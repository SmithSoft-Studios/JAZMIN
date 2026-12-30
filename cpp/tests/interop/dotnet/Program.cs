// Interop: the .NET library reads a file the C++ binding wrote, and checks its rows. Run as
//   dotnet run --project cpp/tests/interop/dotnet -c Release -- <path.jzm>
// The .NET library is native C# (it does not use the C core), so this is a second, independent reader of the bytes
// the C++ binding writes. Exits non-zero if the file does not read as the three rows the C++ quickstart writes.

using Jazmin;

if (args.Length < 1)
{
    Console.Error.WriteLine("usage: dotnet run -- <path.jzm>");
    return 2;
}

using var reader = JazminReader.Open(args[0]);
var rows = reader.Rows().ToList();
var za = reader.Find("""{"country": "ZA"}""").Count();
var names = string.Join(",", reader.Columns.Select(c => c.Name));

bool ok = rows.Count == 3
    && za == 2
    && Convert.ToInt64(rows[0]["id"]) == 1
    && (string)rows[0]["name"]! == "Ann"
    && (string)rows[0]["country"]! == "ZA"
    && names == "id,name,country";

if (!ok)
{
    Console.Error.WriteLine($".NET interop: unexpected content (names={names}, rows={rows.Count}, za={za})");
    return 1;
}

Console.WriteLine($".NET read a C++-written file: {rows.Count} rows, {za} in ZA ({names})");
return 0;
