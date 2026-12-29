using System.Buffers.Binary;
using System.Text;
using System.Text.Json.Nodes;
using Slot = Jazmin.ArrowFlatBuilder.Slot;

namespace Jazmin;

/// <summary>
/// Rows as an Arrow IPC stream (the Apache Arrow columnar format, version 1, metadata version 5): a schema, then one
/// record batch for each chunk that has rows, then the end-of-stream mark. A faithful managed port of the Rust core's
/// <c>arrow.rs</c>, so a .NET-written stream is byte-for-byte what the core writes and any Arrow library reads it.
///
/// Values handed in are the core's typed form: null, <c>bool</c>, <c>long</c> (int and datetime milliseconds),
/// <c>double</c>, <c>string</c> (string and decimal canonical text), <c>byte[]</c> (binary), <see cref="JsonNode"/>
/// (json), <c>IReadOnlyList&lt;object?&gt;</c> (list items) and <c>object?[]</c> (object fields, in field order).
/// </summary>
internal static class ArrowIpcWriter
{
    // Message.fbs and Schema.fbs: the numbers of the union members and enum values used here.
    private const short MetadataV5 = 4;
    private const byte HeaderSchema = 1;
    private const byte HeaderRecordBatch = 3;
    private const byte TypeInt = 2;
    private const byte TypeFloatingPoint = 3;
    private const byte TypeBinary = 4;
    private const byte TypeUtf8 = 5;
    private const byte TypeBool = 6;
    private const byte TypeTimestamp = 10;
    private const byte TypeList = 12;
    private const byte TypeStruct = 13;
    private const short PrecisionDouble = 2;
    private const short UnitMillisecond = 1;

    /// <summary>An encapsulated message (the continuation mark, the length of the metadata, the metadata) with its body.</summary>
    private static void Message(byte headerType, Func<ArrowFlatBuilder, int> header, byte[] body, Stream outp)
    {
        var flat = new ArrowFlatBuilder();
        var head = header(flat);
        // Message: version, header (its kind, then the table), bodyLength.
        var root = flat.Table(Slot.Short(MetadataV5), Slot.Byte(headerType), Slot.Offset(head), Slot.Long(body.LongLength));
        var metadata = flat.Finish(root);
        outp.Write(stackalloc byte[] { 0xff, 0xff, 0xff, 0xff });
        Span<byte> length = stackalloc byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(length, metadata.Length);
        outp.Write(length);
        outp.Write(metadata);
        outp.Write(body);
    }

    private static int KeyValues(ArrowFlatBuilder flat, (string Key, string Value)[] pairs)
    {
        var tables = new int[pairs.Length];
        for (var i = 0; i < pairs.Length; i++)
        {
            var key = flat.String(pairs[i].Key);
            var value = flat.String(pairs[i].Value);
            tables[i] = flat.Table(Slot.Offset(key), Slot.Offset(value));
        }
        return flat.Offsets(tables);
    }

    /// <summary>
    /// A Field: name, nullable, type (its kind, then the table), dictionary, children, custom_metadata. <paramref name="nullable"/>
    /// is the column's own, or true for a field of an object that can itself be null.
    /// </summary>
    private static int Field(ArrowFlatBuilder flat, JazminColumn column, string name, bool nullable)
    {
        var children = new List<int>();
        switch (column.Type)
        {
            case JazminType.List:
                var item = column.Item ?? throw new JazminValidationException($"List column '{name}' has no item type");
                children.Add(Field(flat, item, "item", item.Nullable));
                break;
            case JazminType.Object:
                foreach (var child in column.Fields ?? throw new JazminValidationException($"Object column '{name}' has no fields"))
                    children.Add(Field(flat, child, child.Name, child.Nullable || nullable));
                break;
        }
        var childrenVector = flat.Offsets(children);
        byte kind;
        int table;
        switch (column.Type)
        {
            case JazminType.Bool: kind = TypeBool; table = flat.Table(); break;
            case JazminType.Int: kind = TypeInt; table = flat.Table(Slot.Int(64), Slot.Byte(1)); break;
            case JazminType.Float: kind = TypeFloatingPoint; table = flat.Table(Slot.Short(PrecisionDouble)); break;
            case JazminType.Decimal:
            case JazminType.String:
            case JazminType.Json: kind = TypeUtf8; table = flat.Table(); break;
            case JazminType.Binary: kind = TypeBinary; table = flat.Table(); break;
            case JazminType.DateTime:
                var zone = flat.String("UTC");
                kind = TypeTimestamp;
                table = flat.Table(Slot.Short(UnitMillisecond), Slot.Offset(zone));
                break;
            case JazminType.List: kind = TypeList; table = flat.Table(); break;
            case JazminType.Object: kind = TypeStruct; table = flat.Table(); break;
            default: throw new JazminValidationException($"Column '{name}' has a type Arrow cannot hold");
        }
        var metadata = column.Type switch
        {
            JazminType.Decimal => Slot.Offset(KeyValues(flat, new[] { ("jazmin:type", "decimal") })),
            JazminType.Json => Slot.Offset(KeyValues(flat, new[] { ("ARROW:extension:name", "arrow.json"), ("ARROW:extension:metadata", "") })),
            _ => Slot.Absent,
        };
        var nameOffset = flat.String(name);
        return flat.Table(
            Slot.Offset(nameOffset),
            Slot.Byte((byte)(nullable ? 1 : 0)),
            Slot.Byte(kind),
            Slot.Offset(table),
            Slot.Absent,
            Slot.Offset(childrenVector),
            metadata);
    }

    /// <summary>The start of a stream: the schema of the columns.</summary>
    public static void WriteSchema(IReadOnlyList<JazminColumn> columns, Stream outp)
    {
        Message(HeaderSchema, flat =>
        {
            var fields = new int[columns.Count];
            for (var i = 0; i < columns.Count; i++) fields[i] = Field(flat, columns[i], columns[i].Name, columns[i].Nullable);
            var vector = flat.Offsets(fields);
            // Schema: endianness (little), fields.
            return flat.Table(Slot.Short(0), Slot.Offset(vector));
        }, Array.Empty<byte>(), outp);
    }

    /// <summary>The end of a stream.</summary>
    public static void WriteEnd(Stream outp) => outp.Write(new byte[] { 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0 });

    /// <summary>The body of a record batch as it is made: the buffers, each padded to 8 bytes, with where each is and
    /// each column's length and count of nulls, in the order Arrow reads them (a column, then its children).</summary>
    private sealed class Body
    {
        public readonly List<byte> Bytes = new();
        public readonly List<long[]> Buffers = new();
        public readonly List<long[]> Nodes = new();

        public void Buffer(Action<List<byte>> write)
        {
            var start = Bytes.Count;
            write(Bytes);
            Buffers.Add(new long[] { start, Bytes.Count - start });
            while (Bytes.Count % 8 != 0) Bytes.Add(0);
        }

        /// <summary>A bit for each value, the first in the lowest bit of the first byte.</summary>
        public void Bits(int count, Func<int, bool> set) => Buffer(bytes =>
        {
            var start = bytes.Count;
            for (var i = 0; i < (count + 7) / 8; i++) bytes.Add(0);
            for (var i = 0; i < count; i++)
                if (set(i)) bytes[start + i / 8] |= (byte)(1 << (i % 8));
        });

        /// <summary>The offsets of variable-length values: where each starts in the data, and where the last ends.</summary>
        public void Ends(string name, IEnumerable<int> lengths)
        {
            long end = 0;
            var tooLong = false;
            Buffer(bytes =>
            {
                bytes.AddRange(I32(0));
                foreach (var length in lengths)
                {
                    end += length;
                    if (end > int.MaxValue) tooLong = true;
                    bytes.AddRange(I32((int)end));
                }
            });
            if (tooLong)
                throw new JazminValidationException(
                    $"Column '{name}' holds more than 2 GB in one chunk of the table, which an Arrow column of this kind cannot");
        }
    }

    private static JazminValidationException Mismatch(string name) =>
        new($"Column '{name}' holds a value that is not of its type");

    /// <summary>One column of a batch: its node, its buffers, then its children.</summary>
    private static void Column(Body body, JazminColumn columnDef, IReadOnlyList<object?> values)
    {
        var name = columnDef.Name;
        var nulls = values.Count(v => v is null);
        body.Nodes.Add(new long[] { values.Count, nulls });
        // Validity: left empty when no value is null.
        if (nulls == 0) body.Buffer(_ => { });
        else body.Bits(values.Count, i => values[i] is not null);
        foreach (var v in values)
            if (v is not null && !Fits(columnDef.Type, v)) throw Mismatch(name);
        switch (columnDef.Type)
        {
            case JazminType.Bool:
                body.Bits(values.Count, i => values[i] is true);
                break;
            case JazminType.Int:
            case JazminType.DateTime:
                body.Buffer(bytes =>
                {
                    foreach (var v in values) bytes.AddRange(I64(v is long n ? n : 0));
                });
                break;
            case JazminType.Float:
                body.Buffer(bytes =>
                {
                    foreach (var v in values) bytes.AddRange(F64(v is double d ? d : 0.0));
                });
                break;
            case JazminType.String:
            case JazminType.Decimal:
            case JazminType.Binary:
                var blobs = values.Select(BytesOf).ToArray();
                body.Ends(name, blobs.Select(b => b.Length));
                body.Buffer(bytes =>
                {
                    foreach (var b in blobs) bytes.AddRange(b);
                });
                break;
            case JazminType.Json:
                var texts = values.Select(v => v is JsonNode json ? Encoding.UTF8.GetBytes(Formats.JavaScriptText.JsonColumn(json)) : Array.Empty<byte>()).ToArray();
                body.Ends(name, texts.Select(t => t.Length));
                body.Buffer(bytes =>
                {
                    foreach (var t in texts) bytes.AddRange(t);
                });
                break;
            case JazminType.List:
                var listItem = columnDef.Item ?? throw new JazminValidationException($"List column '{name}' has no item type");
                body.Ends(name, values.Select(v => v is IReadOnlyList<object?> items ? items.Count : 0));
                var flatItems = new List<object?>();
                foreach (var v in values)
                    if (v is IReadOnlyList<object?> items) flatItems.AddRange(items);
                Column(body, listItem, flatItems);
                break;
            case JazminType.Object:
                var fields = columnDef.Fields ?? throw new JazminValidationException($"Object column '{name}' has no fields");
                for (var at = 0; at < fields.Count; at++)
                {
                    var ofField = new object?[values.Count];
                    for (var r = 0; r < values.Count; r++)
                        ofField[r] = values[r] is object?[] row ? (at < row.Length ? row[at] : throw Mismatch(name)) : null;
                    Column(body, fields[at], ofField);
                }
                break;
            default: throw Mismatch(name);
        }
    }

    private static byte[] BytesOf(object? v) => v switch
    {
        string s => Encoding.UTF8.GetBytes(s),
        byte[] b => b,
        _ => Array.Empty<byte>(),
    };

    private static bool Fits(JazminType type, object value) => type switch
    {
        JazminType.Bool => value is bool,
        JazminType.Int => value is long,
        JazminType.Float => value is double,
        JazminType.Decimal => value is string,
        JazminType.String => value is string,
        JazminType.DateTime => value is long,
        JazminType.Binary => value is byte[],
        JazminType.Json => value is JsonNode,
        JazminType.List => value is IReadOnlyList<object?>,
        JazminType.Object => value is object?[],
        _ => false,
    };

    /// <summary>A record batch: these rows, each with a value for each of the columns.</summary>
    public static void WriteBatch(IReadOnlyList<JazminColumn> columns, IReadOnlyList<object?[]> rows, Stream outp)
    {
        var body = new Body();
        for (var at = 0; at < columns.Count; at++)
        {
            var values = new object?[rows.Count];
            for (var r = 0; r < rows.Count; r++)
                values[r] = at < rows[r].Length ? rows[r][at] : throw Mismatch(columns[at].Name);
            Column(body, columns[at], values);
        }
        Message(HeaderRecordBatch, flat =>
        {
            var buffers = flat.Pairs(body.Buffers);
            var nodes = flat.Pairs(body.Nodes);
            // RecordBatch: length, nodes, buffers.
            return flat.Table(Slot.Long(rows.Count), Slot.Offset(nodes), Slot.Offset(buffers));
        }, body.Bytes.ToArray(), outp);
    }

    private static byte[] I32(int value)
    {
        var bytes = new byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(bytes, value);
        return bytes;
    }

    private static byte[] I64(long value)
    {
        var bytes = new byte[8];
        BinaryPrimitives.WriteInt64LittleEndian(bytes, value);
        return bytes;
    }

    private static byte[] F64(double value)
    {
        var bytes = new byte[8];
        BinaryPrimitives.WriteDoubleLittleEndian(bytes, value);
        return bytes;
    }
}
