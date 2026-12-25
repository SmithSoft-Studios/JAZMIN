using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Cryptography;
using Microsoft.Win32.SafeHandles;

namespace Jazmin;

/// <summary>Which file an open file is: its volume and its number there. Two names of one file give the same.</summary>
internal readonly record struct FileId(ulong Volume, ulong Number);

/// <summary>
/// What an open file said of itself: which file it is, and what protects it. Its permissions (Linux and macOS), its
/// owner, group and extended access list as the system keeps it (Linux; <see cref="ListKnown"/> is false where the
/// list could not be read), and its owner and access list (Windows). Read through the open file, never by its name.
/// </summary>
internal sealed record Was(FileId? Id, UnixFileMode Mode, (uint Owner, uint Group)? Owner, bool ListKnown, byte[]? List, FileSecurity? Security)
{
    public static Was Of(FileStream file)
    {
        var handle = file.SafeFileHandle;
        var unknown = JazminFile.CannotLearn.Value;
        var told = !JazminFile.CannotTell.Value;
        if (OperatingSystem.IsWindows()) return new Was(told ? WindowsFiles.Id(handle) : null, default, null, false, null, unknown ? null : WindowsFiles.Security(file));
        var mode = File.GetUnixFileMode(handle);
        if (OperatingSystem.IsMacOS()) return new Was(told ? MacFiles.Id(handle) : null, mode, MacFiles.Owner(handle), false, null, null);
        if (!OperatingSystem.IsLinux()) return new Was(null, mode, null, false, null, null);
        byte[]? list = null;
        var known = !unknown && LinuxFiles.TryList(handle, out list);
        return new Was(told ? LinuxFiles.Id(handle) : null, mode, LinuxFiles.Owner(handle), known, list, null);
    }
}

/// <summary>
/// The file beside a file, which the file's new version is written to and which then takes the file's place (spec
/// 11). A new file is its maker's, with its maker's group and the list its folder gives: put in the place as it is,
/// it could shut out the file's owner, or let in people the file did not. So it is given what protects the file
/// first: its permissions, its owner and its group, its extended access list on Linux, and its access list on
/// Windows. Where it cannot be given them, the new version's bytes are written into the file, which keeps all that
/// is its own.
///
/// All of it is given to the open file, and is that of the open file the new version was made from, never by a
/// name: a name in a folder leads to whatever is under it at that moment, and others may be able to write in the
/// folder. So the file beside is made once, as a file that must not exist yet, and is one open file until it has
/// what protects the file. What is given is read through the file that was opened to be read (or, for a writer over
/// a file, the file that was there when the file beside was made). On Windows the file beside is also held open
/// with nothing shared, so that no other program can open, move or remove it.
/// </summary>
internal sealed class Beside
{
    /// <summary>The open file, to write the new version to. <see cref="Replace"/> and <see cref="GiveUp"/> close it.</summary>
    public FileStream Stream { get; }

    private readonly string _path; // the file whose place it takes
    private readonly string _temp; // its name beside that file
    private readonly Was _was; // what that file said of itself when this one was made
    private readonly FileId? _self; // which file this is
    private FileStream? _old; // that file, held open to the end where it can be: what protects it is read again then

    private Beside(string path, string temp, FileStream stream, Was was, FileStream? old)
    {
        _path = path;
        _temp = temp;
        Stream = stream;
        _was = was;
        _old = old;
        _self = OperatingSystem.IsLinux() ? LinuxFiles.Id(stream.SafeFileHandle) : OperatingSystem.IsMacOS() ? MacFiles.Id(stream.SafeFileHandle) : null;
    }

    /// <summary>
    /// Makes the file beside <paramref name="path"/>. <paramref name="read"/> is the open file the new version is
    /// made from; its caller closes it when it likes. The file beside will hold the whole new version, so it is its
    /// maker's alone from the start (mode 600), and on Windows has the file's access list.
    /// </summary>
    public static Beside Make(string path, FileStream read)
    {
        JazminFile.BeforeBesideMade.Value?.Invoke();
        var was = Was.Of(read);
        var old = OpenAgain(read);
        FileStream? stream = null;
        var temp = JazminFile.BesideName(path);
        try
        {
            if (OperatingSystem.IsWindows())
            {
                stream = WindowsFiles.MakeBeside(temp);
                WindowsFiles.ProtectBeside(was.Security, stream);
            }
            else
            {
                stream = new FileStream(temp, new FileStreamOptions
                {
                    Mode = FileMode.CreateNew, Access = FileAccess.ReadWrite, Share = FileShare.None, BufferSize = 1 << 16,
                    UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite,
                });
            }
            return new Beside(path, temp, stream, was, old);
        }
        catch
        {
            old?.Dispose();
            if (stream is not null)
            {
                stream.Dispose();
                File.Delete(temp); // it was made here: a name that was taken is not this call's to remove
            }
            throw;
        }
    }

    /// <summary>
    /// The same file opened once more through the open file, to be held when its reader is closed: on Linux through
    /// /proc, on Windows with a call of the system. Null where that cannot be (no /proc; macOS; a file this user may
    /// write and not read): then what is given is what the file had when the file beside was made.
    /// </summary>
    private static FileStream? OpenAgain(FileStream read)
    {
        if (JazminFile.NoOpenAgain.Value) return null;
        try
        {
            if (OperatingSystem.IsLinux()) return LinuxFiles.OpenAgain(read.SafeFileHandle, FileAccess.Read);
            if (OperatingSystem.IsWindows()) return WindowsFiles.OpenAgain(read.SafeFileHandle);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            // Not held.
        }
        return null;
    }

    private void Close()
    {
        Stream.Dispose();
        _old?.Dispose();
        _old = null;
    }

    /// <summary>
    /// Whether the name of the file beside still leads to it. Linux asks the system. On Windows it does while the
    /// file is held open, since nothing is shared, and macOS has no call here that tells (TASKS H-108).
    /// </summary>
    private bool Named() => _self is null || UnderItsName() == _self;

    private FileId? UnderItsName() =>
        OperatingSystem.IsLinux() ? LinuxFiles.Id(_temp, follow: false) : OperatingSystem.IsMacOS() ? MacFiles.Id(_temp) : _self;

    private JazminException AnothersLink() =>
        new($"Cannot replace {_path}: it is a symbolic link made by another user, and the file it leads to is not written into. "
            + "Give the path of the file itself. It was not changed.");

    private JazminException NotTheFile() =>
        new($"Cannot replace {_path}: the file there now is not the file its new version was made from. It was not changed.");

    private JazminException NotTold() =>
        new($"Cannot replace {_path}: its new version cannot be given what protects the file, and the system does not tell which file is "
            + "at the path now. It was not changed.");

    /// <summary>
    /// The new version is whole in the file beside, and on storage: it takes the file's place in one step, with what
    /// protects the file, or is written into the file. Readers that have the file open keep reading the version they
    /// opened. The file beside is closed here.
    /// </summary>
    public void Replace()
    {
        try
        {
            JazminFile.BeforeReplace.Value?.Invoke(_temp);
            // What protects the file now, where it is held open; else what protected it when the file beside was made.
            var was = _old is { } old ? Was.Of(old) : _was;
            if (Given(was))
            {
                Rename();
                return;
            }
            // Its maker's alone again: what it was given part of may open it to people the file does not let in, and
            // it holds the whole new version while that is written into the file, and after where that fails.
            if (OperatingSystem.IsWindows()) WindowsFiles.Alone(Stream);
            else File.SetUnixFileMode(Stream.SafeFileHandle, UnixFileMode.UserRead | UnixFileMode.UserWrite);
            WriteInto(was);
        }
        finally
        {
            Close();
        }
    }

    /// <summary>Whether the file beside now has what protects the file, so that it may take its place.</summary>
    private bool Given(Was was)
    {
        if (OperatingSystem.IsWindows()) return WindowsFiles.TryGiveAccessList(was.Security, Stream);
        if (JazminFile.CannotGive.Value) return false;
        if (OperatingSystem.IsLinux() && was.Id is not null) return LinuxFiles.TryGive(Stream.SafeFileHandle, _temp, was);
        if (OperatingSystem.IsMacOS() && was.Id is not null) return MacFiles.TryGive(Stream.SafeFileHandle, _temp, was);
        // Where the system does not tell which file an open file is (a C library older than the call): the permissions
        // (TASKS H-114).
        // Nothing is written into a file there, since it could not be told that it is the file that was read.
        File.SetUnixFileMode(Stream.SafeFileHandle, was.Mode);
        return true;
    }

    private void Rename()
    {
        if (!Named())
        {
            throw new JazminException($"Cannot replace {_path}: the file its new version was written to, {_temp}, was replaced by another meanwhile. "
                + $"{_path} was not changed.");
        }
        Close(); // Windows moves no file that is open, and replaces none
        try
        {
            File.Move(_temp, _path, overwrite: true);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            // Windows refuses to replace an open file; readers allow it to be renamed, so it is replaced around them.
            if (!OperatingSystem.IsWindows()) throw;
            if (WindowsFiles.TryPosixReplace(_temp, _path) || WindowsFiles.TryReplaceInTwoSteps(_temp, _path)) return;
            throw new JazminException($"Cannot replace {_path}: another program has it open and doesn't allow it to be renamed. "
                + "Close that program and retry, or use JazminFile.Append, which works while the file is open.", e);
        }
    }

    /// <summary>
    /// The file to write the new version into: the file the new version was made from, or nothing is opened to be
    /// written. On Linux, where that file is held open, it is opened again through the open file once its name is
    /// seen to lead to it still, and not by its name: for some of what a name can lead to, the opening alone does
    /// something. Elsewhere it is opened by its name, and <see cref="WriteInto"/> checks which file it is.
    /// </summary>
    private FileStream OpenToWriteInto(Was was)
    {
        if (OperatingSystem.IsLinux() && _old is { } old)
        {
            if (was.Id is null) throw NotTold();
            // A symbolic link at the path is followed only where it is the writer's own: another's link leads where
            // that user chose, and what is written into is not theirs to choose.
            if (LinuxFiles.AnothersLink(_path)) throw AnothersLink();
            if (LinuxFiles.Id(_path, follow: true) != was.Id) throw NotTheFile();
            return LinuxFiles.OpenAgain(old.SafeFileHandle, FileAccess.Write);
        }
        if (OperatingSystem.IsMacOS())
        {
            if (was.Id is null) throw NotTold();
            if (MacFiles.AnothersLink(_path)) throw AnothersLink(); // as on Linux
        }
        if (JazminFile.OpenedByName.Value is { } count) count[0]++;
        return new FileStream(_path, FileMode.Open, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete, 0);
    }

    /// <summary>
    /// The new version's bytes written into the file that is there, which stays the file it was: its owner, its group
    /// and its access list are kept. This is not one step. While it is written the file is part old and part new, so
    /// a reader that has it open is given an error, and a process that is stopped leaves a file that is not whole:
    /// the whole new version is then still beside it. It is done only where a new file cannot be given what protects
    /// the old one. The bytes are read from the open file beside, and go only into the file the new version was made
    /// from: where another is at the path by now, nothing is written.
    /// </summary>
    private void WriteInto(Was was)
    {
        if (JazminFile.WrittenInto.Value is { } count) count[0]++;
        FileStream to;
        try
        {
            to = OpenToWriteInto(was);
        }
        catch (IOException e) when (OperatingSystem.IsWindows() && e.HResult == unchecked((int)0x80070020))
        {
            throw new JazminException($"Cannot replace {_path}: another program has it open and doesn't allow it to be written. "
                + "Close that program and retry, or use JazminFile.Append, which works while the file is open.", e);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            // The system's own words may name the open file it was opened through, and not the file: these name it.
            var why = e is UnauthorizedAccessException ? "it is read-only, or not this user's to write" : e.Message;
            throw new JazminException($"Cannot replace {_path}: a new file cannot be given its owner, group or access list, and the file itself cannot be "
                + $"opened to be written ({why}). It was not changed.", e);
        }
        var begun = false; // a byte of the file that is there may have been changed
        try
        {
            using var into = to;
            // Which file was opened: it is the one the new version was made from, or not a byte is written. Windows,
            // Linux and macOS tell; where one of them does not, nothing is written either.
            var tells = true;
            FileId? opened = null;
            if (OperatingSystem.IsWindows()) opened = WindowsFiles.Id(to.SafeFileHandle);
            else if (OperatingSystem.IsLinux()) opened = LinuxFiles.Id(to.SafeFileHandle);
            else if (OperatingSystem.IsMacOS()) opened = MacFiles.Id(to.SafeFileHandle);
            else tells = false;
            if (tells)
            {
                if (opened is null || was.Id is null) throw NotTold();
                if (opened != was.Id) throw NotTheFile();
            }
            Stream.Flush();
            var length = Stream.Length;
            Stream.Position = 0;
            var block = new byte[(int)Math.Clamp(length, 1, 1 << 20)];
            for (var number = 0; ; number++)
            {
                var read = Stream.ReadAtLeast(block, block.Length, throwOnEndOfStream: false);
                if (read == 0) break;
                JazminFile.BeforeBlockWrittenInto.Value?.Invoke(number);
                begun = true;
                to.Write(block, 0, read);
            }
            begun = true;
            to.SetLength(length);
            to.Flush(flushToDisk: true);
        }
        catch (Exception e) when (begun && e is not OutOfMemoryException)
        {
            // The file is part written. The whole new version is kept, under a name that its caller does not remove.
            var mine = Named();
            Close();
            if (!mine)
            {
                throw new JazminException($"{_path} could not be written whole ({e.Message}), and the file its new version was written to, "
                    + $"{_temp}, was replaced by another.", e);
            }
            var kept = $"{_path}.{Convert.ToHexString(RandomNumberGenerator.GetBytes(6)).ToLowerInvariant()}.new";
            File.Move(_temp, kept);
            throw new JazminException($"{_path} could not be written whole ({e.Message}). Its new version is whole in {kept}: "
                + "put that file in its place.", e);
        }
        var named = Named();
        Close();
        if (named) File.Delete(_temp);
    }

    /// <summary>
    /// The new version is given up: the file beside is closed and removed, and the file stays as it was. What is
    /// under its name is removed only while that is this file: another's is left where it is.
    /// </summary>
    public void GiveUp()
    {
        try
        {
            var mine = Named();
            Close();
            if (mine) File.Delete(_temp);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException)
        {
            // Left where it is.
        }
    }
}
