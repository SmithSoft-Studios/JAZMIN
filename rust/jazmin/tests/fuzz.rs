//! Fuzzing the core's readers (TASKS S-5, H-5): a damaged file must give an error, never a panic, a hang or a
//! runaway allocation. A port of the JavaScript fuzzer (`js/test/fuzz-helpers.js`), with the same generator, the same
//! kinds of damage and the same ways of reading, over the files in `spec/fixtures` instead of files made at test time.
//!
//! Whole files are damaged section by section, and each damaged section gets a correct CRC-32 again, so that the
//! damage reaches the decoders instead of stopping at the checksum. In a file with a key that reaches what is not
//! encrypted (the key slots, the owner directory, the envelopes); in a plain file, every decoder. The publisher
//! vectors (spec 6.9) are damaged in their signature block, whose CRC is put right too, so that the damage reaches the
//! protobuf, DER, CMS, JWS and checkpoint readers, and are verified with the suite's test root.
//!
//! The XML import (spec 10.3), a from-scratch parser on untrusted text, is fuzzed too: arbitrary bytes (a seed corpus
//! of tricky snippets, mutated with the same generator) must give columns and rows or an error, never a panic.
//!
//! `cargo test --release --test fuzz` runs a short fuzz with fixed seeds. For a long run:
//! `JAZMIN_FUZZ_MINUTES=60 JAZMIN_FUZZ_OUT=fuzz-findings cargo test --release --test fuzz -- --ignored long_run`,
//! and `JAZMIN_FUZZ_REPLAY=<seed>` to run one seed again (docs/CONTRIBUTING.md, "Fuzzing the readers").

use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use jazmin::{xml_columns, AccessState, Error, Json, OpenOptions, PublisherOptions, Query, Reader, ShapeOptions, XmlRows};

// ---------------------------------------------------------------------------------------------------------------------
// A runaway allocation: no file here is more than 120 KB, so asking for more than 256 MiB at once is a reader that
// believed a length it read. The allocator refuses it, and the process stops with "memory allocation of N bytes
// failed"; a long run names the seed it was on in `current.txt`.

const MOST_AT_ONCE: usize = 256 << 20;

struct Capped;

// SAFETY: every call is passed to the system allocator unchanged, or refused with a null pointer, which `GlobalAlloc`
// allows.
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > MOST_AT_ONCE {
            return std::ptr::null_mut();
        }
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() > MOST_AT_ONCE {
            return std::ptr::null_mut();
        }
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > MOST_AT_ONCE {
            return std::ptr::null_mut();
        }
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

// ---------------------------------------------------------------------------------------------------------------------
// The generator: mulberry32, as the JavaScript fuzzer, so that a failing case is replayed from its seed.

struct Random(u32);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed as u32)
    }

    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    fn int(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.int(list.len())]
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { crc >> 1 ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(buf[at..at + 4].try_into().unwrap())
}

fn u64_at(buf: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(buf[at..at + 8].try_into().unwrap())
}

// ---------------------------------------------------------------------------------------------------------------------
// The files.

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures")
}

fn json_file(path: &Path) -> Json {
    Json::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn member<'a>(json: &'a Json, name: &str) -> &'a Json {
    match json {
        Json::Object(members) => &members.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no {name}")).1,
        _ => panic!("not an object"),
    }
}

fn text(json: &Json) -> String {
    match json {
        Json::String(s) => s.clone(),
        _ => panic!("not text"),
    }
}

/// Every file in a folder of `spec/fixtures` (not its subfolders) of at most `most` bytes, by name.
fn files_in(folder: &Path, most: u64) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "jzm") && std::fs::metadata(p).unwrap().len() <= most)
        .collect();
    list.sort();
    list
}

fn open_options(key: Option<&str>, password: Option<&str>) -> OpenOptions {
    OpenOptions {
        key: key.map(str::to_owned),
        password: password.map(str::to_owned),
        now: Some(1_790_000_000_000), // 2026: keys that expire are checked against a fixed time
        access_state: AccessState::Off,
        ..OpenOptions::default()
    }
}

/// A file to damage, and what opens it.
struct Readable {
    name: String,
    bytes: Vec<u8>,
    options: OpenOptions,
}

/// The fixtures that open, each with the first of nothing, the key, the password or an access key that opens it.
fn readable() -> Vec<Readable> {
    let keys = json_file(&fixtures().join("keys.json"));
    let key = text(member(&keys, "key"));
    let password = text(member(&keys, "password"));
    let bob = text(member(&keys, "bob"));
    let tries = [
        open_options(None, None),
        open_options(Some(&key), None),
        open_options(None, Some(&password)),
        open_options(Some(&bob), None),
    ];
    let mut list = Vec::new();
    let root = fixtures();
    let folders = [
        root.clone(),
        root.join("links"),
        root.join("edit-limits"),
        root.join("text-orders"),
        root.join("chunk-map"),
    ];
    for path in folders.iter().flat_map(|f| files_in(f, 120_000)) {
        let bytes = std::fs::read(&path).unwrap();
        if let Some(options) = tries.iter().find(|o| Reader::open_with(bytes.clone(), o).is_ok()) {
            let name = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            list.push(Readable {
                name,
                bytes,
                options: options.clone(),
            });
        }
    }
    list
}

/// The publisher vectors, with what the suite verifies them with.
struct Signed {
    files: Vec<(String, Vec<u8>)>,
    root: Vec<u8>,
    arc: String,
    password: String,
    revocation_list: String,
    status_answer: (String, String),
    at: i64,
}

fn signed() -> Signed {
    let folder = fixtures().join("publisher");
    let expected = json_file(&folder.join("expected.json"));
    let answer = match member(&expected, "statusAnswers") {
        Json::Array(list) => &list[0],
        _ => panic!("statusAnswers"),
    };
    let files = files_in(&folder, 120_000)
        .into_iter()
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
        .collect();
    Signed {
        files,
        root: std::fs::read(folder.join("pki/test-root.der")).unwrap(),
        arc: text(member(member(&expected, "oids"), "arc")),
        password: text(member(member(&expected, "secrets"), "password")),
        revocation_list: std::fs::read_to_string(folder.join("status/revocation-list.jws")).unwrap().trim().to_owned(),
        status_answer: (
            std::fs::read_to_string(folder.join(text(member(answer, "file")))).unwrap().trim().to_owned(),
            text(member(answer, "nonce")),
        ),
        at: 1_792_238_400_000, // verifyAt: 2026-10-17T12:00:00Z
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Damage, as the JavaScript fuzzer does it.

/// Where each section's 16-byte envelope starts, and its payload's length; the trailers of earlier versions of an
/// appended file are passed over.
fn sections(buf: &[u8]) -> Vec<(usize, usize)> {
    let mut list = Vec::new();
    if buf.len() < 108 {
        return list;
    }
    let end = buf.len() - 44;
    let mut at = 64;
    while at + 16 <= end {
        if at + 44 <= buf.len() && &buf[at + 40..at + 44] == b"JZM1" && crc32(&buf[at..at + 36]) == u32_at(buf, at + 36) {
            at += 44;
            continue;
        }
        let length = u32_at(buf, at + 8) as usize;
        if at + 16 + length > end {
            break;
        }
        list.push((at, length));
        at += 16 + length;
    }
    list
}

const SPECIAL: [u8; 8] = [0x00, 0x01, 0x7f, 0x80, 0xff, 0x0a, 0x12, 0x08];

/// Changes some bytes of `buf[start..start + length]`: a bit, a special value, a long varint, random bytes, a run
/// copied from elsewhere in the region, or one more or less.
fn damage(buf: &mut [u8], start: usize, length: usize, rnd: &mut Random) {
    if length == 0 || start + length > buf.len() {
        return;
    }
    let end = start + length;
    let at = start + rnd.int(length);
    match rnd.int(6) {
        0 => buf[at] ^= 1 << rnd.int(8),
        1 => buf[at] = *rnd.pick(&SPECIAL),
        2 => {
            let to = end.min(at + 1 + rnd.int(9));
            buf[at..to].fill(0xff);
        }
        3 => {
            let to = end.min(at + 1 + rnd.int(16));
            for byte in &mut buf[at..to] {
                *byte = rnd.int(256) as u8;
            }
        }
        4 => {
            let from = start + rnd.int(length);
            let n = (rnd.int(24) + 1).min(end - at.max(from));
            buf.copy_within(from..from + n, at);
        }
        _ => buf[at] = if rnd.next() < 0.5 { buf[at].wrapping_add(1) } else { buf[at].wrapping_sub(1) },
    }
}

fn fix_section_crc(buf: &mut [u8], (at, length): (usize, usize)) {
    let crc = crc32(&buf[at + 16..at + 16 + length]);
    buf[at + 12..at + 16].copy_from_slice(&crc.to_le_bytes());
}

fn fix_trailer_crc(buf: &mut [u8]) {
    let t = buf.len() - 44;
    let crc = crc32(&buf[t..t + 36]);
    buf[t + 36..t + 40].copy_from_slice(&crc.to_le_bytes());
}

/// A damaged copy of a whole file.
fn mutate(file: &[u8], rnd: &mut Random) -> Vec<u8> {
    let mut buf = file.to_vec();
    let list = sections(&buf);
    let op = rnd.next();
    if op < 0.6 && !list.is_empty() {
        let mut k = 1 + if rnd.next() < 0.3 { rnd.int(4) } else { 0 };
        while k > 0 {
            let s = *rnd.pick(&list);
            damage(&mut buf, s.0 + 16, s.1, rnd);
            fix_section_crc(&mut buf, s);
            k -= 1;
        }
    } else if op < 0.7 && !list.is_empty() {
        let s = *rnd.pick(&list);
        damage(&mut buf, s.0, 8, rnd); // codec, flags, raw length
    } else if op < 0.8 {
        if buf.len() < 108 {
            return buf;
        }
        let t = buf.len() - 44;
        damage(&mut buf, t, 36, rnd); // the trailer's offsets and lengths
        fix_trailer_crc(&mut buf);
    } else if op < 0.87 {
        let n = rnd.int(buf.len());
        buf.truncate(n);
    } else if op < 0.93 {
        damage(&mut buf, 0, 64, rnd); // the preamble
    } else if list.len() > 1 {
        // A whole section's payload replaced by another's (lengths kept).
        let a = *rnd.pick(&list);
        let b = *rnd.pick(&list);
        let n = a.1.min(b.1);
        buf.copy_within(b.0 + 16..b.0 + 16 + n, a.0 + 16);
        fix_section_crc(&mut buf, a);
    }
    buf
}

/// Where a signed file's block payload is, and its footer: `None` when the trailer doesn't point past one.
fn block(file: &[u8]) -> Option<(usize, usize)> {
    let t = file.len().checked_sub(44)?;
    let h = usize::try_from(u64_at(file, t)).ok()?;
    let footer = h.checked_sub(16).filter(|f| *f + 16 <= file.len())?;
    let start = footer.checked_sub(u32_at(file, footer) as usize)?;
    Some((start, footer))
}

/// A damaged copy of a signed file: mostly in its block (the CRC put right), else as any file.
fn mutate_signed(file: &[u8], rnd: &mut Random) -> Vec<u8> {
    let Some((start, footer)) = block(file).filter(|_| rnd.next() < 0.8) else {
        return mutate(file, rnd);
    };
    let mut buf = file.to_vec();
    if rnd.next() < 0.9 {
        for _ in 0..1 + if rnd.next() < 0.3 { rnd.int(4) } else { 0 } {
            damage(&mut buf, start, footer - start, rnd);
        }
    } else {
        damage(&mut buf, footer, 16, rnd); // length, CRC, version, reserved, magic
    }
    let crc = crc32(&buf[start..footer]);
    buf[footer + 4..footer + 8].copy_from_slice(&crc.to_le_bytes());
    buf
}

/// A damaged copy of a statement's text: its bytes changed, read back as UTF-8.
fn mutate_text(text: &str, rnd: &mut Random) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let n = bytes.len();
    for _ in 0..1 + rnd.int(3) {
        damage(&mut bytes, 0, n, rnd);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

// ---------------------------------------------------------------------------------------------------------------------
// Reading, every way a caller might.

const FILTERS: [&str; 19] = [
    r#"{"id":5}"#,
    r#"{"id":{"gte":30,"lt":60}}"#,
    r#"{"name":{"contains":"son 1"}}"#,
    r#"{"name":{"startsWith":"Person 2"}}"#,
    r#"{"amount":{"gt":"10.5"}}"#,
    r#"{"amount":"12.12"}"#,
    r#"{"score":{"lt":10}}"#,
    r#"{"active":true}"#,
    r#"{"when":{"isNull":true}}"#,
    r#"{"or":[{"id":{"lt":3}},{"name":{"icontains":"AB"}}]}"#,
    r#"{"staff":{"any":{"name":"N3","pay":{"gt":"5"}}}}"#,
    r#"{"head":{"match":{"city":"C1"}}}"#,
    r#"{"staff":{"all":{"tags":{"any":"a"}}}}"#,
    r#"{"or":[{"not":{"staff":{"any":{"since":null}}}},{"head":{"match":{"score":{"lt":3}}}}]}"#,
    // The fixtures' own columns (spec/fixtures/dataset.json, nested.json, the shared files' partitions).
    r#"{"country":"ZA"}"#,
    r#"{"age":{"gte":18,"lt":65}}"#,
    r#"{"name":{"contains":"an"}}"#,
    r#"{"region":{"in":["north","south"]}}"#,
    r#"{"tags":{"any":"b"}}"#,
];

/// Every query below gives a result or an error; which, does not matter here.
fn read(bytes: Vec<u8>, options: &OpenOptions) {
    let Ok(reader) = Reader::open_with(bytes, options) else { return };
    let _ = (
        reader.metadata(),
        reader.reader_features(),
        reader.writer_features(),
        reader.created(),
        reader.modified(),
    );
    let _ = reader.package();
    let _ = reader.locks();
    for name in reader.tables().into_iter().map(str::to_owned).collect::<Vec<_>>() {
        let Ok(table) = reader.table(Some(&name)) else { continue };
        let _ = (table.columns(), table.indexes(), table.sorted_by(), table.sort());
        let _ = table.masked();
        let n = table.row_count();
        for filter in FILTERS {
            let filter = Json::parse(filter);
            let _ = table.count(filter.as_ref());
            for reverse in [false, true] {
                let query = Query {
                    filter: filter.clone(),
                    limit: Some(if reverse { 20 } else { 40 }),
                    reverse,
                    ..Query::default()
                };
                let _ = table.rows(&query);
            }
        }
        if n > 0 {
            for row in [0, n / 2, n - 1] {
                let _ = table.get(row);
            }
        }
        let select = table.columns().iter().take(2).map(|c| c.name.clone()).collect();
        let _ = table.rows(&Query {
            select: Some(select),
            ..Query::default()
        });
        let _ = table.arrow(&Query {
            limit: Some(50),
            ..Query::default()
        });
    }
    if let Ok(files) = reader.files() {
        for f in files {
            let _ = reader.read_file(&f.path);
            let _ = reader.read_file_range(&f.path, 1, Some(20));
        }
    }
    if let Ok(shapes) = reader.shapes() {
        for name in shapes.iter().map(|s| s.name.clone()).collect::<Vec<_>>() {
            let _ = reader.saved_shape_json(&name, &ShapeOptions::default());
        }
    }
    let _ = reader.verify(); // every section, also those no query reads
}

/// Verified as the suite does, and with only the built-in trust (no roots).
fn verify(bytes: Vec<u8>, signed: &Signed, rnd: &mut Random) {
    let mut options = PublisherOptions {
        revocation_list: Some(signed.revocation_list.clone()),
        ..PublisherOptions::default()
    };
    if rnd.next() < 0.3 {
        options.password = Some(signed.password.clone());
    }
    if rnd.next() < 0.15 {
        options.revocation_list = Some(mutate_text(&signed.revocation_list, rnd));
    }
    if rnd.next() < 0.15 {
        let (answer, nonce) = &signed.status_answer;
        options.status_answer = Some(jazmin::StatusAnswer {
            answer: mutate_text(answer, rnd),
            nonce: nonce.clone(),
        });
    }
    let mut root = signed.root.clone();
    if rnd.next() < 0.05 {
        let n = root.len();
        damage(&mut root, 0, n, rnd);
    }
    let _ = jazmin::verify_publisher_trusting(&bytes, &options, &[root], &signed.arc, signed.at);
    let _ = jazmin::verify_publisher_source(&bytes, &options);
}

// ---------------------------------------------------------------------------------------------------------------------
// The cases.

struct Corpus {
    readable: Vec<Readable>,
    signed: Signed,
}

impl Corpus {
    fn new() -> Corpus {
        let corpus = Corpus {
            readable: readable(),
            signed: signed(),
        };
        assert!(corpus.readable.len() >= 60, "{} files open", corpus.readable.len());
        assert!(corpus.signed.files.len() >= 25, "{} signed files", corpus.signed.files.len());
        corpus
    }

    /// What one seed reads: a damaged file (three in four), or a damaged signed file. Gives what it read and how, for
    /// a finding.
    fn case(&self, seed: u64) -> (Vec<u8>, String, Box<dyn FnOnce() + Send + '_>) {
        let mut rnd = Random::new(seed);
        if rnd.next() < 0.75 {
            let file = rnd.pick(&self.readable);
            let bytes = mutate(&file.bytes, &mut rnd);
            let what = format!("a damaged copy of {} ({:?})", file.name, file.options);
            let options = file.options.clone();
            let input = bytes.clone();
            (bytes, what, Box::new(move || read(input, &options)))
        } else {
            let (name, file) = rnd.pick(&self.signed.files);
            let bytes = mutate_signed(file, &mut rnd);
            let what = format!("a damaged copy of publisher/{name}, verified");
            let input = bytes.clone();
            (bytes, what, Box::new(move || verify(input, &self.signed, &mut rnd)))
        }
    }
}

/// How long one case may take before it is a hang. The slowest take well under a second in a release build.
const HANG: Duration = Duration::from_secs(20);

/// What went wrong with one seed.
struct Finding {
    seed: u64,
    what: String,
    problem: String,
    bytes: Vec<u8>,
}

/// Runs seeds from `first` until `stop` says so, each in a worker thread that a hang can't stop the run from
/// noticing. A panic is a finding, and the run goes on; a hang is a finding, and the run stops.
fn run(corpus: &'static Corpus, first: u64, out: Option<&Path>, mut stop: impl FnMut(u64) -> bool) -> (u64, Vec<Finding>) {
    std::panic::set_hook(Box::new(|_| {})); // a panic is reported as a finding, with its message
    let mut findings = Vec::new();
    let mut seed = first;
    let mut ran = 0;
    while !stop(ran) {
        if let Some(out) = out {
            std::fs::write(out.join("current.txt"), format!("{seed}\n")).unwrap();
            // for a run the allocator stops
        }
        let (bytes, what, work) = corpus.case(seed);
        let (done, wait) = mpsc::channel();
        let work = AssertUnwindSafe(work);
        std::thread::spawn(move || {
            let result = catch_unwind(work);
            let _ = done.send(result.map_err(|panic| {
                panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default()
            }));
        });
        match wait.recv_timeout(HANG) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => findings.push(Finding {
                seed,
                what,
                problem: format!("panicked: {message}"),
                bytes,
            }),
            Err(_) => {
                findings.push(Finding {
                    seed,
                    what,
                    problem: format!("still running after {} s", HANG.as_secs()),
                    bytes,
                });
                break;
            }
        }
        seed += 1;
        ran += 1;
    }
    let _ = std::panic::take_hook();
    (ran, findings)
}

fn corpus() -> &'static Corpus {
    static CORPUS: std::sync::OnceLock<Corpus> = std::sync::OnceLock::new();
    CORPUS.get_or_init(Corpus::new)
}

fn report(findings: &[Finding]) -> String {
    findings.iter().map(|f| format!("seed {}: {}: {}\n", f.seed, f.what, f.problem)).collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// XML import (spec 10.3): a from-scratch parser on untrusted text. Arbitrary bytes must give columns and rows, or an
// error, never a panic, and never `Error::Io` (the input is in-memory bytes). Mirrors the readers above: a seed
// corpus of tricky snippets, randomised mutation with the same generator, a short run in `cargo test` and a longer
// one under `JAZMIN_FUZZ_MINUTES`.

/// The seed corpus: well-formed tables and the shapes most likely to catch a hand-rolled parser out.
fn xml_seeds() -> Vec<Vec<u8>> {
    let snippets = [
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<jazmin>\n  <row><id>1</id><name>Ann</name><score>2.5</score></row>\n</jazmin>\n",
        "<jazmin><row><id>1</id><field name=\"a b\">x</field><field name='x y'>2</field></row></jazmin>",
        "<jazmin><row><a>1</a></row>",      // the root is not ended
        "<jazmin><row><a>1</a></jazmin>",   // an end tag of another name
        "<jazmin><row><a>1</row></jazmin>", // an element is not ended
        "<jazmin><row><a>1</a></row><row",  // a tag is not ended
        "<jazmin><row><a>&amp;&lt;&gt;&quot;&apos;&#65;&#x42;</a></row></jazmin>",
        "<jazmin><row><a>&#xD800;</a></row></jazmin>",   // a reference to a surrogate
        "<jazmin><row><a>&#x110000;</a></row></jazmin>", // past Unicode
        "<jazmin><row><a>&#;</a></row></jazmin>",        // a character reference with no digits
        "<jazmin><row><a>&#xZ;</a></row></jazmin>",      // a character reference with no digits
        "<jazmin><row><a>&</a></row></jazmin>",          // a lone ampersand
        "<jazmin><row><a>&unknown;</a></row></jazmin>",  // an unknown entity
        "<jazmin><row><a>plain &amp text</a></row></jazmin>",
        "<jazmin><row><a><![CDATA[x]]>y</a></row></jazmin>",
        "<jazmin><row><a><![CDATA[x", // CDATA without end
        "<jazmin><row><a>]]> in text</a></row></jazmin>",
        "<jazmin><row><a><!-- a comment --></a></row></jazmin>",
        "<jazmin><row><a><!-- -- --></a></row></jazmin>", // -- in a comment
        "<jazmin><row><a><!-- unended",                   // a comment without end
        "<?pi target?><jazmin><row><a>1</a></row></jazmin>",
        "<jazmin><row><a>1</a></row></jazmin><?pi", // a processing instruction without end
        "<?xml version=\"1.1\"?><jazmin><row><a>1</a></row></jazmin>",
        "<!DOCTYPE jazmin><jazmin><row><a>1</a></row></jazmin>",
        "<!DOCTYPE jazmin [<!ENTITY x \"y\">]><jazmin><row><a>&x;</a></row></jazmin>",
        "<jazmin xmlns:p=\"urn:x\"><row><p:a>1</p:a></row></jazmin>",
        "<jazmin xmlns=\"http://www.w3.org/XML/1998/namespace\"><row><a>1</a></row></jazmin>",
        "<jazmin><row><a xml:space=\"wrong\">1</a></row></jazmin>",
        "<jazmin><row><a xml:space=\"preserve\">1</a></row></jazmin>",
        "<jazmin><row><näme>1</näme></row></jazmin>",           // a name with a letter outside ASCII
        "<jazmin><row><a b=\"1\" b=\"2\">x</a></row></jazmin>", // an attribute twice
        "<jazmin><row><a b=\"<\">x</a></row></jazmin>",         // a '<' in an attribute value
        "<jazmin><row><1a>1</1a></row></jazmin>",               // a name that starts with a digit
        "\u{feff}<jazmin><row><a>1</a></row></jazmin>",         // a byte order mark
        "<jazmin>\n  <row>\n    <a>1</a>\n  </row>\n</jazmin>\n",
        "<jazmin><row/><row></row></jazmin>",
        "<jazmin><row><id>1</id><id>2</id></row></jazmin>", // two elements for one column
        "<jazmin></jazmin>text",                            // text after the root
        "<jazmin><row><a>café €1 👋</a></row></jazmin>",
        "id,name\n1,x\n", // not XML at all
        "",
        "<",
        "<jazmin",
        "<jazmin/>",
    ];
    let mut seeds: Vec<Vec<u8>> = snippets.iter().map(|s| s.as_bytes().to_vec()).collect();
    // Deeply nested elements, well past the root > row > field cap.
    let mut deep = b"<jazmin>".to_vec();
    for _ in 0..600 {
        deep.extend_from_slice(b"<a>");
    }
    for _ in 0..600 {
        deep.extend_from_slice(b"</a>");
    }
    deep.extend_from_slice(b"</jazmin>");
    seeds.push(deep);
    // A huge attribute run on a row element.
    let mut attrs = b"<jazmin><row".to_vec();
    for i in 0..3000 {
        attrs.extend_from_slice(format!(" a{i}=\"{i}\"").as_bytes());
    }
    attrs.extend_from_slice(b"><a>1</a></row></jazmin>");
    seeds.push(attrs);
    // A multi-byte UTF-8 character cut short at the end (not UTF-8 text).
    let mut cut = "<jazmin><row><a>é€👋".as_bytes().to_vec();
    cut.pop();
    seeds.push(cut);
    seeds
}

/// Arbitrary bytes read as XML: the only outcomes are columns and rows, or a validation or format error.
fn xml_read(bytes: &[u8]) {
    let ok = |error: &Error| {
        assert!(matches!(error, Error::Validation(_) | Error::Format(_)), "{error:?} (kind {})", error.kind());
    };
    match xml_columns(bytes, true) {
        Err(error) => ok(&error),
        Ok(columns) => match XmlRows::new(bytes, columns, false) {
            Err(error) => ok(&error),
            Ok(mut rows) => loop {
                match rows.next_row() {
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(error) => {
                        ok(&error);
                        break;
                    }
                }
            },
        },
    }
}

/// The bytes one seed reads: a seed snippet, mostly with a few bytes of damage (which may make it not UTF-8).
fn xml_case(seeds: &[Vec<u8>], seed: u64) -> Vec<u8> {
    let mut rnd = Random::new(seed);
    let mut bytes = rnd.pick(seeds).clone();
    if rnd.next() < 0.9 && !bytes.is_empty() {
        let n = bytes.len();
        for _ in 0..1 + rnd.int(4) {
            damage(&mut bytes, 0, n, &mut rnd);
        }
        if rnd.next() < 0.1 {
            bytes.truncate(rnd.int(n + 1));
        }
    }
    bytes
}

/// Runs XML seeds from `first`, each under `catch_unwind`, until `stop` says so; a panic or a wrong error kind is a
/// finding (its seed and input kept), and the run goes on.
fn xml_run(seeds: &[Vec<u8>], first: u64, mut stop: impl FnMut(u64) -> bool) -> (u64, Vec<Finding>) {
    std::panic::set_hook(Box::new(|_| {}));
    let mut findings = Vec::new();
    let mut ran = 0;
    while !stop(ran) {
        let seed = first + ran;
        let bytes = xml_case(seeds, seed);
        let input = bytes.clone();
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| xml_read(&input))) {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default();
            findings.push(Finding {
                seed,
                what: format!("XML import of {} bytes", bytes.len()),
                problem: format!("panicked: {message}"),
                bytes,
            });
        }
        ran += 1;
    }
    let _ = std::panic::take_hook();
    (ran, findings)
}

#[test]
fn xml_import_of_arbitrary_bytes_gives_an_error_never_a_panic() {
    let seeds = xml_seeds();
    assert!(seeds.len() >= 40, "{} seeds", seeds.len());
    // The seed snippets themselves (no damage), so each tricky shape is read whole.
    for (i, bytes) in seeds.iter().enumerate() {
        assert!(catch_unwind(AssertUnwindSafe(|| xml_read(bytes))).is_ok(), "seed snippet {i}");
    }
    // A short run in `cargo test`; a longer one for `JAZMIN_FUZZ_MINUTES=<n> ... -- xml_import` (seed JAZMIN_FUZZ_SEED).
    let minutes = std::env::var("JAZMIN_FUZZ_MINUTES").ok().and_then(|v| v.parse::<u64>().ok());
    let first = std::env::var("JAZMIN_FUZZ_SEED").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(1);
    let start = Instant::now();
    let (ran, findings) = match minutes {
        Some(minutes) => xml_run(&seeds, first, |_| start.elapsed() >= Duration::from_secs(60 * minutes)),
        None => xml_run(&seeds, first, |ran| ran == 50_000),
    };
    if minutes.is_some() {
        println!(
            "xml fuzz: {ran} seeds from {first} in {:.0} s: {} findings",
            start.elapsed().as_secs_f64(),
            findings.len()
        );
    }
    assert!(findings.is_empty(), "{}", report(&findings));
}

#[test]
fn files_damaged_in_ways_that_once_crashed_a_reader_give_an_error() {
    let names = files_in(&fixtures().join("damaged"), u64::MAX);
    assert!(names.len() >= 15);
    for path in names {
        let bytes = std::fs::read(&path).unwrap();
        let outcome = catch_unwind(|| read(bytes, &open_options(None, None)));
        assert!(outcome.is_ok(), "{}", path.display());
    }
}

#[test]
fn randomly_damaged_files_and_signatures_give_an_error() {
    // 1,000 seeds: about 750 damaged files and 250 damaged signed files.
    let (ran, findings) = run(corpus(), 1, None, |ran| ran == 1_000);
    assert_eq!(ran, 1_000);
    assert!(findings.is_empty(), "{}", report(&findings));
}

/// The long run (docs/CONTRIBUTING.md, "Fuzzing the readers"; the workflow "Fuzz (long run)"): from the seed
/// `JAZMIN_FUZZ_SEED` (1) for `JAZMIN_FUZZ_MINUTES` (1), or the one seed `JAZMIN_FUZZ_REPLAY`. Each finding is saved
/// in `JAZMIN_FUZZ_OUT` (`fuzz-findings`) as `seed-<n>.bin`, the input, and `seed-<n>.txt`, what it was and what went
/// wrong.
#[test]
#[ignore]
fn long_run() {
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|v| v.parse::<u64>().unwrap_or_else(|_| panic!("{name}: a number")))
    };
    let out = PathBuf::from(std::env::var("JAZMIN_FUZZ_OUT").unwrap_or_else(|_| "fuzz-findings".into()));
    std::fs::create_dir_all(&out).unwrap();
    let corpus = corpus();
    let (first, budget) = match number("JAZMIN_FUZZ_REPLAY") {
        Some(seed) => (seed, None),
        None => (
            number("JAZMIN_FUZZ_SEED").unwrap_or(1),
            Some(Duration::from_secs(60 * number("JAZMIN_FUZZ_MINUTES").unwrap_or(1))),
        ),
    };
    let start = Instant::now();
    let (ran, findings) = run(corpus, first, Some(&out), |ran| match budget {
        Some(budget) => start.elapsed() >= budget,
        None => ran == 1,
    });
    for f in &findings {
        std::fs::write(out.join(format!("seed-{}.bin", f.seed)), &f.bytes).unwrap();
        std::fs::write(out.join(format!("seed-{}.txt", f.seed)), format!("{}\n{}\n", f.what, f.problem)).unwrap();
    }
    let _ = std::fs::remove_file(out.join("current.txt"));
    println!(
        "{ran} seeds from {first} in {:.0} s: {} findings",
        start.elapsed().as_secs_f64(),
        findings.len()
    );
    assert!(findings.is_empty(), "{}", report(&findings));
}
