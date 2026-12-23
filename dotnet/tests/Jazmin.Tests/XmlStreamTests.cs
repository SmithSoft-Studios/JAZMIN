using System.Text;
using System.Text.Json.Nodes;
using System.Xml;
using Jazmin.Formats;
using Jazmin.Serialization;
using Xunit;

namespace Jazmin.Tests;

/// <summary>
/// Streaming XML import (TASKS C-2): <see cref="XmlFormat.Parse"/> now reads its rows with <see cref="XmlFormat.ReadRows"/>,
/// which <see cref="JazminConvert.FromXmlFile"/> uses on a file; both must give what the parser before streaming gave.
/// </summary>
public sealed class XmlStreamTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("jazmin-xml-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    /// <summary>
    /// The reference: the document read whole, then walked. It is not the reader the library uses, so it says nothing of
    /// the order in which that one comes on two faults; of text that is not well-formed it says only that.
    /// </summary>
    private static TabularData ReferenceParse(string xml)
    {
        var document = new XmlDocument { PreserveWhitespace = true };
        using (var reader = XmlReader.Create(new StringReader(xml), new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit }))
            document.Load(reader);
        var names = new List<string>();
        var records = new List<Dictionary<string, string>>();
        static bool Passed(XmlNode node) => node.NodeType is XmlNodeType.Comment or XmlNodeType.ProcessingInstruction or XmlNodeType.Whitespace or XmlNodeType.SignificantWhitespace;
        foreach (XmlNode row in document.DocumentElement!.ChildNodes)
        {
            if (Passed(row)) continue;
            if (row.NodeType != XmlNodeType.Element) throw new JazminValidationException("Unexpected text in XML");
            var record = new Dictionary<string, string>();
            foreach (XmlNode field in row.ChildNodes)
            {
                if (Passed(field)) continue;
                if (field.NodeType != XmlNodeType.Element) throw new JazminValidationException("Unexpected text in XML");
                var name = field.LocalName == "field" && field.Attributes!["name"] is { } attribute ? attribute.Value : field.LocalName;
                var text = new StringBuilder();
                foreach (XmlNode part in field.ChildNodes)
                {
                    if (part.NodeType == XmlNodeType.Element) throw new JazminValidationException("XML is nested deeper than root > row > field");
                    if (part.NodeType is not (XmlNodeType.Comment or XmlNodeType.ProcessingInstruction)) text.Append(part.Value);
                }
                if (!names.Contains(name)) names.Add(name);
                if (!record.TryAdd(name, text.ToString())) throw new JazminValidationException($"XML row {records.Count + 1} has more than one element for column '{name}'");
            }
            records.Add(record);
        }
        var rows = records.Select(r => names.Select(name => r.TryGetValue(name, out var v) ? v : null).ToArray()).ToList();
        return TextValues.FromText(names, rows, true, xml: true);
    }

    private static string Outcome(Func<TabularData> parse)
    {
        try
        {
            var data = parse();
            return string.Join(";", data.Columns.Select(c => $"{c.Name}:{c.Type}:{c.Nullable}")) + "#"
                + string.Join("|", data.Rows.Select(r => string.Join(",", r.Select(v => v?.ToString() ?? "<null>"))));
        }
        catch (XmlException)
        {
            return "not well-formed";
        }
        catch (JazminValidationException e) when (e.InnerException is XmlException)
        {
            return "not well-formed";
        }
        catch (Exception e)
        {
            return $"{e.GetType().Name}: {e.Message}";
        }
    }

    [Fact]
    public void Parse_GivesWhatAWalkOverTheWholeDocumentGives()
    {
        var random = new Random(11);
        var (read, refused, notWellFormed) = (0, 0, 0);
        string[] values = ["text", "42", "2.5", "true", "&amp;", "&#233;", "é", "<![CDATA[x<y]]>", " ", ""];
        string[] extras = ["<!-- c -->", "<?pi x?>", "<a><b>1</b></a>", "stray", "</row>", "<row>"];
        for (var n = 0; n < 2000; n++)
        {
            var xml = new StringBuilder(random.Next(3) == 0 ? "<?xml version=\"1.0\"?>\n" : "").Append("<jazmin>");
            for (var r = random.Next(4); r > 0; r--)
            {
                xml.Append("<row>");
                var left = new List<string> { "a", "b", "c" };
                for (var f = random.Next(4); f > 0; f--)
                {
                    // A row names a column once, most of the time: one that names it twice is refused.
                    var name = random.Next(20) == 0 ? "abc"[random.Next(3)].ToString() : left[random.Next(left.Count)];
                    left.Remove(name);
                    xml.Append(random.Next(7) == 0 ? $"<{name}/>" : $"<{name}>{values[random.Next(values.Length)]}</{name}>");
                    if (random.Next(10) == 0) xml.Append("<field name=\"two words\">x</field>");
                }
                if (random.Next(8) == 0) xml.Append(extras[random.Next(extras.Length)]);
                xml.Append("</row>");
            }
            if (random.Next(10) != 0) xml.Append("</jazmin>");
            var text = xml.ToString();
            var expected = Outcome(() => ReferenceParse(text));
            var found = Outcome(() => XmlFormat.Parse(text));
            // Text that is not well-formed may have another fault before the place where it is not: the library, which
            // reads as it goes, then says that one. It is refused either way.
            if (expected == "not well-formed") Assert.True(found == expected || found.StartsWith("JazminValidationException: ", StringComparison.Ordinal), $"{text}\n{found}");
            else Assert.True(expected == found, $"{text}\n  found    {found}\n  expected {expected}");
            if (expected == "not well-formed") notWellFormed++;
            else if (expected.StartsWith("JazminValidationException", StringComparison.Ordinal)) refused++;
            else read++;
        }
        Assert.True(read > 600 && refused > 100 && notWellFormed > 100, $"{read} read, {refused} refused, {notWellFormed} not well-formed");
    }

    private static string Text(JazminRow row) => string.Join("|", row.Values.Select(v => v switch
    {
        byte[] b => Convert.ToBase64String(b),
        JsonNode node => node.ToJsonString(),
        DateTime d => d.ToString("O"),
        _ => v?.ToString(),
    }));

    [Fact]
    public void FromXmlFile_GivesWhatFromXmlGives()
    {
        var path = Path.Combine(_dir, "source.jzm");
        using (var writer = JazminWriter.Create(path, [new("id", JazminType.Int), new("amount", JazminType.Float) { Nullable = true },
                   new("active", JazminType.Bool), new("label", JazminType.String) { Nullable = true }, new("two words", JazminType.String)]))
        {
            for (var i = 0; i < 2500; i++)
                writer.WriteValues([(long)i, i % 7 == 0 ? null : i * 1.25, i % 2 == 0, i % 5 == 0 ? null : $"L & {i % 9} <x>", $"w{i}"]);
        }
        var text = JazminConvert.ToXml(File.ReadAllBytes(path));
        var xml = Path.Combine(_dir, "rows.xml");
        File.WriteAllText(xml, text);
        var output = Path.Combine(_dir, "rows.jzm");
        JazminConvert.FromXmlFile(xml, output);
        using var expected = JazminReader.Open(JazminConvert.FromXml(text));
        using var actual = JazminReader.Open(output);
        Assert.Equal(expected.Columns.Select(c => (c.Name, c.Type, c.Nullable)), actual.Columns.Select(c => (c.Name, c.Type, c.Nullable)));
        Assert.Equal(expected.Rows().Select(Text), actual.Rows().Select(Text));

        // A column that first appears after some rows is nullable, as FromXml infers it.
        var late = Path.Combine(_dir, "late.xml");
        File.WriteAllText(late, "<jazmin><row><a>1</a></row><row><a>2</a><b>x</b></row></jazmin>");
        var lateOutput = Path.Combine(_dir, "late.jzm");
        JazminConvert.FromXmlFile(late, lateOutput);
        using var lateExpected = JazminReader.Open(JazminConvert.FromXml(File.ReadAllText(late)));
        using var lateActual = JazminReader.Open(lateOutput);
        Assert.Equal(lateExpected.Columns.Select(c => (c.Name, c.Type, c.Nullable)), lateActual.Columns.Select(c => (c.Name, c.Type, c.Nullable)));
    }

    [Fact]
    public void FromXmlFile_WithColumns_ReadsEachValueAsItsType_SoAnXmlExportImportsBackExactly()
    {
        JazminColumn[] columns =
        [
            new("id", JazminType.Int), new("at", JazminType.DateTime), new("price", JazminType.Decimal), new("ok", JazminType.Bool),
            new("data", JazminType.Binary), new("meta", JazminType.Json), new("ratio", JazminType.Float),
        ];
        var path = Path.Combine(_dir, "typed.jzm");
        using (var writer = JazminWriter.Create(path, columns.Select(c => new JazminColumn(c.Name, c.Type) { Nullable = true }).ToList()))
        {
            for (var i = 0; i < 300; i++)
                writer.WriteValues([(long)i, i % 4 == 0 ? null : new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddMinutes(i), $"{i}.05", i % 3 == 0,
                    new byte[] { (byte)i, 7 }, JsonNode.Parse($"{{\"i\":{i},\"tags\":[\"a\",\"<b>\"]}}"), i / 8.0]);
        }
        var bytes = File.ReadAllBytes(path);
        var xml = Path.Combine(_dir, "export.xml");
        File.WriteAllText(xml, JazminConvert.ToXml(bytes));
        using var source = JazminReader.Open(bytes);
        var back = Path.Combine(_dir, "back.jzm");
        JazminConvert.FromXmlFile(xml, back, columns: source.Columns);
        using var imported = JazminReader.Open(back);
        Assert.Equal(source.Rows().Select(Text), imported.Rows().Select(Text));
    }

    [Fact]
    public void FromXmlFile_ReportsWhatIsWrong_AndLeavesNoOutput()
    {
        var xml = Path.Combine(_dir, "bad.xml");
        var output = Path.Combine(_dir, "bad.jzm");
        File.WriteAllText(xml, "<jazmin><row><c>1</c></row></jazmin>");
        Assert.Contains("XML element 'c' is not one of the columns given", Assert.Throws<JazminValidationException>(() =>
            JazminConvert.FromXmlFile(xml, output, columns: [new JazminColumn("a", JazminType.Int)])).Message);
        Assert.False(File.Exists(output));
        // Text that is not well-formed XML is refused by the library, in the parser's words (which is kept inside it).
        File.WriteAllText(xml, "<jazmin><row><a>1</a></row><row><a>");
        var notWellFormed = Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(xml, output));
        Assert.StartsWith("XML is not well-formed: ", notWellFormed.Message);
        Assert.IsAssignableFrom<XmlException>(notWellFormed.InnerException);
        Assert.False(File.Exists(output));
        Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXml("<jazmin><row><a>")).Message);
    }

    // ---- one value for a column in a row, and a value of its column's type (TASKS H-80, spec 10.3) ----

    private string XmlFile(string text)
    {
        var path = Path.Combine(_dir, "in.xml");
        File.WriteAllText(path, text, new UTF8Encoding(false));
        return path;
    }

    private void Refused(string message, string xml, IReadOnlyList<JazminColumn>? columns = null, bool asTextToo = true)
    {
        var output = Path.Combine(_dir, "refused.jzm");
        Assert.Equal(message, Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(XmlFile(xml), output, columns: columns)).Message);
        Assert.False(File.Exists(output), "no file is left of text that was refused");
        if (columns is null && asTextToo) Assert.Equal(message, Assert.Throws<JazminValidationException>(() => JazminConvert.FromXml(xml)).Message);
    }

    [Fact]
    public void ARowWithTwoElementsForOneColumn_IsRefusedWithItsRow_OnEveryWayIn()
    {
        const string twice = "<jazmin><row><id>1</id><name>x</name></row><row><id>2</id><name>y</name><id>3</id></row></jazmin>";
        const string wrong = "XML row 2 has more than one element for column 'id'";
        Refused(wrong, twice);
        Refused(wrong, twice, [new JazminColumn("id", JazminType.Int), new JazminColumn("name", JazminType.String)]);
        Assert.Equal(wrong, Assert.Throws<JazminValidationException>(() => JazminConvert.FromXml(twice, inferTypes: false)).Message);
        // An element of the name and a field with it are one column; so are two fields, and two empty elements.
        Refused("XML row 1 has more than one element for column 'a b'", "<jazmin><row><field name=\"a b\">1</field><field name='a b'>2</field></row></jazmin>");
        Refused("XML row 1 has more than one element for column 'id'", "<jazmin><row><id>1</id><field name=\"id\">2</field></row></jazmin>");
        Refused("XML row 1 has more than one element for column 'id'", "<jazmin><row><id/><id/></row></jazmin>");
        // The same name in two rows is what a table is.
        Assert.Equal(2, XmlFormat.Parse("<jazmin><row><id>1</id></row><row><id>2</id></row></jazmin>").Rows.Count);
    }

    [Fact]
    public void AnXmlValueThatIsNotOfItsColumnsType_IsRefusedWithItsRowAndColumn_OnEveryWayIn()
    {
        List<JazminColumn> Columns(JazminType type) => [new JazminColumn("v", type), new JazminColumn("a", JazminType.Int)];
        // An empty element is the text of no characters: no number, no date, no JSON. It ended in a FormatException.
        foreach (var (type, wanted) in new[]
        {
            (JazminType.Int, "a whole number that an int holds"), (JazminType.Float, "a number"), (JazminType.Bool, "true or false"),
            (JazminType.Decimal, "a decimal, such as -12.50"), (JazminType.DateTime, "a date and time, such as 2026-03-14T22:00:00.000Z"), (JazminType.Json, "JSON text"),
        })
        {
            foreach (var empty in new[] { "<v/>", "<v></v>", "<v><![CDATA[]]></v>", "<v><!-- nothing --></v>" })
                Refused($"XML row 2, column 'v': not {wanted}", $"<jazmin><row><a>1</a></row><row><a>2</a>{empty}</row></jazmin>", Columns(type));
        }
        // In a string column it is the empty text, and in a binary column no bytes; an element left out is a null.
        var output = Path.Combine(_dir, "kept.jzm");
        JazminConvert.FromXmlFile(XmlFile("<jazmin><row><s/><b/></row><row/></jazmin>"), output,
            columns: [new JazminColumn("s", JazminType.String), new JazminColumn("b", JazminType.Binary)]);
        using (var kept = JazminReader.Open(File.ReadAllBytes(output)))
        {
            var rows = kept.Rows().ToList();
            Assert.Equal("", rows[0]["s"]);
            Assert.Empty((byte[])rows[0]["b"]!);
            Assert.Null(rows[1]["s"]);
            Assert.Null(rows[1]["b"]);
        }
        // Text that is of another type, by the rule CSV has: never another value ("1,5" was 15).
        foreach (var (type, text, wanted) in new[]
        {
            (JazminType.Int, "1.5", "a whole number that an int holds"), (JazminType.Int, " 5 ", "a whole number that an int holds"),
            (JazminType.Int, "+5", "a whole number that an int holds"), (JazminType.Float, "1,5", "a number"), (JazminType.Float, "abc", "a number"),
            (JazminType.Bool, "yes", "true or false"), (JazminType.Decimal, "1e3", "a decimal, such as -12.50"),
            (JazminType.DateTime, "2026-02-30", "a date and time, such as 2026-03-14T22:00:00.000Z"),
            (JazminType.DateTime, "2026-03-14T22:00:00", "a date and time, such as 2026-03-14T22:00:00.000Z"),
            (JazminType.Binary, "!!", "bytes as Base64 text"), (JazminType.Binary, "AQ ID", "bytes as Base64 text"), (JazminType.Json, "{", "JSON text"),
        })
        {
            Refused($"XML row 2, column 'v': not {wanted}", $"<jazmin><row><a>1</a></row><row><v>{text}</v></row></jazmin>", Columns(type));
        }
        // With the columns worked out, every value is of its column's type but a whole number that 64 bits do not hold.
        Refused("XML row 3, column 'n': not a whole number that an int holds", "<jazmin><row><n>1</n></row><row><n>2</n></row><row><n>99999999999999999999</n></row></jazmin>");
        // A list or an object column is not read from XML: said by its name, at its first value.
        Refused("XML column 'v': a list or an object column is not read from XML", "<jazmin><row><v>[1,2]</v></row></jazmin>",
            [new JazminColumn("v", JazminType.List) { Item = new JazminColumn("item", JazminType.Int) }]);
    }

    [Fact]
    public void TextOutsideAValue_IsRefused_AndNoRowAfterItIsLeftOut()
    {
        // Each of these was read as the rows before the text, and the rows after it were left out without a word.
        foreach (var xml in new[]
        {
            "<jazmin><row><a>1</a></row>x<row><a>2</a></row></jazmin>", "<jazmin><row><a>1</a></row><![CDATA[x]]><row><a>2</a></row></jazmin>",
            "<jazmin><row><a>1</a></row><![CDATA[ ]]><row><a>2</a></row></jazmin>", "<jazmin>x<row><a>1</a></row></jazmin>",
            "<jazmin><row><a>1</a></row>x</jazmin>", "<jazmin><row><a>1</a>x<b>2</b></row></jazmin>", "<jazmin><row><a>1</a>x</row></jazmin>",
            "<jazmin><row><a>1</a>\u00a0</row></jazmin>",
        })
        {
            Refused("Unexpected text in XML", xml);
        }
        Refused("XML is nested deeper than root > row > field", "<jazmin><row><a>x<b>y</b></a></row></jazmin>");
        Refused("XML is nested deeper than root > row > field", "<jazmin><row><a><b/></a></row></jazmin>");
        // What follows the root is read too: more text, or another root, is not well-formed XML.
        foreach (var xml in new[]
        {
            "<jazmin><row><a>1</a></row></jazmin>x", "<jazmin><row><a>1</a></row></jazmin><jazmin><row><a>2</a></row></jazmin>",
            "<jazmin><row><a>1</a></row></jazmin></jazmin>", "<jazmin/><jazmin/>", "<jazmin><row><a>1</a></row></jazmin>\n x",
            "<jazmin><row><a>1</a></row></jazmin>\n<jazmin><row><a>2</a></row></jazmin>", "<jazmin/>\n<jazmin><row><a>2</a></row></jazmin>",
            "<jazmin/>\n<!-- c -->\n x",
        })
        {
            Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXml(xml)).Message);
            Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(XmlFile(xml), Path.Combine(_dir, "no.jzm"))).Message);
            Assert.False(File.Exists(Path.Combine(_dir, "no.jzm")));
        }
        // Comments and white space there are passed over, and a byte order mark before everything, in text as in a file.
        using var read = JazminReader.Open(JazminConvert.FromXml("\uFEFF<!-- c --><jazmin><row><a>1</a></row><!-- c -->\n<row><a>2</a></row></jazmin>\n<!-- c -->\n"));
        Assert.Equal(2, read.RowCount);
    }

    // ---- a name that is not read (TASKS H-87, spec 10.3) ----

    private static string NameNotRead(string name) =>
        $"XML name '{name}' is not read: a name has the letters A-Z and a-z, digits, '_', '.' and '-', and no prefix (a column of another name is <field name=\"...\">)";

    [Fact]
    public void ANameWithAPrefixOrOutsideAscii_IsNotRead_OfAnElementAnAttributeAndAProcessingInstruction()
    {
        static string One(string fields, string attributes = "") => $"<jazmin{attributes}><row>{fields}</row></jazmin>";
        const string p = " xmlns:p=\"urn:x\"";
        const string row = "<jazmin><row><a>1</a></row></jazmin>";
        IReadOnlyList<JazminColumn> columns = [new("a", JazminType.Int)];
        // Up to 1.8.10 each of these was read: an element with a prefix as the column of its local name (which the
        // JavaScript library read as the column of the whole name), and a name outside ASCII as it stands (which the
        // JavaScript library refused).
        foreach (var (name, xml) in new[]
        {
            ("p:a", One("<p:a>1</p:a>", p)), ("p:a", One("<p:a/>", p)), ("p:a", One("<a>1</a><p:a>2</p:a>", p)), ("p:a", One("<p:a xmlns:p=\"urn:x\">1</p:a>")),
            ("p:row", $"<jazmin{p}><p:row><a>1</a></p:row></jazmin>"), ("p:row", $"<jazmin{p}><row><a>1</a></row><p:row/></jazmin>"), ("p:jazmin", "<p:jazmin xmlns:p=\"urn:x\"><row><a>1</a></row></p:jazmin>"),
            ("p:jazmin", "<p:jazmin xmlns:p=\"urn:x\"/>"), ("p:field", One("<p:field name=\"x\">1</p:field>", p)), ("xml:a", One("<xml:a>1</xml:a>")),
            // Two prefixes and one local name were one column twice, and so an error of another kind; a prefix and none were two elements of one column.
            ("p:a", One("<p:a>1</p:a><q:a>2</q:a>", p + " xmlns:q=\"urn:y\"")),
            ("na\u00efve", One("<na\u00efve>1</na\u00efve>")), ("\u65e5\u672c", One("<a>1</a><\u65e5\u672c/>")), ("a\u00b7b", One("<a\u00b7b>1</a\u00b7b>")), ("a\u0301", One("<a\u0301>1</a\u0301>")),
            ("r\u00e5d", "<jazmin><r\u00e5d><a>1</a></r\u00e5d></jazmin>"), ("r\u00e5d", "<jazmin><row><a>1</a></row><r\u00e5d><a>2</a></r\u00e5d></jazmin>"), ("d\u00e4ta", "<d\u00e4ta><row><a>1</a></row></d\u00e4ta>"),
            ("d\u00e4ta", "<d\u00e4ta/>"),
            // Attributes: with a prefix that is not XML's own, or outside ASCII; on a value, a row and the root.
            ("xsi:nil", One("<a xsi:nil=\"true\"/>", " xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"")), ("p:x", One("<a p:x=\"1\">1</a>", p)), ("p:name", One("<field p:name=\"x\">1</field>", p)),
            ("p:name", One("<field name=\"y\" p:name=\"x\">1</field>", p)), ("p:n", $"<jazmin{p}><row p:n=\"1\"><a>1</a></row></jazmin>"), ("p:n", $"<jazmin{p} p:n=\"1\"><row><a>1</a></row></jazmin>"),
            ("p:n", $"<jazmin{p} p:n=\"1\"/>"), ("p:n", $"<jazmin{p}><row p:n=\"1\"/></jazmin>"),
            ("\u00e9", One("<a \u00e9=\"1\">1</a>")), ("c\u00e9", One("<a b=\"1\" c\u00e9=\"2\">1</a>")), ("\u00e9", "<jazmin \u00e9=\"1\"><row><a>1</a></row></jazmin>"), ("\u00e9", "<jazmin><row \u00e9=\"1\"><a>1</a></row></jazmin>"),
            ("xmlns:\u00e9", One("<a>1</a>", " xmlns:\u00e9=\"urn:x\"")), ("xml:\u00e9", One("<a xml:\u00e9=\"1\">1</a>")), ("XML:lang", One("<a XML:lang=\"en\">1</a>", " xmlns:XML=\"urn:x\"")),
            // Processing instructions: wherever one may stand.
            ("na\u00efve", $"<?na\u00efve x?>{row}"), ("na\u00efve", $"<?xml version=\"1.0\"?><?na\u00efve?>{row}"), ("na\u00efve", $"{row}<?na\u00efve x?>"), ("na\u00efve", $"{row}\n<!-- c -->\n<?na\u00efve x?>\n"),
            ("na\u00efve", "<jazmin/><?na\u00efve?>"), ("na\u00efve", One("<a>1<?na\u00efve x?>2</a>")), ("na\u00efve", One("<a><?na\u00efve?></a>")), ("na\u00efve", One("<a>1</a><?na\u00efve?>")),
            ("na\u00efve", One("<?na\u00efve?><a>1</a>")), ("na\u00efve", "<jazmin><?na\u00efve?><row><a>1</a></row></jazmin>"), ("na\u00efve", "<jazmin><row><a>1</a></row><?na\u00efve?></jazmin>"),
            ("na\u00efve", "<jazmin><?na\u00efve?></jazmin>"), ("na\u00efve", "<jazmin><row><?na\u00efve?></row></jazmin>"),
        })
        {
            Refused(NameNotRead(name), xml);
            Refused(NameNotRead(name), xml, columns);
        }
        // A field of the name does not make an element of the name one that is read, in a later row.
        Refused(NameNotRead("na\u00efve"), "<jazmin><row><field name=\"na\u00efve\">1</field></row><row><na\u00efve>2</na\u00efve></row></jazmin>");
        Refused(NameNotRead("na\u00efve"), "<jazmin><row><field name=\"na\u00efve\">1</field></row><row><field name=\"na\u00efve\">2</field></row><row><a>3</a><na\u00efve/></row></jazmin>");
        Refused(NameNotRead("p:a"), $"<jazmin{p}><row><field name=\"p:a\">1</field></row><row><p:a>2</p:a></row></jazmin>");
        // What the parser refuses itself stays refused, in its words: a prefix that is not declared, a name XML has not.
        foreach (var xml in new[]
        {
            One("<p:a>1</p:a>"), One("<a p:x=\"1\">1</a>"), One("<a:b:c>1</a:b:c>"), One("<a>1</a><?a:b x?>"), One("<a\u00d7b>1</a\u00d7b>"), One("<a xml:space=\"bogus\">1</a>"),
            One("<a>1</a>", " xmlns:p=\"\""), One("<a>1</a>", " xmlns:xmlns=\"urn:x\""), One("<a>1</a>", " xmlns:xml=\"urn:x\""), One("<a>1</a>", " xmlns:p=\"http://www.w3.org/XML/1998/namespace\""),
        })
        {
            Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXml(xml)).Message);
            Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(XmlFile(xml), Path.Combine(_dir, "no.jzm"))).Message);
            Assert.False(File.Exists(Path.Combine(_dir, "no.jzm")));
        }
        // What is read: plain names; a column of another name as a field; the default namespace and namespace
        // declarations, which name no element here; the attributes of XML's own; a name that begins with xml.
        foreach (var (xml, expected) in new[]
        {
            ("<_r.o-o_t><Row-1 n=\"1\"><a.b-c_d9 _k.l-m9=\"1\">1</a.b-c_d9><_>2</_><A>3</A></Row-1></_r.o-o_t>", "a.b-c_d9=1,_=2,A=3"),
            (One("<field name=\"p:a\">1</field><field name=\"na\u00efve\">2</field><field name=\"\u65e5\u672c\">3</field>"), "p:a=1,na\u00efve=2,\u65e5\u672c=3"),
            ("<jazmin xmlns=\"urn:w\"><row xmlns=\"urn:x\"><a xmlns=\"urn:y\">1</a><b xmlns=\"\">2</b></row></jazmin>", "a=1,b=2"),
            (One("<a xmlns:q=\"urn:z\">1</a><field xmlns:name=\"urn:x\" name=\"b\">2</field>", " xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\""), "a=1,b=2"),
            (One("<a xml:lang=\"en\" xml:id=\"x\" xml:nonsense=\"1\">1</a><b xml:space=\" preserve&#10;\">2</b><field xml:space=\"default\" name=\"c\">3</field>", " xmlns:xml=\"http://www.w3.org/XML/1998/namespace\""), "a=1,b=2,c=3"),
            ("<jazmin xml:space=\"preserve\">\n <row>\n  <a>1</a>\n </row>\n</jazmin>", "a=1"),
            ($"<?a x?><jazmin><?b?><row><?c?><a>1</a><?d?><b>2<?e?></b></row><?f?></jazmin><?g?>\n<?xml-stylesheet href=\"x\"?>", "a=1,b=2"),
            (One("<xmlThing>1</xmlThing><XML>2</XML><xml>3</xml><xmlns>4</xmlns>"), "xmlThing=1,XML=2,xml=3,xmlns=4"),
            (One("<field xml:name=\"b\">1</field><field p:nme=\"c\" name=\"d\" xmlns:p=\"urn:x\" />").Replace(" p:nme=\"c\"", ""), "field=1,d="),
        })
        {
            string Shown(JazminReader reader) => string.Join(",", reader.Rows().Single().Select(pair => $"{pair.Key}={pair.Value}"));
            using var text = JazminReader.Open(JazminConvert.FromXml(xml));
            Assert.Equal(expected, Shown(text));
            var output = Path.Combine(_dir, "read.jzm");
            JazminConvert.FromXmlFile(XmlFile(xml), output);
            using var file = JazminReader.Open(File.ReadAllBytes(output));
            Assert.Equal(expected, Shown(file));
            File.Delete(output);
        }
        // A reader of the caller's own is held to the same names: one that knows no namespaces gives the whole name.
        using var plain = new XmlTextReader(new StringReader(One("<p:a>1</p:a>"))) { Namespaces = false, DtdProcessing = DtdProcessing.Prohibit };
        Assert.Equal(NameNotRead("p:a"), Assert.Throws<JazminValidationException>(() => XmlFormat.ReadRows(plain, []).ToList()).Message);
        using var attribute = new XmlTextReader(new StringReader(One("<a p:x=\"1\">1</a>"))) { Namespaces = false, DtdProcessing = DtdProcessing.Prohibit };
        Assert.Equal(NameNotRead("p:x"), Assert.Throws<JazminValidationException>(() => XmlFormat.ReadRows(attribute, []).ToList()).Message);
        // And one that was read from already: the root it stands at is looked at too.
        using var begun = XmlReader.Create(new StringReader("<d\u00e4ta><row><a>1</a></row></d\u00e4ta>"), new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit });
        begun.MoveToContent();
        Assert.Equal(NameNotRead("d\u00e4ta"), Assert.Throws<JazminValidationException>(() => XmlFormat.ReadRows(begun, []).ToList()).Message);
    }

    // ---- text that is not XML 1.0 is refused (TASKS H-87, spec 10.3) ----

    [Fact]
    public void AnXmlDeclarationThatIsNotOfXml10_IsRefused_AndOneThatIsIsRead()
    {
        const string row = "<jazmin><row><a>1</a></row></jazmin>";
        const string declaration = "XML is not well-formed: its declaration is not of version 1.0, or the encoding it names is not a name";
        // The platform's parser reads each of these. The JavaScript library refuses them, as XML does.
        foreach (var inside in new[] { "version=\"1.00\"", "version=\"1.0\" encoding=\"\"", "version=\"1.0\" encoding=\"8859\"", "version='1.0' encoding='-utf8'", "version=\"1.0\" encoding=\"UTF 8\"", "version='1.00'", "version='1.0' encoding='8859'" })
        {
            Refused(declaration, $"<?xml {inside}?>{row}");
            Refused(declaration, $"<?xml {inside}?>{row}", [new JazminColumn("a", JazminType.Int)]);
        }
        // What the parser refuses itself stays refused, in its words.
        foreach (var inside in new[] { "version=\"1.1\"", "version=\"2.0\"", "encoding=\"UTF-8\"", "version=\"1.0\" standalone=\"maybe\"", "encoding=\"UTF-8\" version=\"1.0\"", "version=\"1.0\" encoding=\"utf-8\n\"" })
        {
            Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXml($"<?xml {inside}?>{row}")).Message);
            Assert.StartsWith("XML is not well-formed: ", Assert.Throws<JazminValidationException>(() => JazminConvert.FromXmlFile(XmlFile($"<?xml {inside}?>{row}"), Path.Combine(_dir, "no.jzm"))).Message);
            Assert.False(File.Exists(Path.Combine(_dir, "no.jzm")));
        }
        // A declaration of XML 1.0 is read, with an encoding and standalone or without, and so is a document with none.
        foreach (var start in new[]
        {
            "<?xml version=\"1.0\"?>", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>", "<?xml version='1.0' encoding='utf-8' standalone='yes'?>\n", "<?xml version = \"1.0\"\n standalone=\"no\" ?>",
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>", "\uFEFF<?xml version=\"1.0\"?>", "", "<!-- c -->", "\uFEFF",
        })
        {
            using var text = JazminReader.Open(JazminConvert.FromXml(start + row));
            Assert.Equal(1L, text.Rows().Single()["a"]);
            var output = Path.Combine(_dir, "read.jzm");
            JazminConvert.FromXmlFile(XmlFile(start + row), output);
            using var file = JazminReader.Open(File.ReadAllBytes(output));
            Assert.Equal(1L, file.Rows().Single()["a"]);
            File.Delete(output);
        }
        // A reader that was read from already has no declaration to look at, and its rows are read as before.
        using var reader = XmlReader.Create(new StringReader($"<?xml version=\"1.0\"?>{row}"), new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit });
        reader.MoveToContent();
        Assert.Single(XmlFormat.ReadRows(reader, []));
    }

    [Fact]
    public void ToXml_WritesACarriageReturnAsACharacterReference_SoEveryLineEndOfAValueComesBack()
    {
        // The XML writer's own setting wrote every line end of a value as the computer's (CR LF as LF on Linux, LF as
        // CR LF on Windows), and XML reads a carriage return that stands in the text as a line feed: up to 1.8.10 a
        // value with one did not come back from an export.
        var path = Path.Combine(_dir, "line-ends.jzm");
        JazminColumn[] columns = [new("text", JazminType.String), new("a\tb\nc\rd", JazminType.String) { Nullable = true }];
        var rows = new[] { new[] { "one\r\ntwo\rthree\nfour\tfive", "\r" }, new[] { "no line end & <none>", null } };
        using (var writer = JazminWriter.Create(path, columns))
        {
            foreach (var row in rows) writer.WriteValues(row);
        }
        var bytes = File.ReadAllBytes(path);
        using var reader = JazminReader.Open(bytes);
        var shape = JazminShape.Parse("""{ "rows": { "$rows": { "text": "text", "a\tb\nc\rd": "a\tb\nc\rd" } }, "note": { "$value": "x\ry" }, "\r": { "$value": 1 } }""");
        var table = JazminConvert.ToXml(bytes);
        var shaped = shape.ToXml(reader);
        const string field = "<field name=\"a&#x9;b&#xA;c&#xD;d\">&#xD;</field>";
        foreach (var (xml, written) in new[]
        {
            (table, new[] { "<text>one&#xD;\ntwo&#xD;three\nfour\tfive</text>", field, "<text>no line end &amp; &lt;none&gt;</text>" }),
            (shaped, ["<text>one&#xD;\ntwo&#xD;three\nfour\tfive</text>", field, "<note>x&#xD;y</note>", "<field name=\"&#xD;\">1</field>"]),
        })
        {
            // No carriage return stands in the text but the ones between the elements, where this computer has them.
            Assert.DoesNotContain('\r', xml.Replace(Environment.NewLine, "\n"));
            foreach (var one in written) Assert.Contains(one, xml);
        }
        Assert.Equal("<export><rows><item><text>one\r\ntwo\rthree\nfour\tfive</text><field name=\"a\tb\nc\rd\">\r</field></item>"
            + "<item><text>no line end &amp; &lt;none&gt;</text></item></rows><note>x\ry</note><field name=\"\r\">1</field></export>", ConformanceTests.ComparableXml(shaped));

        // Read again, by this library and by an XML reader that knows nothing of it, the values are the ones written.
        string?[][] Read(JazminReader back) => back.Rows().Select(r => columns.Select(c => (string?)r[c.Name]).ToArray()).ToArray();
        using (var asText = JazminReader.Open(JazminConvert.FromXml(table, inferTypes: false))) Assert.Equal(rows, Read(asText));
        var (saved, back) = (Path.Combine(_dir, "line-ends.xml"), Path.Combine(_dir, "line-ends-back.jzm"));
        File.WriteAllText(saved, table);
        JazminConvert.FromXmlFile(saved, back, columns: columns);
        using (var asFile = JazminReader.Open(back)) Assert.Equal(rows, Read(asFile));
        var document = new XmlDocument { PreserveWhitespace = true }; // a value of white space alone is a value
        document.Load(saved);
        var first = document.SelectNodes("/jazmin/row[1]/*")!;
        Assert.Equal(rows[0][0], first[0]!.InnerText);
        Assert.Equal(rows[0][1], first[1]!.InnerText);
        Assert.Equal(columns[1].Name, first[1]!.Attributes!["name"]!.Value);
    }

    [Fact]
    public void ToXml_DeclaresUtf8_SoTheSavedFileLoadsAnywhere()
    {
        // ToXml used to declare utf-16 (a .NET string's encoding): saved as UTF-8, as File.WriteAllText and web responses
        // do, the file was refused by readers that trust the declaration ("There is no Unicode byte order mark").
        var path = Path.Combine(_dir, "source.jzm");
        using (var writer = JazminWriter.Create(path, [new("id", JazminType.Int), new("label", JazminType.String)], new JazminWriteOptions { Metadata = new JsonObject { ["title"] = "Été" } }))
            for (var i = 0; i < 20; i++) writer.WriteValues([(long)i, $"é{i}"]);
        using var reader = JazminReader.Open(path);
        var texts = new[]
        {
            JazminConvert.ToXml(File.ReadAllBytes(path)),
            JazminShape.Parse("""{ "title": { "$meta": "title" }, "rows": { "$rows": { "id": "id", "label": "label" }, "$xmlItem": "row" } }""").ToXml(reader),
        };
        foreach (var text in texts)
        {
            Assert.StartsWith("<?xml version=\"1.0\" encoding=\"utf-8\"?>", text);
            var saved = Path.Combine(_dir, "saved.xml");
            File.WriteAllText(saved, text);
            var document = new XmlDocument();
            document.Load(saved);
            Assert.Contains("é1", document.DocumentElement!.InnerText);
        }
    }

    // ---- a table XML cannot hold, and a name with a line feed at its end (TASKS H-87 point 5, H-90) ----

    private byte[] Table(JazminColumn[] columns, params string?[][] rows)
    {
        var path = Path.Combine(_dir, $"table-{Guid.NewGuid():N}.jzm");
        using (var writer = JazminWriter.Create(path, columns))
        {
            foreach (var row in rows) writer.WriteValues(row);
        }
        return File.ReadAllBytes(path);
    }

    [Fact]
    public void ToXml_SaysWhatIsWrong_WhenAValueOrANameHasACharacterXmlHasNot()
    {
        // The platform's writer refused these with an ArgumentException of its own. The JavaScript library, and this
        // one for an export shape, always gave the library's error.
        const string message = "Value contains characters that XML 1.0 cannot represent";
        foreach (var text in new[] { "a\u0001b", "\u0000", "a\u0008", "a\u000Bb", "\u000C", "\u000Eb", "a\u001F", "\uFFFE", "a\uFFFFb" })
        {
            Assert.Equal(message, Assert.Throws<JazminValidationException>(() => JazminConvert.ToXml(Table([new("v", JazminType.String)], [text]))).Message);
            Assert.Equal(message, Assert.Throws<JazminValidationException>(() => JazminConvert.ToXml(Table([new(text, JazminType.String)], ["x"]))).Message);
        }
        // Half a pair is no character. A file holds none; rows that are given to the writer can.
        foreach (var half in new[] { "x\uD83Dy", "\uDC4B", "x\uD83D", "\uDC4B\uD83D" })
        {
            Assert.Equal(message, Assert.Throws<JazminValidationException>(() => XmlFormat.Write(new StringWriter(), [new JazminColumn("v", JazminType.String)], [new Dictionary<string, object?> { ["v"] = half }])).Message);
            Assert.Equal(message, Assert.Throws<JazminValidationException>(() => XmlFormat.Write(new StringWriter(), [new JazminColumn(half, JazminType.String)], [new Dictionary<string, object?> { [half] = "x" }])).Message);
        }
        // Every character XML has is written, and comes back: the ones beside those that are refused, too.
        const string kept = "tab\there\nline\rreturn \u0020\u007F\u0085\u2028\uD7FF\uE000\uFFFD \uD83D\uDC4B\uDBFF\uDFFF";
        JazminColumn[] columns = [new("v", JazminType.String), new(kept, JazminType.String)];
        var xml = JazminConvert.ToXml(Table(columns, [kept, "x"]));
        using var back = JazminReader.Open(JazminConvert.FromXml(xml, inferTypes: false));
        Assert.Equal([kept, "x"], columns.Select(c => (string?)back.Rows().Single()[c.Name]));
    }

    [Fact]
    public void ANameWithALineFeedAtItsEnd_IsNoXmlName_SoItIsWrittenAsAField()
    {
        // In a .NET pattern $ also matches before a line feed that ends the text, so "a\n" passed as an XML name.
        JazminColumn[] columns = [new("a\n", JazminType.String), new("b", JazminType.String)];
        var bytes = Table(columns, ["1", "2"]);
        var xml = JazminConvert.ToXml(bytes);
        Assert.Contains("<field name=\"a&#xA;\">1</field>", xml);
        Assert.Contains("<b>2</b>", xml);
        using (var back = JazminReader.Open(JazminConvert.FromXml(xml, inferTypes: false)))
        {
            Assert.Equal(["a\n", "b"], back.Columns.Select(c => c.Name));
            Assert.Equal("1", back.Rows().Single()["a\n"]);
        }
        using var reader = JazminReader.Open(bytes);
        var shape = JazminShape.Parse("""{ "rows": { "$rows": { "a\n": "a\n", "b": "b" } } }""");
        Assert.Contains("<field name=\"a&#xA;\">1</field>", shape.ToXml(reader));
        Assert.Equal("'export\n' is not a valid XML element name", Assert.Throws<JazminValidationException>(() => shape.ToXml(reader, root: "export\n")).Message);
        Assert.Contains("must be a valid XML element name", Assert.Throws<JazminValidationException>(() => JazminShape.Parse("""{ "rows": { "$rows": { "b": "b" }, "$xmlItem": "item\n" } }""").ToXml(reader)).Message);
        // A name that is one is written as an element, as before.
        Assert.Contains("<rows>", shape.ToXml(reader, root: "export"));
    }
}
