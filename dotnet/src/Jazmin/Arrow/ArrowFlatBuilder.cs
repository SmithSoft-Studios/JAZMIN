using System.Buffers.Binary;
using System.Text;

namespace Jazmin;

/// <summary>
/// A FlatBuffers buffer, built from its end to its start: an object is written before what points to it, and a
/// place is its distance from the end of the buffer. The bytes are kept in reverse until <see cref="Finish"/>.
/// A faithful managed port of the Rust core's <c>arrow::Flat</c>, so the .NET library writes byte-for-byte the same
/// Arrow IPC metadata the core does (no FlatBuffers dependency).
/// </summary>
internal sealed class ArrowFlatBuilder
{
    private readonly List<byte> _reversed = new();

    /// <summary>A field of a FlatBuffers table.</summary>
    internal readonly struct Slot
    {
        private enum Kind { Absent, Byte, Short, Int, Long, Offset }

        private readonly Kind _kind;
        private readonly long _value;

        private Slot(Kind kind, long value)
        {
            _kind = kind;
            _value = value;
        }

        /// <summary>Left out: a reader takes the default.</summary>
        public static Slot Absent => new(Kind.Absent, 0);

        public static Slot Byte(byte value) => new(Kind.Byte, value);

        public static Slot Short(short value) => new(Kind.Short, value);

        public static Slot Int(int value) => new(Kind.Int, value);

        public static Slot Long(long value) => new(Kind.Long, value);

        /// <summary>A string, a vector or a table written earlier, by its place.</summary>
        public static Slot Offset(int target) => new(Kind.Offset, target);

        internal void Write(ArrowFlatBuilder flat)
        {
            switch (_kind)
            {
                case Kind.Absent: break;
                case Kind.Byte: flat._reversed.Add((byte)_value); break;
                case Kind.Short: flat.Pad(2, 0); flat.Put(U16((ushort)(short)_value)); break;
                case Kind.Int: flat.Pad(4, 0); flat.Put(I32((int)_value)); break;
                case Kind.Long: flat.Pad(8, 0); flat.Put(I64(_value)); break;
                case Kind.Offset: flat.Pad(4, 0); flat.Offset((int)_value); break;
            }
        }

        internal bool IsAbsent => _kind == Kind.Absent;
    }

    private int At() => _reversed.Count;

    /// <summary>Zero bytes, so that after <paramref name="more"/> further bytes the place is a multiple of <paramref name="alignment"/>.</summary>
    private void Pad(int alignment, int more)
    {
        while ((_reversed.Count + more) % alignment != 0) _reversed.Add(0);
    }

    private void Put(ReadOnlySpan<byte> bytes)
    {
        for (var i = bytes.Length - 1; i >= 0; i--) _reversed.Add(bytes[i]);
    }

    /// <summary>A 32-bit offset from where it is written to an object written earlier.</summary>
    private void Offset(int target)
    {
        var from = At() + 4;
        Put(U32((uint)(from - target)));
    }

    public int String(string text)
    {
        var bytes = Encoding.UTF8.GetBytes(text);
        Pad(4, bytes.Length + 1);
        _reversed.Add(0);
        Put(bytes);
        Put(U32((uint)bytes.Length));
        return At();
    }

    /// <summary>A vector of offsets to objects written earlier.</summary>
    public int Offsets(IReadOnlyList<int> targets)
    {
        Pad(4, 0);
        for (var i = targets.Count - 1; i >= 0; i--) Offset(targets[i]);
        Put(U32((uint)targets.Count));
        return At();
    }

    /// <summary>A vector of structs of two 64-bit numbers each (FieldNode, Buffer).</summary>
    public int Pairs(IReadOnlyList<long[]> items)
    {
        Pad(8, 0);
        for (var i = items.Count - 1; i >= 0; i--)
        {
            Put(I64(items[i][1]));
            Put(I64(items[i][0]));
        }
        Put(U32((uint)items.Count));
        return At();
    }

    /// <summary>A table: its fields, then the list of where each is (the vtable).</summary>
    public int Table(params Slot[] slots)
    {
        var start = At();
        var places = new int[slots.Length];
        for (var i = 0; i < slots.Length; i++)
        {
            if (slots[i].IsAbsent) continue;
            slots[i].Write(this);
            places[i] = At();
        }
        // The table starts with the distance back to its vtable, filled in once the vtable is written.
        Pad(4, 0);
        Put(new byte[4]);
        var table = At();
        for (var i = places.Length - 1; i >= 0; i--)
        {
            var distance = places[i] == 0 ? 0 : table - places[i];
            Put(U16((ushort)distance));
        }
        Put(U16((ushort)(table - start)));
        Put(U16((ushort)((slots.Length + 2) * 2)));
        var back = I32(At() - table);
        for (var i = 0; i < 4; i++) _reversed[table - 1 - i] = back[i];
        return table;
    }

    /// <summary>The finished buffer, which starts with the offset to its root table. Its length is a multiple of 8.</summary>
    public byte[] Finish(int root)
    {
        Pad(8, 4);
        Offset(root);
        _reversed.Reverse();
        return _reversed.ToArray();
    }

    private static byte[] U16(ushort value)
    {
        var bytes = new byte[2];
        BinaryPrimitives.WriteUInt16LittleEndian(bytes, value);
        return bytes;
    }

    private static byte[] U32(uint value)
    {
        var bytes = new byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(bytes, value);
        return bytes;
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
}
