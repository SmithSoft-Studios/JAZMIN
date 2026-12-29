import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;

import za.co.smithsoft.jazmin.AccessGrant;
import za.co.smithsoft.jazmin.AppendOptions;
import za.co.smithsoft.jazmin.Applied;
import za.co.smithsoft.jazmin.ApplyOptions;
import za.co.smithsoft.jazmin.Changes;
import za.co.smithsoft.jazmin.ColumnSpec;
import za.co.smithsoft.jazmin.CreateOptions;
import za.co.smithsoft.jazmin.ExportOptions;
import za.co.smithsoft.jazmin.FileSpec;
import za.co.smithsoft.jazmin.Filter;
import za.co.smithsoft.jazmin.Grant;
import za.co.smithsoft.jazmin.GroupPage;
import za.co.smithsoft.jazmin.Jazmin;
import za.co.smithsoft.jazmin.JazminAppendWriter;
import za.co.smithsoft.jazmin.JazminException;
import za.co.smithsoft.jazmin.JazminKeyException;
import za.co.smithsoft.jazmin.JazminReader;
import za.co.smithsoft.jazmin.JazminTransaction;
import za.co.smithsoft.jazmin.JazminWriter;
import za.co.smithsoft.jazmin.OpenOptions;
import za.co.smithsoft.jazmin.OwnerKeyRotation;
import za.co.smithsoft.jazmin.Query;
import za.co.smithsoft.jazmin.RotatedAccessKey;
import za.co.smithsoft.jazmin.RowStream;
import za.co.smithsoft.jazmin.StoredFile;
import za.co.smithsoft.jazmin.TableChange;
import za.co.smithsoft.jazmin.UpdateOptions;
import za.co.smithsoft.jazmin.Written;

/**
 * A tour of writing JAZMIN files from Java. Rows are Arrow IPC data; here they come from a file that is read, so no
 * Arrow library is needed. Run it from the folder java/:
 *
 * <pre>
 * mvn -q compile
 * java --enable-native-access=ALL-UNNAMED -Djazmin.library=/path/to/libjazmin_c.so -cp target/classes examples/Write.java
 * </pre>
 */
public final class Write {
    public static void main(String[] arguments) throws Exception {
        Path source = Path.of(arguments.length > 0 ? arguments[0] : "../spec/fixtures").resolve("js-plain.jzm");
        Path folder = Files.createTempDirectory("jazmin-java-example-");
        Path path = folder.resolve("people.jzm");
        String ownerKey = Jazmin.newKey();          // keep it: the file cannot be read without it
        String bobsKey = Jazmin.newAccessKey(ownerKey);

        try (JazminReader from = Jazmin.open(source)) {
            // 1. A new file, shared with access keys: the columns of the file that is read, partitioned by country.
            //    Bob's key opens the rows of ZA, with every column, and the document lets keys send back changes to the name.
            List<ColumnSpec> columns = from.describe().tables().get(0).columns().stream().map(ColumnSpec::from).toList();
            CreateOptions options = new CreateOptions().columns(columns).key(ownerKey).metadata(Map.of("title", "People"))
                    .partitionBy("country").regroup(true).grant(Grant.key(bobsKey).rows("ZA").allColumns().label("Bob"))
                    .packageSettings(Map.of("edit", Map.of("key", List.of("id"), "columns", List.of("name"), "add", false, "delete", false)));
            try (JazminWriter writer = Jazmin.create(path, options);
                    RowStream rows = from.query(new Query().filter("{\"country\": {\"in\": [\"ZA\", \"NA\"]}}"))) {
                Written done = writer.rows(rows).finish();     // the Arrow stream, a piece at a time
                System.out.println("1. Written: " + done.tables().get(0).rowCount() + " rows, " + Files.size(path) + " bytes");
            }

            // 2. An append: more rows after the file's last version, without writing it again.
            try (JazminWriter writer = Jazmin.append(path, new AppendOptions().key(ownerKey));
                    RowStream rows = from.query(new Query().filter("{\"country\": \"BW\"}"))) {
                Written.TableWritten done = writer.rows(rows).finish().tables().get(0);
                System.out.println("2. Appended " + done.inserted() + " rows: " + done.rowCount() + " now");
            }

            // 2b. A transaction: several calls committed as one append, all of them or none. No file is opened and no
            //     lock is held until commit, so another writer may work on the file until then; a committed batch is
            //     byte-for-byte a single append of the merged rows. Here on a plain file made from the rows that were read.
            Path tx = folder.resolve("transaction.jzm");
            try (RowStream za = from.query(new Query().filter("{\"country\": \"ZA\"}"));
                    JazminWriter writer = Jazmin.create(tx, new CreateOptions().columns(columns))) {
                writer.rows(za).finish();
            }
            try (JazminTransaction transaction = Jazmin.beginAppend(tx);
                    RowStream na = from.query(new Query().filter("{\"country\": \"NA\"}"))) {
                transaction.delete(Filter.json("{\"score\": {\"lt\": 0}}"));   // a delete is a call of its own
                transaction.insert(na);                                        // then rows added by another call
                Written.TableWritten done = transaction.commit().tables().get(0);
                System.out.println("2b. Transaction committed as one append: " + done.inserted() + " inserted, " + done.deleted()
                        + " deleted, " + done.rowCount() + " rows");
            }
            Files.deleteIfExists(tx);

            // 2c. The group writer: many callers' calls merged into as few appends as it can (group commit). Each call
            //     returns a CompletableFuture of the result of the append that wrote it, shared by its batch; rows are
            //     given as column-to-value maps. Here on a small plain file made from CSV, with known columns.
            Path group = folder.resolve("group-writer.jzm");
            try (JazminWriter writer = Jazmin.create(group, new CreateOptions().columns(List.of(ColumnSpec.of("id", "int"), ColumnSpec.of("name", "string"))))) {
                writer.csv("id,name\n1,Ann\n2,Ben\n".getBytes(StandardCharsets.UTF_8)).finish();
            }
            try (JazminAppendWriter writer = Jazmin.openWriter(group, new AppendOptions().keyColumns("id"))) {
                CompletableFuture<Written> added = writer.insert(List.of(Map.of("id", 3L, "name", "Cat"), Map.of("id", 4L, "name", "Dee")));
                CompletableFuture<Written> changed = writer.upsert(List.of(Map.of("id", 1L, "name", "Ann II")));
                System.out.println("2c. Group writer: " + added.get().table("").inserted() + " inserted, " + changed.get().table("").updated()
                        + " updated; " + changed.get().table("").rowCount() + " rows now");
            }
            Files.deleteIfExists(group);
        }

        // 3. An update: the file written again with changes. Rows deleted, a value set, and an index added.
        TableChange change = new TableChange().delete(Filter.json("{\"id\": {\"lt\": 50}}")).set(Map.of("active", false))
                .where(Filter.json("{\"country\": \"BW\"}")).index("name", "sorted");
        try (JazminWriter writer = Jazmin.update(path, new UpdateOptions().key(ownerKey).table("", change))) {
            // How far the rewrite is, printed to stderr; throwing from here would stop it and leave the file as it was.
            writer.onProgress(at -> System.err.println("   " + at.stage() + ": " + at.done() + (at.total().isPresent() ? " of " + at.total().getAsLong() : "")));
            Written.TableWritten done = writer.finish().table("");
            System.out.println("3. Updated: " + done.deleted() + " rows deleted, " + done.rowCount() + " left (progress on stderr)");
        }

        // 4. Bob opens it with his key, sees his rows only, and sends back a change.
        byte[] changeFile;
        try (JazminReader bob = Jazmin.open(path, OpenOptions.key(bobsKey))) {
            String first = bob.export("{\"$rows\": \"id\", \"$limit\": 1}", new ExportOptions());
            long id = Long.parseLong(first.replaceAll("[^0-9]", ""));
            System.out.println("4. Bob reads " + bob.count() + " rows, and renames row " + id);
            changeFile = bob.writeChanges(new Changes().update(Map.of("id", id, "name", "Renamed by Bob")));
        }

        // 5. The owner applies it: first a dry run, then for real.
        Applied would = Jazmin.applyChanges(path, changeFile, new ApplyOptions().key(ownerKey).dryRun(true));
        Applied done = Jazmin.applyChanges(path, changeFile, new ApplyOptions().key(ownerKey));
        System.out.println("5. Applied: " + done.updated() + " row updated (the dry run said " + would.updated() + "), from key " + done.sender().length()
                + " digits long, " + done.conflicts().size() + " held, " + done.refused().size() + " refused");

        try (JazminReader owner = Jazmin.open(path, OpenOptions.key(ownerKey))) {
            System.out.println("6. The owner reads " + owner.count() + " rows; renamed: " + owner.count(Filter.json("{\"name\": \"Renamed by Bob\"}"))
                    + "; the file checks out: " + owner.verify().checkedBy());
            // Who the file is shared with: each grant by its key's id, never by its key.
            for (AccessGrant grant : owner.access().grants()) {
                System.out.println("7. Shared with " + grant.label() + ": rows " + grant.rows() + ", key id " + grant.keyId().length() + " digits long");
            }
        }
        // 8. CSV: the owner's rows as CSV text in a file, and a new file made from that text. Both are read and written
        //    a piece at a time: neither is ever held whole.
        Path csv = folder.resolve("people.csv");
        Path fromCsv = folder.resolve("from-csv.jzm");
        try (JazminReader owner = Jazmin.open(path, OpenOptions.key(ownerKey));
                RowStream text = owner.exportCsv(new Query().select("id", "name", "country", "score"));
                OutputStream out = Files.newOutputStream(csv)) {
            text.transferTo(out);
        }
        List<ColumnSpec> csvColumns = Jazmin.csvColumns(csv);     // worked out from every record of the text
        try (JazminWriter writer = Jazmin.create(fromCsv, new CreateOptions().columns(csvColumns)); InputStream in = Files.newInputStream(csv)) {
            Written made = writer.csv(in).finish();
            System.out.println("8. CSV: a file of " + made.tables().get(0).rowCount() + " rows made from " + Files.size(csv) + " bytes of text; id is "
                    + csvColumns.get(0).type() + ", score " + csvColumns.get(3).type());
        }
        // 9. New keys, for when the owner key may be known to someone else: the file gets a new owner key, and every
        //    grant a new access key. The answer is the only record of them, and says which key each takes the place of.
        OwnerKeyRotation rotated = Jazmin.rotateOwnerKey(path, ownerKey);
        RotatedAccessKey bobsNew = rotated.accessKeys().get(0);
        boolean oldOpens = true;
        try (JazminReader old = Jazmin.open(path, OpenOptions.key(ownerKey))) {
            old.count();
        } catch (JazminKeyException refused) {
            oldOpens = false;
        }
        try (JazminReader bob = Jazmin.open(path, OpenOptions.key(bobsNew.key())); JazminReader owner = Jazmin.open(path, OpenOptions.key(rotated.ownerKey()))) {
            System.out.println("9. New keys: " + bobsNew.label() + "'s new key reads " + bob.count() + " rows, the new owner key " + owner.count()
                    + "; the old owner key opens the file: " + oldOpens);
        }
        // 10. A shared file's per-group actions and a page (spec 6.8, format 1.7): in an access-controlled file, some of
        //     a stored file's groups get their own actions in place of the file's, and the file can be a page of the
        //     document that only its groups' keys know of. The owner reads the groups, each group's actions (when they
        //     differ) and the page back; an access key reads what any of its groups allows and the page, not the groups.
        Path shared = folder.resolve("enriched.jzm");
        try {
            String owner = Jazmin.newKey();
            String alice = Jazmin.newAccessKey(owner);
            try (JazminWriter writer = Jazmin.create(shared, new CreateOptions().columns(List.of(ColumnSpec.of("id", "int"))).key(owner)
                    .grant(Grant.key(alice).allRows().allColumns().files("staff", "board")))) {
                writer.csv("id\n1\n2\n".getBytes(StandardCharsets.UTF_8));
                writer.file(FileSpec.path("report.html").type("text/html").groups("staff", "board")
                        .groupActions(Map.of("staff", Map.of("print", false), "board", Map.of("print", true)))
                        .page(GroupPage.title("Report").order(2)), "<h1>Report</h1>".getBytes(StandardCharsets.UTF_8));
                writer.finish();
            }
            try (JazminReader owner2 = Jazmin.open(shared, OpenOptions.key(owner))) {
                StoredFile report = owner2.files().stream().filter(f -> f.path().equals("report.html")).findFirst().orElseThrow();
                System.out.println("10. report.html: groups=" + report.groups() + ", groupActions=" + report.groupActions() + ", page=" + report.page());
            }
        } catch (JazminException pending) {
            // The per-group actions and page are surfaced through the C interface; where the loaded C library does not
            // carry them yet (the C binding is a sibling change), the step says so rather than failing the example.
            System.out.println("10. per-group actions/page are not carried by the loaded C library yet: " + pending.getMessage());
        }
        Files.deleteIfExists(shared);

        Files.delete(csv);
        Files.delete(fromCsv);
        Files.delete(path);
        Files.delete(folder);
    }
}
