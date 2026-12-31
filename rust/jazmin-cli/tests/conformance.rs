//! The command-line tool as a writer in the conformance suite (spec/conformance/README.md, "Writing"). For each
//! `write`-level case the tool writes the file with `jazmin create --spec`, and reads it back with `jazmin check`;
//! a case the writer must refuse is run and expected to fail with the validation status, leaving no file.
//!
//! With `JAZMIN_WRITTEN` set to a folder, the files are kept in `<folder>/cli`, and the JavaScript and .NET tests
//! read every case's checks on that folder (the CI job "Core writes, JavaScript and .NET read"). The tool writes the
//! `write` level only for now: the `sequences` level needs the management surface (change files, locks, grants),
//! which is a later slice, and the readers claim a level from a folder only when it holds that level's files.
//!
//! The tool takes a key or a password as a secret (env here), never in the spec, so the driver strips them from the
//! `write` object and passes them with `--key-env` / `--password-env`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use jazmin::Json;

const BIN: &str = env!("CARGO_BIN_EXE_jazmin");

fn spec_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec")
}

fn read_json(path: &Path) -> Json {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    Json::parse(&text).unwrap_or_else(|| panic!("{} is not JSON", path.display()))
}

/// Follows one step of a JSON Pointer (RFC 6901) into an object or an array.
fn step<'a>(value: &'a Json, part: &str) -> Option<&'a Json> {
    let part = part.replace("~1", "/").replace("~0", "~");
    match value {
        Json::Object(_) => value.get(&part),
        Json::Array(items) => part.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
}

/// Resolves `{ "$ref": "<file>#<pointer>" }` anywhere in a value: a value kept under `spec/`, read and pointed into,
/// itself resolved (nested refs). Everything else is copied, its members and items resolved.
fn resolve(value: &Json) -> Json {
    if let Json::Object(members) = value {
        if let [(name, target)] = members.as_slice() {
            if name == "$ref" {
                let reference = target.as_str().expect("a $ref is text");
                let (file, pointer) = reference.split_once('#').unwrap_or((reference, ""));
                let mut found = read_json(&spec_dir().join(file));
                for part in pointer.split('/').skip(1).filter(|p| !p.is_empty()) {
                    found = step(&found, part).unwrap_or_else(|| panic!("{reference}: nothing at /{part}")).clone();
                }
                return resolve(&found);
            }
        }
        return Json::Object(members.iter().map(|(name, value)| (name.clone(), resolve(value))).collect());
    }
    if let Json::Array(items) = value {
        return Json::Array(items.iter().map(resolve).collect());
    }
    value.clone()
}

/// The write object without `key` and `password` (given as secrets instead), as the spec file the tool reads.
fn spec_without_secrets(write: &Json) -> Json {
    let Json::Object(members) = write else { panic!("a write is an object") };
    Json::Object(members.iter().filter(|(name, _)| name != "key" && name != "password").cloned().collect())
}

fn written_name(id: &str) -> String {
    format!("{}.jzm", id.replace('/', "--"))
}

/// Runs the tool, returning its exit code. Secrets are passed by env, never on the command line.
fn run(args: &[&str], secrets: &[(&str, &str)]) -> i32 {
    let mut command = Command::new(BIN);
    command.args(args);
    for (env, value) in secrets {
        command.env(env, value);
    }
    let output = command.output().expect("the tool runs");
    output.status.code().unwrap_or(-1)
}

#[test]
fn the_write_level() {
    let dir = match std::env::var_os("JAZMIN_WRITTEN") {
        Some(root) => PathBuf::from(root).join("cli"),
        None => std::env::temp_dir().join(format!("jazmin-cli-conformance-{}", std::process::id())),
    };
    fs::create_dir_all(&dir).unwrap();
    let specs = std::env::temp_dir().join(format!("jazmin-cli-specs-{}", std::process::id()));
    fs::create_dir_all(&specs).unwrap();

    let cases_dir = spec_dir().join("conformance/cases/write");
    let mut groups: Vec<PathBuf> = fs::read_dir(&cases_dir).unwrap().map(|e| e.unwrap().path()).collect();
    groups.sort();

    let (mut cases, mut failures) = (0usize, Vec::<String>::new());
    for group in groups {
        let data = read_json(&group);
        for case in data.get("cases").and_then(Json::as_array).expect("a case file has cases") {
            cases += 1;
            let id = case.get("id").and_then(Json::as_str).expect("a case has an id");
            let write = resolve(case.get("write").expect("a write case has 'write'"));
            let out = dir.join(written_name(id));
            let _ = fs::remove_file(&out);

            // The key or the password, resolved; passed by env, and stripped from the spec file the tool reads.
            let key = write.get("key").and_then(Json::as_str).map(str::to_owned);
            let password = write.get("password").and_then(Json::as_str).map(str::to_owned);
            let spec_path = specs.join(written_name(id)).with_extension("json");
            fs::create_dir_all(spec_path.parent().unwrap()).unwrap();
            fs::write(&spec_path, spec_without_secrets(&write).to_string()).unwrap();

            // The secrets to pass by env, and the flags that name them. A case may give a key, a password, or (to be
            // refused) both.
            let mut secrets: Vec<(&str, &str)> = Vec::new();
            let mut secret_flags: Vec<&str> = Vec::new();
            if let Some(key) = &key {
                secrets.push(("JAZMIN_CLI_KEY", key.as_str()));
                secret_flags.extend(["--key-env", "JAZMIN_CLI_KEY"]);
            }
            if let Some(password) = &password {
                secrets.push(("JAZMIN_CLI_PASSWORD", password.as_str()));
                secret_flags.extend(["--password-env", "JAZMIN_CLI_PASSWORD"]);
            }

            let out_str = out.to_string_lossy().into_owned();
            let spec_str = spec_path.to_string_lossy().into_owned();
            let mut args = vec!["create", &out_str, "--spec", &spec_str];
            args.extend(secret_flags.iter().copied());
            let code = run(&args, &secrets);

            match case.get("expect") {
                // A refused write: the tool fails with the validation status (6) and leaves no file (spec 11).
                Some(_) => {
                    if code != 6 {
                        failures.push(format!("{id}: refused write exited {code}, not 6 (validation)"));
                    }
                    if out.exists() {
                        failures.push(format!("{id}: a refused write left a file"));
                    }
                }
                None => {
                    if code != 0 {
                        failures.push(format!("{id}: create exited {code}"));
                        continue;
                    }
                    // Read it back with the tool's own reader, to catch a writer that writes what it cannot read. A
                    // file is encrypted by a key or a password, not both, so the same secrets open it.
                    let mut check = vec!["check", &out_str];
                    check.extend(secret_flags.iter().copied());
                    let checked = run(&check, &secrets);
                    if checked != 0 {
                        failures.push(format!("{id}: the tool could not read back what it wrote (check exited {checked})"));
                    }
                }
            }
        }
    }

    let _ = fs::remove_dir_all(&specs);
    assert!(cases > 0, "the write level has cases");
    assert!(
        failures.is_empty(),
        "{} of {cases} write cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
