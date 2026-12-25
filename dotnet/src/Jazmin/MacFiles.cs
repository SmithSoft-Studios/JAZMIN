using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using Microsoft.Win32.SafeHandles;

namespace Jazmin;

/// <summary>
/// What macOS tells of a file and gives one: which file it is, its owner and its group. .NET has no call for these.
/// An open file is asked and given through itself, never by a name. Extended access lists are not looked at on macOS
/// (TASKS H-114).
/// </summary>
[SupportedOSPlatform("macos")]
internal static class MacFiles
{
    private const int NotPermitted = 1, NoSuchUser = 22;

    // struct stat with a 64-bit file number: the only one of an Apple processor, and the one "$INODE64" names on an
    // Intel one. st_dev (32 bits) at 0, st_mode (16 bits) at 4, st_ino (64 bits) at 8, st_uid at 16, st_gid at 20,
    // st_size (64 bits) at 96; 144 bytes.
    private const int Size = 144;
    private static readonly bool Intel = RuntimeInformation.ProcessArchitecture is Architecture.X64 or Architecture.X86;

    /// <summary>For tests: stands in for the call that gives the open file an owner and group; returns its error number, or 0.</summary>
    internal static readonly AsyncLocal<Func<string, uint, uint, int>?> GiveOwner = new();

    /// <summary>For tests: a symbolic link is taken as made by another user.</summary>
    internal static readonly AsyncLocal<bool> LinkIsAnothers = new();

    private static int Number(SafeFileHandle file) => (int)file.DangerousGetHandle();

    private static int _sound; // 1 once the layout above was seen to be this system's

    /// <summary>
    /// What the system tells of an open file, or null where it does not, or not in the layout above: the permissions
    /// and the length it tells there are then not the ones .NET itself tells of this file, and nothing is taken from it.
    /// </summary>
    private static byte[]? Told(SafeFileHandle file)
    {
        var told = new byte[Size];
        try
        {
            if ((Intel ? fstat64(Number(file), told) : fstat(Number(file), told)) != 0) return null;
            if (_sound == 0)
            {
                if ((UnixFileMode)(BitConverter.ToUInt16(told, 4) & 0xFFF) != File.GetUnixFileMode(file)) return null;
                if (BitConverter.ToInt64(told, 96) != RandomAccess.GetLength(file)) return null;
                _sound = 1;
            }
            return told;
        }
        catch (EntryPointNotFoundException)
        {
            return null;
        }
        finally
        {
            GC.KeepAlive(file);
        }
    }

    /// <summary>What the system tells of what is under a name, a symbolic link there not followed; null as above.</summary>
    private static byte[]? Told(string path)
    {
        if (_sound == 0) return null; // an open file is asked first
        var told = new byte[Size];
        try
        {
            return (Intel ? lstat64(path, told) : lstat(path, told)) == 0 ? told : null;
        }
        catch (EntryPointNotFoundException)
        {
            return null;
        }
    }

    private static FileId? IdIn(byte[]? told) => told is null ? null : new FileId(BitConverter.ToUInt32(told, 0), BitConverter.ToUInt64(told, 8));

    /// <summary>Which file an open file is (its volume and its number there), or null where the system does not tell.</summary>
    public static FileId? Id(SafeFileHandle file) => IdIn(Told(file));

    /// <summary>Which file is under a name now, a symbolic link there not followed; null where nothing is, or it is not told.</summary>
    public static FileId? Id(string path) => IdIn(Told(path));

    /// <summary>The owner and group of an open file, or null where the system does not tell.</summary>
    public static (uint Owner, uint Group)? Owner(SafeFileHandle file) =>
        Told(file) is { } told ? (BitConverter.ToUInt32(told, 16), BitConverter.ToUInt32(told, 20)) : null;

    /// <summary>Whether what is under a name is a symbolic link that another user made.</summary>
    public static bool AnothersLink(string path)
    {
        var told = Told(path);
        if (told is null || (BitConverter.ToUInt16(told, 4) & 0xF000) != 0xA000) return false; // no link, or nothing there
        return LinkIsAnothers.Value || BitConverter.ToUInt32(told, 16) != geteuid();
    }

    /// <summary>
    /// Gives the open file beside the owner, the group and then the permissions of the file it is for. False where
    /// they are not this user's to give: its caller then writes the new version into the file that is there.
    /// </summary>
    public static bool TryGive(SafeFileHandle temp, string name, Was was)
    {
        if (was.Owner is not { } owner || Owner(temp) is not { } made) return false;
        if (owner != made)
        {
            var error = GiveOwner.Value is { } stand ? stand(name, owner.Owner, owner.Group)
                : fchown(Number(temp), owner.Owner, owner.Group) == 0 ? 0 : Marshal.GetLastPInvokeError();
            // Not this user's to give: only root gives a file away, and a group one is in. Or an owner this system
            // has no number for: the file itself keeps that owner.
            if (error is NotPermitted or NoSuchUser) return false;
            if (error != 0) throw new IOException($"Cannot give {name} the owner and group of the file it is for: {Marshal.GetPInvokeErrorMessage(error)}");
        }
        File.SetUnixFileMode(temp, was.Mode); // after the owner: giving a file away clears some of its permissions
        GC.KeepAlive(temp);
        return true;
    }

    [DllImport("libc", SetLastError = true)]
    private static extern int fstat(int file, byte[] told);

    [DllImport("libc", EntryPoint = "fstat$INODE64", SetLastError = true)]
    private static extern int fstat64(int file, byte[] told);

    [DllImport("libc", SetLastError = true)]
    private static extern int lstat(string path, byte[] told);

    [DllImport("libc", EntryPoint = "lstat$INODE64", SetLastError = true)]
    private static extern int lstat64(string path, byte[] told);

    [DllImport("libc", SetLastError = true)]
    private static extern int fchown(int file, uint owner, uint group);

    [DllImport("libc")]
    private static extern uint geteuid();
}
