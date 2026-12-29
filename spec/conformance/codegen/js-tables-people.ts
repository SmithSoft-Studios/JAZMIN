// Interfaces describing what reader.find() returns, from `jazmin schema --as ts` (J-8).
// Generated from a file's columns; edit this file, not the file it came from.

export interface People {
  id: number | bigint;
  name: string | null;
  country: string | null;
  score: number | null;
  balance: string | null;
  joined: Date | null;
  active: boolean | null;
  blob: Uint8Array | null;
  extra: unknown;
}
