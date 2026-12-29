// J-8 Part 2 acceptance: the generated TypeScript interfaces describe what reader.find() returns. `npm run typecheck`
// type-checks this file against the goldens (spec/conformance/codegen/tsconfig.json); each constant below is the shape
// find() yields for a row of the fixture, so if a generated type were wrong (a decimal typed as number, a datetime as
// string, a big int without bigint) the assignment would not compile. Run but never emitted (noEmit).
import type { Row as PlainRow } from './js-plain.ts';
import type { Row as NestedRow, Staff, Head } from './js-nested.ts';
import type { JazminValue } from '@smithsoft-studios/jazmin';

// A plain row: an int (as a number, and the big-id case as a bigint), a string, a decimal as its text, a float, a
// datetime as a Date, a bool, binary as a Uint8Array, and a json value as anything.
const plain: PlainRow = {
  id: 1,
  name: 'Ann Johnson',
  country: null,
  score: 1.5,
  balance: '250.50',
  joined: new Date('2015-03-14T22:00:00.000Z'),
  active: true,
  blob: new Uint8Array([1, 2, 3]),
  extra: { note: 'anything goes' },
};
const bigId: PlainRow = { ...plain, id: 9007199254740993n }; // a big int comes back as a bigint

// A nested row: a list of objects (null items allowed), a nested object with its own nested object, and a list of
// lists of ints.
const head: Head = { city: 'Cape Town', at: { lat: -33.9, lng: 18.4 } };
const staff: Staff = {
  name: 'Sipho', active: true, score: 9.5, pay: '1000.00', since: new Date(0),
  photo: new Uint8Array([7]), extra: null, tags: ['lead'], projects: [{ code: 'X', hours: 40n }, null],
};
const nested: NestedRow = {
  id: 2,
  staff: [staff, null],
  head,
  grid: [[1, 2n, null], null],
};

// A json value from a row is a JazminValue; it is assignable to the generated `extra: unknown`.
const fromFind: JazminValue = plain.extra as JazminValue;

// Reference the bindings so noUnusedLocals (were it on) and readers both see they are used.
export const checked = { plain, bigId, nested, fromFind };
