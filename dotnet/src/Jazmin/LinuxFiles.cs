using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Jazmin;

/// <summary>
/// Linux: the owner, the group and the extended access list of a file (the entries of setfacl), which .NET has no
/// call for. A file that takes the place of another is given all three first, with its permissions, so that it
/// protects what the old one did (spec 11, TASKS H-108). The calls are those of the system's C library.
/// </summary>
[SupportedOSPlatform("linux")]
internal static class LinuxFiles
{
    private const int AtCurrentFolder = -100, NotPermitted = 1, NoSuchList = 61, NoListsHere = 95;
    private const uint WithOwner = 0x8, WithGroup = 0x10;
    private const string AccessList = "system.posix_acl_access";

    /// <summary>
    /// For tests: stands in for the call that gives a file an owner and group, and returns the system's error number
    /// (0 when done). Seen only by the code that set it, and the code it calls.
    /// </summary>
    internal static readonly AsyncLocal<Func<string, uint, uint, int>?> GiveOwner = new();

    /// <summary>
    /// Gives the new file the owner, the group, the extended access list and the permissions of the file that is
    /// there. False where one of them cannot be learnt or given (only root gives a file away, and another user gives a
    /// group they are in): the caller then writes the new version into the file that is there, which keeps them.
    /// </summary>
    public static bool TryGiveOwnerAndList(string path, string temp)
    {
        if (Owner(path) is not { } was || Owner(temp) is not { } made) return false;
        if (was != made)
        {
            var error = GiveOwner.Value is { } stand ? stand(temp, was.Owner, was.Group)
                : chown(temp, was.Owner, was.Group) == 0 ? 0 : Marshal.GetLastPInvokeError();
            if (error == NotPermitted) return false;
            if (error != 0) throw new IOException($"Cannot give {temp} the owner and group of {path}: {Marshal.GetPInvokeErrorMessage(error)}");
        }

        // The list, then the permissions: giving a file away clears some of its permissions, and the permissions of a
        // file with a list say what the list lets its group class do.
        if (!TryList(path, out var list) || !TryList(temp, out var mine)) return false;
        if (list is null)
        {
            if (mine is not null && removexattr(temp, AccessList) != 0) return false; // its folder gave it one
        }
        else if (mine is null || !mine.AsSpan().SequenceEqual(list))
        {
            if (setxattr(temp, AccessList, list, (nuint)list.Length, 0) != 0) return false;
        }
        File.SetUnixFileMode(temp, File.GetUnixFileMode(path));
        if (!TryList(temp, out mine)) return false;
        return list is null ? mine is null : mine is not null && mine.AsSpan().SequenceEqual(list);
    }

    /// <summary>The owner and group of a file, or null where the system does not tell.</summary>
    private static (uint Owner, uint Group)? Owner(string path)
    {
        // struct statx is the same on every kind of processor: stx_mask at 0, stx_uid at 20, stx_gid at 24; 256 bytes.
        var buffer = new byte[256];
        try
        {
            if (statx(AtCurrentFolder, path, 0, WithOwner | WithGroup, buffer) != 0) return null;
        }
        catch (EntryPointNotFoundException)
        {
            return null; // a C library older than the call
        }
        if ((BitConverter.ToUInt32(buffer, 0) & (WithOwner | WithGroup)) != (WithOwner | WithGroup)) return null;
        return (BitConverter.ToUInt32(buffer, 20), BitConverter.ToUInt32(buffer, 24));
    }

    /// <summary>The extended access list of a file as the system keeps it, or null where it has none. False where it cannot be read.</summary>
    private static bool TryList(string path, out byte[]? list)
    {
        list = null;
        for (var tries = 0; tries < 4; tries++)
        {
            var size = getxattr(path, AccessList, null, 0);
            if (size < 0)
            {
                var error = Marshal.GetLastPInvokeError();
                return error is NoSuchList or NoListsHere; // none, or a file system that keeps none
            }
            var value = new byte[size];
            if (getxattr(path, AccessList, value, (nuint)size) == size)
            {
                list = value;
                return true;
            }
            // It changed between the two calls: read again.
        }
        return false;
    }

    [DllImport("libc", SetLastError = true)]
    private static extern int statx(int folder, string path, int flags, uint mask, byte[] buffer);

    [DllImport("libc", SetLastError = true)]
    private static extern int chown(string path, uint owner, uint group);

    [DllImport("libc", SetLastError = true)]
    private static extern nint getxattr(string path, string name, byte[]? value, nuint size);

    [DllImport("libc", SetLastError = true)]
    private static extern int setxattr(string path, string name, byte[] value, nuint size, int flags);

    [DllImport("libc", SetLastError = true)]
    private static extern int removexattr(string path, string name);
}
