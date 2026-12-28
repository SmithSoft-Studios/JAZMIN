package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.List;
import java.util.Map;

import org.junit.jupiter.api.Test;

/** Every option of every way of writing, set once: the JSON made of them is what the C header says, member by member. */
class OptionsJsonTest {
    static CreateOptions create() {
        return new CreateOptions().key("k").password("p")
                .columns(ColumnSpec.of("id", "int").nullable(false).description("Row").attributes(Map.of("unit", "none")).index("sorted", "trigram"),
                        ColumnSpec.of("tags", "list").item(ColumnSpec.of(null, "string")),
                        ColumnSpec.of("who", "object").fields(ColumnSpec.of("name", "string"), ColumnSpec.of("age", "int").nullable(true)),
                        ColumnSpec.of("card", "string").mask(Mask.lock("cards").showLast(4)))
                .sortedBy("id", "card").links(List.of(Map.of("name", "l"))).metadata(Map.of("title", "T")).codec("none").level(7).chunkRows(100).chunkBytes(2048)
                .kdfIterations(5000).compactIndexes(true).partitionBy("country").columnGroup("pay", "card", "iban").columnGroup("hr", "who").regroup(true)
                .grant(Grant.key("g1").rows("ZA", "NA").columns("pay").files("docs").label("Bob").expires(Instant.ofEpochMilli(4070908800000L)).unlockToken("t1")
                        .editColumns("card").editAdd(true).editDelete(false))
                .grant(Grant.key("g2").allRows().allColumns().allFiles().noEditLimit()).grant(Grant.key("g3").allRows().allColumns())
                .lock(LockSpec.id("cards").password("w1").iterations(1000)).lock(LockSpec.id("board").unlockToken("t2").keyService("https://k.example").online())
                .packageSettings(Map.of("entry", "index.html"))
                .shape(ShapeSpec.of("Ids", "{\"$rows\": \"id\"}").description("d").makeDefault().table("t").groups("docs")).shape(ShapeSpec.of("All", "{}").allGroups());
    }

    /** What the options are as JSON, name by name: src/test/resources/options-json.txt, which was read against the C header. */
    private static void same(String name, String json) {
        try {
            for (String line : Files.readAllLines(Path.of("src", "test", "resources", "options-json.txt"), StandardCharsets.UTF_8)) {
                if (line.startsWith(name + " ")) {
                    assertEquals(line.substring(name.length() + 1), json, name);
                    return;
                }
            }
        } catch (IOException error) {
            throw new AssertionError(error);
        }
        throw new AssertionError("no line " + name);
    }

    @Test
    void everyOptionIsWrittenAsTheCLibraryTakesIt() {
        same("CREATE", Json.write(create().members(new SecretSet())));
        same("TABLES", Json.write(new CreateOptions().tables(TableSpec.of("a", ColumnSpec.of("x", "int")).sortedBy("x").partitionBy("x").columnGroup("g", "x"),
                TableSpec.of("b", List.of(ColumnSpec.of("y", "string"))).sort(new SortKey("y", true, true), new SortKey("z", false, false))).sort(new SortKey("q", false, true)).shared()
                .members(new SecretSet())));
        same("APPEND", Json.write(new AppendOptions().table("t").keyColumns("id", "v").delete(Filter.json("{\"id\": 1}")).removeFiles("a.txt", "b.txt")
                .grant(Grant.key("g1").rows("ZA").allColumns()).columns(ColumnSpec.of("who", "object").fields(ColumnSpec.of("name", "string"))).metadata(Map.of("m", 1)).codec("deflate").level(1)
                .chunkRows(5).chunkBytes(6).members(new SecretSet())));
        same("UPDATE", Json.write(new UpdateOptions()
                .table("people", new TableChange().delete(Filter.json("{\"a\": 1}")).set(Map.of("s", "closed")).where(Filter.json("{}")).keyColumns("id").sortedBy("id")
                        .index("name", "sorted").index("old").columns(ColumnSpec.of("tags", "list").item(ColumnSpec.of(null, "int"))).mask("card", Mask.lock("cards")).unmask("iban"))
                .table("", new TableChange().sort(new SortKey("n", true, false)))
                .addTable(TableSpec.of("extra", ColumnSpec.of("id", "int"))).removeTables("old", "older").renameTable("a", "b").renameTable("c", "d").links(List.of())
                .removeFiles("f.txt").packageSettings(Map.of()).addShape(ShapeSpec.of("S", "{}")).removeShapes("R").grant(Grant.key("g1").allRows().allColumns()).revoke("r1", "r2")
                .lock(LockSpec.id("l").password("w")).removeLocks("gone").compactIndexes(false).metadata(Map.of("m", 2)).level(3).members(new SecretSet())));
        same("FILE", FileSpec.path("docs/a.pdf").type("application/pdf").groups("docs", "board").actions(Map.of("save", false)).pdf(Map.of("format", "A4")).lock("board").json());
        same("FILE2", FileSpec.path("a").allGroups().json());
        same("FILE3", FileSpec.path("report.html").type("text/html").groups("ZA", "template").groupActions(Map.of("ZA", Map.of("print", false)))
                .page(GroupPage.title("Report").online("optional").table("t").pdf(Map.of("format", "A4")).actions(Map.of("print", true)).order(2)).json());
        same("APPLY", new ApplyOptions().overwrite(true).dryRun(true).keyId("0123456789abcdef").receivedAt(Instant.ofEpochMilli(5)).json());
        same("CHANGES", new Changes().update(Map.of("id", 1)).add(Map.of("id", 2)).delete(Map.of("id", 3)).json() + " " + new Changes().json());
    }
}
