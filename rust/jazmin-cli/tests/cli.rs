//! The command-line tool, driven as a user or an agent would: run the binary, check its stdout, stderr and exit
//! code. The fixtures are the published test files in `spec/fixtures` (made up on purpose).

use std::process::Command;

const PLAIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/browser-plain.jzm");
const ENCRYPTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/browser-files-key.jzm");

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
