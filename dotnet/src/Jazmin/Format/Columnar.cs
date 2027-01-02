using System.Buffers;
using System.Text.Json.Nodes;

namespace Jazmin.Format;

/// <summary>Columnar chunk layout (spec section 5.4): one stream per column, with per-type encodings.</summary>
internal static class Columnar
{
    public const byte Plain = 0, Delta = 1, Dictionary = 2, Bitmap = 3, Scaled = 4;
    private const byte HasNulls = 0x10;
    private const int MaxWriteScale = 15;
    internal const long MaxMantissa = 9007199254740991; // 2^53 - 1
    internal static readonly double[] Pow10 = Enumerable.Range(0, 23).Select(s => Math.Pow(10, s)).ToArray(); // exact for s <= 22

    internal static bool IsAllowed(JazminType type, int encoding) => Allowed(type, encoding);

    private static bool Allowed(JazminType type, int encoding) => TypeNames.IsNested(type) ? encoding == Nested.Encoding : encoding == Plain || (type, encoding) switch
    {
        (JazminType.Bool, Bitmap) => true,
        (JazminType.Int or JazminType.DateTime, Delta) => true,
        (JazminType.Float, Scaled) => true,
        (JazminType.String or JazminType.Decimal, Dictionary) => true,
        _ => false,
    };

    // ---- writing ----------------------------------------------------------------------------

    private static int VarIntSize(long v)
    {
        var z = (ulong)((v << 1) ^ (v >> 63));
        var n = 1;
        while (z >= 0x80) { z >>= 7; n++; }
        return n;
    }

    /// <summary>Adds a delta to the running total of a delta-encoded int or datetime column. Overflowing 64 bits is
    /// damage - the Rust core errors with a checked add; this does the same instead of wrapping (an unchecked wrap of
    /// a datetime can even land back in range and read a silently wrong instant).</summary>
    internal static long DeltaAdd(long previous, long delta, int ordinal)
    {
        try
        {
            return checked(previous + delta);
        }
        catch (OverflowException)
        {
            throw new JazminFormatException($"Chunk {ordinal}: a delta-encoded value overflows 64 bits");
        }
    }

    /// <summary>Scale (0..15) at which m / 10^s gives exactly v's bits, or -1 (always for -0, NaN, infinities).</summary>
    internal static int ScaleOf(double v, out long mantissa)
    {
        mantissa = 0;
        if (!double.IsFinite(v) || (v == 0 && double.IsNegative(v))) return -1;
        for (var s = 0; s <= MaxWriteScale; s++)
        {
            var m = Math.Round(v * Pow10[s]);
            if (Math.Abs(m) > MaxMantissa) return -1;
            if (BitConverter.DoubleToInt64Bits(m / Pow10[s]) == BitConverter.DoubleToInt64Bits(v))
            {
                mantissa = (long)m;
                return s;
            }
        }
        return -1;
    }

    private static void WritePlain(ByteWriter w, JazminType type, List<object> values)
    {
        foreach (var v in values)
        {
            switch (type)
            {
                case JazminType.Bool: w.Byte((bool)v ? (byte)1 : (byte)0); break;
                case JazminType.Int or JazminType.DateTime: w.VarInt((long)v); break;
                case JazminType.Float: w.Float64((double)v); break;
                case JazminType.Binary: w.Blob((byte[])v); break;
                case JazminType.Decimal: Decimals.Write(w, v); break; // scale + integer (spec 5.1)
                default: w.String((string)v); break; // string, json (normalized to text)
            }
        }
    }

    private static byte WriteBody(ByteWriter w, JazminType type, List<object> values)
    {
        switch (type)
        {
            case JazminType.Bool:
            {
                var bits = new byte[(values.Count + 7) >> 3];
                for (var i = 0; i < values.Count; i++) if ((bool)values[i]) bits[i >> 3] |= (byte)(1 << (i & 7));
                w.Bytes(bits);
                return Bitmap;
            }
            case JazminType.Int or JazminType.DateTime when values.Count > 1:
            {
                long plain = 0, delta = VarIntSize((long)values[0]);
                var deltas = new long[values.Count - 1];
                var fits = true;
                for (var i = 0; i < values.Count; i++)
                {
                    plain += VarIntSize((long)values[i]);
                    if (i == 0) continue;
                    try
                    {
                        deltas[i - 1] = checked((long)values[i] - (long)values[i - 1]);
                    }
                    catch (OverflowException)
                    {
                        fits = false;
                        break;
                    }
                    delta += VarIntSize(deltas[i - 1]);
                }
                if (fits && delta < plain)
                {
                    w.VarInt((long)values[0]);
                    foreach (var d in deltas) w.VarInt(d);
                    return Delta;
                }
                WritePlain(w, type, values);
                return Plain;
            }
            case JazminType.Float:
            {
                var scales = new int[values.Count];
                var mantissas = new long[values.Count];
                long scaledSize = 0;
                for (var i = 0; i < values.Count; i++)
                {
                    scales[i] = ScaleOf((double)values[i], out mantissas[i]);
                    scaledSize += scales[i] < 0 ? 9 : 1 + VarIntSize(mantissas[i]);
                }
                if (scaledSize < values.Count * 8L)
                {
                    for (var i = 0; i < values.Count; i++)
                    {
                        if (scales[i] < 0)
                        {
                            w.Byte(255);
                            w.Float64((double)values[i]);
                        }
                        else
                        {
                            w.Byte((byte)scales[i]);
                            w.VarInt(mantissas[i]);
                        }
                    }
                    return Scaled;
                }
                WritePlain(w, type, values);
                return Plain;
            }
            case JazminType.String or JazminType.Decimal:
            {
                var ids = new Dictionary<string, int>(StringComparer.Ordinal);
                foreach (var v in values) ids.TryAdd((string)v, ids.Count);
                if (values.Count > 0 && ids.Count * 2 <= values.Count)
                {
                    w.VarUInt((ulong)ids.Count);
                    foreach (var key in ids.Keys) // insertion order = id order
                    {
                        if (type == JazminType.Decimal) Decimals.Write(w, key);
                        else w.String(key);
                    }
                    foreach (var v in values) w.VarUInt((ulong)ids[(string)v]);
                    return Dictionary;
                }
                WritePlain(w, type, values);
                return Plain;
            }
            default:
                WritePlain(w, type, values);
                return Plain;
        }
    }

    /// <summary>
    /// Encodes one chunk payload. <paramref name="columns"/>[j] holds the chunk's values of column j in
    /// normalized form (null for null).
    /// </summary>
    public static byte[] Encode(IReadOnlyList<JazminType> types, IReadOnlyList<List<object?>> columns, int rowCount)
    {
        var output = new ByteWriter(64 * 1024);
        var body = new ByteWriter(1024);
        for (var j = 0; j < types.Count; j++)
        {
            var all = columns[j];
            byte[]? nulls = null;
            var values = new List<object>(rowCount);
            for (var r = 0; r < rowCount; r++)
            {
                if (all[r] is { } v) values.Add(v);
                else
                {
                    nulls ??= new byte[(rowCount + 7) >> 3];
                    nulls[r >> 3] |= (byte)(1 << (r & 7));
                }
            }
            body.Reset();
            var encoding = WriteBody(body, types[j], values);
            output.VarUInt((ulong)(1 + (nulls?.Length ?? 0) + body.Length));
            output.Byte((byte)(encoding | (nulls is null ? 0 : HasNulls)));
            if (nulls is not null) output.Bytes(nulls);
            output.Bytes(body.AsSpan());
        }
        return output.ToArray();
    }

    // ---- reading ----------------------------------------------------------------------------

    /// <summary>
    /// Decodes a columnar payload into one array per column (public value forms, null for null).
    /// Columns with <paramref name="wanted"/>[j] false are skipped and left null.
    /// </summary>
    public static object?[]?[] Decode(byte[] raw, IReadOnlyList<JazminType> types, int rowCount, int ordinal, bool[]? wanted = null, StringPool? strings = null,
        IReadOnlyList<JazminColumn>? schema = null)
    {
        var typed = DecodeTyped(raw, raw.Length, types, rowCount, ordinal, wanted, strings, schema: schema);
        var columns = new object?[]?[types.Count];
        for (var j = 0; j < typed.Length; j++)
        {
            if (typed[j] is not { } column) continue;
            var values = new object?[rowCount];
            for (var r = 0; r < rowCount; r++) values[r] = column.Get(r);
            columns[j] = values;
        }
        return columns;
    }

    /// <summary>
    /// Decodes a columnar payload into typed columns (no boxing): values are boxed only when read with
    /// <see cref="DecodedColumn.Get"/>. Columns with <paramref name="wanted"/>[j] false are skipped and left null. With
    /// <paramref name="rows"/>, plain text, decimal, json and binary values are made only for the rows it marks (the rows
    /// a query returns); the others are passed over and left null. Values after the last row it marks are not read (nor
    /// checked: whole streams are checked when every row is decoded), so a lookup reads each column only as far as its
    /// row. The payload starts at offset (a nested column's streams are decoded in place), and schema gives the columns
    /// by position: the structure of list and object columns (5.4).
    /// </summary>
    public static DecodedColumn?[] DecodeTyped(byte[] raw, int rawLength, IReadOnlyList<JazminType> types, int rowCount, int ordinal, bool[]? wanted = null, StringPool? strings = null,
        bool[]? rows = null, int offset = 0, IReadOnlyList<JazminColumn>? schema = null)
    {
        // Every column takes at least a bit per row: a damaged row count fails here instead of sizing the arrays.
        if (rowCount < 0 || (rowCount > 0 && rowCount > (long)(rawLength - offset) * 8)) throw new JazminFormatException($"Chunk {ordinal}: row count does not match its size");
        var reader = new ByteReader(raw, offset, rawLength);
        var columns = new DecodedColumn?[types.Count];
        var last = rows is null ? rowCount - 1 : Array.LastIndexOf(rows, true); // the last row read
        for (var j = 0; j < types.Count; j++)
        {
            var length = reader.VarUInt();
            if (length < 1 || length > (ulong)(rawLength - reader.Position))
                throw new JazminFormatException($"Chunk {ordinal}: invalid stream length");
            var end = reader.Position + (int)length;
            if (wanted is not null && !wanted[j])
            {
                reader.Skip((int)length);
                continue;
            }
            var type = types[j];
            var flags = reader.Byte();
            var encoding = flags & 0x0f;
            if ((flags & 0xe0) != 0) throw new JazminFormatException($"Chunk {ordinal}: reserved stream flags are set");
            if (encoding > Nested.Encoding || !Allowed(type, encoding))
                throw new JazminFormatException($"Chunk {ordinal}: encoding {encoding} is not valid for a {type} column");
            byte[]? nulls = (flags & HasNulls) != 0 ? reader.Bytes((rowCount + 7) >> 3).ToArray() : null;
            if (encoding == Nested.Encoding)
            {
                // A list or object: its streams are decoded now (the chunk's bytes are reused afterwards).
                if (schema is null || j >= schema.Count || schema[j].Type != type) throw new JazminFormatException($"Chunk {ordinal}: a nested column has no definition");
                if (reader.Position > end) throw new JazminFormatException($"Chunk {ordinal}: stream length does not match its contents");
                columns[j] = new NestedValues(schema[j], rowCount, nulls, raw, reader.Position, end, rows, ordinal);
                reader.Skip(end - reader.Position);
                continue;
            }
            var column = DecodedColumn.For(type, rowCount, nulls);
            var row = -1;
            int NextRow()
            {
                do row++;
                while (nulls is not null && row < rowCount && (nulls[row >> 3] & (1 << (row & 7))) != 0);
                return row;
            }
            var count = rowCount;
            if (nulls is not null) for (var r = 0; r < rowCount; r++) if ((nulls[r >> 3] & (1 << (r & 7))) != 0) count--;

            switch (encoding)
            {
                case Plain:
                    if (rows is null)
                    {
                        for (var i = 0; i < count; i++) column.ReadPlain(NextRow(), reader, strings);
                        break;
                    }
                    for (var i = 0; i < count; i++)
                    {
                        var r = NextRow();
                        if (r > last) break;
                        if (rows[r]) column.ReadPlain(r, reader, strings);
                        else column.SkipPlain(r, reader);
                    }
                    break;
                case Delta:
                {
                    var longs = ((LongValues)column).Values;
                    long previous = 0;
                    for (var i = 0; i < count; i++)
                    {
                        var r = NextRow();
                        if (r > last) break;
                        var d = reader.VarInt();
                        previous = i == 0 ? d : DeltaAdd(previous, d, ordinal);
                        longs[r] = previous;
                    }
                    break;
                }
                case Dictionary:
                {
                    var k = reader.VarUInt();
                    // Each entry takes at least one byte. The nulls bitmap or k itself may already have run past the stream.
                    if (k < 1 || reader.Position > end || k > (ulong)(end - reader.Position)) throw new JazminFormatException($"Chunk {ordinal}: invalid dictionary size");
                    var entries = new string[(int)k];
                    for (var i = 0; i < entries.Length; i++)
                        entries[i] = type == JazminType.Decimal ? Decimals.ReadText(reader) : strings?.Read(reader) ?? reader.String();
                    var texts = ((StringValues)column).Values;
                    for (var i = 0; i < count; i++)
                    {
                        var r = NextRow();
                        if (r > last) break;
                        var id = reader.VarUInt();
                        if (id >= k) throw new JazminFormatException($"Chunk {ordinal}: dictionary index out of range");
                        texts[r] = entries[(int)id];
                    }
                    break;
                }
                case Bitmap:
                {
                    var bits = reader.Bytes((count + 7) >> 3);
                    var bools = ((BoolValues)column).Values;
                    for (var i = 0; i < count; i++)
                    {
                        var r = NextRow();
                        if (r > last) break;
                        bools[r] = (bits[i >> 3] & (1 << (i & 7))) != 0;
                    }
                    break;
                }
                case Scaled:
                {
                    var doubles = ((DoubleValues)column).Values;
                    for (var i = 0; i < count; i++)
                    {
                        var r = NextRow();
                        if (r > last) break;
                        var s = reader.Byte();
                        double v;
                        if (s == 255) v = reader.Float64();
                        else if (s <= 22)
                        {
                            var m = reader.VarInt();
                            if (m > MaxMantissa + 1 || m < -(MaxMantissa + 1)) throw new JazminFormatException($"Chunk {ordinal}: scaled value out of range");
                            v = m / Pow10[s];
                        }
                        else throw new JazminFormatException($"Chunk {ordinal}: invalid scale {s}");
                        doubles[r] = v;
                    }
                    break;
                }
            }
            if (last < rowCount - 1 && reader.Position <= end) reader.Skip(end - reader.Position); // stopped after the last row read
            else if (reader.Position != end) throw new JazminFormatException($"Chunk {ordinal}: stream length does not match its contents");
            // Every datetime read from the file is in the range the format holds (spec 5.1), whether it is later
            // materialized as a DateTime or compared in its long key form, so a foreign out-of-range value is refused.
            if (type == JazminType.DateTime)
            {
                var instants = ((LongValues)column).Values;
                for (var r = 0; r < rowCount; r++)
                    if (nulls is null || (nulls[r >> 3] & (1 << (r & 7))) == 0) Values.CheckDateMs(instants[r]);
            }
            columns[j] = column;
        }
        if (reader.Position != rawLength) throw new JazminFormatException($"Chunk {ordinal} has trailing bytes");
        return columns;
    }
}

internal static partial class ColumnarRange
{
    /// <summary>Passes over one plain value of a type, making nothing.</summary>
    private static void Skip(ByteReader reader, JazminType type)
    {
        switch (type)
        {
            case JazminType.Bool: reader.Byte(); break;
            case JazminType.Int or JazminType.DateTime: reader.VarInt(); break;
            case JazminType.Float: reader.Float64(); break;
            case JazminType.Decimal: Decimals.Skip(reader); break;
            default: reader.Skip(reader.Length()); break; // string, json, binary
        }
    }

    private static bool Bit(byte[] bits, int at, int i) => (bits[at + (i >> 3)] & (1 << (i & 7))) != 0;

    /// <summary>
    /// A list's lengths (one int stream without nulls, a length per list): where the items of lists [from, to) start
    /// (to - from + 1 entries, the last where list to - 1's items end), and how many items all <paramref name="entries"/>
    /// lists have. No array of every length is made.
    /// </summary>
    public static int[] Starts(byte[] raw, int at, int limit, int entries, int from, int to, int ordinal, out int total)
    {
        var reader = new ByteReader(raw, at, limit);
        var length = reader.VarUInt();
        if (length < 1 || length > (ulong)reader.Remaining) throw new JazminFormatException($"Chunk {ordinal}: invalid stream length");
        var flags = reader.Byte();
        var encoding = flags & 0x0f;
        if ((flags & 0xf0) != 0 || encoding is not (Columnar.Plain or Columnar.Delta)) throw new JazminFormatException($"Chunk {ordinal}: list lengths are not valid");
        var starts = new int[to - from + 1];
        long sum = 0, previous = 0;
        for (var r = 0; r < entries; r++)
        {
            var v = reader.VarInt();
            if (encoding == Columnar.Delta) v = previous = r == 0 ? v : unchecked(previous + v);
            if (v < 0) throw new JazminFormatException($"Chunk {ordinal}: invalid list length");
            if (r == from) starts[0] = (int)sum;
            sum += v;
            if (sum > int.MaxValue) throw new JazminFormatException($"Chunk {ordinal}: too many list items");
            if (r >= from && r < to) starts[r - from + 1] = (int)sum;
        }
        if (reader.Remaining != 0) throw new JazminFormatException($"Chunk {ordinal}: stream length does not match its contents");
        if (from >= entries) starts[0] = (int)sum;
        total = (int)sum;
        return starts;
    }

    /// <summary>
    /// Entries [from, to) of one stream (its length at <paramref name="at"/>), as a column of to - from entries: values
    /// before are passed over and later ones are not read, so one row of a nested column costs little more than its own
    /// values. The rest of the stream is not checked (a whole stream is decoded by <see cref="Columnar.DecodeTyped"/>).
    /// </summary>
    public static DecodedColumn Decode(byte[] raw, int at, int limit, JazminType type, int entries, int from, int to, int ordinal, StringPool? strings = null)
    {
        var reader = new ByteReader(raw, at, limit);
        var length = reader.VarUInt();
        if (length < 1 || length > (ulong)reader.Remaining) throw new JazminFormatException($"Chunk {ordinal}: invalid stream length");
        var flags = reader.Byte();
        var encoding = flags & 0x0f;
        if ((flags & 0xe0) != 0) throw new JazminFormatException($"Chunk {ordinal}: reserved stream flags are set");
        if (encoding > Columnar.Scaled || !Columnar.IsAllowed(type, encoding))
            throw new JazminFormatException($"Chunk {ordinal}: encoding {encoding} is not valid for a {type} column");
        var all = (flags & 0x10) != 0 ? reader.Position : -1; // the stream's null bitmap, read in place
        if (all >= 0) reader.Skip((entries + 7) >> 3);
        var n = to - from;
        byte[]? nulls = null;
        if (all >= 0)
        {
            nulls = new byte[(n + 7) >> 3];
            for (var i = 0; i < n; i++) if (Bit(raw, all, from + i)) nulls[i >> 3] |= (byte)(1 << (i & 7));
        }
        var column = DecodedColumn.For(type, n, nulls);
        bool IsNull(int r) => all >= 0 && Bit(raw, all, r);
        switch (encoding)
        {
            case Columnar.Plain:
                for (var r = 0; r < to; r++)
                {
                    if (IsNull(r)) continue;
                    if (r >= from) column.ReadPlain(r - from, reader, strings);
                    else Skip(reader, type);
                }
                break;
            case Columnar.Delta:
            {
                var longs = ((LongValues)column).Values;
                long previous = 0;
                var first = true;
                for (var r = 0; r < to; r++)
                {
                    if (IsNull(r)) continue;
                    var d = reader.VarInt();
                    previous = first ? d : Columnar.DeltaAdd(previous, d, ordinal);
                    first = false;
                    if (r >= from) longs[r - from] = previous;
                }
                break;
            }
            case Columnar.Dictionary:
            {
                // Where each entry starts; only the entries these rows use become text (once each).
                var k = reader.VarUInt();
                if (k < 1 || k > (ulong)reader.Remaining) throw new JazminFormatException($"Chunk {ordinal}: invalid dictionary size");
                var count = (int)k;
                var offsets = ArrayPool<int>.Shared.Rent(count);
                var made = ArrayPool<string?>.Shared.Rent(count);
                try
                {
                    for (var i = 0; i < count; i++)
                    {
                        offsets[i] = reader.Position;
                        if (type == JazminType.Decimal) Decimals.Skip(reader);
                        else reader.Skip(reader.Length());
                    }
                    var texts = ((StringValues)column).Values;
                    for (var r = 0; r < to; r++)
                    {
                        if (IsNull(r)) continue;
                        var id = reader.VarUInt();
                        if (id >= k) throw new JazminFormatException($"Chunk {ordinal}: dictionary index out of range");
                        if (r < from) continue;
                        if (made[id] is not { } text)
                        {
                            var entry = new ByteReader(raw, offsets[id], limit);
                            made[id] = text = type == JazminType.Decimal ? Decimals.ReadText(entry) : strings?.Read(entry) ?? entry.String();
                        }
                        texts[r - from] = text;
                    }
                }
                finally
                {
                    ArrayPool<int>.Shared.Return(offsets);
                    ArrayPool<string?>.Shared.Return(made, clearArray: true);
                }
                break;
            }
            case Columnar.Bitmap:
            {
                var count = entries;
                if (all >= 0) for (var r = 0; r < entries; r++) if (Bit(raw, all, r)) count--;
                var bits = reader.Bytes((count + 7) >> 3);
                var bools = ((BoolValues)column).Values;
                var i = 0;
                for (var r = 0; r < to; r++)
                {
                    if (IsNull(r)) continue;
                    if (r >= from) bools[r - from] = (bits[i >> 3] & (1 << (i & 7))) != 0;
                    i++;
                }
                break;
            }
            case Columnar.Scaled:
            {
                var doubles = ((DoubleValues)column).Values;
                for (var r = 0; r < to; r++)
                {
                    if (IsNull(r)) continue;
                    var s = reader.Byte();
                    double v;
                    if (s == 255) v = reader.Float64();
                    else if (s <= 22)
                    {
                        var m = reader.VarInt();
                        if (m > Columnar.MaxMantissa + 1 || m < -(Columnar.MaxMantissa + 1)) throw new JazminFormatException($"Chunk {ordinal}: scaled value out of range");
                        v = m / Columnar.Pow10[s];
                    }
                    else throw new JazminFormatException($"Chunk {ordinal}: invalid scale {s}");
                    if (r >= from) doubles[r - from] = v;
                }
                break;
            }
        }
        return column;
    }
}

/// <summary>A decoded column of one chunk: typed values by row, boxed only when read.</summary>
internal abstract class DecodedColumn(byte[]? nulls)
{
    /// <summary>The null bitmap (null: no nulls).</summary>
    protected byte[]? NullBits { get; } = nulls;

    public bool IsNull(int row) => NullBits is not null && (NullBits[row >> 3] & (1 << (row & 7))) != 0;

    public object? Get(int row) => IsNull(row) ? null : Box(row);

    protected abstract object Box(int row);

    public abstract void ReadPlain(int row, ByteReader reader, StringPool? strings);

    /// <summary>Passes over a plain value of a row no one reads. Numbers and bools cost as little to read.</summary>
    public virtual void SkipPlain(int row, ByteReader reader) => ReadPlain(row, reader, null);

    public static DecodedColumn For(JazminType type, int rows, byte[]? nulls) => type switch
    {
        JazminType.Int => new LongValues(rows, nulls, dates: false),
        JazminType.DateTime => new LongValues(rows, nulls, dates: true),
        JazminType.Float => new DoubleValues(rows, nulls),
        JazminType.Bool => new BoolValues(rows, nulls),
        JazminType.String => new StringValues(rows, nulls, decimals: false),
        JazminType.Decimal => new StringValues(rows, nulls, decimals: true),
        JazminType.Json => new JsonValues(rows, nulls),
        _ => new BlobValues(rows, nulls),
    };
}

internal sealed class LongValues(int rows, byte[]? nulls, bool dates) : DecodedColumn(nulls)
{
    public long[] Values { get; } = new long[rows];
    protected override object Box(int row) => dates ? Format.Values.FromEpochMs(Values[row]) : Format.Values.BoxInt(Values[row]);
    public override void ReadPlain(int row, ByteReader reader, StringPool? strings) => Values[row] = reader.VarInt();
}

internal sealed class DoubleValues(int rows, byte[]? nulls) : DecodedColumn(nulls)
{
    public double[] Values { get; } = new double[rows];
    protected override object Box(int row) => Values[row];
    public override void ReadPlain(int row, ByteReader reader, StringPool? strings) => Values[row] = reader.Float64();
}

internal sealed class BoolValues(int rows, byte[]? nulls) : DecodedColumn(nulls)
{
    public bool[] Values { get; } = new bool[rows];
    protected override object Box(int row) => Values[row] ? Format.Values.BoxedTrue : Format.Values.BoxedFalse;
    public override void ReadPlain(int row, ByteReader reader, StringPool? strings) => Values[row] = reader.Byte() != 0;
}

internal sealed class StringValues(int rows, byte[]? nulls, bool decimals) : DecodedColumn(nulls)
{
    public string[] Values { get; } = new string[rows];
    protected override object Box(int row) => Values[row];
    public override void ReadPlain(int row, ByteReader reader, StringPool? strings) =>
        Values[row] = decimals ? Decimals.ReadText(reader) : strings?.Read(reader) ?? reader.String();

    public override void SkipPlain(int row, ByteReader reader)
    {
        if (decimals) Decimals.Skip(reader);
        else reader.Skip(reader.Length());
    }
}

/// <summary>
/// Json values as stored (UTF-8). Typed reads deserialize them straight into objects, with no text or JsonNode in
/// between; a JsonNode is made only when one is asked for, then kept (a row's value is the same node each time). A
/// value is checked when it is read.
/// </summary>
internal sealed class JsonValues(int rows, byte[]? nulls) : DecodedColumn(nulls)
{
    public byte[][] Raw { get; } = new byte[rows][];
    private System.Text.Json.Nodes.JsonNode?[]? _nodes;

    protected override object Box(int row) =>
        (_nodes ??= new System.Text.Json.Nodes.JsonNode?[Raw.Length])[row] ??= Format.Values.ParseJson(Raw[row], "A json value") ?? throw new JazminFormatException("json value is null");

    public override void ReadPlain(int row, ByteReader reader, StringPool? strings) => Raw[row] = reader.Bytes(reader.Length()).ToArray();

    public override void SkipPlain(int row, ByteReader reader) => reader.Skip(reader.Length());
}

internal sealed class BlobValues(int rows, byte[]? nulls) : DecodedColumn(nulls)
{
    public object[] Values { get; } = new object[rows];
    protected override object Box(int row) => Values[row];
    public override void ReadPlain(int row, ByteReader reader, StringPool? strings) => Values[row] = reader.Blob();

    public override void SkipPlain(int row, ByteReader reader) => reader.Skip(reader.Length()); // a length, then bytes
}
