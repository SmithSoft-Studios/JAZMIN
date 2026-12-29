package za.co.smithsoft.jazmin;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Map;

import org.junit.jupiter.api.Test;

/**
 * One row of a table as a JSON Schema (draft 2020-12), from {@link JazminReader#jsonSchema} (J-8), against the shared
 * golden spec/conformance/json-schema.json: every fixture present must give its named schema byte-for-byte, the same
 * text the JavaScript library (the reference), the .NET library and the core give. Derived from the columns; no row is
 * read.
 */
class SchemaTest {
    static final Path SPEC = ConformanceTest.SPEC;

    @Test
    void jsonSchemaMatchesTheGoldenForEveryFixture() throws IOException {
        Map<String, Object> golden = Json.object(ConformanceTest.readJson(SPEC.resolve("conformance").resolve("json-schema.json")));
        Map<String, Object> schemas = Json.object(golden.get("schemas"));
        int checked = 0;
        for (Object each : Json.list(golden.get("fixtures"))) {
            Map<String, Object> entry = Json.object(each);
            Path path = SPEC.resolve("fixtures").resolve((String) entry.get("file"));
            if (!Files.exists(path)) {
                continue; // cross-writer fixtures are written when the fixtures are regenerated
            }
            String table = (String) entry.get("table");
            String expected = Json.write(schemas.get((String) entry.get("schema")));
            try (JazminReader reader = Jazmin.open(path)) {
                assertEquals(expected, Json.write(reader.jsonSchema(table)), entry.toString());
            }
            checked++;
        }
        assertTrue(checked > 0, "no schema fixtures were found in spec/fixtures");
    }
}
