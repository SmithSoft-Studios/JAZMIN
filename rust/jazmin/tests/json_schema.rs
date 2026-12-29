//! One row of a table as a JSON Schema (draft 2020-12), from `Table::json_schema` (J-8), against the shared golden
//! `spec/conformance/json-schema.json`: every fixture present must give its named schema byte-for-byte, the same text
//! the JavaScript library (the reference) and the .NET library give. Derived from the columns; no row is read.

use std::path::PathBuf;

use jazmin::{Json, Reader};

fn spec(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec").join(path)
}

#[test]
fn json_schema_matches_the_golden_for_every_fixture() {
    let golden = Json::parse(&std::fs::read_to_string(spec("conformance/json-schema.json")).unwrap()).unwrap();
    let schemas = golden.get("schemas").unwrap();
    let fixtures = golden.get("fixtures").and_then(Json::as_array).unwrap();
    let mut checked = 0;
    for entry in fixtures {
        let file = entry.get("file").and_then(Json::as_str).unwrap();
        let path = spec("fixtures").join(file);
        if !path.exists() {
            continue; // cross-writer fixtures are written when the fixtures are regenerated
        }
        let reader = Reader::open_path(&path).unwrap();
        let table = reader.table(entry.get("table").and_then(Json::as_str)).unwrap();
        let expected = schemas.get(entry.get("schema").and_then(Json::as_str).unwrap()).unwrap();
        assert_eq!(table.json_schema().to_string(), expected.to_string(), "{file}");
        checked += 1;
    }
    assert!(checked > 0, "no schema fixtures were found in spec/fixtures");
}
