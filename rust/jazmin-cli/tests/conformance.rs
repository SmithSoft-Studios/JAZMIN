//! The command-line tool as a writer in the conformance suite (spec/conformance/README.md, "Writing").
//!
//! For each `write`-level case the tool writes the file with `jazmin create --spec`. For each `sequences`-level case
//! it writes the initial file the same way and then drives the steps through `argv`: `append` and `update` with a
//! spec, the change-file flow `write-changes` / `apply-changes`, and the writer lock a `hold` / `release` makes
//! beside the file (the runner makes the lock file itself, as another writer on another computer would). A step the
//! writer must refuse is run and expected to fail, leaving the file as it was.
//!
//! With `JAZMIN_WRITTEN` set to a folder, the files are kept in `<folder>/cli`, and the JavaScript and .NET tests
//! read every case's checks on that folder (the CI job "Core writes, JavaScript and .NET read"): what the tool
//! writes is read, unchanged, by the reference libraries, at both the `write` and `sequences` levels.
//!
//! Secrets never go in the spec or on the command line (design §5): a file's own key or password is passed with
//! `--key-env` / `--password-env`, and a shared file's grant keys, lock passwords and revoked keys are rewritten in
//! the spec to name an environment variable (`{"env":"NAME"}`) that the runner sets.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use jazmin::Json;

const BIN: &str = env!("CARGO_BIN_EXE_jazmin");
const KEY_ENV: &str = "JAZMIN_CLI_KEY";
const PASSWORD_ENV: &str = "JAZMIN_CLI_PASSWORD";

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

/// The environment variables the tool reads its secrets from: a file's own key and password under fixed names, and a
/// shared file's grant keys, lock passwords, revoked keys and change senders under generated names, one per value.
#[derive(Default)]
struct Secrets {
    env: Vec<(String, String)>,
    by_value: HashMap<String, String>,
}

impl Secrets {
    /// The name of the environment variable holding `value`, adding one (`JAZMIN_S<n>`) the first time.
    fn env_for(&mut self, value: &str) -> String {
        if let Some(name) = self.by_value.get(value) {
            return name.clone();
        }
        let name = format!("JAZMIN_S{}", self.env.len());
        self.env.push((name.clone(), value.to_owned()));
        self.by_value.insert(value.to_owned(), name.clone());
        name
    }

    fn set(&mut self, name: &str, value: &str) {
        self.env.push((name.to_owned(), value.to_owned()));
    }

    fn env(&self) -> Vec<(&str, &str)> {
        self.env.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect()
    }
}

/// A secret value rewritten to `{"env":"NAME"}`, the form the tool reads it from (never the value itself).
fn env_ref(value: &str, secrets: &mut Secrets) -> Json {
    Json::Object(vec![("env".to_owned(), Json::String(secrets.env_for(value)))])
}

/// A grant with its key and, if online, its unlock token rewritten to name an environment variable.
fn ext_grant(grant: &Json, secrets: &mut Secrets) -> Json {
    let Json::Object(members) = grant else { return grant.clone() };
    Json::Object(
        members
            .iter()
            .map(|(name, value)| match (name.as_str(), value.as_str()) {
                ("key" | "unlockToken", Some(secret)) => (name.clone(), env_ref(secret, secrets)),
                _ => (name.clone(), value.clone()),
            })
            .collect(),
    )
}

/// A lock with its password and, if online, its unlock token rewritten to name an environment variable.
fn ext_lock(lock: &Json, secrets: &mut Secrets) -> Json {
    let Json::Object(members) = lock else { return lock.clone() };
    Json::Object(
        members
            .iter()
            .map(|(name, value)| match (name.as_str(), value.as_str()) {
                ("password" | "unlockToken", Some(secret)) => (name.clone(), env_ref(secret, secrets)),
                _ => (name.clone(), value.clone()),
            })
            .collect(),
    )
}

/// A write object or a step, with every secret it carries rewritten to name an environment variable, and the file's
/// own `key`/`password` dropped (passed with `--key-env`/`--password-env` instead).
fn externalize(spec: &Json, secrets: &mut Secrets) -> Json {
    let Json::Object(members) = spec else { return spec.clone() };
    let mut out = Vec::new();
    for (name, value) in members {
        match name.as_str() {
            "key" | "password" => {} // the file's own secret: given as --key-env / --password-env.
            "access" => out.push((name.clone(), ext_access(value, secrets))),
            "grants" => out.push((name.clone(), map_array(value, |g| ext_grant(g, secrets)))),
            "locks" => out.push((name.clone(), map_array(value, |l| ext_lock(l, secrets)))),
            "revoke" => out.push((
                name.clone(),
                map_array(value, |k| k.as_str().map(|s| env_ref(s, secrets)).unwrap_or_else(|| k.clone())),
            )),
            _ => out.push((name.clone(), value.clone())),
        }
    }
    Json::Object(out)
}

/// The access object with the keys of its grants rewritten to name environment variables.
fn ext_access(access: &Json, secrets: &mut Secrets) -> Json {
    let Json::Object(members) = access else { return access.clone() };
    Json::Object(
        members
            .iter()
            .map(|(name, value)| match name.as_str() {
                "grants" => (name.clone(), map_array(value, |g| ext_grant(g, secrets))),
                _ => (name.clone(), value.clone()),
            })
            .collect(),
    )
}

fn map_array(value: &Json, f: impl FnMut(&Json) -> Json) -> Json {
    match value {
        Json::Array(items) => Json::Array(items.iter().map(f).collect()),
        other => other.clone(),
    }
}

fn written_name(id: &str) -> String {
    format!("{}.jzm", id.replace('/', "--"))
}

/// The exit code of an error kind (design §6), for a step that must fail with a named kind.
fn code_of(kind: &str) -> i32 {
    match kind {
        "format" => 1,
        "key" => 2,
        "unlockRequired" => 3,
        "accessExpired" => 4,
        "fileLocked" => 5,
        "validation" => 6,
        "unsupported" => 7,
        "io" => 8,
        _ => -1,
    }
}

/// Runs the tool with the given secrets in its environment, returning its exit code and its stdout.
fn run(args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
    let mut command = Command::new(BIN);
    command.args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("the tool runs");
    (output.status.code().unwrap_or(-1), String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The flags that name the file's own key and/or password, for every step and the final read-back.
fn file_secret_flags<'a>(key: Option<&str>, password: Option<&str>) -> Vec<&'a str> {
    let mut flags = Vec::new();
    if key.is_some() {
        flags.extend(["--key-env", KEY_ENV]);
    }
    if password.is_some() {
        flags.extend(["--password-env", PASSWORD_ENV]);
    }
    flags
}

/// A step the writer must refuse leaves the file as it was and nothing of its own beside it (spec 11): the bytes
/// unchanged, no half-written temp file, and a lock file only if a `hold` made it (kept with the bytes it was given).
fn refusal_kept(out: &Path, before: &[u8], held: Option<&str>) -> Result<(), String> {
    if fs::read(out).map_err(|e| e.to_string())? != before {
        return Err("the refused step changed the file".to_owned());
    }
    let base = out.file_name().expect("a file name").to_string_lossy().into_owned();
    let lock_name = format!("{base}.lock");
    for entry in fs::read_dir(out.parent().expect("a parent")).map_err(|e| e.to_string())? {
        let name = entry.map_err(|e| e.to_string())?.file_name().to_string_lossy().into_owned();
        if name != base && name != lock_name && name.starts_with(&base) {
            return Err(format!("the refused step left {name} beside the file"));
        }
    }
    let lock_path = out.with_file_name(&lock_name);
    match held {
        None if lock_path.exists() => Err("the refused step left a lock file".to_owned()),
        Some(text) if fs::read_to_string(&lock_path).map_err(|e| e.to_string())? != text => Err("the refused step changed the lock file".to_owned()),
        _ => Ok(()),
    }
}

/// Writes one case: the initial file, then each `sequences` step. Returns the failures found (empty when it passes).
#[allow(clippy::too_many_arguments)]
fn run_case(case: &Json, id: &str, out: &Path, specs: &Path) -> Vec<String> {
    let mut failures = Vec::new();
    let write = resolve(case.get("write").expect("a write case has 'write'"));
    let key = write.get("key").and_then(Json::as_str).map(str::to_owned);
    let password = write.get("password").and_then(Json::as_str).map(str::to_owned);

    let mut secrets = Secrets::default();
    if let Some(key) = &key {
        secrets.set(KEY_ENV, key);
    }
    if let Some(password) = &password {
        secrets.set(PASSWORD_ENV, password);
    }
    let file_flags = file_secret_flags(key.as_deref(), password.as_deref());

    // A fresh spec for this case, and a stale lock from an earlier run cleared.
    let case_specs = specs.join(id.replace('/', "--"));
    fs::create_dir_all(&case_specs).unwrap();
    let lock_path = out.with_file_name(format!("{}.lock", out.file_name().unwrap().to_string_lossy()));
    let _ = fs::remove_file(&lock_path);
    let _ = fs::remove_file(out);

    let create_spec = externalize(&write, &mut secrets);
    let spec_path = case_specs.join("create.json");
    fs::write(&spec_path, create_spec.to_string()).unwrap();

    let out_str = out.to_string_lossy().into_owned();
    let spec_str = spec_path.to_string_lossy().into_owned();
    let mut args = vec!["create", &out_str, "--spec", &spec_str];
    args.extend(file_flags.iter().copied());
    let (code, _) = run(&args, &secrets.env());

    // A case the initial write must refuse: the tool fails with the kind's status and leaves no file.
    if let Some(expect) = case.get("expect") {
        let kind = expect.get("error").and_then(Json::as_str).unwrap_or("validation");
        if code != code_of(kind) {
            failures.push(format!("{id}: refused create exited {code}, not {} ({kind})", code_of(kind)));
        }
        if out.exists() {
            failures.push(format!("{id}: a refused create left a file"));
        }
        return failures;
    }
    if code != 0 {
        failures.push(format!("{id}: create exited {code}"));
        return failures;
    }

    // The steps of a `sequences` case, in order, by the file's owner (a change file is made by a reader's key).
    let mut held: Option<String> = None;
    let mut changes: HashMap<String, PathBuf> = HashMap::new();
    for (n, step) in case.get("steps").and_then(Json::as_array).into_iter().flatten().enumerate() {
        let step = resolve(step);
        let Json::Object(members) = &step else { panic!("a step is an object") };
        let (kind, given) = &members[0];
        if let Some(why) = run_step(
            id,
            n,
            kind,
            given,
            out,
            &lock_path,
            &case_specs,
            &file_flags,
            &mut secrets,
            &mut held,
            &mut changes,
        ) {
            failures.push(why);
            return failures; // a step gone wrong invalidates the rest of the sequence.
        }
    }

    // The tool reads back what it wrote, to catch a writer that writes what it cannot read.
    let mut check = vec!["check", &out_str];
    check.extend(file_flags.iter().copied());
    let (checked, _) = run(&check, &secrets.env());
    if checked != 0 {
        failures.push(format!("{id}: the tool could not read back what it wrote (check exited {checked})"));
    }
    failures
}

/// One step of a `sequences` case. Returns a failure message, or `None` when the step did what the case expects.
#[allow(clippy::too_many_arguments)]
fn run_step(
    id: &str,
    n: usize,
    kind: &str,
    given: &Json,
    out: &Path,
    lock_path: &Path,
    case_specs: &Path,
    file_flags: &[&str],
    secrets: &mut Secrets,
    held: &mut Option<String>,
    changes: &mut HashMap<String, PathBuf>,
) -> Option<String> {
    let out_str = out.to_string_lossy().into_owned();
    let expect = given.get("expect");
    match kind {
        // The runner makes `<file>.lock`, as another writer on another computer would; a writer step is then refused.
        "hold" => {
            let text = given.get("text").and_then(Json::as_str).unwrap_or("").to_owned();
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(lock_path)
                .unwrap_or_else(|e| panic!("{id}: making the lock file: {e}"));
            file.write_all(text.as_bytes()).unwrap();
            *held = Some(text);
            None
        }
        // The runner takes its own lock file back; it must still hold the bytes it wrote (no library touched it).
        "release" => {
            if fs::read_to_string(lock_path).ok().as_deref() != held.as_deref() {
                return Some(format!("{id}: the lock file changed before release"));
            }
            fs::remove_file(lock_path).unwrap();
            *held = None;
            None
        }
        // A reader's key proposes a change file, kept until a later step applies it.
        "change" => {
            let change_id = given.get("id").and_then(Json::as_str).expect("a change has an id").to_owned();
            let sender = given.get("key").and_then(Json::as_str).expect("a change has a key");
            let sender_env = secrets.env_for(sender);
            let changes_spec = Json::Object(
                ["update", "add", "delete"]
                    .into_iter()
                    .filter_map(|name| given.get(name).map(|rows| (name.to_owned(), rows.clone())))
                    .collect(),
            );
            let spec_path = case_specs.join(format!("change-{n}.json"));
            fs::write(&spec_path, changes_spec.to_string()).unwrap();
            let jzc = case_specs.join(format!("change-{n}.jzc"));
            let (spec_str, jzc_str) = (spec_path.to_string_lossy().into_owned(), jzc.to_string_lossy().into_owned());
            let args = vec!["write-changes", &out_str, "--changes", &spec_str, "--out", &jzc_str, "--key-env", &sender_env];
            let (code, _) = run(&args, &secrets.env());
            if code != 0 {
                return Some(format!("{id}: making change '{change_id}' exited {code}"));
            }
            changes.insert(change_id, jzc);
            None
        }
        // The owner applies a change file: its counts, or its refusal, is the step's expect.
        "apply" => {
            let change_id = given.get("change").and_then(Json::as_str).expect("an apply names a change");
            let jzc = changes.get(change_id).expect("a change file made earlier").to_string_lossy().into_owned();
            let before = fs::read(out).unwrap();
            let mut args = vec!["apply-changes", &out_str, "--change", &jzc];
            if given.get("overwrite").is_some() {
                args.push("--overwrite");
            }
            args.extend(file_flags.iter().copied());
            let (code, stdout) = run(&args, &secrets.env());
            check_apply(id, change_id, expect, code, &stdout, out, &before, held.as_deref())
        }
        // append or update, from a spec with its secrets externalized.
        "append" | "update" => {
            let spec = externalize(given, secrets);
            let spec_path = case_specs.join(format!("step-{n}.json"));
            fs::write(&spec_path, spec.to_string()).unwrap();
            let spec_str = spec_path.to_string_lossy().into_owned();
            let before = fs::read(out).unwrap();
            let mut args = vec![kind, &out_str, "--spec", &spec_str];
            args.extend(file_flags.iter().copied());
            let (code, _) = run(&args, &secrets.env());
            check_writer_step(id, kind, expect, code, out, &before, held.as_deref())
        }
        other => Some(format!("{id}: a step is '{other}', not hold/release/change/apply/append/update")),
    }
}

/// An `append` or `update` step: it must succeed, or be refused as the case says (the file then left as it was).
fn check_writer_step(id: &str, kind: &str, expect: Option<&Json>, code: i32, out: &Path, before: &[u8], held: Option<&str>) -> Option<String> {
    match expect {
        None => (code != 0).then(|| format!("{id}: {kind} exited {code}")),
        Some(expect) => {
            if code == 0 {
                return Some(format!("{id}: {kind} was not refused, expected {expect}"));
            }
            // `refused` passes on any failure; `error` names the kind.
            if let Some(error) = expect.get("error").and_then(Json::as_str) {
                if code != code_of(error) {
                    return Some(format!("{id}: {kind} refused with {code}, not {} ({error})", code_of(error)));
                }
            }
            refusal_kept(out, before, held).err().map(|why| format!("{id}: {kind}: {why}"))
        }
    }
}

/// An `apply` step: refused as the case says, or its counts matched against the step's expect.
#[allow(clippy::too_many_arguments)]
fn check_apply(id: &str, change_id: &str, expect: Option<&Json>, code: i32, stdout: &str, out: &Path, before: &[u8], held: Option<&str>) -> Option<String> {
    let expect = expect.expect("an apply step has 'expect'");
    if expect.get("refused").and_then(Json::as_str) == Some("another-writer") {
        if code == 0 {
            return Some(format!("{id}: applying '{change_id}' was not refused"));
        }
        return refusal_kept(out, before, held).err().map(|why| format!("{id}: applying '{change_id}': {why}"));
    }
    if let Some(error) = expect.get("error").and_then(Json::as_str) {
        return (code != code_of(error)).then(|| format!("{id}: applying '{change_id}' exited {code}, not {} ({error})", code_of(error)));
    }
    // The counts the apply reported, compared against each the case names (updated/added/deleted/conflicts/refused).
    if code != 0 {
        return Some(format!("{id}: applying '{change_id}' exited {code}, expected {expect}"));
    }
    let got = stdout.lines().last().and_then(Json::parse).unwrap_or(Json::Null);
    for name in ["updated", "added", "deleted", "conflicts", "refused"] {
        if let Some(want) = expect.get(name).and_then(Json::as_f64) {
            let have = got.get(name).and_then(Json::as_f64).unwrap_or(-1.0);
            if want != have {
                return Some(format!("{id}: applying '{change_id}' reported {name}={have}, expected {want}"));
            }
        }
    }
    None
}

#[test]
fn the_write_and_sequences_levels() {
    let dir = match std::env::var_os("JAZMIN_WRITTEN") {
        Some(root) => PathBuf::from(root).join("cli"),
        None => std::env::temp_dir().join(format!("jazmin-cli-conformance-{}", std::process::id())),
    };
    fs::create_dir_all(&dir).unwrap();
    let specs = std::env::temp_dir().join(format!("jazmin-cli-specs-{}", std::process::id()));
    fs::create_dir_all(&specs).unwrap();

    let cases_in = |level: &str| -> Vec<PathBuf> {
        let mut groups: Vec<PathBuf> = fs::read_dir(spec_dir().join("conformance/cases").join(level))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        groups.sort();
        groups
    };
    let mut groups = cases_in("write");
    groups.extend(cases_in("sequences"));

    let (mut cases, mut failures) = (0usize, Vec::<String>::new());
    for group in groups {
        let data = read_json(&group);
        for case in data.get("cases").and_then(Json::as_array).expect("a case file has cases") {
            cases += 1;
            let id = case.get("id").and_then(Json::as_str).expect("a case has an id");
            let out = dir.join(written_name(id));
            failures.extend(run_case(case, id, &out, &specs));
        }
    }

    let _ = fs::remove_dir_all(&specs);
    assert!(cases > 0, "the suite has cases");
    assert!(
        failures.is_empty(),
        "{} of {cases} write/sequences cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
    println!("write and sequences: {cases} cases pass");
}
