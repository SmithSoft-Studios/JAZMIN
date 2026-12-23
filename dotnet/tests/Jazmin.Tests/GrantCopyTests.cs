using System.Reflection;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// A grant that is written again keeps everything it had (spec 11.1). In .NET a grant is a class, and writing one again
/// makes a copy of it. These tests hold that the copy carries every member, also a member added to the class later:
/// a copy that listed the members by hand and missed one is how a key lost its limit (1.8.0 to 1.8.9).
/// </summary>
public class GrantCopyTests
{
    /// <summary>Every member of a grant that can be set, the internal ones too. The key is given to the copy.</summary>
    private static readonly PropertyInfo[] Members = typeof(JazminGrant)
        .GetProperties(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
        .Where(p => p.SetMethod is not null).ToArray();

    /// <summary>A value for a member that a new grant does not have. A member of a new type needs a line here.</summary>
    private static object ValueFor(PropertyInfo member) => member.PropertyType switch
    {
        var t when t == typeof(bool) => true,
        var t when t == typeof(string) => "Infection control",
        var t when t == typeof(IReadOnlyList<string>) => new[] { member.Name },
        var t when t == typeof(DateTimeOffset?) => new DateTimeOffset(2099, 1, 1, 0, 0, 0, TimeSpan.Zero),
        var t when t == typeof(TimeSpan?) => TimeSpan.FromHours(2),
        var t when t == typeof(JazminGrantMode) => JazminGrantMode.Online,
        var t when t == typeof(byte[]) => new byte[] { 1, 2, 3 },
        var t when t == typeof(JazminEditLimit) => new JazminEditLimit { Columns = ["ackNote"], Add = false, Delete = false },
        var t => throw new Xunit.Sdk.XunitException($"JazminGrant.{member.Name} is of a type this test has no value for ({t}): give it one in ValueFor"),
    };

    /// <summary>A grant with every member set to something a new grant does not have.</summary>
    private static JazminGrant Filled(JazminAccessKey key)
    {
        var (grant, fresh) = (new JazminGrant(key), new JazminGrant(key));
        foreach (var member in Members)
        {
            var value = ValueFor(member);
            Assert.False(Equals(member.GetValue(fresh), value), $"the value for JazminGrant.{member.Name} is what a new grant has: the test would not see it lost");
            member.SetValue(grant, value);
        }
        return grant;
    }

    /// <summary>The members whose value in the copy is not the one in the grant it was made from.</summary>
    private static string[] Differing(JazminGrant from, JazminGrant copy) =>
        Members.Where(m => !Equals(m.GetValue(from), m.GetValue(copy))).Select(m => m.Name).Order(StringComparer.Ordinal).ToArray();

    [Fact]
    public void TheMembersOfAGrant_AreAllSeenByTheseTests()
    {
        var names = Members.Select(m => m.Name).ToArray();
        // The members that are not public are found too, and the key is not one of them (it has no setter).
        Assert.Contains("Edit", names);
        Assert.Contains("EditLost", names);
        Assert.Contains("EditCarried", names);
        Assert.Contains("Share", names);
        Assert.DoesNotContain("Key", names);
        // Every other property of the class can be set, so none is left out of the list above.
        Assert.Equal(["Key"], typeof(JazminGrant).GetProperties(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic).Where(p => p.SetMethod is null).Select(p => p.Name));
        // A grant keeps nothing outside its properties.
        Assert.DoesNotContain(typeof(JazminGrant).GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic), f => !f.Name.Contains("BackingField", StringComparison.Ordinal));
    }

    [Fact]
    public void ACopyOfAGrant_CarriesEveryMember_ForItsOwnKeyOrAnother()
    {
        var owner = JazminKey.Generate();
        var from = Filled(owner.CreateAccessKey());

        var same = new JazminGrant(from, from.Key);
        Assert.Same(from.Key, same.Key);
        Assert.Empty(Differing(from, same));

        var other = owner.CreateAccessKey();
        var moved = new JazminGrant(from, other);
        Assert.Same(other, moved.Key);
        Assert.Empty(Differing(from, moved));
    }

    [Fact]
    public void AGrantWrittenAgain_DiffersOnlyInWhatWasAskedFor()
    {
        var from = Filled(JazminKey.Generate().CreateAccessKey());

        var columns = from.WithColumns(["*", "mask.result"]);
        Assert.Equal(["AllColumns", "Columns"], Differing(from, columns));
        Assert.Equal((false, "*,mask.result"), (columns.AllColumns, string.Join(",", columns.Columns!)));

        var share = from.WithShare([9, 9]);
        Assert.Equal(["Share"], Differing(from, share));
        Assert.Equal([9, 9], share.Share);

        var edit = from.WithEdit(null, lost: false, carried: false);
        Assert.Equal(["Edit", "EditCarried", "EditLost"], Differing(from, edit));
        Assert.Equal((null, false, false), (edit.Edit, edit.EditLost, edit.EditCarried));

        foreach (var copy in new[] { columns, share, edit }) Assert.Same(from.Key, copy.Key);
    }
}
