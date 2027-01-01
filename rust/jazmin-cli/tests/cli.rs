//! The command-line tool, driven as a user or an agent would: run the binary, check its stdout, stderr and exit
//! code. The fixtures are the published test files in `spec/fixtures` (made up on purpose).

use std::process::Command;

const PLAIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/browser-plain.jzm");
const ENCRYPTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/browser-files-key.jzm");
// A cross-library file of three versions (spec 11.3): v0 "first write" 3 rows, +"added east africa", +"added NA,
// dropped 1"; live row counts 5, 5, 3.
const VERSIONED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/js-versioned.jzm");

/// Runs `jazmin` with the arguments, returning (stdout, stderr, exit code).
fn jazmin(args: &[&str]) -> (String, String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_jazmin")).args(args).output().expect("run jazmin");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

#[test]
fn help_shows_usage() {
    let (out, _, code) = jazmin(&["help"]);
    assert_eq!(code, 0);
    assert!(out.contains("Usage: jazmin"), "{out}");
}

#[test]
fn inspect_lists_the_tables() {
    let (out, _, code) = jazmin(&["inspect", PLAIN]);
    assert_eq!(code, 0);
    assert!(out.contains("\"tables\""), "{out}");
    assert!(out.contains("\"columns\""), "{out}");
}

#[test]
fn inspect_rejects_an_unknown_what() {
    let (_, err, code) = jazmin(&["inspect", PLAIN, "--what", "bogus"]);
    assert_eq!(code, 6, "{err}");
    assert!(err.contains("\"kind\":\"validation\""), "{err}");
}

#[test]
fn count_is_a_json_object() {
    let (out, _, code) = jazmin(&["count", PLAIN]);
    assert_eq!(code, 0);
    assert!(out.trim_start().starts_with("{\"count\":"), "{out}");
}

#[test]
fn query_gives_one_json_line_per_row() {
    let (out, _, code) = jazmin(&["query", PLAIN, "--limit", "3"]);
    assert_eq!(code, 0);
    assert_eq!(out.lines().count(), 3, "{out}");
    assert!(out.lines().next().unwrap().starts_with('{'), "{out}");
}

#[test]
fn query_as_csv_has_a_header_row() {
    let (out, _, code) = jazmin(&["query", PLAIN, "--format", "csv", "--limit", "1"]);
    assert_eq!(code, 0);
    assert!(out.lines().next().unwrap().contains(','), "{out}");
}

#[test]
fn query_rejects_a_bad_filter() {
    let (_, err, code) = jazmin(&["query", PLAIN, "--filter", "{not json"]);
    assert_eq!(code, 64, "{err}");
}

#[test]
fn schema_is_a_json_schema() {
    let (out, _, code) = jazmin(&["schema", PLAIN]);
    assert_eq!(code, 0);
    assert!(out.contains("json-schema.org"), "{out}");
}

#[test]
fn versions_lists_the_history_newest_first_with_notes() {
    let (out, _, code) = jazmin(&["versions", VERSIONED]);
    assert_eq!(code, 0, "{out}");
    let (v2, v0) = (out.find("\"version\":2,"), out.find("\"version\":0,"));
    assert!(v2.is_some() && v0.is_some() && v2 < v0, "newest first: {out}");
    assert!(out.contains("\"note\":\"first write\""), "{out}");
    assert!(out.contains("\"note\":\"added NA, dropped 1\""), "{out}");
}

#[test]
fn as_of_opens_the_file_as_of_an_earlier_version() {
    // Newest, the file has five live rows; as of version 0 it had three.
    let (now, _, code) = jazmin(&["count", VERSIONED]);
    assert_eq!((code, now.trim()), (0, "{\"count\":5}"), "{now}");
    let (then, _, code) = jazmin(&["count", VERSIONED, "--as-of", "0"]);
    assert_eq!((code, then.trim()), (0, "{\"count\":3}"), "{then}");
}

#[test]
fn as_of_past_the_newest_version_is_a_validation_error() {
    let (_, err, code) = jazmin(&["versions", VERSIONED, "--as-of", "9"]);
    assert_eq!(code, 6, "{err}");
    assert!(err.contains("\"kind\":\"validation\""), "{err}");
}

#[test]
fn as_of_that_is_not_a_number_is_a_usage_error() {
    let (_, err, code) = jazmin(&["count", VERSIONED, "--as-of", "soon"]);
    assert_eq!(code, 64, "{err}");
}

#[test]
fn query_exports_a_shape_as_json_and_xml() {
    let dir = scratch("shape");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,name\n1,Ann\n2,Bo\n").unwrap();
    let jzm = dir.join("t.jzm");
    let shape = dir.join("shape.json");
    std::fs::write(&shape, r#"{"$rows":{"id":"id","name":"name"}}"#).unwrap();
    let (jzm, csv, shape) = (jzm.to_str().unwrap(), csv.to_str().unwrap(), shape.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);

    let (json, err, code) = jazmin(&["query", jzm, "--shape-file", shape, "--format", "json"]);
    assert_eq!(code, 0, "{err}");
    assert!(json.contains("\"name\":\"Ann\"") && json.trim_start().starts_with('['), "{json}");

    let (xml, _, code) = jazmin(&["query", jzm, "--shape-file", shape, "--format", "xml", "--root", "people"]);
    assert_eq!(code, 0);
    assert!(xml.contains("<people>") && xml.contains("<name>Ann</name>"), "{xml}");

    // A shape is exported as json or xml only.
    assert_eq!(jazmin(&["query", jzm, "--shape-file", shape, "--format", "csv"]).2, 64);
}

#[test]
fn query_a_missing_saved_shape_is_a_validation_error() {
    let (_, _, code) = jazmin(&["query", PLAIN, "--shape", "no-such-shape"]);
    assert_eq!(code, 6);
}

#[test]
fn get_gives_one_row_object() {
    let dir = scratch("get");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,country\n1,ZA\n2,BW\n3,NA\n").unwrap();
    let jzm = dir.join("t.jzm");
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);

    let (out, err, code) = jazmin(&["get", jzm, "--row", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.trim_start().starts_with('{') && out.contains("\"country\":\"BW\""), "{out}");

    // --select narrows the columns; a position past the end is a validation error; no --row is a usage error.
    assert!(jazmin(&["get", jzm, "--row", "1", "--select", "country"]).0.contains("\"country\":\"BW\""));
    assert_eq!(jazmin(&["get", jzm, "--row", "9"]).2, 6);
    assert_eq!(jazmin(&["get", jzm]).2, 64);
}

#[test]
fn check_reports_the_sections() {
    let (out, _, code) = jazmin(&["check", PLAIN]);
    assert_eq!(code, 0);
    assert!(out.contains("\"sections\""), "{out}");
}

#[test]
fn verify_an_unsigned_file_says_none() {
    let (out, _, code) = jazmin(&["verify", PLAIN]);
    assert_eq!(code, 0);
    assert!(out.contains("\"status\":\"none\""), "{out}");
}

#[test]
fn an_encrypted_file_without_a_key_is_a_key_error() {
    let (_, err, code) = jazmin(&["inspect", ENCRYPTED]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("\"kind\":\"key\""), "{err}");
}

#[test]
fn an_unknown_command_is_a_usage_error() {
    let (_, err, code) = jazmin(&["frobnicate"]);
    assert_eq!(code, 64);
    assert!(err.contains("\"kind\":\"usage\""), "{err}");
}

#[test]
fn there_is_no_bare_key_option_for_a_secret() {
    // A key must come from a file, an environment variable or stdin, never a plain --key on the command line.
    let (_, _, code) = jazmin(&["count", PLAIN, "--key", "jzk1-whatever"]);
    assert_eq!(code, 64);
}

#[test]
fn keygen_makes_a_key_and_an_access_key() {
    let (key, _, code) = jazmin(&["keygen"]);
    assert_eq!(code, 0);
    assert!(key.trim().starts_with("jzk1-"), "{key}");

    // An access key from that owner key, passed as a secret through the environment.
    let output = Command::new(env!("CARGO_BIN_EXE_jazmin"))
        .args(["keygen", "--access", "--owner-key-env", "JAZMIN_TEST_OWNER"])
        .env("JAZMIN_TEST_OWNER", key.trim())
        .output()
        .expect("run jazmin");
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stdout).trim().starts_with("jza1-"));
}

// --- the write surface: create, append, compact, convert ---

/// A unique scratch folder for one test, removed and made fresh.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("jazmin-cli-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

#[test]
fn create_from_csv_then_read_back() {
    let dir = scratch("create-csv");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,country,score\n1,ZA,50\n2,BW,70\n").unwrap();
    let jzm = dir.join("out.jzm");
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());

    let (out, err, code) = jazmin(&["create", jzm, "--from", csv]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"rows\":2"), "{out}");

    let (count, _, code) = jazmin(&["count", jzm]);
    assert_eq!(code, 0);
    assert!(count.contains("\"count\":2"), "{count}");

    let (rows, _, _) = jazmin(&["query", jzm]);
    assert_eq!(rows.lines().count(), 2, "{rows}");
}

#[test]
fn create_from_a_spec_encrypted_with_a_password() {
    let dir = scratch("create-spec");
    let spec = dir.join("spec.json");
    std::fs::write(
        &spec,
        r#"{"columns":[{"name":"country","type":"string","nullable":false},{"name":"people","type":"int"}],
            "rows":[{"country":"BW","people":"100"},{"country":"NA","people":"200"}],
            "sortedBy":["country"],"metadata":{"note":"hi"}}"#,
    )
    .unwrap();
    let jzm = dir.join("s.jzm");
    let (jzm, spec) = (jzm.to_str().unwrap(), spec.to_str().unwrap());

    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_jazmin"))
            .args(args)
            .env("JZ_PW", "hunter2")
            .output()
            .expect("run jazmin");
        (String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code().unwrap_or(-1))
    };

    let (_, code) = run(&["create", jzm, "--spec", spec, "--password-env", "JZ_PW"]);
    assert_eq!(code, 0);

    // Without the password it is a key error; with it the rows come back, in the declared order.
    let (_, _, code) = jazmin(&["query", jzm]);
    assert_eq!(code, 2);
    let (rows, code) = run(&["query", jzm, "--password-env", "JZ_PW"]);
    assert_eq!(code, 0);
    assert_eq!(rows.lines().count(), 2, "{rows}");
    assert!(rows.lines().next().unwrap().contains("BW"), "{rows}");
}

#[test]
fn a_key_in_a_spec_is_a_usage_error() {
    let dir = scratch("spec-key");
    let spec = dir.join("bad.json");
    std::fs::write(&spec, r#"{"key":"jzk1-x","columns":[{"name":"a","type":"int"}],"rows":[]}"#).unwrap();
    let jzm = dir.join("b.jzm");
    let (_, err, code) = jazmin(&["create", jzm.to_str().unwrap(), "--spec", spec.to_str().unwrap()]);
    assert_eq!(code, 64, "{err}");
    assert!(!jzm.exists(), "no file is left");
}

#[test]
fn create_needs_a_source() {
    let dir = scratch("create-none");
    let (_, _, code) = jazmin(&["create", dir.join("x.jzm").to_str().unwrap()]);
    assert_eq!(code, 64);
}

#[test]
fn create_rejects_a_kdf_iteration_count_beyond_32_bits() {
    // 4_294_968_960 = u32::MAX + 1665. The old code cast the parsed u64 to u32, so it silently wrapped to 1664 and
    // wrote a near-minimum KDF cost: a secret-strength parameter quietly weakened. It must be refused, not truncated.
    let dir = scratch("kdf-overflow");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id\n1\n").unwrap();
    let jzm = dir.join("out.jzm");
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());

    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_jazmin"))
            .args(args)
            .env("JZ_PW", "hunter2")
            .output()
            .expect("run jazmin");
        (String::from_utf8_lossy(&output.stderr).into_owned(), output.status.code().unwrap_or(-1))
    };

    let (err, code) = run(&["create", jzm, "--from", csv, "--password-env", "JZ_PW", "--kdf-iterations", "4294968960"]);
    assert_eq!(code, 64, "{err}");
    assert!(err.contains("\"kind\":\"usage\""), "{err}");
    assert!(
        !std::path::Path::new(jzm).exists(),
        "no file should be written when the option is refused: {err}"
    );

    // A value inside the 32-bit range (and the format's accepted 1000..=10_000_000) still works.
    let (err, code) = run(&["create", jzm, "--from", csv, "--password-env", "JZ_PW", "--kdf-iterations", "250000"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn create_rejects_a_stored_file_too_large_to_allocate() {
    // A crafted spec asks for a repeated stored file of 10^18 bytes. The tool must refuse it with a clean usage
    // error and leave no file, not try to allocate it and abort - which would bypass the exit-code contract.
    let dir = scratch("huge-stored-file");
    let spec = dir.join("spec.json");
    std::fs::write(
        &spec,
        r#"{"columns":[{"name":"a","type":"int"}],"rows":[],
            "files":[{"path":"big.bin","content":{"repeat":"AA==","size":1e18}}]}"#,
    )
    .unwrap();
    let jzm = dir.join("huge.jzm");
    let (_, err, code) = jazmin(&["create", jzm.to_str().unwrap(), "--spec", spec.to_str().unwrap()]);
    assert_eq!(code, 64, "{err}");
    assert!(err.contains("\"kind\":\"usage\""), "{err}");
    assert!(!jzm.exists(), "no file is left");
}

#[test]
fn append_adds_rows() {
    let dir = scratch("append");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,country,score\n1,ZA,50\n2,BW,70\n").unwrap();
    let more = dir.join("more.json");
    std::fs::write(&more, r#"[{"id":3,"country":"NA","score":90}]"#).unwrap();
    let jzm = dir.join("out.jzm");
    let (jzm, csv, more) = (jzm.to_str().unwrap(), csv.to_str().unwrap(), more.to_str().unwrap());

    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);
    let (out, err, code) = jazmin(&["append", jzm, "--from", more]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"inserted\":1"), "{out}");
    assert!(jazmin(&["count", jzm]).0.contains("\"count\":3"));
}

#[test]
fn compact_reports_the_sizes() {
    let dir = scratch("compact");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "a\n1\n2\n3\n").unwrap();
    let jzm = dir.join("c.jzm");
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);
    let (out, err, code) = jazmin(&["compact", jzm]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"bytesBefore\":") && out.contains("\"bytesAfter\":"), "{out}");
}

#[test]
fn convert_imports_and_exports() {
    let dir = scratch("convert");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,country\n1,ZA\n2,BW\n").unwrap();
    let jzm = dir.join("mid.jzm");
    let back = dir.join("back.csv");
    let (csv, jzm, back) = (csv.to_str().unwrap(), jzm.to_str().unwrap(), back.to_str().unwrap());

    assert_eq!(jazmin(&["convert", csv, jzm]).2, 0);
    assert_eq!(jazmin(&["convert", jzm, back]).2, 0);
    let text = std::fs::read_to_string(back).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}"); // header + two rows
}

#[test]
fn convert_between_two_data_files_is_a_usage_error() {
    let dir = scratch("convert-bad");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "a\n1\n").unwrap();
    let (_, _, code) = jazmin(&["convert", csv.to_str().unwrap(), dir.join("out.json").to_str().unwrap()]);
    assert_eq!(code, 64);
}

// --- the management surface: update, write-changes, apply-changes ---

/// Runs `jazmin` with some environment variables set, returning (stdout, stderr, exit code).
fn jazmin_env(args: &[&str], env: &[(&str, &str)]) -> (String, String, i32) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_jazmin"));
    command.args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("run jazmin");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

#[test]
fn update_deletes_rows_by_a_filter() {
    let dir = scratch("update-delete");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,country,score\n1,ZA,50\n2,BW,70\n").unwrap();
    let jzm = dir.join("u.jzm");
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);

    let (out, err, code) = jazmin(&["update", jzm, "--delete", r#"{"country":"BW"}"#]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"deleted\":1"), "{out}");
    assert!(jazmin(&["count", jzm]).0.contains("\"count\":1"), "one row left");
}

#[test]
fn update_needs_a_change() {
    let dir = scratch("update-none");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "a\n1\n").unwrap();
    let jzm = dir.join("u.jzm");
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);
    let (_, _, code) = jazmin(&["update", jzm]);
    assert_eq!(code, 64);
}

#[test]
fn a_grant_key_in_a_spec_must_name_an_env_or_a_file() {
    // A shared file's grant key is a secret: a literal value in the spec is refused, and no file is left.
    let dir = scratch("grant-literal");
    let spec = dir.join("spec.json");
    std::fs::write(
        &spec,
        r#"{"columns":[{"name":"a","type":"int","nullable":false}],"rows":[{"a":"1"}],
            "access":{"grants":[{"key":"jza1-not-a-reference"}]}}"#,
    )
    .unwrap();
    let jzm = dir.join("g.jzm");
    let (_, err, code) = jazmin_env(
        &["create", jzm.to_str().unwrap(), "--spec", spec.to_str().unwrap(), "--key-env", "OWNER"],
        &[("OWNER", "ignored")],
    );
    assert_eq!(code, 64, "{err}");
    assert!(!jzm.exists(), "no file is left");
}

#[test]
fn the_change_file_flow() {
    // A reader's key proposes a change; the owner applies it (spec 7.9). The owner makes a shared file whose one
    // editable column a granted key may change, that key writes a change file, and the owner applies it.
    let dir = scratch("changes");
    let (owner, _, code) = jazmin(&["keygen"]);
    assert_eq!(code, 0);
    let owner = owner.trim().to_owned();
    let (access, _, code) = jazmin_env(&["keygen", "--access", "--owner-key-env", "OWNER"], &[("OWNER", &owner)]);
    assert_eq!(code, 0);
    let access = access.trim().to_owned();

    // A shared file: id identifies a row, note may be changed, and the access key is granted it all.
    let spec = dir.join("spec.json");
    std::fs::write(
        &spec,
        r#"{"columns":[{"name":"id","type":"int","nullable":false},{"name":"note","type":"string"}],
            "rows":[{"id":"1","note":"old"},{"id":"2","note":"keep"}],
            "edit":{"key":["id"],"columns":["note"]},
            "access":{"grants":[{"key":{"env":"ACCESS"}}]}}"#,
    )
    .unwrap();
    let jzm = dir.join("doc.jzm");
    let (jzm, spec) = (jzm.to_str().unwrap(), spec.to_str().unwrap());
    let env = [("OWNER", owner.as_str()), ("ACCESS", access.as_str())];
    assert_eq!(jazmin_env(&["create", jzm, "--spec", spec, "--key-env", "OWNER"], &env).2, 0);

    // The granted key proposes a change to row 1's note.
    let changes = dir.join("changes.json");
    std::fs::write(&changes, r#"{"update":[{"id":"1","note":"new"}]}"#).unwrap();
    let change = dir.join("change.jzc");
    let (out, err, code) = jazmin_env(
        &[
            "write-changes",
            jzm,
            "--changes",
            changes.to_str().unwrap(),
            "--out",
            change.to_str().unwrap(),
            "--key-env",
            "ACCESS",
        ],
        &env,
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"change\""), "{out}");

    // The owner applies it: one row updated, and the note is now 'new'.
    let (out, err, code) = jazmin_env(&["apply-changes", jzm, "--change", change.to_str().unwrap(), "--key-env", "OWNER"], &env);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"updated\":1"), "{out}");

    let (rows, _, code) = jazmin_env(&["query", jzm, "--key-env", "OWNER"], &env);
    assert_eq!(code, 0);
    assert!(rows.contains("\"new\"") && !rows.contains("\"old\""), "{rows}");
}

#[test]
fn write_changes_needs_an_out_file() {
    let dir = scratch("wc-no-out");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,note\n1,x\n").unwrap();
    let jzm = dir.join("w.jzm");
    let changes = dir.join("ch.json");
    std::fs::write(&changes, r#"{"update":[]}"#).unwrap();
    let (jzm, csv) = (jzm.to_str().unwrap(), csv.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);
    let (_, _, code) = jazmin(&["write-changes", jzm, "--changes", changes.to_str().unwrap()]);
    assert_eq!(code, 64);
}

#[test]
fn apply_changes_needs_a_change_file() {
    let (_, _, code) = jazmin(&["apply-changes", PLAIN]);
    assert_eq!(code, 64);
}

// --- stored files, unlock tokens and key rotation ---

#[test]
fn put_get_and_list_a_stored_file() {
    let dir = scratch("files");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "id,note\n1,x\n").unwrap();
    let jzm = dir.join("doc.jzm");
    let asset = dir.join("asset.txt");
    std::fs::write(&asset, "hello stored file\n").unwrap();
    let got = dir.join("got.txt");
    let (jzm, csv, asset, got) = (jzm.to_str().unwrap(), csv.to_str().unwrap(), asset.to_str().unwrap(), got.to_str().unwrap());
    assert_eq!(jazmin(&["create", jzm, "--from", csv]).2, 0);

    let (out, err, code) = jazmin(&["put-file", jzm, "--path", "assets/a.txt", "--from", asset, "--media-type", "text/plain"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"stored\":\"assets/a.txt\""), "{out}");

    let (list, _, code) = jazmin(&["list-files", jzm]);
    assert_eq!(code, 0);
    assert!(list.contains("assets/a.txt") && list.contains("text/plain"), "{list}");

    let (bytes, _, code) = jazmin(&["get-file", jzm, "--path", "assets/a.txt"]);
    assert_eq!(code, 0);
    assert_eq!(bytes, "hello stored file\n", "stdout is the stored bytes");

    assert_eq!(jazmin(&["get-file", jzm, "--path", "assets/a.txt", "--out", got]).2, 0);
    assert_eq!(std::fs::read_to_string(got).unwrap(), "hello stored file\n");
}

#[test]
fn get_file_needs_a_path() {
    let dir = scratch("getfile-none");
    let csv = dir.join("in.csv");
    std::fs::write(&csv, "a\n1\n").unwrap();
    let jzm = dir.join("d.jzm");
    assert_eq!(jazmin(&["create", jzm.to_str().unwrap(), "--from", csv.to_str().unwrap()]).2, 0);
    let (_, _, code) = jazmin(&["get-file", jzm.to_str().unwrap()]);
    assert_eq!(code, 64);
}

#[test]
fn rotate_key_changes_the_key() {
    let dir = scratch("rotate-key");
    let (k1, _, _) = jazmin(&["keygen"]);
    let (k2, _, _) = jazmin(&["keygen"]);
    let (k1, k2) = (k1.trim().to_owned(), k2.trim().to_owned());
    let spec = dir.join("spec.json");
    std::fs::write(&spec, r#"{"columns":[{"name":"id","type":"int","nullable":false}],"rows":[{"id":"1"}]}"#).unwrap();
    let jzm = dir.join("k.jzm");
    let (jzm, spec) = (jzm.to_str().unwrap(), spec.to_str().unwrap());
    let env = [("K1", k1.as_str()), ("K2", k2.as_str())];
    assert_eq!(jazmin_env(&["create", jzm, "--spec", spec, "--key-env", "K1"], &env).2, 0);

    let (out, err, code) = jazmin_env(&["rotate-key", jzm, "--key-env", "K1", "--new-key-env", "K2"], &env);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"bytes\":"), "{out}");

    assert_eq!(jazmin_env(&["count", jzm, "--key-env", "K1"], &env).2, 2, "the old key no longer opens it");
    assert_eq!(jazmin_env(&["count", jzm, "--key-env", "K2"], &env).2, 0, "the new key opens it");
}

#[test]
fn rotate_key_needs_a_new_secret() {
    let dir = scratch("rotate-key-none");
    let (k1, _, _) = jazmin(&["keygen"]);
    let spec = dir.join("spec.json");
    std::fs::write(&spec, r#"{"columns":[{"name":"id","type":"int","nullable":false}],"rows":[]}"#).unwrap();
    let jzm = dir.join("k.jzm");
    let (jzm, spec) = (jzm.to_str().unwrap(), spec.to_str().unwrap());
    let env = [("K1", k1.trim())];
    assert_eq!(jazmin_env(&["create", jzm, "--spec", spec, "--key-env", "K1"], &env).2, 0);
    // No --new-key / --new-password: the core refuses (a validation error, not a crash).
    let (_, _, code) = jazmin_env(&["rotate-key", jzm, "--key-env", "K1"], &env);
    assert_eq!(code, 6);
}

#[test]
fn rotate_owner_key_gives_new_keys_and_retires_the_old() {
    let dir = scratch("rotate-owner");
    let (owner, _, _) = jazmin(&["keygen"]);
    let owner = owner.trim().to_owned();
    let (access, _, _) = jazmin_env(&["keygen", "--access", "--owner-key-env", "O"], &[("O", &owner)]);
    let access = access.trim().to_owned();
    let spec = dir.join("s.json");
    std::fs::write(
        &spec,
        r#"{"columns":[{"name":"ward","type":"string","nullable":false},{"name":"v","type":"int"}],
            "rows":[{"ward":"W1","v":"1"}],
            "access":{"partitionBy":"ward","grants":[{"key":{"env":"ACC"}}]}}"#,
    )
    .unwrap();
    let jzm = dir.join("s.jzm");
    let (jzm, spec) = (jzm.to_str().unwrap(), spec.to_str().unwrap());
    let env = [("O", owner.as_str()), ("ACC", access.as_str())];
    assert_eq!(jazmin_env(&["create", jzm, "--spec", spec, "--key-env", "O"], &env).2, 0);

    let (out, err, code) = jazmin_env(&["rotate-owner-key", jzm, "--key-env", "O"], &env);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"ownerKey\":\"jzk1-") && out.contains("\"key\":\"jza1-"), "{out}");
    // The old owner key no longer opens the new version.
    assert_eq!(jazmin_env(&["count", jzm, "--key-env", "O"], &env).2, 2);
}

#[test]
fn keygen_makes_unlock_tokens() {
    let (u, _, code) = jazmin(&["keygen", "--unlock-token"]);
    assert_eq!(code, 0);
    assert!(u.trim().starts_with("jzu1-"), "{u}");
    let (f, _, code) = jazmin(&["keygen", "--file-unlock-token"]);
    assert_eq!(code, 0);
    assert!(f.trim().starts_with("jzf1-"), "{f}");
    // Two kinds at once is a usage error.
    assert_eq!(jazmin(&["keygen", "--access", "--unlock-token"]).2, 64);
}

#[test]
fn an_online_key_needs_an_unlock_token_the_owner_issues() {
    let dir = scratch("online-token");
    let (owner, _, _) = jazmin(&["keygen"]);
    let owner = owner.trim().to_owned();
    let (access, _, _) = jazmin_env(&["keygen", "--access", "--owner-key-env", "O"], &[("O", &owner)]);
    let access = access.trim().to_owned();
    let (token, _, _) = jazmin(&["keygen", "--unlock-token"]);
    let token = token.trim().to_owned();
    // A shared file whose one grant is online: the access key opens it only with an unlock token.
    let spec = dir.join("s.json");
    std::fs::write(
        &spec,
        r#"{"columns":[{"name":"ward","type":"string","nullable":false},{"name":"v","type":"int"}],
            "rows":[{"ward":"W1","v":"1"}],
            "access":{"partitionBy":"ward","grants":[{"key":{"env":"ACC"},"unlockToken":{"env":"TOK"}}]}}"#,
    )
    .unwrap();
    let jzm = dir.join("s.jzm");
    let (jzm, spec) = (jzm.to_str().unwrap(), spec.to_str().unwrap());
    let env = [("O", owner.as_str()), ("ACC", access.as_str()), ("TOK", token.as_str())];
    assert_eq!(jazmin_env(&["create", jzm, "--spec", spec, "--key-env", "O"], &env).2, 0);

    // Without a token, the online key is refused (exit 3, unlock required).
    assert_eq!(jazmin_env(&["count", jzm, "--key-env", "ACC"], &env).2, 3);

    // The owner issues the token for the access key; the key then reads with it.
    let (issued, err, code) = jazmin_env(&["issue-unlock-token", jzm, "--key-env", "O", "--access-key-env", "ACC"], &env);
    assert_eq!(code, 0, "{err}");
    assert!(issued.trim().starts_with("jzu1-"), "{issued}");

    let (listed, _, code) = jazmin_env(&["list-unlock-tokens", jzm, "--key-env", "O"], &env);
    assert_eq!(code, 0);
    assert!(listed.contains("jzu1-"), "{listed}");

    let read = [("ACC", access.as_str()), ("TK", issued.trim())];
    let (count, _, code) = jazmin_env(&["count", jzm, "--key-env", "ACC", "--unlock-token-env", "TK"], &read);
    assert_eq!(code, 0, "the issued token opens the online key");
    assert!(count.contains("\"count\":1"), "{count}");
}

#[test]
fn issue_unlock_token_needs_an_access_key() {
    // The owner key is given (so resolution passes) but no access key: a usage error before any work.
    let (_, _, code) = jazmin_env(&["issue-unlock-token", PLAIN, "--key-env", "O"], &[("O", "jzk1-whatever")]);
    assert_eq!(code, 64);
}

#[test]
fn issue_file_unlock_token_needs_a_lock() {
    let (_, _, code) = jazmin(&["issue-file-unlock-token", PLAIN, "--key-env", "NOPE"]);
    assert_eq!(code, 64);
}
