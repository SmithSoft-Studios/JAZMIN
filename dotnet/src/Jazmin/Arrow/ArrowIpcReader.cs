using System.Buffers.Binary;
using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using Jazmin.Format;

namespace Jazmin;

/// <summary>What the bytes of an Arrow IPC stream start with, so a stream that comes in pieces can be fed a message at a time.</summary>
internal enum ArrowPieceKind
{
    /// <summary>The schema's message, whole.</summary>
    Schema,

    /// <summary>A record batch's message, whole.</summary>
    Batch,

    /// <summary>The mark that ends the stream.</summary>
    End,

    /// <summary>The start of a message, or nothing: more bytes are needed to say.</summary>
    More,
}

internal readonly record struct ArrowPiece(ArrowPieceKind Kind, int Size);

/// <summary>
/// Rows from Arrow record batches: the messages of an Arrow IPC stream (metadata version 5) as rows for a writer, an
/// update or an append. A faithful managed port of the Rust core's <c>arrow_read.rs</c>. Nothing in a message is
/// trusted: each place in it is checked before it is read. Every unsupported Arrow type is refused by name.
/// </summary>
internal static class ArrowIpcReader
{
    /// <summary>Lists and structs nested deeper than this are refused: more than a JAZMIN column can be.</summary>
    private const int MaxDepth = 66;

    private static JazminFormatException Broken() => new("The Arrow data is damaged");

    private static JazminValidationException Invalid(string message) => new(message);

    /// <summary>A table of a FlatBuffers buffer: its fields are found by its vtable, and one left out has its default.</summary>
    private readonly struct Flat
    {
        private readonly byte[] _bytes;
        public readonly int AtPos;
        private readonly int _vtable;
        private readonly int _size;

        private Flat(byte[] bytes, int at, int vtable, int size)
        {
            _bytes = bytes;
            AtPos = at;
            _vtable = vtable;
            _size = size;
        }

        public static Flat At(byte[] bytes, int at)
        {
            var back = (long)ReadI32(bytes, at);
            var vtable = at - back;
            if (vtable < 0 || vtable > int.MaxValue) throw Broken();
            var size = ReadU16(bytes, (int)vtable);
            return new Flat(bytes, at, (int)vtable, size);
        }

        /// <summary>Where a field is, if it is there.</summary>
        public int? Place(int field)
        {
            var slot = 4 + 2 * field;
            if (slot + 2 > _size) return null;
            var distance = ReadU16(_bytes, _vtable + slot);
            return distance != 0 ? AtPos + distance : null;
        }

        public byte Byte(int field) => Place(field) is { } at ? ReadU8(_bytes, at) : (byte)0;

        public short Short(int field) => Place(field) is { } at ? (short)ReadU16(_bytes, at) : (short)0;

        public int Int(int field, int defaultValue) => Place(field) is { } at ? ReadI32(_bytes, at) : defaultValue;

        public long Long(int field) => Place(field) is { } at ? ReadI64(_bytes, at) : 0L;

        private int Follow(int at)
        {
            var distance = (long)ReadU32(_bytes, at);
            var target = at + distance;
            if (target < 0 || target > int.MaxValue) throw Broken();
            return (int)target;
        }

        public Flat? Table(int field) => Place(field) is { } at ? At(_bytes, Follow(at)) : null;

        /// <summary>A vector: where its first item is, and how many there are of <paramref name="size"/> bytes each, all inside the buffer.</summary>
        public (int First, int Count) Vector(int field, int size)
        {
            if (Place(field) is not { } at) return (0, 0);
            var start = Follow(at);
            var count = (long)ReadU32(_bytes, start);
            var first = start + 4;
            var end = count * size + first;
            if (end > _bytes.Length) throw Broken();
            return (first, (int)count);
        }

        public string? Text(int field)
        {
            if (Place(field) is null) return null;
            var (first, count) = Vector(field, 1);
            if (first + count > _bytes.Length) throw Broken();
            try
            {
                return StrictUtf8.GetString(_bytes, first, count);
            }
            catch (DecoderFallbackException)
            {
                throw Broken();
            }
        }

        public List<Flat> Tables(int field)
        {
            var (first, count) = Vector(field, 4);
            var result = new List<Flat>(count);
            for (var i = 0; i < count; i++) result.Add(At(_bytes, Follow(first + 4 * i)));
            return result;
        }

        /// <summary>A vector of structs of two 64-bit numbers each (FieldNode, Buffer), none negative.</summary>
        public List<long[]> Pairs(int field)
        {
            var (first, count) = Vector(field, 16);
            var result = new List<long[]>(count);
            for (var i = 0; i < count; i++)
            {
                var a = ReadI64(_bytes, first + 16 * i);
                var b = ReadI64(_bytes, first + 16 * i + 8);
                if (a < 0 || b < 0) throw Broken();
                result.Add(new[] { a, b });
            }
            return result;
        }
    }

    private static readonly UTF8Encoding StrictUtf8 = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

    /// <summary>An encapsulated message: its header, which must be of the kind wanted, and its body.</summary>
    private static (Flat Header, byte[] Body) Message(byte[] bytes, byte kind)
    {
        if (bytes.Length < 4 || ReadU32(bytes, 0) != 0xffffffff) throw Broken();
        var size = ReadI32(bytes, 4);
        if (size < 0 || 8L + size > bytes.Length) throw Broken();
        var metadata = bytes[8..(8 + size)];
        var root = Flat.At(metadata, (int)ReadU32(metadata, 0));
        // Message: version, the header's kind, the header, bodyLength.
        if (root.Byte(1) != kind) throw Broken();
        var length = root.Long(3);
        if (length < 0 || 8L + size + length > bytes.Length) throw Broken();
        var body = bytes[(8 + size)..(8 + size + (int)length)];
        return (root.Table(2) ?? throw Broken(), body);
    }

    /// <summary>What the bytes of an Arrow IPC stream start with (see the summary): a message at a time, from the front.</summary>
    public static ArrowPiece Piece(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length < 4) return new ArrowPiece(ArrowPieceKind.More, 0);
        if (!(bytes[0] == 0xff && bytes[1] == 0xff && bytes[2] == 0xff && bytes[3] == 0xff)) throw Broken();
        if (bytes.Length < 8) return new ArrowPiece(ArrowPieceKind.More, 0);
        var size = BinaryPrimitives.ReadInt32LittleEndian(bytes[4..8]);
        if (size < 0) throw Broken();
        if (size == 0) return new ArrowPiece(ArrowPieceKind.End, 8);
        if (bytes.Length < 8 + size) return new ArrowPiece(ArrowPieceKind.More, 0);
        var metadata = bytes[8..(8 + size)].ToArray();
        var root = Flat.At(metadata, (int)ReadU32(metadata, 0));
        var kind = root.Byte(1);
        var body = root.Long(3);
        if (body < 0) throw Broken();
        var whole = 8L + size + body;
        if (whole > int.MaxValue) throw Broken();
        return kind switch
        {
            2 => throw Invalid("The Arrow data has dictionaries, which this version does not read: an Arrow library writes them as plain columns"),
            1 when bytes.Length < whole => new ArrowPiece(ArrowPieceKind.More, 0),
            3 when bytes.Length < whole => new ArrowPiece(ArrowPieceKind.More, 0),
            1 => new ArrowPiece(ArrowPieceKind.Schema, (int)whole),
            3 => new ArrowPiece(ArrowPieceKind.Batch, (int)whole),
            _ => throw Broken(),
        };
    }

    /// <summary>The Arrow types that are read.</summary>
    private enum KindTag { Null, Bool, Int, Single, Double, Text, Binary, Timestamp, Decimal, List, Struct }

    private readonly record struct Kind(KindTag Tag, int IntSize = 0, bool Signed = false, bool Large = false, long Unit = 0, bool Zoned = false, int Scale = 0);

    /// <summary>A column of a schema, the items of a list or a field of a struct.</summary>
    private sealed class Field
    {
        public required string Name { get; init; }
        public required bool Nullable { get; init; }
        public required Kind Kind { get; init; }

        /// <summary>What the field's metadata says its text is: jazmin:type, or the extension type arrow.json.</summary>
        public JazminType? Marked { get; init; }

        public required List<Field> Children { get; init; }

        /// <summary><paramref name="left"/> is how many more fields the schema may have: damaged data can lead to one field from many places.</summary>
        public static Field Read(Flat table, int depth, ref int left)
        {
            if (--left < 0) throw Broken();
            if (depth > MaxDepth) throw Invalid("Lists and structs of the Arrow data are nested too deep");
            // Field: name, nullable, the type's kind, the type, dictionary, children, custom_metadata.
            var name = table.Text(0) ?? "";
            JazminValidationException Refuse(string what) =>
                Invalid($"Column '{name}' is an Arrow {what}, which has no column type: cast it to another type first");
            if (table.Table(4) is not null) throw Refuse("dictionary");
            var of = table.Table(3);
            short ShortOf(int field) => of?.Short(field) ?? 0;
            int IntOf(int field, int d) => of?.Int(field, d) ?? d;
            Kind kind;
            switch (table.Byte(2))
            {
                case 1: kind = new Kind(KindTag.Null); break;
                case 2:
                    var signed = (of?.Byte(1) ?? 0) != 0;
                    kind = IntOf(0, 0) switch
                    {
                        8 or 16 or 32 or 64 => new Kind(KindTag.Int, IntSize: IntOf(0, 0) / 8, Signed: signed),
                        _ => throw Broken(),
                    };
                    break;
                case 3:
                    kind = ShortOf(0) switch
                    {
                        1 => new Kind(KindTag.Single),
                        2 => new Kind(KindTag.Double),
                        _ => throw Refuse("half-precision float"),
                    };
                    break;
                case 4: kind = new Kind(KindTag.Binary, Large: false); break;
                case 5: kind = new Kind(KindTag.Text, Large: false); break;
                case 6: kind = new Kind(KindTag.Bool); break;
                case 7:
                    kind = IntOf(2, 128) switch
                    {
                        128 => new Kind(KindTag.Decimal, Scale: IntOf(1, 0)),
                        _ => throw Refuse("decimal of another size than 128 bits"),
                    };
                    break;
                case 8: throw Refuse("date");
                case 9: throw Refuse("time");
                case 10:
                    var unit = ShortOf(0) switch
                    {
                        0 => 1L,
                        1 => 1_000L,
                        2 => 1_000_000L,
                        3 => 1_000_000_000L,
                        _ => throw Broken(),
                    };
                    var zone = of?.Text(1);
                    kind = new Kind(KindTag.Timestamp, Unit: unit, Zoned: !string.IsNullOrEmpty(zone));
                    break;
                case 11: throw Refuse("interval");
                case 12: kind = new Kind(KindTag.List, Large: false); break;
                case 13: kind = new Kind(KindTag.Struct); break;
                case 14: throw Refuse("union");
                case 15: throw Refuse("fixed-size binary");
                case 16: throw Refuse("fixed-size list");
                case 17: throw Refuse("map");
                case 18: throw Refuse("duration");
                case 19: kind = new Kind(KindTag.Binary, Large: true); break;
                case 20: kind = new Kind(KindTag.Text, Large: true); break;
                case 21: kind = new Kind(KindTag.List, Large: true); break;
                default: throw Refuse("type that this version does not read");
            }
            var children = new List<Field>();
            foreach (var child in table.Tables(5)) children.Add(Read(child, depth + 1, ref left));
            if (kind.Tag == KindTag.List && children.Count != 1) throw Broken();
            JazminType? marked = null;
            foreach (var pair in table.Tables(6))
            {
                switch (pair.Text(0), pair.Text(1))
                {
                    case ("jazmin:type", "decimal"): marked = JazminType.Decimal; break;
                    case ("ARROW:extension:name", "arrow.json"): marked = JazminType.Json; break;
                }
            }
            return new Field
            {
                Name = name,
                Nullable = table.Byte(1) != 0,
                Kind = kind,
                Marked = kind.Tag == KindTag.Text ? marked : null,
                Children = children,
            };
        }

        /// <summary>The JAZMIN column for this field.</summary>
        public JazminColumn Column(string name)
        {
            var columnType = Kind.Tag switch
            {
                KindTag.Null => throw Invalid($"Column '{Name}' has no values to take its type from: give the columns"),
                KindTag.Bool => JazminType.Bool,
                KindTag.Int => JazminType.Int,
                KindTag.Single or KindTag.Double => JazminType.Float,
                KindTag.Text => Marked ?? JazminType.String,
                KindTag.Binary => JazminType.Binary,
                KindTag.Timestamp => JazminType.DateTime,
                KindTag.Decimal => JazminType.Decimal,
                KindTag.List => JazminType.List,
                KindTag.Struct => JazminType.Object,
                _ => throw Broken(),
            };
            return new JazminColumn(name, columnType)
            {
                Nullable = Nullable,
                Item = columnType == JazminType.List ? Children[0].Column("item") : null,
                Fields = columnType == JazminType.Object ? Children.Select(c => c.Column(c.Name)).ToList() : null,
            };
        }
    }

    /// <summary>The buffers of one column of a batch.</summary>
    private sealed class Cells
    {
        public required Field Field { get; init; }
        public required int Length { get; init; }

        /// <summary>A bit for each value, set when it is not null. Absent when none is.</summary>
        public byte[]? Valid { get; set; }
        public int ValidFrom { get; set; }

        public byte[] Offsets { get; set; } = Array.Empty<byte>();
        public int OffsetsFrom { get; set; }
        public int OffsetsLen { get; set; }

        public byte[] Data { get; set; } = Array.Empty<byte>();
        public int DataFrom { get; set; }
        public int DataLen { get; set; }

        public List<Cells> Children { get; } = new();

        public bool IsNull(int at) => Field.Kind.Tag == KindTag.Null
            || (Valid is not null && (Valid[ValidFrom + at / 8] >> (at % 8) & 1) == 0);
    }

    /// <summary>The buffers of a batch, taken in the order its columns have them.</summary>
    private sealed class Taking
    {
        private readonly IEnumerator<long[]> _nodes;
        private readonly IEnumerator<long[]> _buffers;
        private readonly byte[] _body;

        public Taking(List<long[]> nodes, List<long[]> buffers, byte[] body)
        {
            _nodes = nodes.GetEnumerator();
            _buffers = buffers.GetEnumerator();
            _body = body;
        }

        /// <summary>The next buffer (its start and length), which holds at least <paramref name="needed"/> bytes (null: more than there can be).</summary>
        private (int Start, int Length) Buffer(long? needed)
        {
            if (!_buffers.MoveNext()) throw Broken();
            var start = _buffers.Current[0];
            var length = _buffers.Current[1];
            var end = start + length;
            if (end > _body.Length) throw Broken();
            if (needed is null || length < needed) throw Broken();
            return ((int)start, (int)length);
        }

        public Cells MakeCells(Field field)
        {
            if (!_nodes.MoveNext()) throw Broken();
            var length = (int)_nodes.Current[0];
            var nulls = _nodes.Current[1];
            var cells = new Cells { Field = field, Length = length };
            if (field.Kind.Tag == KindTag.Null) return cells;
            var (validStart, validLen) = Buffer(0);
            if (nulls > 0)
            {
                var need = (length + 7) / 8;
                if (validLen < need) throw Broken();
                cells.Valid = _body;
                cells.ValidFrom = validStart;
            }
            switch (field.Kind.Tag)
            {
                case KindTag.Null:
                case KindTag.Struct:
                    break;
                case KindTag.Bool:
                    (cells.DataFrom, cells.DataLen) = Buffer((length + 7) / 8);
                    cells.Data = _body;
                    break;
                case KindTag.Int:
                    (cells.DataFrom, cells.DataLen) = Buffer((long)length * field.Kind.IntSize);
                    cells.Data = _body;
                    break;
                case KindTag.Single:
                    (cells.DataFrom, cells.DataLen) = Buffer((long)length * 4);
                    cells.Data = _body;
                    break;
                case KindTag.Double:
                case KindTag.Timestamp:
                    (cells.DataFrom, cells.DataLen) = Buffer((long)length * 8);
                    cells.Data = _body;
                    break;
                case KindTag.Decimal:
                    (cells.DataFrom, cells.DataLen) = Buffer((long)length * 16);
                    cells.Data = _body;
                    break;
                case KindTag.Text:
                case KindTag.Binary:
                case KindTag.List:
                    var size = field.Kind.Large ? 8 : 4;
                    var offsetsNeed = length == 0 ? (long?)0 : (long)(length + 1) * size;
                    (cells.OffsetsFrom, cells.OffsetsLen) = Buffer(offsetsNeed);
                    cells.Offsets = _body;
                    if (field.Kind.Tag != KindTag.List)
                    {
                        (cells.DataFrom, cells.DataLen) = Buffer(0);
                        cells.Data = _body;
                    }
                    break;
            }
            foreach (var child in field.Children)
            {
                var c = MakeCells(child);
                if (field.Kind.Tag == KindTag.Struct && c.Length < length) throw Broken();
                cells.Children.Add(c);
            }
            return cells;
        }
    }

    /// <summary>A whole number of 128 bits, divided by ten to the power of <paramref name="scale"/>, as text: every digit the type has.</summary>
    internal static string DecimalText(Int128 unscaled, int scale)
    {
        var magnitude = unscaled < 0 ? (UInt128)(-unscaled) : (UInt128)unscaled;
        var digits = magnitude.ToString(CultureInfo.InvariantCulture);
        var sign = unscaled < 0 ? "-" : "";
        var places = (int)Math.Abs((long)scale);
        if (scale < 0 && unscaled != 0) return $"{sign}{digits}{new string('0', places)}";
        if (scale <= 0) return $"{sign}{digits}";
        if (digits.Length > places)
        {
            var whole = digits[..(digits.Length - places)];
            var part = digits[(digits.Length - places)..];
            return $"{sign}{whole}.{part}";
        }
        return $"{sign}0.{digits.PadLeft(places, '0')}";
    }

    private static int Offset(Cells cells, int at, bool large)
    {
        if (large)
        {
            var value = ReadI64(cells.Offsets, cells.OffsetsFrom + 8 * at);
            if (value < 0 || value > int.MaxValue) throw Broken();
            return (int)value;
        }
        var v = ReadI32(cells.Offsets, cells.OffsetsFrom + 4 * at);
        if (v < 0) throw Broken();
        return v;
    }

    private static (int Start, int End) Range(Cells cells, int at, bool large)
    {
        var start = Offset(cells, at, large);
        var end = Offset(cells, at + 1, large);
        if (start > end) throw Broken();
        return (start, end);
    }

    private static byte[] Bytes(Cells cells, int at, bool large)
    {
        var (start, end) = Range(cells, at, large);
        if (cells.DataFrom + end > cells.Data.Length || start > end) throw Broken();
        return cells.Data[(cells.DataFrom + start)..(cells.DataFrom + end)];
    }

    private static string TextAt(Cells cells, int at, bool large)
    {
        try
        {
            return StrictUtf8.GetString(Bytes(cells, at, large));
        }
        catch (DecoderFallbackException)
        {
            throw Broken();
        }
    }

    private static Int128 IntAt(Cells cells, int at, int size, bool signed)
    {
        var data = cells.Data;
        var f = cells.DataFrom;
        return (size, signed) switch
        {
            (1, true) => (sbyte)ReadU8(data, f + at),
            (1, false) => ReadU8(data, f + at),
            (2, true) => BinaryPrimitives.ReadInt16LittleEndian(Slice(data, f + 2 * at, 2)),
            (2, false) => BinaryPrimitives.ReadUInt16LittleEndian(Slice(data, f + 2 * at, 2)),
            (4, true) => BinaryPrimitives.ReadInt32LittleEndian(Slice(data, f + 4 * at, 4)),
            (4, false) => BinaryPrimitives.ReadUInt32LittleEndian(Slice(data, f + 4 * at, 4)),
            (_, true) => BinaryPrimitives.ReadInt64LittleEndian(Slice(data, f + 8 * at, 8)),
            (_, false) => BinaryPrimitives.ReadUInt64LittleEndian(Slice(data, f + 8 * at, 8)),
        };
    }

    private static double FloatAt(Cells cells, int at) => cells.Field.Kind.Tag == KindTag.Single
        ? BinaryPrimitives.ReadSingleLittleEndian(Slice(cells.Data, cells.DataFrom + 4 * at, 4))
        : BinaryPrimitives.ReadDoubleLittleEndian(Slice(cells.Data, cells.DataFrom + 8 * at, 8));

    /// <summary>A value as the value of a column, in the reader's row form (datetime as DateTime, nested as JsonNode).</summary>
    private static object? Value(Cells cells, int at, JazminColumn column)
    {
        if (cells.IsNull(at)) return null;
        var kind = cells.Field.Kind;
        JazminValidationException Refused(string why) => Invalid($"Column '{column.Name}' {why}");
        switch (column.Type, kind.Tag)
        {
            case (JazminType.Bool, KindTag.Bool):
                return (cells.Data[cells.DataFrom + at / 8] >> (at % 8) & 1) == 1;
            case (JazminType.Int, KindTag.Int):
            {
                var n = IntAt(cells, at, kind.IntSize, kind.Signed);
                if (n < long.MinValue || n > long.MaxValue) throw Refused($"is int: {n} does not fit in 64 bits");
                return (long)n;
            }
            case (JazminType.Int, KindTag.Single or KindTag.Double):
            {
                var n = FloatAt(cells, at);
                if (n % 1 != 0 || Math.Abs(n) > 9_007_199_254_740_992.0)
                    throw Refused($"is int: the float {n.ToString(CultureInfo.InvariantCulture)} is not a whole number it can hold exactly");
                return (long)n;
            }
            case (JazminType.Float, KindTag.Single or KindTag.Double):
                return FloatAt(cells, at);
            case (JazminType.Float, KindTag.Int):
                return (double)IntAt(cells, at, kind.IntSize, kind.Signed);
            case (JazminType.Decimal, KindTag.Decimal):
                if (Math.Abs((long)kind.Scale) > 1_000) throw Refused($"is decimal: a scale of {kind.Scale} is more than it can hold");
                return DecimalText(BinaryPrimitives.ReadInt128LittleEndian(Slice(cells.Data, cells.DataFrom + 16 * at, 16)), kind.Scale);
            case (JazminType.Decimal, KindTag.Int):
                return IntAt(cells, at, kind.IntSize, kind.Signed).ToString(CultureInfo.InvariantCulture);
            case (JazminType.Decimal, KindTag.Text):
                return TextAt(cells, at, kind.Large);
            case (JazminType.String, KindTag.Text) when cells.Field.Marked is null:
                return TextAt(cells, at, kind.Large);
            case (JazminType.Json, KindTag.Text):
                var text = TextAt(cells, at, kind.Large);
                return Values.ParseJson(text, "A json value") ?? throw Refused("is json: a text is not valid JSON");
            case (JazminType.DateTime, KindTag.Timestamp) when !kind.Zoned:
                throw Refused("is datetime: a timestamp must have a time zone (for example UTC)");
            case (JazminType.DateTime, KindTag.Timestamp):
            {
                var n = ReadI64(cells.Data, cells.DataFrom + 8 * at);
                long ms;
                if (kind.Unit > 1)
                {
                    // Integer floor division, like the Rust core's div_euclid: a (double) divide loses precision past
                    // 2^53 and can round a large nanosecond value up across a millisecond boundary.
                    ms = FloorDiv(n, kind.Unit / 1_000);
                }
                else
                {
                    try
                    {
                        ms = checked(n * 1_000);
                    }
                    catch (OverflowException)
                    {
                        throw Refused($"is datetime: {n} seconds since 1970 is out of range");
                    }
                }
                try
                {
                    return DateTimeOffset.FromUnixTimeMilliseconds(ms).UtcDateTime;
                }
                catch (ArgumentOutOfRangeException)
                {
                    throw Refused($"is datetime: {ms} milliseconds since 1970 is out of range");
                }
            }
            case (JazminType.Binary, KindTag.Binary):
                return Bytes(cells, at, kind.Large);
            case (JazminType.List, KindTag.List):
            {
                var item = column.Item ?? throw Broken();
                if (cells.Children.Count != 1) throw Broken();
                var items = cells.Children[0];
                var (start, end) = Range(cells, at, kind.Large);
                if (end > items.Length) throw Broken();
                var array = new JsonArray();
                for (var i = start; i < end; i++) array.Add(LeafJson(item, items, i));
                return array;
            }
            case (JazminType.Object, KindTag.Struct):
            {
                var fields = column.Fields ?? throw Broken();
                var obj = new JsonObject();
                var found = 0;
                foreach (var field in fields)
                {
                    var child = cells.Children.FirstOrDefault(c => c.Field.Name == field.Name);
                    if (child is null) { obj[field.Name] = null; continue; }
                    found++;
                    obj[field.Name] = LeafJson(field, child, at);
                }
                if (found != cells.Children.Count)
                {
                    var names = cells.Children.Select(c => c.Field.Name);
                    var unknown = Unknown(names, fields);
                    throw Refused(unknown is not null ? $"has no field '{unknown}'" : "has a field more than once in the Arrow data");
                }
                return obj;
            }
            default:
                var given = kind.Tag switch
                {
                    KindTag.Null => "null",
                    KindTag.Bool => "bool",
                    KindTag.Int => "int",
                    KindTag.Single or KindTag.Double => "float",
                    KindTag.Text when cells.Field.Marked == JazminType.Json => "JSON",
                    KindTag.Text when cells.Field.Marked == JazminType.Decimal => "decimal",
                    KindTag.Text => "string",
                    KindTag.Binary => "binary",
                    KindTag.Timestamp => "timestamp",
                    KindTag.Decimal => "decimal",
                    KindTag.List => "list",
                    KindTag.Struct => "struct",
                    _ => "value",
                };
                throw Refused($"is {TypeNames.ToName(column.Type)}: an Arrow {given} cannot be written to it");
        }
    }

    /// <summary>A nested leaf as the JSON an untyped row holds (what the writer's nested staging reads).</summary>
    private static JsonNode? LeafJson(JazminColumn column, Cells cells, int at)
    {
        var value = Value(cells, at, column);
        return value switch
        {
            null => null,
            JsonNode node => node,
            _ => Nested.ToJson(column.Type, value),
        };
    }

    /// <summary>The first name that is not one of the columns'.</summary>
    private static string? Unknown(IEnumerable<string> names, IReadOnlyList<JazminColumn> columns) =>
        names.FirstOrDefault(name => columns.All(c => c.Name != name));

    /// <summary>The schema of Arrow data: what each record batch that follows it holds.</summary>
    public sealed class Schema
    {
        private readonly List<Field> _fields;

        private Schema(List<Field> fields) => _fields = fields;

        /// <summary>Reads the schema's message. A type that has no JAZMIN column type is a validation error.</summary>
        public static Schema Read(byte[] message)
        {
            var (schema, _) = Message(message, 1);
            // Schema: endianness, fields.
            if (schema.Short(0) != 0) throw Invalid("The Arrow data is big-endian, which this version does not read");
            var left = message.Length;
            var fields = new List<Field>();
            foreach (var field in schema.Tables(1)) fields.Add(Field.Read(field, 1, ref left));
            return new Schema(fields);
        }

        /// <summary>The columns of a table that holds this data (each field's name, nullability and the type its Arrow type becomes).</summary>
        public IReadOnlyList<JazminColumn> Columns() => _fields.Select(f => f.Column(f.Name)).ToList();

        /// <summary>The rows of a record batch, each with a value for each of <paramref name="columns"/>.</summary>
        public IEnumerable<object?[]> Rows(byte[] message, IReadOnlyList<JazminColumn> columns)
        {
            var (batch, body) = Message(message, 3);
            // RecordBatch: length, nodes, buffers, compression.
            if (batch.Table(3) is not null) throw Invalid("The Arrow data is compressed, which this version does not read");
            var length = batch.Long(0);
            if (length < 0 || length > int.MaxValue) throw Broken();
            var taking = new Taking(batch.Pairs(1), batch.Pairs(2), body);
            var arrow = new Cells?[_fields.Count];
            for (var i = 0; i < _fields.Count; i++)
            {
                var cells = taking.MakeCells(_fields[i]);
                if (cells.Length != length) throw Broken();
                arrow[i] = cells;
            }
            if (Unknown(_fields.Select(f => f.Name), columns) is { } missing) throw Invalid($"The table has no column '{missing}'");
            var mapped = new (JazminColumn Column, Cells? Cells)[columns.Count];
            for (var i = 0; i < columns.Count; i++)
            {
                var at = _fields.FindIndex(f => f.Name == columns[i].Name);
                Cells? cells = null;
                if (at >= 0)
                {
                    cells = arrow[at];
                    arrow[at] = null;
                }
                mapped[i] = (columns[i], cells);
            }
            if (arrow.FirstOrDefault(c => c is not null) is { } twice)
                throw Invalid($"The Arrow data has column '{twice.Field.Name}' more than once");
            return Enumerate(mapped, (int)length);
        }

        private static IEnumerable<object?[]> Enumerate((JazminColumn Column, Cells? Cells)[] mapped, int length)
        {
            for (var at = 0; at < length; at++)
            {
                var row = new object?[mapped.Length];
                for (var c = 0; c < mapped.Length; c++)
                    row[c] = mapped[c].Cells is { } cells ? Value(cells, at, mapped[c].Column) : null;
                yield return row;
            }
        }
    }

    private static ReadOnlySpan<byte> Slice(byte[] bytes, int at, int length)
    {
        if (at < 0 || (long)at + length > bytes.Length) throw Broken();
        return bytes.AsSpan(at, length);
    }

    private static byte ReadU8(byte[] bytes, int at)
    {
        if (at < 0 || at >= bytes.Length) throw Broken();
        return bytes[at];
    }

    private static ushort ReadU16(byte[] bytes, int at) => BinaryPrimitives.ReadUInt16LittleEndian(Slice(bytes, at, 2));

    private static uint ReadU32(byte[] bytes, int at) => BinaryPrimitives.ReadUInt32LittleEndian(Slice(bytes, at, 4));

    private static int ReadI32(byte[] bytes, int at) => BinaryPrimitives.ReadInt32LittleEndian(Slice(bytes, at, 4));

    private static long ReadI64(byte[] bytes, int at) => BinaryPrimitives.ReadInt64LittleEndian(Slice(bytes, at, 8));

    /// <summary>Division that rounds towards negative infinity (Euclidean for a positive divisor), so a pre-1970
    /// timestamp truncates the same way the Rust core's div_euclid does.</summary>
    private static long FloorDiv(long n, long divisor)
    {
        var quotient = n / divisor;
        var remainder = n % divisor;
        return remainder != 0 && (remainder < 0) != (divisor < 0) ? quotient - 1 : quotient;
    }
}
