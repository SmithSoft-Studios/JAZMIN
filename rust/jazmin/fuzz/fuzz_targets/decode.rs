// Fuzz the decode path: open arbitrary bytes as a file and, when they open, run every read the reader offers. The
// property is that reading never panics, hangs or aborts — a malformed file must be a clean `Err`, never a crash.
// The seed corpus is the published fixtures and the deliberately damaged ones (spec/fixtures, spec/fixtures/damaged);
// see README.md. The stable-Rust floor under this target is rust/jazmin/tests/fuzz_smoke.rs, which runs everywhere.
#![no_main]

use jazmin::{Query, Reader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(reader) = Reader::open(data.to_vec()) else { return };
    let _ = jazmin::describe::describe(&reader, "file");
    let _ = jazmin::describe::versions(&reader);
    let _ = reader.verify();
    let names: Vec<String> = reader.tables().into_iter().map(str::to_owned).collect();
    for name in names {
        let Ok(table) = reader.table(Some(&name)) else { continue };
        let _ = table.count(None);
        if let Ok(found) = table.rows(&Query::default()) {
            let rows = found.rows.len() as u64;
            for row in 0..rows.min(8) {
                let _ = table.get(row);
            }
        }
    }
});
