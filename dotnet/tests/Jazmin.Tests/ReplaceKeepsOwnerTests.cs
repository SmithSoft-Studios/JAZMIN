using System.Diagnostics;
using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using Jazmin.Query;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A file that takes the place of another keeps what protects it (spec 11, TASKS H-108): its permissions, its owner
/// and its group, its extended access list on Linux, and its access list on Windows. A new file is its maker's, with
/// its maker's group and the list its folder gives: put in the place as it is, it shut out the file's owner, or let
/// in people the file did not. Now the new file is given what protects the old one before it takes the place; where it
/// cannot be given, the new version's bytes are written into the file that is there. Mirrors
/// js/test/replace-keeps-owner.test.js.
/// </summary>
public sealed partial class ReplaceKeepsOwnerTests : IDisposable
{
    private static readonly JazminColumn[] Columns = [new("id", JazminType.Int), new("name", JazminType.String)];
    private static readonly bool Linux = OperatingSystem.IsLinux();
    private static readonly bool Mac = OperatingSystem.IsMacOS();
    private static readonly bool Root = !OperatingSystem.IsWindows() && Environment.IsPrivilegedProcess;
    private readonly string _folder = Directory.CreateTempSubdirectory("jazmin-keeps-").FullName;
    private readonly string _file;

    public ReplaceKeepsOwnerTests() => _file = Path.Combine(_folder, "people.jzm");

    public void Dispose()
    {
        StandInForGiving(null);
        JazminFile.BeforeBlockWrittenInto.Value = null;
        JazminFile.CannotGive.Value = false;
        JazminFile.WrittenInto.Value = null;
        JazminFile.BeforeBesideMade.Value = null;
        JazminFile.BeforeReplace.Value = null;
        JazminFile.BesideSuffix.Value = null;
        JazminFile.NoOpenAgain.Value = false;
        JazminFile.CannotLearn.Value = false;
        JazminFile.CannotTell.Value = false;
        JazminFile.OpenedByName.Value = null;
        Directory.Delete(_folder, recursive: true);
    }

    private static void Write(string path, int rows = 2, JazminKey? key = null, bool random = false)
    {
        using var writer = JazminWriter.Create(path, Columns, key is null ? null : new JazminWriteOptions { Key = key });
        for (var id = 0; id < rows; id++) writer.WriteValues((long)id, random ? Convert.ToBase64String(RandomNumberGenerator.GetBytes(48)) : $"name {id}");
    }

    /// <summary>Rows of text that does not compress.</summary>
    private static List<Dictionary<string, object?>> Many(int rows) =>
        [.. Enumerable.Range(100, rows).Select(id => Row(id, Convert.ToBase64String(RandomNumberGenerator.GetBytes(48))))];

    private static int Rows(string path, JazminKey? key = null)
    {
        using var reader = JazminReader.Open(path, key is null ? null : new JazminReadOptions { Key = key });
        return reader.Rows().Count();
    }

    private static Dictionary<string, object?> Row(long id, string name) => new() { ["id"] = id, ["name"] = name };

    private string[] Besides() => [.. Directory.EnumerateFileSystemEntries(_folder).Select(Path.GetFileName).Where(name => name != "people.jzm").Order(StringComparer.Ordinal)!];

    /// <summary>Each call that puts a new version in the file's place: what it is, how the file is made first, the call, and whether its rows are right after.</summary>
    private IEnumerable<(string What, Action Make, Action Call, Func<bool> Right)> Calls()
    {
        var key = JazminKey.Generate();
        var newKey = JazminKey.Generate();
        yield return ("Update", () => Write(_file), () => JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] }), () => Rows(_file) == 3);
        yield return ("Compact", () => Write(_file), () => JazminFile.Compact(_file), () => Rows(_file) == 2);
        yield return ("RotateKey", () => Write(_file, 2, key), () => JazminFile.RotateKey(_file, new JazminKeyRotation { Key = key, NewKey = newKey }), () => Rows(_file, newKey) == 2);
    }

    private void Clear()
    {
        foreach (var entry in Directory.EnumerateFileSystemEntries(_folder)) File.Delete(entry);
    }

    /// <summary>What a program of the system prints, or null where it is not there or fails.</summary>
    private static string? Run(string program, params string[] arguments)
    {
        try
        {
            var start = new ProcessStartInfo(program) { RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false };
            foreach (var argument in arguments) start.ArgumentList.Add(argument);
            using var process = Process.Start(start)!;
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit();
            return process.ExitCode == 0 ? output.Trim() : null;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return null;
        }
    }

    /// <summary>A file's owner, group and permissions, as "1234:2345:640", and its number in the file system.</summary>
    private static string Owner(string path) => (Mac ? Run("/usr/bin/stat", "-f", "%u:%g:%Lp", path) : Run("stat", "-c", "%u:%g:%a", path))!;
    private static string Number(string path) => (Mac ? Run("/usr/bin/stat", "-f", "%i", path) : Run("stat", "-c", "%i", path))!;

    /// <summary>A handle to the file as it is now. After a call, what it reads tells whether the same file was written into.</summary>
    private static FileStream Hold(string path) => new(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);

    private static bool SameFile(FileStream held, string path)
    {
        held.Position = 0;
        var bytes = new byte[held.Length];
        held.ReadExactly(bytes);
        return bytes.AsSpan().SequenceEqual(File.ReadAllBytes(path));
    }

    // ---- Linux and macOS: the owner, the group and the permissions ----

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void A_file_of_another_owner_and_group_keeps_both_and_its_permissions_when_root_puts_a_new_version_in_its_place()
    {
        if (!Linux || !Root) return;
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            Assert.NotNull(Run("chown", "1234:2345", _file));
            File.SetUnixFileMode(_file, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.GroupRead);
            using var held = Hold(_file);
            call();
            Assert.True(Owner(_file) == "1234:2345:640", $"{what}: {Owner(_file)}");
            Assert.False(SameFile(held, _file), $"{what}: a new file took the place, in one step");
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    /// <summary>
    /// A group this user is in that is not the group of the files this user makes, or null. On macOS a new file has the
    /// group of its folder, so it is a group that a file made in the test's folder has not, and can be given.
    /// </summary>
    private string? AnotherGroup()
    {
        var mine = Run("id", "-g");
        var groups = Run("id", "-G")?.Split(' ', StringSplitOptions.RemoveEmptyEntries) ?? [];
        if (!Mac) return groups.FirstOrDefault(group => group != mine);
        var probe = Path.Combine(_folder, "probe");
        File.WriteAllBytes(probe, []);
        try
        {
            mine = Owner(probe).Split(':')[1];
            return groups.FirstOrDefault(group => group != mine && Run("chgrp", group, probe) is not null);
        }
        finally
        {
            File.Delete(probe);
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void A_file_of_ones_own_in_another_of_ones_groups_keeps_that_group()
    {
        if (!(Linux || Mac) || Root) return;
        // Every account of macOS is in more than one group: the test is not left out there for want of one.
        if (AnotherGroup() is not { } group) { Assert.False(Mac, "macOS: this user is in no second group to give the file"); return; }
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            Assert.NotNull(Run("chgrp", group, _file));
            File.SetUnixFileMode(_file, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.GroupRead | UnixFileMode.GroupWrite);
            var was = Owner(_file);
            Assert.EndsWith($":{group}:660", was);
            var number = Number(_file);
            call();
            Assert.True(Owner(_file) == was, $"{what}: {Owner(_file)}");
            Assert.NotEqual(number, Number(_file)); // a new file took the place, in one step
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    /// <summary>Stands in for the system call that gives an open file an owner and group (null: the call itself).</summary>
    private static void StandInForGiving(Func<string, uint, uint, int>? stand)
    {
        if (OperatingSystem.IsLinux()) LinuxFiles.GiveOwner.Value = stand;
        else if (OperatingSystem.IsMacOS()) MacFiles.GiveOwner.Value = stand;
    }

    /// <summary>From here on a symbolic link is taken as made by another user, or no longer.</summary>
    private static void LinkIsAnothers(bool so)
    {
        if (OperatingSystem.IsLinux()) LinuxFiles.LinkIsAnothers.Value = so;
        else if (OperatingSystem.IsMacOS()) MacFiles.LinkIsAnothers.Value = so;
    }

    [Fact]
    public void MacOS_tells_which_file_an_open_file_is_and_whose_as_the_systems_own_tool_does()
    {
        if (!OperatingSystem.IsMacOS()) return;
        Write(_file);
        var other = Path.Combine(_folder, "other.jzm");
        Write(other);
        using var open = Hold(_file);
        using var another = Hold(other);
        var id = MacFiles.Id(open.SafeFileHandle);
        Assert.NotNull(id);
        Assert.Equal(Number(_file), id.Value.Number.ToString(System.Globalization.CultureInfo.InvariantCulture));
        Assert.Equal(id, MacFiles.Id(_file));
        Assert.NotEqual(id, MacFiles.Id(another.SafeFileHandle));
        Assert.Null(MacFiles.Id(Path.Combine(_folder, "none.jzm")));
        var owner = MacFiles.Owner(open.SafeFileHandle);
        Assert.NotNull(owner);
        Assert.StartsWith($"{owner.Value.Owner}:{owner.Value.Group}:", Owner(_file));
        // A link is told of itself, not of the file it leads to.
        var link = Path.Combine(_folder, "link.jzm");
        File.CreateSymbolicLink(link, _file);
        Assert.NotEqual(id, MacFiles.Id(link));
        Assert.False(MacFiles.AnothersLink(link)); // this user's own
        Assert.False(MacFiles.AnothersLink(_file)); // no link
    }

    /// <summary>The file given another owner or group than a new file gets, where this user can; false where it cannot.</summary>
    private bool GivenAway()
    {
        if (Root) return Run("chown", "1234:2345", _file) is not null;
        return AnotherGroup() is { } group && Run("chgrp", group, _file) is not null;
    }

    [Fact]
    public void Where_a_new_file_cannot_be_given_the_owner_the_new_version_is_written_into_the_file_that_is_there()
    {
        if (!(Linux || Mac)) return;
        Write(_file);
        if (!GivenAway()) return;
        var was = Owner(_file);
        var number = Number(_file);
        var asked = new List<string>();
        StandInForGiving((path, owner, group) =>
        {
            asked.Add($"{Path.GetFileName(path)[^4..]} {owner}:{group}");
            return 1; // EPERM: not this user's to give
        });
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal([$".tmp {was[..was.LastIndexOf(':')]}"], asked); // the owner and group of the file, asked for once
        Assert.Equal(was, Owner(_file));
        Assert.Equal(number, Number(_file)); // it is the file that was there
        Assert.Equal(3, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void An_owner_this_system_has_no_number_for_cannot_be_given_and_the_new_version_is_written_into_the_file()
    {
        if (!(Linux || Mac)) return;
        Write(_file);
        if (!GivenAway()) return;
        var was = Owner(_file);
        var number = Number(_file);
        StandInForGiving((_, _, _) => 22); // EINVAL: as in a container that maps only some users
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(was, Owner(_file));
        Assert.Equal(number, Number(_file)); // it is the file that was there
        Assert.Equal(3, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void A_file_that_cannot_be_written_into_either_is_refused_with_its_path_and_stays_as_it_was()
    {
        if (Root) return; // root writes to a file whatever its permissions say
        Write(_file);
        var bytes = File.ReadAllBytes(_file);
        if (OperatingSystem.IsWindows()) File.SetAttributes(_file, FileAttributes.ReadOnly);
        else File.SetUnixFileMode(_file, UnixFileMode.UserRead | UnixFileMode.GroupRead);
        try
        {
            Refuse();
            var error = Assert.Throws<JazminException>(() => JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] }));
            Assert.StartsWith($"Cannot replace {_file}: a new file cannot be given its owner, group or access list, and the file itself cannot be opened to be written (", error.Message);
            Assert.EndsWith("). It was not changed.", error.Message);
            Assert.DoesNotContain("/proc/", error.Message);
            Assert.NotNull(error.InnerException);
        }
        finally
        {
            if (OperatingSystem.IsWindows()) File.SetAttributes(_file, FileAttributes.Normal);
            else File.SetUnixFileMode(_file, UnixFileMode.UserRead | UnixFileMode.UserWrite);
        }
        Assert.Equal(bytes, File.ReadAllBytes(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void A_symbolic_link_at_the_path_is_followed_to_write_into_its_file_only_where_the_link_is_the_writers_own()
    {
        if (!(Linux || Mac)) return;
        var real = Path.Combine(_folder, "real.jzm");
        Write(real);
        File.CreateSymbolicLink(_file, real);
        var number = Number(real);
        Refuse();
        var written = JazminFile.WrittenInto.Value = [0];
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(1, written[0]);
        Assert.NotNull(new FileInfo(_file).LinkTarget); // the link stays
        Assert.Equal(number, Number(real)); // its file was written into
        Assert.Equal(3, Rows(real));
        // The same link, as made by another user.
        var bytes = File.ReadAllBytes(real);
        LinkIsAnothers(true);
        try
        {
            var error = Assert.Throws<JazminException>(() => JazminFile.Update(_file, new JazminUpdate { Insert = [Row(8, "Hal")] }));
            Assert.Equal($"Cannot replace {_file}: it is a symbolic link made by another user, and the file it leads to is not written into. "
                + "Give the path of the file itself. It was not changed.", error.Message);
        }
        finally
        {
            LinkIsAnothers(false);
        }
        Assert.Equal(bytes, File.ReadAllBytes(real));
        Assert.NotNull(new FileInfo(_file).LinkTarget);
        Assert.Equal(["real.jzm"], Besides());
    }

    [Fact]
    public void Another_error_of_the_system_when_the_owner_is_given_is_that_error_and_the_file_stays_as_it_was()
    {
        if (!(Linux || Mac)) return;
        Write(_file);
        if (!GivenAway()) return;
        var bytes = File.ReadAllBytes(_file);
        StandInForGiving((_, _, _) => 5); // EIO
        Assert.Throws<IOException>(() => JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] }));
        Assert.Equal(bytes, File.ReadAllBytes(_file));
        Assert.Empty(Besides());
    }

    // ---- Written into the file, where a new file cannot be given what protects the old one ----

    /// <summary>From here on in this test a new file cannot be given what protects the old one, on any system.</summary>
    private static void Refuse() => JazminFile.CannotGive.Value = true;

    [Fact]
    public void A_new_version_written_into_the_file_is_whole_there_and_nothing_is_left_beside_it()
    {
        Refuse();
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            using var held = Hold(_file);
            var written = JazminFile.WrittenInto.Value = [0];
            call();
            Assert.Equal(1, written[0]);
            Assert.True(SameFile(held, _file), $"{what}: it is the file that was there");
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    [Fact]
    public void A_new_version_of_more_than_a_megabyte_is_written_into_the_file_whole()
    {
        Write(_file);
        Refuse();
        using var held = Hold(_file);
        JazminFile.Update(_file, new JazminUpdate { Insert = Many(40_000) }); // text that does not compress: more than one block of a megabyte
        Assert.True(new FileInfo(_file).Length > 1 << 20);
        Assert.True(SameFile(held, _file));
        Assert.Equal(40_002, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void A_shorter_new_version_written_into_the_file_leaves_none_of_the_old_one()
    {
        var fresh = Path.Combine(_folder, "fresh.jzm");
        Write(_file, 20_000);
        // How long the new version is: the same change, made to a copy that takes its file's place as it is.
        File.Copy(_file, fresh);
        JazminFile.Update(fresh, new JazminUpdate { Delete = JazminFilter.Gte("id", 2L) });
        var size = new FileInfo(fresh).Length;
        File.Delete(fresh);
        Assert.True(new FileInfo(_file).Length > 10 * size);
        Refuse();
        using var held = Hold(_file);
        JazminFile.Update(_file, new JazminUpdate { Delete = JazminFilter.Gte("id", 2L) });
        Assert.True(SameFile(held, _file));
        Assert.Equal(size, new FileInfo(_file).Length);
        Assert.Equal(2, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void A_write_into_the_file_that_fails_before_a_byte_of_it_is_written_is_that_error_and_the_file_stays_as_it_was()
    {
        Write(_file);
        var bytes = File.ReadAllBytes(_file);
        Refuse();
        JazminFile.BeforeBlockWrittenInto.Value = _ => throw new IOException("the disk is gone");
        var error = Assert.Throws<IOException>(() => JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] }));
        Assert.Equal("the disk is gone", error.Message);
        Assert.Equal(bytes, File.ReadAllBytes(_file));
        Assert.Empty(Besides()); // the new version is removed, as after any write that fails
    }

    [Fact]
    public void A_write_into_the_file_that_fails_part_way_says_where_the_whole_new_version_is_and_leaves_it_there()
    {
        Write(_file);
        Refuse();
        JazminFile.BeforeBlockWrittenInto.Value = block =>
        {
            if (block == 1) throw new IOException("There is not enough space on the disk");
        };
        // More than one block of a megabyte, of text that does not compress.
        var error = Assert.Throws<JazminException>(() => JazminFile.Update(_file, new JazminUpdate { Insert = Many(40_000) }));
        var kept = Assert.Single(Besides());
        Assert.Matches(@"^people\.jzm\.[0-9a-f]{12}\.new$", kept);
        Assert.Contains(Path.Combine(_folder, kept), error.Message);
        Assert.Contains("could not be written whole", error.Message);
        Assert.IsType<IOException>(error.InnerException);
        Assert.Equal(40_002, Rows(Path.Combine(_folder, kept)));
        Assert.ThrowsAny<JazminException>(() => Rows(_file)); // part old and part new: refused, and not read as a mix
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void The_file_beside_is_its_makers_alone_while_it_is_written_and_has_the_files_permissions_after()
    {
        if (OperatingSystem.IsWindows()) return;
        Write(_file);
        var mode = UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.GroupRead | UnixFileMode.GroupWrite | UnixFileMode.OtherRead;
        File.SetUnixFileMode(_file, mode);
        const UnixFileMode alone = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        using (var writer = JazminWriter.Create(_file, Columns))
        {
            for (var id = 0; id < 5000; id++) writer.WriteValues((long)id, $"name {id}");
        }
        Assert.Equal(mode, File.GetUnixFileMode(_file));
        var seen = new List<UnixFileMode>();
        JazminFile.Update(_file, new JazminUpdate
        {
            Insert = [.. Enumerable.Range(6000, 5000).Select(id => Row(id, $"name {id}"))],
            Progress = new Inline(_ =>
            {
                if (seen.Count == 0) seen.AddRange(Besides().Where(name => name.EndsWith(".tmp", StringComparison.Ordinal)).Select(name => File.GetUnixFileMode(Path.Combine(_folder, name))));
            }),
        });
        Assert.Equal([alone], seen);
        Assert.Equal(mode, File.GetUnixFileMode(_file));
        Assert.Equal(10_000, Rows(_file));
    }

    /// <summary>Progress that is reported where it happens, and not later on another thread.</summary>
    private sealed class Inline(Action<JazminWriteProgress> report) : IProgress<JazminWriteProgress>
    {
        public void Report(JazminWriteProgress value) => report(value);
    }

    // ---- Linux: the extended access list (the entries of setfacl) ----

    private static string? ExtendedList(string path) => Run("getfacl", "-c", "-n", "-E", "--", path);

    /// <summary>Whether the files of the test folder can be given extended access lists, and this system has the tools.</summary>
    private bool TakesLists()
    {
        if (!Linux) return false;
        var probe = Path.Combine(_folder, "probe");
        File.WriteAllText(probe, "");
        var can = Run("setfacl", "-m", "u:1234:r", probe) is not null && ExtendedList(probe)?.Contains("user:1234:r--") == true;
        File.Delete(probe);
        return can;
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void A_file_with_an_extended_access_list_keeps_it_and_is_replaced_in_one_step()
    {
        if (!TakesLists()) return;
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            File.SetUnixFileMode(_file, UnixFileMode.UserRead | UnixFileMode.UserWrite);
            // One more user may read and write; the file's group may do nothing. Its permissions now read 660.
            Assert.NotNull(Run("setfacl", "-m", "u:1234:rw", "-m", "g::---", _file));
            var was = ExtendedList(_file)!;
            Assert.Matches(@"user:1234:rw-\n(.*\n)*group::---", was);
            var number = Number(_file);
            call();
            Assert.True(ExtendedList(_file) == was, $"{what}: {ExtendedList(_file)}");
            Assert.NotEqual(number, Number(_file)); // the list is given to the new file, which takes the place
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void A_file_with_no_extended_list_keeps_having_none_in_a_folder_that_gives_new_files_one()
    {
        if (!TakesLists()) return;
        Write(_file);
        File.SetUnixFileMode(_file, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.GroupRead);
        Assert.NotNull(Run("setfacl", "-d", "-m", "u:1234:rw", _folder)); // from now on a new file in the folder lets one more user in
        var was = ExtendedList(_file)!;
        Assert.DoesNotContain("user:1234", was);
        var number = Number(_file);
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(was, ExtendedList(_file));
        Assert.Equal("640", Owner(_file).Split(':')[2]);
        Assert.NotEqual(number, Number(_file));
        Assert.Equal(3, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void A_file_with_a_list_of_its_own_keeps_it_in_a_folder_that_gives_new_files_another()
    {
        if (!TakesLists()) return;
        Write(_file);
        Assert.NotNull(Run("setfacl", "-m", "u:1234:r", _file));
        Assert.NotNull(Run("setfacl", "-d", "-m", "u:4321:rw", _folder)); // a new file in the folder lets another user in
        var was = ExtendedList(_file)!;
        Assert.Contains("user:1234:r--", was);
        Assert.DoesNotContain("user:4321", was);
        var number = Number(_file);
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(was, ExtendedList(_file));
        Assert.NotEqual(number, Number(_file));
        Assert.Equal(3, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void A_file_with_the_list_its_folder_gives_keeps_it()
    {
        if (!TakesLists()) return;
        Assert.NotNull(Run("setfacl", "-d", "-m", "u:1234:rw", _folder));
        Write(_file);
        var was = ExtendedList(_file)!;
        Assert.Contains("user:1234:rw-", was);
        var number = Number(_file);
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(was, ExtendedList(_file));
        Assert.NotEqual(number, Number(_file));
        Assert.Equal(3, Rows(_file));
    }

    // ---- Windows: the access list ----

    [SupportedOSPlatform("windows")]
    private static string List(string path) =>
        new FileInfo(path).GetAccessControl(AccessControlSections.Access).GetSecurityDescriptorSddlForm(AccessControlSections.Access);

    /// <summary>
    /// The entries of a file's list, each account by its number: the text form of a list writes some accounts by a
    /// short name (the built-in administrator is LA), so it is not compared with a number.
    /// </summary>
    [SupportedOSPlatform("windows")]
    private static string Entries(string path)
    {
        var list = new FileInfo(path).GetAccessControl(AccessControlSections.Access);
        var entries = list.GetAccessRules(includeExplicit: true, includeInherited: true, typeof(SecurityIdentifier)).Cast<FileSystemAccessRule>()
            .Select(entry => $"{entry.AccessControlType} {entry.FileSystemRights} {entry.IdentityReference.Value}{(entry.IsInherited ? " (from its folder)" : "")}");
        return $"{(list.AreAccessRulesProtected ? "its own" : "with its folder's")}: {string.Join(", ", entries)}";
    }

    /// <summary>Gives the file a list of its own: one entry, the user who runs this, and nothing from its folder.</summary>
    [SupportedOSPlatform("windows")]
    private static void Alone(string path)
    {
        var own = new FileSecurity();
        own.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
        own.AddAccessRule(new FileSystemAccessRule(WindowsIdentity.GetCurrent().User!, FileSystemRights.FullControl, AccessControlType.Allow));
        new FileInfo(path).SetAccessControl(own);
    }

    /// <summary>Gives the file one entry more than its folder gives it.</summary>
    [SupportedOSPlatform("windows")]
    private static void OneMore(string path)
    {
        var file = new FileInfo(path);
        var list = file.GetAccessControl(AccessControlSections.Access);
        list.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(WellKnownSidType.BuiltinGuestsSid, null), FileSystemRights.Read, AccessControlType.Deny));
        file.SetAccessControl(list);
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_a_file_keeps_its_access_list_and_is_replaced_in_one_step()
    {
        if (!OperatingSystem.IsWindows()) return;
        foreach (var (what, make, call, right) in Calls())
        {
            foreach (var given in new[] { "its own", "one more", "its folder's" })
            {
                Clear();
                make();
                if (given == "its own") Alone(_file);
                if (given == "one more") OneMore(_file);
                var was = List(_file);
                Assert.Equal(given == "its own", was.StartsWith("D:P", StringComparison.Ordinal));
                using var held = Hold(_file);
                var written = JazminFile.WrittenInto.Value = [0];
                call();
                Assert.Equal(0, written[0]);
                Assert.True(List(_file) == was, $"{what}, {given}: {List(_file)}");
                Assert.False(SameFile(held, _file), $"{what}, {given}: a new file took the place, and a reader that has the old one keeps it");
                Assert.True(right(), what);
                Assert.Empty(Besides());
            }
        }
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_the_file_beside_has_the_files_list_while_it_is_written()
    {
        if (!OperatingSystem.IsWindows()) return;
        Write(_file);
        Alone(_file);
        var own = List(_file);
        using (var writer = JazminWriter.Create(_file, Columns))
        {
            for (var id = 0; id < 5000; id++) writer.WriteValues((long)id, $"name {id}");
        }
        Assert.Equal(own, List(_file));
        var seen = new List<string>();
        JazminFile.Update(_file, new JazminUpdate
        {
            Insert = [.. Enumerable.Range(6000, 5000).Select(id => Row(id, $"name {id}"))],
            Progress = new Inline(_ =>
            {
                if (seen.Count == 0) seen.AddRange(Besides().Where(name => name.EndsWith(".tmp", StringComparison.Ordinal)).Select(name => List(Path.Combine(_folder, name))));
            }),
        });
        Assert.Equal([own], seen);
        Assert.Equal(own, List(_file));
        Assert.Equal(10_000, Rows(_file));
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_where_the_list_cannot_be_given_the_file_beside_is_closed_to_all_but_its_maker_while_it_is_written()
    {
        if (!OperatingSystem.IsWindows()) return;
        Write(_file);
        OneMore(_file);
        var was = List(_file);
        // Nothing from its folder, and one entry: all rights for the account that makes it.
        var alone = $"its own: Allow FullControl {WindowsIdentity.GetCurrent().User!.Value}";
        Refuse();
        using (var writer = JazminWriter.Create(_file, Columns))
        {
            for (var id = 0; id < 5000; id++) writer.WriteValues((long)id, $"name {id}");
        }
        Assert.Equal(was, List(_file));
        var seen = new List<string>();
        JazminFile.Update(_file, new JazminUpdate
        {
            Insert = [.. Enumerable.Range(6000, 5000).Select(id => Row(id, $"name {id}"))],
            Progress = new Inline(_ =>
            {
                if (seen.Count == 0) seen.AddRange(Besides().Where(name => name.EndsWith(".tmp", StringComparison.Ordinal)).Select(name => Entries(Path.Combine(_folder, name))));
            }),
        });
        Assert.Equal([alone], seen);
        Assert.Equal(was, List(_file));
        Assert.Equal(10_000, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_a_file_with_entries_of_the_folder_it_came_from_keeps_them_and_is_written_into()
    {
        if (!OperatingSystem.IsWindows()) return;
        // A file that is moved keeps the entries its first folder gave it. A new file cannot be given those: what a
        // file has from its folder is the folder's to give.
        var first = Directory.CreateDirectory(Path.Combine(_folder, "first"));
        var gives = first.GetAccessControl(AccessControlSections.Access);
        gives.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(WellKnownSidType.BuiltinGuestsSid, null), FileSystemRights.Read,
            InheritanceFlags.ObjectInherit, PropagationFlags.None, AccessControlType.Deny));
        first.SetAccessControl(gives);
        Write(Path.Combine(first.FullName, "people.jzm"));
        File.Move(Path.Combine(first.FullName, "people.jzm"), _file);
        first.Delete();
        var was = List(_file);
        Assert.Matches(@"\(D;ID;[A-Z]+;;;BG\)", was); // guests are refused (D), by the folder it came from (ID)
        var written = JazminFile.WrittenInto.Value = [0];
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(was, List(_file));
        Assert.Equal(1, written[0]);
        Assert.Equal(3, Rows(_file));
        Assert.Empty(Besides());
    }

    [Fact]
    public void Windows_a_file_that_another_program_holds_against_writing_is_not_written_into_and_the_error_says_so()
    {
        if (!OperatingSystem.IsWindows()) return;
        Write(_file);
        var bytes = File.ReadAllBytes(_file);
        Refuse();
        using (new FileStream(_file, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete))
        {
            var error = Assert.Throws<JazminException>(() => JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] }));
            Assert.Contains("another program has it open and doesn't allow it to be written", error.Message);
        }
        Assert.Equal(bytes, File.ReadAllBytes(_file));
        Assert.Empty(Besides());
    }

    [SupportedOSPlatform("windows")]
    private static SecurityIdentifier OwnerOf(string path) =>
        (SecurityIdentifier)new FileInfo(path).GetAccessControl(AccessControlSections.Owner).GetOwner(typeof(SecurityIdentifier))!;

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_a_file_keeps_its_owner_where_this_account_may_give_it()
    {
        if (!OperatingSystem.IsWindows()) return;
        Write(_file);
        // An owner this account may give, other than the one its new files get: itself, where its new files are its
        // administrators group's (an account that runs with all its rights), or that group, where it is in it.
        var me = WindowsIdentity.GetCurrent().User!;
        var other = OwnerOf(_file).Equals(me) ? new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null) : me;
        try
        {
            var given = new FileSecurity();
            given.SetOwner(other);
            new FileInfo(_file).SetAccessControl(given);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or InvalidOperationException)
        {
            return; // this account may give no other owner
        }
        foreach (var (what, _, call, _) in Calls().Where(one => one.What != "RotateKey"))
        {
            Assert.Equal(other, OwnerOf(_file));
            var written = JazminFile.WrittenInto.Value = [0];
            call();
            Assert.Equal(0, written[0]);
            Assert.True(OwnerOf(_file).Equals(other), $"{what}: {OwnerOf(_file)}");
        }
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_where_the_list_cannot_be_given_the_new_version_is_written_into_the_file_which_keeps_its_list()
    {
        if (!OperatingSystem.IsWindows()) return;
        Write(_file);
        Alone(_file);
        var own = List(_file);
        Refuse();
        using var held = Hold(_file);
        JazminFile.Update(_file, new JazminUpdate { Insert = [Row(7, "Gus")] });
        Assert.Equal(own, List(_file));
        Assert.True(SameFile(held, _file)); // it is the file that was there
        Assert.Equal(3, Rows(_file));
        Assert.Empty(Besides());
    }
}
