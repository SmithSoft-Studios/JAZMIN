using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Jazmin;

/// <summary>
/// Windows refuses to replace a file that is open (TASKS W-1). Readers open files so that they may be renamed, so a file
/// can still be replaced while they read it: they keep reading the version they opened, as on Linux and macOS.
/// </summary>
[SupportedOSPlatform("windows")]
internal static class WindowsFiles
{
    private const uint Delete = 0x00010000, Synchronize = 0x00100000, ShareAll = 0x7, OpenExisting = 3;
    private const int FileRenameInfoEx = 22;
    private const uint ReplaceIfExists = 0x1, PosixSemantics = 0x2;
    private const uint ReadControl = 0x20000, ReadAttributes = 0x80;

    /// <summary>Which file an open file is (its volume's number and its number there), or null where the system does not tell.</summary>
    public static FileId? Id(SafeFileHandle file)
    {
        // BY_HANDLE_FILE_INFORMATION is 13 numbers of 32 bits: the volume's serial number is the 8th, and the file's
        // number the last two.
        var told = new uint[13];
        return GetFileInformationByHandle(file, told) ? new FileId(told[7], ((ulong)told[11] << 32) | told[12]) : null;
    }

    /// <summary>The access list and the owner of an open file, read through it, or null where they cannot be read.</summary>
    public static FileSecurity? Security(FileStream file)
    {
        try
        {
            return file.GetAccessControl();
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException or InvalidOperationException or ArgumentException or NotSupportedException)
        {
            return null; // not this account's to read, or a volume that keeps no lists
        }
    }

    /// <summary>
    /// The same file opened once more, through the open file and not by a name, sharing all: it is held when its
    /// reader is closed, and stops no other program. It is opened to be asked about (its list, its owner, which
    /// file it is) and not to read its bytes: the system looks through a file that is opened for its bytes, which
    /// took 4 ms a call when measured. Null where the system or the volume has no such call, or this account may
    /// not read the file's list.
    /// </summary>
    public static FileStream? OpenAgain(SafeFileHandle file)
    {
        var again = ReOpenFile(file, ReadControl | ReadAttributes, ShareAll, 0);
        if (!again.IsInvalid) return new FileStream(again, FileAccess.Read, 1);
        again.Dispose();
        return null;
    }

    /// <summary>
    /// Replaces <paramref name="destination"/> with <paramref name="source"/> in one step with POSIX semantics (Windows
    /// 10 version 1709 and later, on NTFS): the old file leaves the folder at once, and readers that have it open keep
    /// it. False where the system or the file system doesn't support it.
    /// </summary>
    public static bool TryPosixReplace(string source, string destination)
    {
        var name = Encoding.Unicode.GetBytes(Path.GetFullPath(destination));
        // FILE_RENAME_INFO: Flags (4 bytes), RootDirectory (a handle, pointer-aligned), FileNameLength (4 bytes), FileName.
        var lengthAt = 2 * IntPtr.Size;
        var nameAt = lengthAt + 4;
        var info = new byte[nameAt + name.Length + sizeof(char)];
        BinaryPrimitives.WriteUInt32LittleEndian(info, ReplaceIfExists | PosixSemantics);
        BinaryPrimitives.WriteUInt32LittleEndian(info.AsSpan(lengthAt), (uint)name.Length);
        name.CopyTo(info, nameAt);

        using var handle = CreateFileW(Path.GetFullPath(source), Delete | Synchronize, ShareAll, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero);
        if (handle.IsInvalid) return false;
        var pinned = GCHandle.Alloc(info, GCHandleType.Pinned);
        try
        {
            return SetFileInformationByHandle(handle, FileRenameInfoEx, pinned.AddrOfPinnedObject(), (uint)info.Length);
        }
        finally
        {
            pinned.Free();
        }
    }

    /// <summary>
    /// Replaces in two steps where one isn't available: the open file is moved aside, the new version takes its place,
    /// and the old one is deleted. For an instant the path is missing; if the new version can't take its place, the old
    /// one is put back. False, with nothing changed, when the open file can't be moved: a program holds it without
    /// allowing that.
    /// </summary>
    public static bool TryReplaceInTwoSteps(string source, string destination)
    {
        var aside = $"{destination}.{Convert.ToHexString(RandomNumberGenerator.GetBytes(6)).ToLowerInvariant()}.old";
        try
        {
            File.Move(destination, aside);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            return false;
        }
        try
        {
            File.Move(source, destination);
        }
        catch
        {
            File.Move(aside, destination);
            throw;
        }
        try
        {
            File.Delete(aside);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            // Not deleted now: the new version is in place, and the old one is only a leftover.
        }
        return true;
    }

    /// <summary>
    /// The file beside, made as a file that must not exist yet, with nothing shared (no other program opens, moves
    /// or removes it while it is open), and opened with the right to read and change its own list and owner: so
    /// they are given through this open file, and never by its name.
    /// </summary>
    public static FileStream MakeBeside(string temp) =>
        new FileInfo(temp).Create(FileMode.CreateNew,
            FileSystemRights.Read | FileSystemRights.Write | FileSystemRights.ChangePermissions | FileSystemRights.TakeOwnership,
            FileShare.None, 1 << 16, FileOptions.None, null);

    /// <summary>
    /// Gives the open new file the access list that the file had (<paramref name="was"/>, read through the open
    /// file), where the two differ, so that the file keeps its list when the new one takes its place (spec 11, TASKS
    /// H-108). A new file has the list its folder gives, which is the list of nearly every file: then nothing is
    /// given. False where the list could not be read, or is not the same after it was given: the caller then writes
    /// the new version into the file that is there, which keeps it.
    /// </summary>
    public static bool TryGiveAccessList(FileSecurity? was, FileStream temp)
    {
        try
        {
            if (was is null) return false;
            if (JazminFile.CannotGive.Value) throw new UnauthorizedAccessException(); // for tests: as where the system refuses
            var made = temp.GetAccessControl();
            var list = was.GetSecurityDescriptorSddlForm(AccessControlSections.Access);
            if (made.GetSecurityDescriptorSddlForm(AccessControlSections.Access) != list)
            {
                var given = new FileSecurity();
                given.SetSecurityDescriptorSddlForm(list, AccessControlSections.Access);
                temp.SetAccessControl(given);
                // Read back: the entries a file has from its folder are the folder's to give, and are not copied.
                var now = temp.GetAccessControl().GetSecurityDescriptorSddlForm(AccessControlSections.Access);
                if (now != list) return false;
            }
            GiveOwner(was, made, temp);
            return true;
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException or InvalidOperationException or ArgumentException or NotSupportedException)
        {
            return false; // not this account's to read or to give, or a volume that keeps no lists
        }
    }

    /// <summary>
    /// The file beside, which will hold the whole new version, with the list of the file it is for. Where that list
    /// cannot be given, it is closed to all but the account that makes it: never open to more than the file is.
    /// </summary>
    public static void ProtectBeside(FileSecurity? was, FileStream temp)
    {
        if (!TryGiveAccessList(was, temp)) Alone(temp);
    }

    /// <summary>
    /// The open file for the account that writes it alone, with nothing from its folder. Where that cannot be given,
    /// it keeps the list it has.
    /// </summary>
    public static void Alone(FileStream temp)
    {
        try
        {
            var alone = new FileSecurity();
            alone.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
            alone.AddAccessRule(new FileSystemAccessRule(WindowsIdentity.GetCurrent().User!, FileSystemRights.FullControl, AccessControlType.Allow));
            temp.SetAccessControl(alone);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException or InvalidOperationException or ArgumentException or NotSupportedException)
        {
            // It keeps the list its folder gave it, as before.
        }
    }

    /// <summary>
    /// The owner too, where this account may give it (itself, a group it owns files as, or any with the right to
    /// restore files). Where it may not, the new file stays its maker's: the list, which says who may read and
    /// write, is the file's own.
    /// </summary>
    private static void GiveOwner(FileSecurity was, FileSecurity made, FileStream temp)
    {
        if (was.GetOwner(typeof(SecurityIdentifier)) is not { } owner || owner.Equals(made.GetOwner(typeof(SecurityIdentifier)))) return;
        try
        {
            var given = new FileSecurity();
            given.SetOwner(owner);
            temp.SetAccessControl(given);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException or InvalidOperationException or ArgumentException or NotSupportedException)
        {
            // Not this account's to give.
        }
    }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint mode, uint flags, IntPtr template);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, IntPtr info, uint size);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandle(SafeFileHandle handle, [Out] uint[] information);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern SafeFileHandle ReOpenFile(SafeFileHandle original, uint access, uint share, uint flags);
}
