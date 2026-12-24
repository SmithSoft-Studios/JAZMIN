using System.Security.Cryptography;

namespace Jazmin;

/// <summary>
/// A new file at a path (spec 11). Where a file with something in it is at the path already, the new one is written
/// beside it, in the same folder, and takes its place when it is whole: a write that fails leaves the file that was
/// there as it was, and a reader sees that file or the new one, never half of one. Where nothing is at the path, or
/// what is there holds nothing (an empty file; a device or a pipe, which the platform does not tell from one), the
/// path itself is written to, as it was before files were written beside.
/// </summary>
internal sealed class NewFile
{

    private readonly string _path; // as it was given: what is written when the file is written in its place
    private readonly string? _place; // written beside: where the new file is to be (for a symbolic link, the file it names)
    private string? _beside; // the file that is written, while it is not in its place

    /// <summary>The open file, to write to. Its owner closes it, and then calls <see cref="Done"/> or <see cref="GiveUp"/>.</summary>
    public FileStream Stream { get; }

    public NewFile(string path)
    {
        _path = path;
        if (FileThere(path) is { } place)
        {
            // As before, a file that may not be written to is not written over: the system refuses it here. A reader
            // that has it open is no obstacle: it keeps the file it opened.
            new FileStream(place, FileMode.Open, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete, 1).Dispose();
            var beside = $"{place}.{Convert.ToHexString(RandomNumberGenerator.GetBytes(6)).ToLowerInvariant()}.tmp";
            try
            {
                var options = new FileStreamOptions { Mode = FileMode.CreateNew, Access = FileAccess.Write, Share = FileShare.None, BufferSize = 1 << 16 };
                // For its maker alone while it is written: it is given the owner, group, list and permissions of the
                // file that was there when it takes the place (ReplaceFile). On Windows it has that file's list from
                // the start, and no other program opens it while it is written.
                if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
                Stream = new FileStream(beside, options);
                if (OperatingSystem.IsWindows()) WindowsFiles.ProtectBeside(place, beside);
                _place = place;
                _beside = beside;
                return;
            }
            catch (Exception e) when (e is UnauthorizedAccessException or IOException)
            {
                // No file can be made beside it (a folder that takes no new file): it is written in its place, as it
                // was before files were written beside.
            }
        }
        Stream = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.None, 1 << 16);
    }

    /// <summary>The file at a path that holds something (for a symbolic link, the file the link names), or null.</summary>
    private static string? FileThere(string path)
    {
        try
        {
            var place = File.ResolveLinkTarget(path, returnFinalTarget: true)?.FullName ?? path;
            var file = new FileInfo(place);
            return file.Exists && file.Length > 0 ? place : null;
        }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException or ArgumentException or NotSupportedException)
        {
            return null; // the open that follows says why, in the system's words
        }
    }

    /// <summary>The file is whole and its stream closed: one written beside the file that was there takes its place.</summary>
    public void Done()
    {
        if (_beside is null) return;
        var beside = _beside;
        _beside = null;
        try
        {
            JazminFile.ReplaceFile(beside, _place!);
        }
        catch
        {
            // It could not take the place: the file that was there stays, and the new one is not left beside it.
            try
            {
                File.Delete(beside);
            }
            catch (Exception e) when (e is UnauthorizedAccessException or IOException)
            {
                // Left where it is.
            }
            throw;
        }
    }

    /// <summary>
    /// The file is given up and its stream closed: what was written beside the file that was there is removed, and
    /// that file stays as it was. One written at the path itself stays, as before: readers refuse it as incomplete.
    /// </summary>
    public void GiveUp()
    {
        if (_beside is null) return;
        File.Delete(_beside);
        _beside = null;
    }

    /// <summary><see cref="GiveUp"/>, and what was written at the path itself is removed too.</summary>
    public void Remove()
    {
        if (_place is null) File.Delete(_path);
        else GiveUp();
    }
}
