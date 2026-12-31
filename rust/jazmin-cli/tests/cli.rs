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
