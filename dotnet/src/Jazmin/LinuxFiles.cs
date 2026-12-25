using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using Microsoft.Win32.SafeHandles;

namespace Jazmin;

/// <summary>
/// Linux: the owner, the group and the extended access list of a file (the entries of setfacl), which .NET has no
/// call for. A file that takes the place of another is given all three first, with its permissions, so that it
/// protects what the old one did (spec 11, TASKS H-108). Each is read from an open file and given to an open file,
/// never by a name. The calls are those of the system's C library.
/// </summary>
[SupportedOSPlatform("linux")]
internal static class LinuxFiles
{
    private const int AtCurrentFolder = -100, TheOpenFile = 0x1000, NotWhatALinkNames = 0x100;
    private const int NotPermitted = 1, NoSuchUser = 22, NoSuchList = 61, NoListsHere = 95;
    private const uint WithKind = 0x1, WithOwner = 0x8, WithGroup = 0x10, WithNumber = 0x100;
    private const string AccessList = "system.posix_acl_access";

    /// <summary>
    /// For tests: stands in for the call that gives a file an owner and group, and returns the system's error number
    /// (0 when done). It is told the name of the file beside. Seen only by the code that set it, and the code it calls.
    /// </summary>
    internal static readonly AsyncLocal<Func<string, uint, uint, int>?> GiveOwner = new();

    /// <summary>For tests: a symbolic link at a path is taken to be one that another user made.</summary>
    internal static readonly AsyncLocal<bool> LinkIsAnothers = new();

    /// <summary>The system's number of an open file: its holder keeps the file open for as long as the number is used.</summary>
    private static int Number(SafeFileHandle file) => (int)file.DangerousGetHandle();

    /// <summary>
    /// The same file opened once more, through the open file (/proc) and not by a name: whatever is under its name
    /// by now, it is this file. The system checks again that this user may open it so.
    /// </summary>
    public static FileStream OpenAgain(SafeFileHandle file, FileAccess access)
    {
        var again = new FileStream($"/proc/self/fd/{Number(file)}", FileMode.Open, access, FileShare.ReadWrite | FileShare.Delete, 0);
        GC.KeepAlive(file);
        return again;
    }

    /// <summary>
    /// Gives the open file beside the owner, the group, the extended access list and the permissions that the file
    /// had. False where one of them cannot be learnt or given (only root gives a file away, and another user gives a
    /// group they are in): the caller then writes the new version into the file that is there, which keeps them.
    /// <paramref name="name"/> is the name of the file beside, for an error's text.
    /// </summary>
    public static bool TryGive(SafeFileHandle temp, string name, Was was)
    {
        if (was.Owner is not { } owner || Owner(temp) is not { } made) return false;
        if (owner != made)
        {
            var error = GiveOwner.Value is { } stand ? stand(name, owner.Owner, owner.Group)
                : fchown(Number(temp), owner.Owner, owner.Group) == 0 ? 0 : Marshal.GetLastPInvokeError();
            // Not this user's to give: only root gives a file away, and a group one is in. Or an owner this system
            // has no number for (a container that maps only some users): the file itself keeps that owner.
            if (error is NotPermitted or NoSuchUser) return false;
            if (error != 0) throw new IOException($"Cannot give {name} the owner and group of the file it is for: {Marshal.GetPInvokeErrorMessage(error)}");
        }

        // The list, then the permissions: giving a file away clears some of its permissions, and the permissions of a
        // file with a list say what the list lets its group class do.
        if (!was.ListKnown || !TryList(temp, out var mine)) return false;
        if (was.List is null)
        {
            if (mine is not null && fremovexattr(Number(temp), AccessList) != 0) return false; // its folder gave it one
        }
        else if (mine is null || !mine.AsSpan().SequenceEqual(was.List))
        {
            if (fsetxattr(Number(temp), AccessList, was.List, (nuint)was.List.Length, 0) != 0) return false;
        }
        File.SetUnixFileMode(temp, was.Mode);
        if (!TryList(temp, out mine)) return false;
        GC.KeepAlive(temp);
        return was.List is null ? mine is null : mine is not null && mine.AsSpan().SequenceEqual(was.List);
    }

    /// <summary>What the system says of a file, or null where it does not tell all that is asked for.</summary>
    private static byte[]? Told(int folder, string path, int how, uint asked)
    {
        // struct statx is the same on every kind of processor: stx_mask at 0, stx_uid at 20, stx_gid at 24, stx_ino at
        // 32, stx_dev_major at 136, stx_dev_minor at 140; 256 bytes.
        var buffer = new byte[256];
        try
        {
            if (statx(folder, path, how, asked, buffer) != 0) return null;
        }
        catch (EntryPointNotFoundException)
        {
            return null; // a C library older than the call
        }
        return (BitConverter.ToUInt32(buffer, 0) & asked) == asked ? buffer : null;
    }

    /// <summary>The owner and group of an open file, or null where the system does not tell.</summary>
    public static (uint Owner, uint Group)? Owner(SafeFileHandle file)
    {
        var told = Told(Number(file), "", TheOpenFile, WithOwner | WithGroup);
        GC.KeepAlive(file);
        return told is null ? null : (BitConverter.ToUInt32(told, 20), BitConverter.ToUInt32(told, 24));
    }

    /// <summary>
    /// Whether what is under a name is a symbolic link that another user than the one who writes made. Such a link
    /// leads where that user chose: it is not followed to write into a file. Nothing is opened. It is asked only
    /// where a new version is written into a file, so a replace in one step pays nothing for it.
    /// </summary>
    public static bool AnothersLink(string path)
    {
        var told = Told(AtCurrentFolder, path, NotWhatALinkNames, WithKind | WithOwner);
        if (told is null || (BitConverter.ToUInt16(told, 28) & 0xF000) != 0xA000) return false; // no link, or nothing there
        return LinkIsAnothers.Value || BitConverter.ToUInt32(told, 20) != geteuid();
    }

    private static FileId? IdIn(byte[]? told) =>
        told is null ? null : new FileId(((ulong)BitConverter.ToUInt32(told, 136) << 32) | BitConverter.ToUInt32(told, 140), BitConverter.ToUInt64(told, 32));

    /// <summary>Which file an open file is, or null where the system does not tell.</summary>
    public static FileId? Id(SafeFileHandle file)
    {
        var told = Told(Number(file), "", TheOpenFile, WithNumber);
        GC.KeepAlive(file);
        return IdIn(told);
    }

    /// <summary>
    /// Which file a name leads to now, or null where it leads to none. Nothing is opened. With
    /// <paramref name="follow"/> a symbolic link is followed to the file it names, as an open would; without, the
    /// link itself is told of.
    /// </summary>
    public static FileId? Id(string path, bool follow) => IdIn(Told(AtCurrentFolder, path, follow ? 0 : NotWhatALinkNames, WithNumber));

    /// <summary>The extended access list of an open file as the system keeps it, or null where it has none. False where it cannot be read.</summary>
    public static bool TryList(SafeFileHandle file, out byte[]? list)
    {
        list = null;
        try
        {
            for (var tries = 0; tries < 4; tries++)
            {
                var size = fgetxattr(Number(file), AccessList, null, 0);
                if (size < 0)
                {
                    var error = Marshal.GetLastPInvokeError();
                    return error is NoSuchList or NoListsHere; // none, or a file system that keeps none
                }
                var value = new byte[size];
                if (fgetxattr(Number(file), AccessList, value, (nuint)size) == size)
                {
                    list = value;
                    return true;
                }
                // It changed between the two calls: read again.
            }
            return false;
        }
        finally
        {
            GC.KeepAlive(file);
        }
    }

    [DllImport("libc", SetLastError = true)]
    private static extern int statx(int folder, string path, int flags, uint mask, byte[] buffer);

    [DllImport("libc", SetLastError = true)]
    private static extern int fchown(int file, uint owner, uint group);

    [DllImport("libc")]
    private static extern uint geteuid();

    [DllImport("libc", SetLastError = true)]
    private static extern nint fgetxattr(int file, string name, byte[]? value, nuint size);

    [DllImport("libc", SetLastError = true)]
    private static extern int fsetxattr(int file, string name, byte[] value, nuint size, int flags);

    [DllImport("libc", SetLastError = true)]
    private static extern int fremovexattr(int file, string name);
}
