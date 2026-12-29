// Interfaces describing what reader.find() returns, from `jazmin schema --as ts` (J-8).
// Generated from a file's columns; edit this file, not the file it came from.

export interface Row {
  id: number | bigint;
  first_name: string | null;
  "full name": string | null;
  "user-id": number | bigint | null;
  score: number | null;
  balance: string | null;
  joined: Date | null;
  active: boolean | null;
  photo: Uint8Array | null;
  extra: unknown;
  home_address: HomeAddress | null;
  order_ids: (number | bigint | null)[] | null;
}

export interface HomeAddress {
  line_1: string | null;
  "post code": string | null;
  zip: number | bigint | null;
}
