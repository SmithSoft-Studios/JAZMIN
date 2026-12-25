using System.Runtime.Versioning;
using System.Security.AccessControl;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// What a new version is given when it takes a file's place (its owner, its group, its permissions and its access
/// list; spec 11) is given to the open file it was written to, and is that of the open file it was made from. A name
/// in a folder leads to whatever is put under it, and the folder may be one that others can write in: so nothing is
/// given, read or written by the name of the file beside, and a file put under a name meanwhile is not touched.
/// Mirrors js/test/replace-through-open-file.test.js.
/// </summary>
public sealed partial class ReplaceKeepsOwnerTests
{
    private const UnixFileMode OwnerOnly = UnixFileMode.UserRead | UnixFileMode.UserWrite;
    private const UnixFileMode GroupToo = OwnerOnly | UnixFileMode.GroupRead;

    /// <summary>Another file in the folder, which no call here is to touch.</summary>
    private string Another()
    {
        var another = Path.Combine(_folder, "another");
        File.WriteAllText(another, "not this one");
        if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(another, OwnerOnly | UnixFileMode.GroupRead | UnixFileMode.OtherRead);
        return another;
    }

    /// <summary>Puts another file in the place of the file, as a program that may write in the folder can.</summary>
    private void PutInItsPlace(string another)
    {
        if (OperatingSystem.IsWindows()) File.Move(_file, Path.Combine(_folder, "aside")); // Windows replaces no file that is open
        File.Move(another, _file, overwrite: true);
    }

    /// <summary>The names in the folder that are files beside: what a call wrote its new version to.</summary>
    private string[] FilesBeside() => [.. Besides().Where(name => name.EndsWith(".tmp", StringComparison.Ordinal))];

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void Another_file_put_under_the_name_of_the_file_beside_is_not_touched_and_does_not_take_the_place()
    {
        if (!Linux) return;
        foreach (var (what, make, call, _) in Calls())
        {
            Clear();
            make();
            if (Root) Assert.NotNull(Run("chown", "1234:2345", _file));
            File.SetUnixFileMode(_file, GroupToo);
            var listed = Run("setfacl", "-m", "u:1234:rw-", _file) is not null;
            var before = File.ReadAllBytes(_file);
            var another = Another();
            var was = Owner(another);
            JazminFile.BeforeReplace.Value = beside =>
            {
                File.Delete(beside);
                File.CreateSymbolicLink(beside, another);
            };
            var error = Assert.Throws<JazminException>(call);
            JazminFile.BeforeReplace.Value = null;
            Assert.True(error.Message.Contains("was replaced by another meanwhile", StringComparison.Ordinal), $"{what}: {error.Message}");
            Assert.True(File.ReadAllText(another) == "not this one", what);
            Assert.True(Owner(another) == was, $"{what}: {Owner(another)}");
            if (listed) Assert.True(ExtendedList(another)?.Contains("user:1234", StringComparison.Ordinal) == false, what);
            Assert.True(before.AsSpan().SequenceEqual(File.ReadAllBytes(_file)), $"{what}: the file is as it was");
            // What is under the name is not this call's file: it is left there.
            var left = Assert.Single(FilesBeside());
            Assert.True(new FileInfo(Path.Combine(_folder, left)).LinkTarget == another, what);
        }
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_the_file_beside_is_held_until_it_has_what_protects_the_file_no_other_program_opens_moves_or_removes_it()
    {
        if (!OperatingSystem.IsWindows()) return;
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            var tried = 0;
            JazminFile.BeforeReplace.Value = beside =>
            {
                tried++;
                Assert.Throws<IOException>(() => File.Delete(beside));
                Assert.Throws<IOException>(() => File.Move(beside, beside + ".moved"));
                Assert.Throws<IOException>(() => new FileStream(beside, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete).Dispose());
            };
            call();
            JazminFile.BeforeReplace.Value = null;
            Assert.True(tried == 1, what);
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void Written_into_the_file_the_bytes_are_those_written_to_the_file_beside_whatever_is_under_its_name()
    {
        if (!Linux) return;
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            var number = Number(_file);
            var another = Another();
            Refuse();
            JazminFile.BeforeReplace.Value = beside =>
            {
                File.Delete(beside);
                File.CreateSymbolicLink(beside, another);
            };
            call();
            JazminFile.BeforeReplace.Value = null;
            JazminFile.CannotGive.Value = false;
            Assert.True(Number(_file) == number, $"{what}: it is the file that was there");
            Assert.True(right(), what);
            Assert.True(File.ReadAllText(another) == "not this one", what);
            var left = Assert.Single(FilesBeside());
            Assert.True(new FileInfo(Path.Combine(_folder, left)).LinkTarget == another, $"{what}: what is under the name is left");
        }
    }

    [Fact]
    public void Written_into_the_file_it_is_the_file_the_new_version_was_made_from_or_nothing_is_written()
    {
        if (!Linux && !OperatingSystem.IsWindows()) return;
        foreach (var (what, make, call, _) in Calls())
        {
            foreach (var link in OperatingSystem.IsWindows() ? [false] : new[] { false, true })
            {
                var where = $"{what}, {(link ? "a link to another file" : "another file")} in its place";
                Clear();
                make();
                var another = Another();
                Refuse();
                JazminFile.BeforeReplace.Value = _ =>
                {
                    if (!link) PutInItsPlace(another);
                    else
                    {
                        File.Delete(_file);
                        File.CreateSymbolicLink(_file, another);
                    }
                };
                var error = Assert.Throws<JazminException>(call);
                JazminFile.BeforeReplace.Value = null;
                JazminFile.CannotGive.Value = false;
                Assert.True(error.Message.Contains("is not the file its new version was made from", StringComparison.Ordinal), $"{where}: {error.Message}");
                Assert.True(File.ReadAllText(_file) == "not this one", where);
                Assert.True(File.ReadAllText(link ? another : _file) == "not this one", where);
                Assert.Empty(FilesBeside());
            }
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void The_permissions_and_the_owner_given_are_those_of_the_file_the_new_version_was_made_from_not_of_one_put_in_its_place_meanwhile()
    {
        if (!Linux) return;
        foreach (var early in new[] { false, true })
        {
            foreach (var (what, make, call, right) in Calls())
            {
                var where = $"{what}, another file in its place {(early ? "before the file beside is made" : "when the new version is whole")}";
                Clear();
                make();
                if (Root) Assert.NotNull(Run("chown", "1234:2345", _file));
                File.SetUnixFileMode(_file, OwnerOnly);
                var was = Owner(_file);
                var another = Another();
                var put = 0;
                Action<string> swap = _ =>
                {
                    put++;
                    PutInItsPlace(another);
                };
                if (early) JazminFile.BeforeBesideMade.Value = () => swap("");
                else JazminFile.BeforeReplace.Value = swap;
                call();
                JazminFile.BeforeBesideMade.Value = null;
                JazminFile.BeforeReplace.Value = null;
                Assert.True(put == 1, where);
                Assert.True(Owner(_file) == was, $"{where}: {Owner(_file)}, and it was {was}");
                Assert.True(right(), where);
                Assert.Empty(Besides());
            }
        }
    }

    [Fact]
    [SupportedOSPlatform("windows")]
    public void Windows_the_list_given_is_that_of_the_file_the_new_version_was_made_from_not_of_one_put_in_its_place_meanwhile()
    {
        if (!OperatingSystem.IsWindows()) return;
        foreach (var early in new[] { false, true })
        {
            foreach (var (what, make, call, right) in Calls())
            {
                var where = $"{what}, another file in its place {(early ? "before the file beside is made" : "when the new version is whole")}";
                Clear();
                make();
                Alone(_file);
                var was = Entries(_file);
                var another = Another();
                Assert.NotEqual(was, Entries(another));
                var put = 0;
                Action<string> swap = _ =>
                {
                    put++;
                    PutInItsPlace(another);
                };
                if (early) JazminFile.BeforeBesideMade.Value = () => swap("");
                else JazminFile.BeforeReplace.Value = swap;
                call();
                JazminFile.BeforeBesideMade.Value = null;
                JazminFile.BeforeReplace.Value = null;
                Assert.True(put == 1, where);
                Assert.True(Entries(_file) == was, $"{where}: {Entries(_file)}, and it was {was}");
                Assert.True(right(), where);
                Assert.Empty(FilesBeside());
            }
        }
    }

    [Fact]
    public void The_file_beside_is_a_new_file_a_name_that_is_taken_already_is_not_written_to()
    {
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            var before = File.ReadAllBytes(_file);
            var taken = $"{_file}.0123456789ab.tmp";
            File.WriteAllText(taken, "kept");
            JazminFile.BesideSuffix.Value = "0123456789ab";
            if (what == "a writer over the file")
            {
                call(); // as where no file can be made beside it: written in its place
                Assert.True(right(), what);
            }
            else
            {
                Assert.ThrowsAny<IOException>(call);
                Assert.True(before.AsSpan().SequenceEqual(File.ReadAllBytes(_file)), $"{what}: the file is as it was");
            }
            JazminFile.BesideSuffix.Value = null;
            Assert.True(File.Exists(taken) && File.ReadAllText(taken) == "kept", $"{what}: the file that had the name is as it was");
        }
    }

    [Fact]
    public void A_call_that_fails_when_its_new_version_is_whole_leaves_the_file_as_it_was_and_nothing_beside_it()
    {
        foreach (var (what, make, call, _) in Calls())
        {
            Clear();
            make();
            var before = File.ReadAllBytes(_file);
            JazminFile.BeforeReplace.Value = _ => throw new IOException("stopped here");
            var error = Assert.Throws<IOException>(call);
            JazminFile.BeforeReplace.Value = null;
            Assert.Equal("stopped here", error.Message);
            Assert.True(before.AsSpan().SequenceEqual(File.ReadAllBytes(_file)), $"{what}: the file is as it was");
            Assert.Empty(Besides());
        }
    }

    [Fact]
    public void What_protects_the_file_is_read_when_its_new_version_is_whole_a_change_made_while_it_was_written_is_kept()
    {
        if (!Linux && !OperatingSystem.IsWindows()) return;
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            if (OperatingSystem.IsWindows()) Alone(_file);
            else File.SetUnixFileMode(_file, OwnerOnly);
            var now = "";
            JazminFile.BeforeReplace.Value = _ =>
            {
                if (OperatingSystem.IsWindows())
                {
                    OneMore(_file);
                    now = Entries(_file);
                }
                else
                {
                    File.SetUnixFileMode(_file, GroupToo);
                    now = Owner(_file);
                }
            };
            call();
            JazminFile.BeforeReplace.Value = null;
            var after = OperatingSystem.IsWindows() ? Entries(_file) : Owner(_file);
            Assert.True(now != "" && after == now, $"{what}: {after}, and it was {now}");
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    [Fact]
    public void Where_the_file_cannot_be_held_open_what_is_given_is_what_it_had_when_the_file_beside_was_made()
    {
        if (!Linux && !OperatingSystem.IsWindows()) return;
        string Now() => OperatingSystem.IsWindows() ? Entries(_file) : Owner(_file);
        foreach (var early in new[] { false, true })
        {
            foreach (var (what, make, call, right) in Calls())
            {
                var where = $"{what}, another file in its place {(early ? "before the file beside is made" : "when the new version is whole")}";
                Clear();
                make();
                if (OperatingSystem.IsWindows()) Alone(_file);
                else File.SetUnixFileMode(_file, OwnerOnly);
                var was = Now();
                var another = Another();
                Assert.NotEqual(was, OperatingSystem.IsWindows() ? Entries(another) : Owner(another));
                JazminFile.NoOpenAgain.Value = true;
                // A file of other permissions is in its place by then: it is not the one that is asked.
                if (early) JazminFile.BeforeBesideMade.Value = () => PutInItsPlace(another);
                else JazminFile.BeforeReplace.Value = _ => PutInItsPlace(another);
                call();
                JazminFile.BeforeBesideMade.Value = null;
                JazminFile.BeforeReplace.Value = null;
                JazminFile.NoOpenAgain.Value = false;
                Assert.True(Now() == was, $"{where}: {Now()}, and it was {was}");
                Assert.True(right(), where);
                Assert.Empty(FilesBeside());
            }
        }
    }

    [Fact]
    public void Where_the_system_does_not_tell_which_file_is_open_nothing_is_written_into_a_file()
    {
        if (!Linux && !OperatingSystem.IsWindows()) return;
        foreach (var held in new[] { true, false })
        {
            foreach (var (what, make, call, right) in Calls())
            {
                Clear();
                make();
                var before = File.ReadAllBytes(_file);
                JazminFile.CannotTell.Value = true;
                JazminFile.NoOpenAgain.Value = !held;
                Refuse();
                var error = Assert.Throws<JazminException>(call);
                Assert.True(error.Message.Contains("does not tell which file is at the path now", StringComparison.Ordinal), $"{what}: {error.Message}");
                Assert.True(before.AsSpan().SequenceEqual(File.ReadAllBytes(_file)), $"{what}: the file is as it was");
                Assert.Empty(Besides());

                // And where the new file can be given what protects the file, it takes the place as ever. On Linux
                // that is the permissions only then, since the owner is told by the same call.
                JazminFile.CannotGive.Value = false;
                if (OperatingSystem.IsLinux()) File.SetUnixFileMode(_file, GroupToo);
                var into = JazminFile.WrittenInto.Value = new int[1];
                call();
                JazminFile.CannotTell.Value = false;
                JazminFile.NoOpenAgain.Value = false;
                Assert.True(into[0] == 0, what);
                if (Linux) Assert.True(Owner(_file).EndsWith(":640", StringComparison.Ordinal), $"{what}: {Owner(_file)}");
                Assert.True(right(), what);
                Assert.Empty(Besides());
            }
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void A_link_under_the_name_of_the_file_beside_does_not_take_the_place_though_it_leads_to_the_file_beside()
    {
        if (!Linux) return;
        foreach (var (what, make, call, _) in Calls())
        {
            Clear();
            make();
            var before = File.ReadAllBytes(_file);
            var kept = Path.Combine(_folder, "kept");
            var linked = false;
            JazminFile.BeforeReplace.Value = beside =>
            {
                linked = Run("ln", beside, kept) is not null; // a second name of the file beside
                File.Delete(beside);
                File.CreateSymbolicLink(beside, kept);
            };
            var error = Assert.Throws<JazminException>(call);
            JazminFile.BeforeReplace.Value = null;
            Assert.True(linked, what);
            Assert.True(error.Message.Contains("was replaced by another meanwhile", StringComparison.Ordinal), $"{what}: {error.Message}");
            Assert.True(new FileInfo(_file).LinkTarget is null, $"{what}: the file is no link");
            Assert.True(before.AsSpan().SequenceEqual(File.ReadAllBytes(_file)), $"{what}: the file is as it was");
        }
    }

    [Fact]
    public void Where_what_protects_the_file_cannot_be_learnt_the_new_version_is_written_into_the_file()
    {
        if (!Linux && !OperatingSystem.IsWindows()) return;
        foreach (var (what, make, call, right) in Calls())
        {
            Clear();
            make();
            if (OperatingSystem.IsWindows()) Alone(_file);
            else File.SetUnixFileMode(_file, GroupToo);
            var was = OperatingSystem.IsWindows() ? Entries(_file) : $"{Owner(_file)} {Number(_file)}";
            JazminFile.CannotLearn.Value = true;
            var into = JazminFile.WrittenInto.Value = new int[1];
            call();
            JazminFile.CannotLearn.Value = false;
            Assert.True(into[0] == 1, $"{what}: written into the file {into[0]} time(s)");
            var now = OperatingSystem.IsWindows() ? Entries(_file) : $"{Owner(_file)} {Number(_file)}";
            Assert.True(now == was, $"{what}: {now}, and it was {was}");
            Assert.True(right(), what);
            Assert.Empty(Besides());
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void Written_into_the_file_the_file_is_opened_again_through_the_open_file_and_by_its_name_only_where_that_cannot_be()
    {
        if (!Linux) return;
        foreach (var held in new[] { true, false })
        {
            foreach (var (what, make, call, right) in Calls())
            {
                Clear();
                make();
                var number = Number(_file);
                Refuse();
                JazminFile.NoOpenAgain.Value = !held;
                var byName = JazminFile.OpenedByName.Value = new int[1];
                var into = JazminFile.WrittenInto.Value = new int[1];
                call();
                JazminFile.CannotGive.Value = false;
                JazminFile.NoOpenAgain.Value = false;
                Assert.True(into[0] == 1, what);
                Assert.True(byName[0] == (held ? 0 : 1), $"{what}: opened by its name {byName[0]} time(s), held open: {held}");
                Assert.True(Number(_file) == number, $"{what}: it is the file that was there");
                Assert.True(right(), what);
                Assert.Empty(Besides());
            }
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void A_file_that_is_reached_through_a_link_of_the_callers_own_is_written_into_and_the_link_stays()
    {
        if (!Linux) return;
        foreach (var held in new[] { true, false })
        {
            Clear();
            Write(_file);
            var number = Number(_file);
            var link = Path.Combine(_folder, "link");
            File.CreateSymbolicLink(link, _file);
            Refuse();
            JazminFile.NoOpenAgain.Value = !held;
            var into = JazminFile.WrittenInto.Value = new int[1];
            JazminFile.Update(link, new JazminUpdate { Insert = [Row(7, "Gus")] });
            JazminFile.CannotGive.Value = false;
            JazminFile.NoOpenAgain.Value = false;
            Assert.True(into[0] == 1, $"held open: {held}");
            Assert.True(new FileInfo(link).LinkTarget == _file, $"held open: {held}: the link is a link still");
            Assert.True(Number(_file) == number && Rows(_file) == 3, $"held open: {held}: the file it names has the new version");
            Assert.Equal(["link"], Besides());
        }
    }

    [Fact]
    [UnsupportedOSPlatform("windows")]
    public void Where_the_file_cannot_be_held_open_one_written_into_is_still_the_file_the_new_version_was_made_from_or_nothing_is_written()
    {
        if (!Linux) return;
        foreach (var (what, make, call, _) in Calls())
        {
            Clear();
            make();
            var another = Another();
            Refuse();
            JazminFile.NoOpenAgain.Value = true;
            JazminFile.BeforeReplace.Value = _ => PutInItsPlace(another);
            var error = Assert.Throws<JazminException>(call);
            JazminFile.BeforeReplace.Value = null;
            JazminFile.CannotGive.Value = false;
            JazminFile.NoOpenAgain.Value = false;
            Assert.True(error.Message.Contains("is not the file its new version was made from", StringComparison.Ordinal), $"{what}: {error.Message}");
            Assert.True(File.ReadAllText(_file) == "not this one", what);
            Assert.Empty(FilesBeside());
        }
    }
}
