// The JavaScript library's compact, for comparison with the core's (rust/jazmin/examples/compact_file.rs): the file
// is copied, the copy is compacted, and the time and the most memory the process held are printed. The file itself is
// left as it is.
//
//   node rust/bench/compact.mjs big.jzm [runs]
//
// With a key in JAZMIN_KEY, the file is opened and written again with it. One run by default, as the core's example
// makes one: the most memory held is that of the whole process.
import fs from 'node:fs';
import { compact } from '../../js/src/index.js';

const [file, runs = '1'] = process.argv.slice(2);
if (!file) {
  console.error('usage: node rust/bench/compact.mjs <file.jzm> [runs]');
  process.exit(1);
}
const key = process.env.JAZMIN_KEY || undefined;
const copy = `${file}.compact-copy`;
try {
  for (let run = 0; run < Number(runs); run++) {
    fs.copyFileSync(file, copy);
    const started = process.hrtime.bigint();
    const done = compact(copy, key ? { key } : {});
    const ms = Number((process.hrtime.bigint() - started) / 1_000_000n);
    console.log(`${done.rowCount} rows, ${done.bytesBefore} bytes before and ${done.bytesAfter} after, in ${ms} ms`);
  }
} finally {
  fs.rmSync(copy, { force: true });
  fs.rmSync(`${copy}.lock`, { force: true });
}
console.log(`peak memory: ${Math.round(process.resourceUsage().maxRSS)} kB`);
