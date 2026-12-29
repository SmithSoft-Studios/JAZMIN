// Interfaces describing what reader.find() returns, from `jazmin schema --as ts` (J-8).
// Generated from a file's columns; edit this file, not the file it came from.

export interface Row {
  id: number | bigint;
  staff: (Staff | null)[] | null;
  head: Head | null;
  grid: ((number | bigint | null)[] | null)[] | null;
}

export interface Staff {
  name: string | null;
  active: boolean | null;
  score: number | null;
  pay: string | null;
  since: Date | null;
  photo: Uint8Array | null;
  extra: unknown;
  tags: string[] | null;
  projects: (Projects | null)[] | null;
}

export interface Head {
  city: string | null;
  at: At | null;
}

export interface Projects {
  code: string | null;
  hours: number | bigint | null;
}

export interface At {
  lat: number | null;
  lng: number | null;
}
