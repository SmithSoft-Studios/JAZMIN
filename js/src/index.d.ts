// Type definitions for the JAZMIN JavaScript library.

/** `list` and `object` columns (nested columns, spec 5.4) store their items or fields as columns of their own. */
export type JazminType = 'bool' | 'int' | 'float' | 'decimal' | 'string' | 'datetime' | 'binary' | 'json' | 'list' | 'object';
export type JazminIndexKind = 'sorted' | 'trigram';
export type JazminCodec = 'none' | 'deflate' | 'brotli';
/**
 * What reading or writing favours where memory and speed pull apart (default 'balanced'). It sets the default
 * thread count; the file written and the rows read are the same whichever is chosen.
 */
export type JazminPriority = 'memory' | 'balanced' | 'speed';

/** Values as returned by readers. A list is an array of its items' values; an object has every field. */
export type JazminValue = boolean | number | bigint | string | Date | Buffer | JsonValue | JazminValue[] | { [field: string]: JazminValue } | null;
export type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
export type JazminRow = Record<string, JazminValue>;

export interface JazminColumnInput {
  name: string;
  type: JazminType;
  /** Default true. */
  nullable?: boolean;
  /** Shared files: shown masked until its lock opens (1.7, spec 7.6.8). */
  mask?: MaskOptions;
  description?: string;
  /** Free-form details (units, format hints, max length...). */
  attributes?: Record<string, JsonValue>;
  index?: JazminIndexKind | JazminIndexKind[];
  /** A list column's items: their type and, for lists and objects within lists, their own parts. */
  item?: JazminPartInput;
  /** An object column's fields, in order (at least one, unique names). */
  fields?: (JazminPartInput & { name: string })[];
}

/** A list's item or an object's field (nested columns, spec 5.4): never indexed; at most 64 levels deep. */
export interface JazminPartInput {
  /** Fields need one; an item is named 'item'. */
  name?: string;
  type: JazminType;
  /** Default true. */
  nullable?: boolean;
  description?: string;
  attributes?: Record<string, JsonValue>;
  item?: JazminPartInput;
  fields?: (JazminPartInput & { name: string })[];
}

export interface JazminColumn {
  name: string;
  type: JazminType;
  nullable: boolean;
  description?: string;
  attributes?: Record<string, JsonValue>;
  /** List columns: their items. */
  item?: JazminColumn;
  /** Object columns: their fields, in order. */
  fields?: JazminColumn[];
}

export type KeyInput = JazminKey | JazminAccessKey | string | Uint8Array;

/**
 * A grant in an access-controlled file. Say both its rows and its columns: '*' means all. One that is left out means
 * all too, with a DeprecationWarning (code JAZMIN_GRANT_ALL) once in a process: the next major version refuses a
 * grant that leaves either out.
 */
export interface Grant {
  key: JazminAccessKey | string;
  /** Partition names (values of partitionBy) this key may see, or '*' for every row, also of partitions added later. */
  rows?: '*' | string[];
  /** Column group names (in a list, '*' is the default group) this key may see, or '*' alone for every column. */
  columns?: '*' | string[];
  label?: string;
  /** Absolute end of access (Date, ISO string or epoch ms). */
  expires?: Date | string | number;
  /** End of access relative to when the file is written: '2h', '14d', '5y', ... or ms. */
  expiresIn?: string | number;
  /**
   * 'offline' (default): enforced by the library. 'online': opening also needs an unlock token from your key service. An
   * online key granted again by append() keeps its token; update({ grant }) gives it a new one.
   */
  mode?: 'offline' | 'online';
  /** Extra file groups this key may see (embedded files), besides '*' and groups named like its partitions. */
  files?: '*' | string[];
  /**
   * What this key may send back through the document (spec 7.9.1, 1.8): narrower than package.edit, never wider. Given
   * again for a key already granted: left out keeps its limit, null removes it.
   */
  edit?: EditLimit | null;
}

/** A grant's limit on what its key may send back (spec 7.9.1): each member left out narrows nothing. */
export interface EditLimit {
  /** The columns this key may set: some of package.edit.columns. */
  columns?: string[];
  /** false: this key may not add rows. */
  add?: boolean;
  /** false: this key may not delete rows. */
  delete?: boolean;
}

/** A file to embed: give `content` (bytes or text) or `file` (a path on disk, read in blocks). */
export interface FileInput {
  /** Relative path with '/' separators, e.g. 'img/logo.png'. */
  path: string;
  content?: Uint8Array | string;
  file?: string;
  /** Media type (default: from the extension). */
  type?: string;
  /** Groups that may see the file: '*' (default: everyone with a key) or partition / named file-group names. */
  groups?: '*' | string[];
  /** What viewers may do with the file (format 1.4): each allowed when left out. */
  actions?: FileActions;
  /**
   * Shared files: actions for some of the file's groups, instead of `actions` (1.7). A key that sees the file through
   * several groups may do what any of them allows.
   */
  groupActions?: Record<string, FileActions>;
  /** Shared files: the id of the lock (one of WriteOptions.locks) that must be opened before the file is (1.7, spec 6.8.1). */
  lock?: string;
  /**
   * Shared files: the file is a page of the document that only its groups' keys know of (1.7, spec 6.8), shown as a tab
   * after package.pages, by order. Pages every key may know of go in package.pages instead.
   */
  page?: GroupPage;
}

/**
 * A lock of stored files (spec 6.8.1): a password, an unlock token from the owner's key service (online: true), or both.
 * One lock can cover several files: one unlock opens them all. The owner key opens every lock.
 */
export interface LockOptions {
  password?: string;
  online?: boolean;
  /** PBKDF2 iterations for the password (default 600000; 1000 to 10,000,000). */
  iterations?: number;
  /** Online locks: this lock's own key service (spec 6.8.2), over the file's package.keyService; null: the file's. */
  keyService?: string | null;
}

/** A lock as a reader lists it: `unlocked` once unlock() opened it (always for the owner). */
export interface LockInfo {
  id: string;
  kind: 'password' | 'online' | 'both';
  unlocked: boolean;
  /** Online kinds: where the unlock token comes from (spec 6.8.2): the lock's own key service, else the file's. */
  keyService?: string;
}

/**
 * An export shape saved in the file under a name (docs/design/saved-shapes.md). In a shared file, each key that sees it
 * (its groups) must see every column it uses, or the write is refused; readers list only shapes their key can use.
 */
export interface SavedShapeInput {
  /** 1 to 200 characters, unique in the file. */
  name: string;
  shape: ExportShape;
  description?: string;
  /** Offered first (at most one default for each group). */
  default?: boolean;
  /** The table the shape reads (default: the file's first). */
  table?: string;
  /** File groups whose keys see it: '*' (default: everyone) or partition / named file-group names. */
  groups?: '*' | string[];
}

/** A saved shape this key can use. `groups` is given to the owner and in files that aren't shared. */
export interface SavedShape {
  name: string;
  shape: ExportShape;
  description?: string;
  default?: true;
  table?: string;
  groups?: string[];
}

/**
 * What viewers may do with an embedded file (spec 6.8). These steer viewers (the JAZMIN viewer, editor extensions): a
 * key that sees a file can always read it with the library.
 */
export interface FileActions {
  /** Show the file in a viewer. */
  open?: boolean;
  /** Save (download) the file as it is. */
  save?: boolean;
  /** Print the page. */
  print?: boolean;
  /** Save the page as PDF: true, false, or the page settings for its PDFs (which allow it). */
  pdf?: boolean | PdfSettings;
  /** Save the page as an image. */
  image?: boolean;
  /** List the file among the file's files; false keeps one the document page uses out of viewers' lists (1.7). */
  list?: boolean;
}

/** Page settings for a document's PDFs, each optional; checked when written. */
export interface PdfSettings {
  format?: 'A0' | 'A1' | 'A2' | 'A3' | 'A4' | 'A5' | 'A6' | 'Letter' | 'Legal' | 'Tabloid' | 'Ledger';
  landscape?: boolean;
  /** Lengths such as '12mm', '1cm', '0.5in' or '20px'. */
  margin?: { top?: string; right?: string; bottom?: string; left?: string };
  /** 0.1 to 2. */
  scale?: number;
  printBackground?: boolean;
  /** The page's CSS @page size wins over format. */
  preferCSSPageSize?: boolean;
}

export interface FileInfo {
  path: string;
  type: string;
  size: number;
  sha256: string;
  /** Present for the owner and for single-key files. */
  groups?: string[];
  /** What viewers may do with the file, when its writer set it (seen through several groups: what any of them allows). */
  actions?: FileActions;
  /** The owner of a shared file: each group's actions, when they differ (1.7). */
  groupActions?: Record<string, FileActions>;
  /** The file's lock, when it has one (1.7): readFile() throws JazminFileLockedError until unlock() opens it. */
  lock?: LockInfo;
  /** A page of the document only some keys know of (1.7, spec 6.8): written in its file group's directory. */
  page?: GroupPage;
}

/** A page of the document (1.7, spec 6.8): a tab in viewers. */
export interface PageSettings {
  /** The tab's name. */
  title: string;
  /** This page needs the network (over the package's online): offline, viewers say so in its tab, and show the others. */
  online?: 'required' | 'optional';
  /** The table the page's jazmin.query and jazmin.count read when it names none (else the first table). */
  table?: string;
  /** Page settings for this page's PDFs, over the package's. */
  pdf?: PdfSettings;
  /** Its buttons, over the page file's own actions; the page's code can turn allowed ones off and on (jazmin.setActions). */
  actions?: { print?: boolean; pdf?: boolean; image?: boolean };
}

/** One of package.pages: a stored HTML page and its settings. */
export interface PackagePage extends PageSettings {
  path: string;
}

/** A page in a file group's directory: shown after package.pages, by order (pages without one last), then by path. */
export interface GroupPage extends PageSettings {
  order?: number;
}

/** Settings for viewers that render a file's embedded website. */
/** A key of a table's order (spec 6.7): text compared ignoring case and accents, and/or with numbers by value. */
export interface SortKey {
  column: string;
  /** apple, Banana, Émile: case and accents ignored. */
  nocase?: boolean;
  /** A2 before A10: the numbers inside the text by value. */
  natural?: boolean;
}

/** A table's order: column names (compared as values), or keys with other text comparisons. */
export type SortOrder = (string | SortKey)[];

export interface PackageSettings {
  entry?: string;
  title?: string;
  /** https origins the rendered page may contact. */
  allowedOrigins?: string[];
  allowWasm?: boolean;
  /** The document's page settings for PDFs (format 1.4). */
  pdf?: PdfSettings;
  /** What the document may change (format 1.4; docs/design/editable-documents.md). */
  edit?: EditSettings;
  /** The owner's key service for the file's online locks (1.7, spec 6.8.2): an https address viewers sign in at. */
  keyService?: string;
  /** How viewers show masked columns' revealed values, by column (1.7, spec 7.6.8). */
  masks?: Record<string, MaskViewSettings>;
  /**
   * The document needs the network (1.7, spec 6.8): 'required' (it doesn't work offline) or 'optional' (it works with
   * less). Viewers say it needs to be online. Needs allowedOrigins, the sites it loads from.
   */
  online?: 'required' | 'optional';
  /** The document's pages, shown as tabs in this order (1.7, spec 6.8). entry is one of them (the first, when left out). */
  pages?: PackagePage[];
  /**
   * The document's own files (1.7, spec 6.8): stored paths, or folders ending in '/'. Viewers keep them, and the pages,
   * out of lists of the file's files; pages load them as before. Names here are seen by every key of a shared file.
   */
  files?: string[];
}

/** How viewers show a masked column's revealed values (defaults: 'value', 30, true, 60). */
export interface MaskViewSettings {
  /** One value at a time, or the whole column. */
  reveal?: 'value' | 'column';
  /** How long a revealed value shows; 0: while unlocked. */
  seconds?: number;
  /** Mask again when the viewer's window is hidden or loses focus. */
  whenHidden?: boolean;
  /** Mask again after this long without input; 0: never. */
  idleSeconds?: number;
  /** false: viewers never export its revealed values (an export has what they show). Default true: when asked. */
  export?: boolean;
}

/**
 * A masked column (1.7, spec 7.6.8): shown masked to keys granted it until its lock opens. Shared files only. show:
 * what a masked value shows ('none', the last characters, the first and last, the format kept, or a column the owner
 * fills); rows: a filter of the rows to mask (the others' values go to an unmasked column).
 */
export interface MaskOptions {
  lock: string;
  show?: 'none' | { last: number } | { first: number; last?: number } | { keepFormat: true; last?: number } | { column: string };
  rows?: Filter;
}

/** A masked column as a reader lists it. Until its lock is unlocked it isn't in columns or rows. */
export interface MaskedColumn {
  column: string;
  type: string;
  group: string;
  lock: LockInfo;
  /** The column with what its values show. */
  shown?: string;
  /** The column with its values in the rows that aren't masked. */
  unmasked?: string;
  /** Where the column is (or will be, once unlocked) in columns: viewers show it in its place. */
  at: number;
  /** The owner only: what its values show (the rule, as update({ masks }) takes it). */
  show?: MaskOptions['show'];
  /** The owner only: the rows masked, when not every row is. */
  rows?: Filter;
}

/** What a file's document may change: rows of one table, by their key. */
export interface EditSettings {
  /** The table (default: the file's first). */
  table?: string;
  /** The columns that identify a row: string, int, decimal, datetime or bool. */
  key: string[];
  /** The columns a change may set (not the key's). */
  columns?: string[];
  /** Whether rows may be added (default false). */
  add?: boolean;
  /** Whether rows may be deleted (default false). */
  delete?: boolean;
}

/** Changes to a file's rows: each row by its key, once per call. */
export interface Changes {
  /** The key, and the columns that change. */
  update?: JazminRow[];
  /** The key, and the columns set (the others are left empty). */
  add?: JazminRow[];
  /** The key only. */
  delete?: JazminRow[];
}

export interface ChangeConflict {
  op: 'update' | 'add' | 'delete';
  key: JazminRow;
  /** changed: a value differs from what the sender saw; exists: an added key is there; missing: the row is gone. */
  kind: 'changed' | 'exists' | 'missing';
  columns?: { name: string; before: unknown; wanted: unknown; now: unknown }[];
}

export interface ApplyChangesResult {
  /** The sender's access key id (shared files), or null. */
  sender: string | null;
  /** The file was rewritten since the changes were made (a new file id). */
  fileChanged: boolean;
  updated: number;
  added: number;
  deleted: number;
  /** Held: rows changed since the sender's copy (applied only with overwrite). */
  conflicts: ChangeConflict[];
  /** Never applied: what the document or the sender's grant doesn't allow. */
  refused: { op: string; key: JazminRow; reason: string }[];
}

export interface ApplyChangesOptions {
  /** The file's key (a shared file's owner key) or password. */
  key?: string | JazminKey;
  password?: string;
  /** A shared file: the sender's access key id, when known (otherwise each grant is tried). */
  keyId?: string;
  /** Apply rows changed since the sender's copy too. */
  overwrite?: boolean;
  /** Everything but the write: what would happen. */
  dryRun?: boolean;
  /** When the change file arrived (ms or Date; default now): checked against the sender's grant's expiry. */
  receivedAt?: number | Date;
}

/**
 * A change file for changes to an open file whose document allows them (package.edit), with the earlier values from
 * that file. Sealed with a shared file's submission key, or the key or password given for a file that isn't shared.
 */
export function writeChanges(source: JazminReader, changes: Changes, options?: { key?: string | JazminKey; password?: string }): Buffer;

/**
 * Applies a change file to the file at `path`, as its document allows changes now. Rows changed since the sender's
 * copy are held as conflicts; a shared file's sender may change only its grant's rows and columns.
 */
export function applyChanges(path: string, change: string | Uint8Array, options?: ApplyChangesOptions): ApplyChangesResult;

/** The kinds of file a submission may carry, told apart by their first bytes. */
export type SubmissionFileType = 'application/pdf' | 'image/jpeg' | 'image/png' | 'image/webp';

/** The kinds of file fileSubmission accepts unless told otherwise: PDF, JPEG, PNG and WebP. */
export const SUBMISSION_FILE_TYPES: readonly SubmissionFileType[];

export interface FileSubmissionOptions {
  /** The shared file's owner key. */
  key: string | JazminKey;
  /** The sender's access key id (the filing layout names each batch <key id>.<anything>.jzm). */
  keyId: string;
  /** When the batch arrived (ms or Date; default now), by the server's clock: checked against the grant's expiry. */
  receivedAt?: number | Date;
  /** The column that identifies a record (default 'id'): a record sent again changes the filed one. */
  idColumn?: string;
  /** 'replace' (default): a record sent again changes the filed one; 'skip': filed records never change. */
  onDuplicate?: 'replace' | 'skip';
  /** The json column listing each record's files (default 'attachments'). */
  filesColumn?: string;
  /** The kinds of file accepted (default all of SUBMISSION_FILE_TYPES). */
  fileTypes?: readonly SubmissionFileType[];
  /** Largest file (default 10 MB). */
  maxFileBytes?: number;
  /** Largest total of a batch's files, identical files counted once (default 50 MB). */
  maxBatchFileBytes?: number;
  /** Check everything but the write: what would be filed. */
  dryRun?: boolean;
}

export interface FileSubmissionResult {
  /** The sender's access key id. */
  sender: string;
  /** New records. */
  filed: number;
  /** Filed records changed. */
  updated: number;
  /** Rows that changed nothing (a batch sent twice). */
  duplicates: number;
  /** Files stored or newly shared. */
  files: number;
  /** The batch's columns the sender may not write, or the shared file doesn't have: not filed. */
  ignoredColumns: string[];
}

/**
 * Files a submission - records an access key holder sent back, locked with their submission key, with any files - into
 * the shared file at `path`, with its owner key, by the filing rules (USER-GUIDE 15.6): the sender's grant, expiry,
 * partitions and columns; records sent again; files checked by their first bytes and size. One append.
 * Throws JazminSubmissionRejectedError for a batch that must not be filed.
 */
export function fileSubmission(path: string, batch: string | Uint8Array, options: FileSubmissionOptions): FileSubmissionResult;

/** Where readers keep each expiring key's last-seen time (to detect a clock being set back). */
export type AccessState = false | { dir: string } | { read(name: string): string | undefined; write(name: string, text: string): void };

/** Makes a file access-controlled. Requires the owner's JazminKey as `key`. */
export interface AccessOptions {
  /** String or int column whose value names each row's partition, e.g. 'section'. */
  partitionBy?: string;
  /** Named column groups, e.g. { pii: ['salary', 'idNumber'] }. Other columns form group '*'. */
  columnGroups?: Record<string, string[]>;
  grants?: Grant[];
}

export interface AccessInfo {
  isOwner: boolean;
  partitionBy: string | null;
  columnGroups: string[];
  visiblePartitions: string[];
  visibleColumnGroups: string[];
  /** Access keys: this key's id, as the owner's grants list it. */
  keyId?: string;
  /** Access keys: whether opening needs an unlock token, and when access ends. */
  online?: boolean;
  expires?: string;
  /** Access keys: this key's limit on what it may send back (spec 7.9.1), absent when it has none. */
  edit?: EditLimit;
  /** Access keys: an older release lost this key's limit, so it may send nothing until the owner grants it again. */
  editLost?: true;
  /** Owner only. */
  grants?: {
    keyId: string; rows: '*' | string[]; columns: '*' | string[]; label?: string; mode: 'offline' | 'online'; expires?: string;
    /** Extra file groups this key sees (Grant.files); absent when it has none. A new grant for the key replaces them. */
    files?: '*' | string[];
    /** The key's limit on what it may send back (spec 7.9.1), absent when it has none. */
    edit?: EditLimit;
    /** An older release lost the key's limit (or it can't be read): it may send nothing until granted again with one. */
    editLost?: true;
    /** The key's limit is there but this library can't read it: it may send nothing. */
    editUnreadable?: true;
  }[];
  /** Owner only: the columns of each column group ('*' holds the columns of no named group). */
  groupColumns?: Record<string, string[]>;
}

/** One table of a file with several (WriteOptions.tables; docs/design/several-tables.md). */
export interface TableDefinition {
  /** Unique and non-empty. */
  name: string;
  columns: JazminColumnInput[];
  sortedBy?: SortOrder;
  /** Access-controlled files: the partition column. Partition names are shared by every table of the file. */
  partitionBy?: string;
  /** Access-controlled files: this table's restricted column groups. Group names are shared too. */
  columnGroups?: Record<string, string[]>;
  /** Default: the writer's chunkRows / chunkBytes. Small chunks (e.g. 256) suit tables looked up by key. */
  chunkRows?: number;
  chunkBytes?: number;
}

/**
 * Progress of a rewrite or write: 'sort' (rows put into a new sort order, when update() or compact() change it),
 * 'write' (rows written into the new file, after each chunk) and 'indexes' (indexes built at the end, per table).
 * `total` is null when the number of rows isn't known (rows from a generator).
 */
export interface RewriteProgress {
  stage: 'sort' | 'write' | 'indexes';
  done: number;
  total: number | null;
}

export interface RewriteProgressOptions {
  /** Called as the rewrite goes: see RewriteProgress. */
  onProgress?: (progress: RewriteProgress) => void;
  /**
   * Stops the rewrite at its next report with the signal's reason (an AbortError): write() leaves no file, update() and
   * compact() leave the file as it was.
   */
  signal?: AbortSignal;
}

export interface WriteOptions extends RewriteProgressOptions {
  /** Omit to infer the schema from the rows. */
  columns?: JazminColumnInput[];
  /**
   * Several tables, written one after another (JazminWriter.startTable), instead of columns, sortedBy and
   * access.partitionBy / columnGroups. Grants and keys stay file-wide.
   */
  tables?: TableDefinition[];
  metadata?: Record<string, JsonValue>;
  codec?: JazminCodec;
  /** Deflate 0-9, Brotli 0-11. */
  level?: number;
  /** Rows per chunk (default 4096). Smaller = finer random access. */
  chunkRows?: number;
  /** Flush a chunk once it reaches this many raw bytes (default 1 MiB). */
  chunkBytes?: number;
  /**
   * Threads compressing (and encrypting) chunks: worker threads start from the third chunk, so small files
   * never pay for them. 1 = this thread only (lowest memory). Default by priority: 'balanced' and 'speed' up
   * to 2 (more threads did not write faster), 'memory' 1; at most one fewer than the processors.
   */
  maxDegreeOfParallelism?: number;
  /** Memory or speed first (default 'balanced'): sets the default of maxDegreeOfParallelism. */
  priority?: JazminPriority;
  /**
   * Sorted indexes with keys and first row ids as differences from the previous entry's (reader feature
   * 'index-deltas'): much smaller for whole numbers and dates, and lookups as fast or faster. Readers before 1.2 refuse
   * such files, naming the feature. Default false until 2.0. An append keeps the file's choice.
   */
  compactIndexes?: boolean;
  /**
   * Access-controlled files with partitionBy: rows are stored grouped by partition, each partition's rows in the order
   * given, so rows of many partitions in turn don't make a chunk of nearly every row (a chunk holds one partition). Row
   * order and row numbers then differ from the order given. The writer holds back up to 65,536 rows (or about 16 MB, as
   * chunkBytes counts them), and writes a partition's rows once they fill a chunk, or the partitions holding the most
   * when it reaches that limit. A sortedBy must start with the partition column (rows already grouped). Default false:
   * rows are stored in the order given. As compact({ regroup: true }) for an existing file.
   */
  regroup?: boolean;
  /** Files to embed. Identical content is stored once. */
  files?: FileInput[];
  package?: PackageSettings;
  /** Export shapes saved in the file, offered by name. */
  shapes?: SavedShapeInput[];
  /**
   * Shared files: locks of stored files by id (1 to 64 characters), named by FileInput.lock (spec 6.8.1). In
   * update/append: add or change a lock (a new password; an online lock keeps its secret, so issued tokens still work),
   * or null to remove one (its files stay, unlocked); the file's other locks are kept.
   */
  locks?: Record<string, LockOptions | null>;
  key?: KeyInput;
  password?: string;
  /** PBKDF2 iterations for password encryption (default 600000). */
  kdfIterations?: number;
  /** Shorthand to add indexes: { country: 'sorted', name: ['trigram'] }. */
  indexes?: Record<string, JazminIndexKind | JazminIndexKind[]>;
  /** Detect ISO-8601 strings as datetime when inferring a schema. */
  detectDates?: boolean;
  /**
   * Rows must arrive in this order; recorded so updates can merge in place. Column names, or keys whose text compares
   * ignoring case and accents (nocase) or with the numbers inside it by value (natural), spec 6.7.
   */
  sortedBy?: SortOrder;
  access?: AccessOptions;
  /** Clock used for expiry calculations and file dates (default: the system clock). */
  now?: Date | number;
  /** Links between the tables, checked against them and kept in the metadata ('jazmin.links'). */
  links?: JazminLink[];
  /** A note for this version, shown by JazminReader.versions() (spec 11.3). An append or compact may set its own. */
  note?: string;
}

export interface ReadOptions {
  key?: KeyInput;
  password?: string;
  /** Online access keys: the "jzu1-..." token from the owner's key service. */
  unlockToken?: string;
  /**
   * Clock for expiry checks (default: the system clock).
   * @deprecated Removed in 2.0: setting it back lets an expired key open the file (docs/SECURITY-REVIEW.md, D1).
   */
  now?: Date | number;
  /** Expiring keys: where the last-seen record is kept (default: the user's app-data folder). */
  accessState?: AccessState;
  /** The table to read, by name (default: the first). */
  table?: string;
  /**
   * Open the file as of an earlier version (spec 11.3): the version number from JazminReader.versions(). 0 is the
   * full write; k is the file after k appends. Default: the newest version. A value past the newest is an error.
   */
  asOf?: number;
  /**
   * Memory or speed first (default 'balanced'). With 'speed', scans of files with one column group decompress the
   * next chunks on worker threads (up to 4; 2 for scans of more than a quarter of the columns) while rows are built.
   */
  priority?: JazminPriority;
}

/** One version a file holds (spec 11.3), as JazminReader.versions() gives it. */
export interface Version {
  /** The version number: 0 is the full write, k is the file after k appends. */
  version: number;
  /** When this version was written, in milliseconds since the epoch. */
  writtenAt: number;
  /** The note given when this version was written, or null. */
  note: string | null;
  /** Each table's live row count at this version, in the file's table order. */
  rows: { table: string; rows: number }[];
}

/** Operators for one column (GraphQL-style "where" input). */
export interface Condition {
  eq?: unknown;
  ne?: unknown;
  gt?: unknown;
  gte?: unknown;
  lt?: unknown;
  lte?: unknown;
  in?: unknown[];
  contains?: string;
  icontains?: string;
  startsWith?: string;
  isNull?: boolean;
  /** List columns: at least one item matches. A filter of the items' fields, or for items that are not objects, a condition on the item itself (`{ tags: { any: 'vip' } }`). */
  any?: Filter | Condition | string | number | bigint | boolean | Date | null;
  /** List columns: every item matches (an empty list does). */
  all?: Filter | Condition | string | number | bigint | boolean | Date | null;
  /** Object columns: the object's fields match. A null list or object matches nothing. */
  match?: Filter;
}

/** `{ column: value }` is shorthand for `{ column: { eq: value } }`; keys in one object are ANDed. */
export type Filter = {
  and?: Filter[];
  or?: Filter[];
  not?: Filter;
} & { [column: string]: Condition | string | number | bigint | boolean | Date | null | Filter[] | Filter | undefined };

/** What a read would cost (reader.estimate()): chunks, rows and stored bytes find() and count() read. */
export interface ReadEstimate {
  chunks: number;
  rows: number;
  bytes: number;
  countChunks: number;
  countRows: number;
  countBytes: number;
}

/** Progress of a long read, reported after each chunk: chunks finished and planned, and matching rows so far. */
export interface ReadProgress {
  done: number;
  total: number;
  matches: number;
}

export interface ProgressOptions {
  /** Called after each chunk is read (not at all when no chunk needs reading). */
  onProgress?: (progress: ReadProgress) => void;
  /** Stops the read before its next chunk: it throws (or rejects with) the signal's reason, an AbortError. */
  signal?: AbortSignal;
}

export interface QueryOptions extends ProgressOptions {
  /**
   * The columns of a row, each named once, in this order (default: every column). A name that is not a column, and a
   * column named twice, throw a JazminValidationError.
   */
  select?: string[];
  /**
   * The most rows that are given: a whole number from 0 (0 gives none). Not given, null or Infinity: all. A negative
   * number, a fraction and what is no number throw a JazminValidationError when the rows are asked for (spec 9.6).
   */
  limit?: number | null;
  /**
   * Rows that are passed over first: a whole number from 0. Not given or null: none. A negative number, a fraction
   * and what is no number throw a JazminValidationError when the rows are asked for (spec 9.6).
   */
  offset?: number | null;
  /** Last row first (1.7): in a file sorted by date, the newest first, as fast as the oldest. offset and limit count from the end. */
  reverse?: boolean;
}

export interface ExportOptions extends QueryOptions {
  filter?: Filter;
  /**
   * Masked columns (1.7, spec 7.6.8): 'merge' (the default) gives each as one column, as viewers show it; 'raw' as
   * stored (the masked column once unlocked, and its shown and unmasked columns apart).
   */
  masked?: 'merge' | 'raw';
  /**
   * With masked: 'merge': an unlocked masked column's values (true, the default), what they show (false), or the
   * values of only these columns.
   */
  revealMasked?: boolean | string[];
  /** JSON only. */
  pretty?: boolean;
  /** JSON only: leave out null properties. */
  omitNulls?: boolean;
  /**
   * CSV only: one character that is not a quote or a line end (default a comma; null is not given). Any other throws
   * a JazminValidationError before anything is written (spec 10.2).
   */
  delimiter?: string | null;
  /** CSV only: the end of each record, CRLF unless given (null is not given). No other text is a line end of CSV. */
  newline?: '\r\n' | '\n' | '\r' | null;
  /**
   * JSON and XML: the structure of the output (docs/design/export-shapes.md), or the name of a shape saved in the file
   * (run on its table). Use instead of select/limit/offset.
   */
  shape?: ExportShape | string;
  /**
   * XML only: the name of the root element (default 'jazmin'; with a shape 'export'). A name has the letters A-Z and
   * a-z, digits, `_`, `.` and `-`, and begins with a letter or `_`. Any other text throws a JazminValidationError
   * before anything is written (spec 10.3): the name is written as it stands. With no shape, null is not given.
   */
  root?: string | null;
  /** XML only, with no shape: the name of each row's element (default 'row'), by the rule of `root`. */
  row?: string | null;
}

/**
 * A node of an export shape: a column name (in a set of rows: its first value), a literal, an object of
 * nodes, a list (`$rows`), a constant (`$value`), a metadata member (`$meta`) or an aggregate.
 */
export type ShapeNode =
  | string | number | boolean | null
  | ShapeObject | ShapeList | ShapeLinkedList | ShapeLinkedOne
  | { $value: JsonValue } | { $meta: string }
  | { $count: true } | { $sum: string } | { $min: string } | { $max: string };

export interface ShapeObject { [member: string]: ShapeNode }

/** A list: one item per row, or per distinct `$groupBy` key (the item then sees the group's rows). */
export interface ShapeList {
  $rows: ShapeNode;
  $filter?: Filter;
  $groupBy?: string | string[];
  /** Column names; prefix with '-' for descending. Nulls first. */
  $sort?: string[];
  $limit?: number;
  /** XML element name of each item (default 'item'). */
  $xmlItem?: string;
}

/**
 * A list of the rows of another table of the file, linked to the row (or set) it is written for
 * (docs/design/export-shapes.md section 7). Column names inside are the linked table's.
 */
export interface ShapeLinkedList extends Omit<ShapeList, '$rows'> {
  /** The linked table. */
  $from: string;
  /** Linked table's column -> this row's column, e.g. { customer_id: 'id' }; every pair must be equal. */
  $on: Record<string, string>;
  $rows: ShapeNode;
}

/** The linked rows of another table as one set: first values, aggregates and lists; null when none are linked. */
export interface ShapeLinkedOne {
  $from: string;
  $on: Record<string, string>;
  $filter?: Filter;
  $one: ShapeNode;
}

export type ExportShape = ShapeObject | ShapeList;

export type QueryPlan =
  | { strategy: 'index'; candidateRows: number }
  | { strategy: 'scan'; chunks: number; chunksSkipped: number };

/** Column values as arrays (JazminReader.columnArrays). */
export interface ColumnArrays {
  rowCount: number;
  /** int, float and datetime (milliseconds) as Float64Array; bool as Uint8Array (1 = true); other types as arrays. */
  values: Record<string, Float64Array | Uint8Array | unknown[]>;
  /** For typed columns with nulls: bit (i & 7) of byte (i >> 3) is set where row i is null (the value is NaN, or 0). */
  nulls: Record<string, Uint8Array>;
}

/** What reader.verify() checked: every section of the file's current version. */
export interface VerifyResult {
  /**
   * How each section was checked: 'signature' (a shared file: each section against the owner's signature),
   * 'encryption' (each section's authentication tag: a change to any section is caught) or 'checksum' (a plain file:
   * CRC-32, accidental damage only).
   */
  checkedBy: 'signature' | 'encryption' | 'checksum';
  sections: number;
  /** Bytes checked (the 64-byte preamble and 44-byte trailer are checked for allowed values and not counted). */
  bytes: number;
  /** Bytes earlier versions left behind (after appends): not used, not checked; compact() removes them. 0 in a file never appended to. */
  unusedBytes: number;
  /** The publisher signature block before the header (User Guide 26), checked to be whole, not who signed it; or 0. */
  publisherBytes: number;
}

/** How a file's bytes are used (reader.storage()): what compact() would give back. */
export interface StorageReport {
  /** The file's size. */
  fileBytes: number;
  /** Bytes the current version uses. */
  usedBytes: number;
  /** Bytes it no longer uses: headers and sections appends replaced, embedded files replaced or removed, an interrupted append. */
  unusedBytes: number;
  /** Rows deleted (or replaced) by appends, still stored until compact(). */
  deletedRows: number;
  /** Their bytes, estimated from the chunks they are in. */
  deletedBytes: number;
  /** Appends since the file was last written in full. */
  appendCount: number;
  tables: {
    name: string;
    /** Live rows. */
    rows: number;
    deletedRows: number;
    deletedBytes: number;
    chunks: number;
    /** Stored rows per chunk, on average: appends add small chunks, which compact({ regroup: true }) merges. */
    rowsPerChunk: number;
    /** Each index's segments: 1 after a full write, one more per append; compact() merges them. */
    indexes: { column: string; kind: 'sorted' | 'trigram'; segments: number }[];
  }[];
}

/** A link between a file's tables: each row of `from` refers to the row of `to` with equal values in the columns. */
export interface JazminLink {
  name: string;
  /** table: a table's name ('' for a file's single unnamed table). */
  from: { table: string; columns: string[] };
  to: { table: string; columns: string[] };
}

/** A link checked against the rows (reader.checkLinks()). */
export interface LinkCheck {
  name: string;
  from: { table: string; columns: string[] };
  to: { table: string; columns: string[] };
  /** Rows of `from` checked. */
  rows: number;
  /** Rows with no value to link by. */
  empty: number;
  /** Rows whose link finds nothing; examples: the first few of their values. */
  missing: number;
  examples: unknown[][];
  /** Target values that repeat (a link should find one row); duplicateExamples: the first few. */
  duplicateTargets: number;
  duplicateExamples: unknown[][];
  /** 'merge': both tables sorted by the link columns, walked side by side; 'hash': the target's values held. */
  method: 'merge' | 'hash';
}

/** reader.advise(): layout advice from chunk directories and statistics (no rows decoded). */
export interface LayoutAdvice {
  rows: number;
  chunks: number;
  rowsPerChunk: number;
  bytesPerChunk: number;
  sortedBy: string[];
  /** Per requested column: how many chunks the rows of one value lie in, and what reading one value costs. */
  columns: { column: string; indexed: boolean; chunksPerValue: number | null; bytesPerValue: number | null; distinctValues: number | null }[];
  /** Access-controlled files: each partition's chunks and rows. */
  partitions: { partition: string; chunks: number; rows: number }[];
  /** A sortedBy or chunkRows that would make those lookups read less, partitions compact({ regroup: true }) would merge. */
  suggestions: string[];
}

/** What a query read: explain(filter, { analyze: true }). */
export interface QueryCost {
  /** Rows the query returned. */
  rows: number;
  /** Bytes of the sections read: chunks, index pages, statistics and directories. */
  bytesRead: number;
  /** Chunks read and decoded. */
  chunksRead: number;
  /** Index sections read: index directories, pages and trigram indexes. */
  indexPagesRead: number;
  /** Column streams decoded: one per column per chunk. */
  columnsDecoded: number;
  /** Time taken, in milliseconds. */
  ms: number;
}

export class JazminKey {
  constructor(bytes: Uint8Array);
  static generate(): JazminKey;
  /** Parses "jzk1-..." text; throws JazminKeyError on a checksum mismatch. */
  static parse(text: string): JazminKey;
  static from(value: JazminKey | string | Uint8Array): JazminKey;
  readonly bytes: Buffer;
  /** 65-byte uncompressed P-256 public key used to sign access-controlled files. */
  readonly ownerPublicKey: Buffer;
  /** Issues a new access key; grant it rows/columns with `access.grants` or grantAccess(). */
  createAccessKey(): JazminAccessKey;
  /**
   * The submission key of one of this owner's access keys (spec 7.8): the key of the files its holder sends back.
   * The holder gets the same key from the shared file (reader.submissionKey).
   */
  submissionKey(accessKey: JazminAccessKey | string): JazminKey;
  /** The key's secret text ("jzk1-..."), to store in a secret manager or pass to parse(). Keep it out of logs. */
  export(): string;
  /** @deprecated To get the key's secret text, use export(): from 2.0, toString() won't print the secret. */
  toString(): string;
}

/** Opens only the parts of an access-controlled file it was granted ("jza1-..."). */
export class JazminAccessKey {
  constructor(secret: Uint8Array, ownerFingerprint: Uint8Array);
  static parse(text: string): JazminAccessKey;
  readonly secret: Buffer;
  readonly ownerFingerprint: Buffer;
  /** Short public identifier, safe to log. */
  readonly id: string;
  /** The key's secret text ("jza1-..."), to send to its holder or pass to parse(). Keep it out of logs. */
  export(): string;
  /** @deprecated To get the key's secret text, use export(): from 2.0, toString() prints only the key's id. */
  toString(): string;
}

/** One table's row changes in update()'s `tables`: as update()'s own options change its main table. */
export interface TableChanges {
  insert?: Record<string, unknown>[];
  upsert?: Record<string, unknown>[];
  keyColumns?: string[];
  delete?: Filter;
  set?: Record<string, unknown>;
  where?: Filter;
  indexes?: Record<string, JazminIndexKind | JazminIndexKind[] | null>;
  sortedBy?: SortOrder | null;
  /** Nested columns given fields at the end of their objects: their new definitions (USER-GUIDE 4.2). */
  columns?: JazminColumnInput[];
  /**
   * Masks changed (1.7, spec 7.6.8): a column masked (again) for the keys that see it, or unmasked (null) for the
   * keys that had it masked. Shared files, with the owner key.
   */
  masks?: Record<string, MaskOptions | null>;
}

export interface UpdateOptions extends RewriteProgressOptions {
  /** Required for encrypted files; the OWNER key for access-controlled files. */
  key?: KeyInput;
  password?: string;
  /** The main table's masks changed (see TableChanges.masks). */
  masks?: Record<string, MaskOptions | null>;
  insert?: Record<string, unknown>[];
  /** Replace rows whose keyColumns match; insert the rest. The last row for a key wins. */
  upsert?: Record<string, unknown>[];
  keyColumns?: string[];
  delete?: Filter;
  /** Merged into the existing metadata. */
  metadata?: Record<string, JsonValue>;
  /** A note for the new version, shown by JazminReader.versions() (spec 11.3). compact() collapses history to one version. */
  note?: string;
  grant?: Grant[];
  revoke?: (JazminAccessKey | string)[];
  codec?: JazminCodec;
  level?: number;
  chunkRows?: number;
  chunkBytes?: number;
  /** Threads compressing chunks (default by priority, as for a new file; 1 = this thread only). */
  maxDegreeOfParallelism?: number;
  /** Memory or speed first while the file is rewritten (default 'balanced'). */
  priority?: JazminPriority;
  /** Sorted indexes with keys as differences (see WriteOptions.compactIndexes). Default: as the file has them. */
  compactIndexes?: boolean;
  /** Clock used to drop expired grants (default: the system clock). */
  now?: Date | number;
  /** Embedded files to add (a path that exists is replaced). */
  addFiles?: FileInput[];
  /** Paths of embedded files to remove. */
  removeFiles?: string[];
  package?: PackageSettings;
  /** Shared files: locks to add, change, or remove (null), as WriteOptions.locks; the file's other locks are kept. */
  locks?: Record<string, LockOptions | null>;
  /** Saved export shapes to add (a name that exists is replaced). */
  addShapes?: SavedShapeInput[];
  /** Names of saved export shapes to remove. */
  removeShapes?: string[];
  /** The table the rows change in (default: the first). The file's other tables are kept. */
  table?: string;
  /**
   * The indexes a column has afterwards ('sorted', 'trigram', both, or [] for none); columns not named keep theirs. The
   * first sortedBy column keeps no sorted index (the sort order finds its values); re-sorted away from it, the old first
   * sort column gets a sorted index unless named here.
   */
  indexes?: Record<string, JazminIndexKind | JazminIndexKind[] | null>;
  /** A new sort order (null or [] for none): every row is put in it, within a memory budget. */
  sortedBy?: SortOrder | null;
  /** Rows sorted in memory at a time when re-sorting (default by priority: 10,000, 25,000 or 100,000); more go through temporary files locked with a key of their own. */
  sortRunRows?: number;
  /** New tables, written after the others. rows: any iterable, read once (put in sortedBy's order within the memory budget). */
  addTables?: (TableDefinition & { rows?: Iterable<JazminRow> })[];
  /** Tables to leave out; saved shapes and package.edit that read one are refused unless they go too. */
  removeTables?: string[];
  /** Tables to rename, old name to new; saved shapes and package.edit follow. A file's single unnamed table is ''. */
  renameTables?: Record<string, string>;
  /** The links between tables, replacing the file's ([] for none); without it the file's are kept, following renames. */
  links?: JazminLink[];
  /** Columns set on the rows `where` matches; rows whose sort columns change move to their place. They go together. */
  set?: Record<string, unknown>;
  /** The rows `set` changes ({} for every row). */
  where?: Filter;
  /** Other tables' changes, in the same rewrite (the options above change the main table, `table`). */
  tables?: Record<string, TableChanges>;
  /** Nested columns given fields at the end of their objects: their new definitions (USER-GUIDE 4.2). */
  columns?: JazminColumnInput[];
}

export interface UpdateResult {
  rowCount: number;
  inserted: number;
  updated: number;
  deleted: number;
  /** Grants dropped because they had expired. */
  expiredGrantsRemoved: number;
  /** With `tables`: the main table's and each named table's counts, by the table's name afterwards. */
  tables?: Record<string, { rowCount: number; inserted: number; updated: number; deleted: number }>;
}

/** Streams the file into a new version with the changes applied, then atomically replaces it. */
export function update(path: string, options: UpdateOptions): UpdateResult;

export interface AppendOptions extends Omit<UpdateOptions, 'revoke' | 'compactIndexes' | 'onProgress' | 'signal'> {
  /** Compact automatically afterwards when either threshold is reached. */
  autoCompact?: { deletedRatio?: number; appends?: number };
}

export interface AppendResult extends UpdateResult {
  appendCount: number;
  deletedRowCount: number;
  compacted: boolean;
}

/**
 * Applies changes by appending them to the end of the file (existing bytes are never modified).
 * Cost is proportional to the change. Deleted/replaced rows are recorded and removed by compact().
 * In a sortedBy file, appended rows must sort after the existing rows.
 */
export function append(path: string, options: AppendOptions): AppendResult;

/** beginAppend()'s options: append()'s, without the rows (give those with insert(), upsert() and delete()). */
export type TransactionOptions = Omit<AppendOptions, 'insert' | 'upsert' | 'delete'>;

/**
 * Calls collected in memory and written by commit() as one append: all of them or none, with one pair of flushes to
 * disk. They are written in call order, and each call's delete and upsert see the file as the earlier calls leave it.
 * A call that would see a row an earlier call adds (a delete matching it, an upsert with its key, rows sorting before
 * it in a sorted file) is refused at commit. No lock or file handle is held until commit().
 */
export interface JazminTransaction {
  insert(rows: Record<string, unknown>[]): void;
  /** Needs keyColumns in beginAppend()'s options. */
  upsert(rows: Record<string, unknown>[]): void;
  delete(filter: Filter): void;
  /** Writes one append and returns its result. If it fails the file is left as it was; either way the transaction ends. */
  commit(): AppendResult;
  /** Discards the calls. */
  rollback(): void;
}

/** Starts a transaction on a file: its calls are written by commit() as one append. */
export function beginAppend(path: string, options?: TransactionOptions): JazminTransaction;

/**
 * openWriter()'s options: append()'s that apply to every batch. Those that change the file as a whole (metadata,
 * grant, files, package, shapes, locks, columns) are refused: use append() or beginAppend() for them.
 */
export interface WriterOptions extends Omit<AppendOptions, 'insert' | 'upsert' | 'delete' | 'metadata' | 'grant' | 'addFiles' | 'removeFiles' | 'package' | 'addShapes' | 'removeShapes' | 'locks' | 'columns'> {
  /** Milliseconds to wait for more calls before a batch is written (default 0: the next turn of the event loop). */
  maxDelay?: number;
  /** Rows per append at most (default 10,000); a single call with more is written alone. */
  maxRows?: number;
}

/**
 * Many callers' changes merged into few appends (group commit). Each call resolves with the result of the append that
 * wrote it, shared by the other calls in that batch, or rejects with its own error: a failed batch is tried again in
 * halves. Calls are written in call order; a call that would see a row an earlier call adds starts a new append.
 */
export interface JazminAppendWriter {
  insert(rows: Record<string, unknown>[]): Promise<AppendResult>;
  /** Needs keyColumns in openWriter()'s options. */
  upsert(rows: Record<string, unknown>[]): Promise<AppendResult>;
  delete(filter: Filter): Promise<AppendResult>;
  /** Writes what is waiting now and resolves once it is written (or has failed). */
  flush(): Promise<void>;
  /** Writes what is waiting, then refuses further calls. */
  close(): Promise<void>;
}

/** Opens a group writer on a file. The flushes to disk are awaited, so the event loop is not blocked while they run. */
export function openWriter(path: string, options?: WriterOptions): JazminAppendWriter;

/**
 * Key service: the unlock token (jzf1-...) of an online lock of the file's stored files, for reader.unlock(lockId,
 * { unlockToken }), after the service's own checks (owner key required). It stays the same across updates and appends.
 */
export function issueFileUnlockToken(path: string, ownerKey: KeyInput, lockId: string): string;
/** Key service: the unlock tokens of the file's online locks, for services that store them (owner key required). */
export function listFileUnlockTokens(path: string, ownerKey: KeyInput): { lockId: string; kind: 'online' | 'both'; keyService?: string; token: string }[];
/** Key service: the unlock token for an online grant, if it exists and has not expired (owner key required). */
export function issueUnlockToken(path: string, ownerKey: KeyInput, accessKey: JazminAccessKey | string, options?: { now?: Date | number }): string;
/** The access key a shared file grants, by its id or the key itself, from the grant list (owner key required). */
export function accessKeyOf(path: string, ownerKey: KeyInput, accessKey: JazminAccessKey | string): JazminAccessKey;
/** Key service: every online grant's token, for services that store them. */
export function listUnlockTokens(path: string, ownerKey: KeyInput): { keyId: string; label?: string; expires?: string; token: string }[];

/**
 * C# classes for a table's columns (reader.columns), for the .NET library's Query<T> / DeserializeObject<T> (J-8,
 * docs/design/schema-and-codegen.md section 3). Returns the source text: a POCO per nested object, the top one first.
 * `name` is the top class (default the PascalCase table name, or Row); `namespace` is the C# namespace (default
 * Jazmin.Generated); `table` gives the default name. Printed by `jazmin schema --as cs`.
 */
export function toCSharp(columns: JazminColumn[], options?: { name?: string; namespace?: string; table?: string }): string;

/**
 * TypeScript interfaces describing what find() returns for a table's columns (reader.columns) (J-8, section 3.2).
 * Returns the source text: an interface per nested object, the top one first. `name` is the top interface (default the
 * PascalCase table name, or Row); `table` gives the default name. Printed by `jazmin schema --as ts`.
 */
export function toTypeScript(columns: JazminColumn[], options?: { name?: string; table?: string }): string;
/** What can be read without a key: the file id (send it with a key id to your key service) and its features. */
export function inspect(path: string): {
  fileId: string; version: string; encrypted: boolean; passwordProtected: boolean; accessControlled: boolean; appended: boolean;
};

/**
 * Rewrites the file in full: drops deleted rows and superseded data, re-locks with fresh secrets. With `regroup` (an
 * access-controlled file without sortedBy, or sorted by its partition column first), each partition's rows are
 * written together, in their file order: appends leave one chunk per append, and regrouping merges them.
 */
export function compact(path: string, options?: UpdateOptions & { regroup?: boolean }):
  { rowCount: number; bytesBefore: number; bytesAfter: number; expiredGrantsRemoved: number };
/**
 * Encrypts a file again under a new key or password, without decoding its rows: every section is decrypted and
 * encrypted again as stored. Only the new key or password opens the result. A file with appends is compacted first.
 * Not for access-controlled files.
 */
export function rotateKey(path: string, options: {
  key?: KeyInput; password?: string; newKey?: KeyInput; newPassword?: string; kdfIterations?: number;
}): { sections: number; bytes: number };
/**
 * A shared (access-controlled) file under a new owner key (default: generated). Every access key is replaced too: each
 * grant keeps its rows, columns, files, label, expiry and mode under a new key. Online grants need new unlock tokens.
 * Expired grants are dropped. The file is rewritten with fresh secrets.
 */
export function rotateOwnerKey(path: string, options: { key: KeyInput; newKey?: KeyInput; now?: Date | number }): {
  ownerKey: JazminKey;
  accessKeys: { previous: string; key: JazminAccessKey; label?: string; mode: 'offline' | 'online'; expires?: Date }[];
};
/**
 * Owner only: lets accessKey see the given partitions / column groups (rewrites the file). A key not yet granted gets
 * every partition and column group unless given: say rows and columns for such a key ('*' for all), as leaving one
 * out warns, as for any grant. A key already granted keeps what isn't given (rows, columns, label, expiry, online
 * mode, file groups). update({ grant }) replaces a grant whole.
 */
export function grantAccess(path: string, ownerKey: KeyInput, accessKey: JazminAccessKey | string,
  grant?: { rows?: '*' | string[]; columns?: '*' | string[]; label?: string; edit?: EditLimit | null }): UpdateResult;
/** Owner only: removes a key's access; the new version uses fresh secrets. */
export function revokeAccess(path: string, ownerKey: KeyInput, accessKey: JazminAccessKey | string): UpdateResult;

export class JazminReader implements Iterable<JazminRow> {
  constructor(source: string | Uint8Array, options?: ReadOptions);
  /** Names of the file's tables, in order. */
  readonly tables: string[];
  /** Name of the table this reader reads. */
  readonly table: string;
  /**
   * Another table of this file, without opening it again: shares the open file, keys and checks. Close it too;
   * the file closes with the last reader.
   */
  openTable(name: string): JazminReader;
  readonly columns: JazminColumn[];
  /**
   * A JSON Schema (draft 2020-12) describing one row of this reader's table, nested columns included (spec 5.4).
   * Identical to the .NET library's JsonSchema(). For a multi-table file, openTable(name).jsonSchema() covers the others.
   */
  jsonSchema(): Record<string, JsonValue>;
  readonly metadata: Record<string, JsonValue>;
  /** The links the file declares between its tables (metadata 'jazmin.links'). */
  readonly links: JazminLink[];
  /** Each declared link checked against the rows this key sees; reads only the link columns. */
  checkLinks(options?: { limit?: number; links?: JazminLink[] }): LinkCheck[];
  readonly rowCount: number;
  readonly chunkCount: number;
  readonly encrypted: boolean;
  /** Live rows in the file this key may not see. */
  readonly hiddenRowCount: number;
  /** Rows deleted by appends and not yet removed by compaction. */
  readonly deletedRowCount: number;
  /** Appends since the file was last written in full. */
  readonly appendCount: number;
  /** The file's id (hex); a rewrite (update, compact) gives it a new one. */
  readonly fileId: string;
  /** When the file was last written (its last append, or when it was created), by the writer's clock. */
  readonly writtenAt: Date;
  /**
   * The reader features the file needs (spec 3.2), such as 'index-deltas' (compact indexes) or 'nested-columns': a reader
   * that doesn't know one refuses the file. Empty for files every 1.x release reads.
   */
  readonly readerFeatures: string[];
  /**
   * The writer features of the file (spec 12), such as 'file-locks': a library that doesn't know one refuses to modify
   * the file, and still reads it.
   */
  readonly writerFeatures: string[];
  /**
   * The submission key (spec 7.8): lock the files you send back to the owner with it. Only an access key that opened
   * this file has it; null for the owner and for files written before submission keys existed.
   */
  readonly submissionKey: JazminKey | null;
  /** True when an interrupted append was found at the end of the file and the previous version was used. */
  readonly recovered: boolean;
  /** The order's leading plain keys: those every reader relies on (see sort). */
  readonly sortedBy: string[] | undefined;
  /** The whole order when a key compares text another way (1.7, spec 6.7); else undefined (the order is sortedBy). */
  readonly sort: SortKey[] | undefined;
  readonly kdfIterations: number | undefined;
  /** Access-control details, or null for ordinary files. */
  readonly access: AccessInfo | null;
  readonly indexes: { column: string; kind: JazminIndexKind }[];
  /** Embedded files this key can see. */
  readonly files: FileInfo[];
  readonly package: PackageSettings | undefined;
  /**
   * What this key may send back through the document now (spec 7.9.1): package.edit narrowed by the key's limit and the
   * columns it sees; null when the document takes no changes.
   */
  readonly edit: (EditSettings & { columns: string[]; add: boolean; delete: boolean }) | null;
  /** Saved export shapes this key can use (by name); use one with toJSON(reader, { shape: name }). */
  readonly shapes: SavedShape[];
  /** Locks of the stored files this key can see (1.7). */
  readonly locks: LockInfo[];
  /** This table's masked columns (1.7, spec 7.6.8); unlock() with their lock adds them to columns and rows. */
  readonly masked: MaskedColumn[];
  /**
   * Opens a lock for as long as the reader is open: { password }, { unlockToken } (from the file owner's key service), or
   * both, as its kind needs. Throws JazminKeyError when they are wrong.
   */
  unlock(lockId: string, secrets: { password?: string; unlockToken?: string }): void;
  /** A whole embedded file (checked against its SHA-256). */
  readFile(path: string): Buffer;
  /** Bytes [start, end) of an embedded file; only the blocks involved are read. */
  readFileRange(path: string, start?: number, end?: number): Buffer;
  /** An embedded file as a stream, block by block. */
  openFile(path: string): import('node:stream').Readable;
  get(rowId: number): JazminRow;
  rows(options?: QueryOptions): Generator<JazminRow>;
  find(filter: Filter | null | undefined, options?: QueryOptions): Generator<JazminRow>;
  /**
   * find() for async code: chunks are read with non-blocking reads, a few ahead of decoding, and other work
   * gets the event loop between chunks. Same rows, same order. One query at a time per reader.
   */
  findAsync(filter: Filter | null | undefined, options?: QueryOptions): AsyncGenerator<JazminRow>;
  /** findAsync() yielding each chunk's rows as one array: as fast as find(), still non-blocking. */
  findBatchesAsync(filter: Filter | null | undefined, options?: QueryOptions): AsyncGenerator<JazminRow[]>;
  rowsAsync(options?: QueryOptions): AsyncGenerator<JazminRow>;
  /**
   * Matching rows. Exact index answers and chunks whose statistics prove every row matches are counted without
   * reading rows; elsewhere only the filter's columns are decoded.
   */
  count(filter?: Filter | null, options?: ProgressOptions): number;
  /** count() for async code: the event loop gets a turn between chunks, so a signal aborted meanwhile stops it. */
  countAsync(filter?: Filter | null, options?: ProgressOptions): Promise<number>;
  /**
   * Column values as arrays, for charts and totals: far less memory than an object per row. Integers beyond ±2^53 are
   * refused (a Float64Array cannot hold them exactly).
   */
  columnArrays(filter?: Filter | null, options?: { select?: string[]; offset?: number; limit?: number } & ProgressOptions): ColumnArrays;
  /** Layout advice for lookups of these columns (chunk directories and statistics only). */
  advise(options?: { columns?: string[] }): LayoutAdvice;
  /**
   * How the file's bytes are used, for deciding whether to compact it: used and unused bytes, deleted rows still
   * stored, chunks and index segments per table. Reads directories, not rows. Owner key for shared files.
   */
  storage(): StorageReport;
  /**
   * Checks every section of the file's current version, not only those queries read: throws a JazminFormatError
   * naming the first section that changed or is damaged. One section at a time. Owner key for shared files.
   * `quick` (a plain file; other files are checked the same either way): each section's CRC-32 and envelope without
   * decompressing it, several times faster; a changed decompressed length in a compressed section's envelope is then
   * left to the query that reads the section.
   */
  verify(options?: { quick?: boolean }): VerifyResult;
  explain(filter: Filter): QueryPlan;
  /**
   * Runs the query (with any find() options) and reports what it read. Indexes and the last chunk this reader
   * already holds are not read again: analyze on a freshly opened reader to see a query's full cost.
   */
  explain(filter: Filter, options: QueryOptions & { analyze: true }): QueryPlan & QueryCost;
  explain(filter: Filter, options?: QueryOptions & { analyze?: boolean }): QueryPlan | (QueryPlan & QueryCost);
  /**
   * What a read would cost, known before it starts (no rows are read): chunks, rows and stored bytes find() reads at
   * most, and those count() reads (0 when indexes or chunk statistics answer it).
   */
  estimate(filter?: Filter | null, options?: { offset?: number }): ReadEstimate;
  /**
   * Whether the file at this reader's path is no longer the version it opened: an append added a version, or update(),
   * compact() or a key rotation replaced it. Cheap: the file's id, size and last 44 bytes are compared. Bytes left by an
   * interrupted append are not a change; a file that is gone is. Throws JazminValidationError for a reader opened from bytes.
   */
  changed(): boolean;
  /**
   * This reader when the file is unchanged; otherwise a NEW reader of the new version, opened from the same path with the
   * same options. This reader keeps reading its version until you close it. If the new version can't be opened (key
   * revoked or expired, file damaged), throws as open() would and this reader is untouched.
   */
  refresh(): JazminReader;
  /**
   * The versions this file holds (spec 11.3), newest first. Version 0 is the full write; version k is the file after
   * k appends. Open an earlier version with ReadOptions.asOf. For an access-controlled file this needs the owner key.
   */
  versions(): Version[];
  close(): void;
  [Symbol.iterator](): Iterator<JazminRow>;
}

/** A reader leased from a JazminReaderCache: release it when the request is done (or `using`). */
export interface JazminReaderLease {
  /** For this lease only: don't close it, and don't use it after release(). */
  readonly reader: JazminReader;
  /** Releases the lease (twice is harmless): the reader stays open for the next request. */
  release(): void;
  [Symbol.dispose](): void;
}

/**
 * Open readers kept for the next request, least recently used closed first (default max 100). open() leases a reader:
 * an idle cached reader is checked with changed() and replaced by refresh() when its file changed; a reader in use
 * gets a separate reader for that lease only. Entries are matched by path and an HMAC of key, password, unlock token,
 * table and priority. An expired key is dropped and refused as open() refuses it.
 */
export class JazminReaderCache {
  constructor(options?: { max?: number });
  readonly max: number;
  /** How many readers are cached. */
  readonly size: number;
  open(path: string, options?: ReadOptions): JazminReaderLease;
  /** Closes every cached reader; those leased now close when their leases are released. */
  clear(): void;
  /** clear(), and open() refuses from now on. */
  close(): void;
  [Symbol.dispose](): void;
}

export class JazminWriter {
  /**
   * target: file path, or null to build in memory (finish() then returns a Buffer). Where a file is at the path, the new
   * one is written beside it and takes its place at finish(): until then, and when the writer fails or is given up, the
   * file that was there stays as it was.
   */
  constructor(target: string | null, options: WriteOptions & ({ columns: JazminColumnInput[] } | { tables: TableDefinition[] }));
  /** Columns, row count and name of the table rows go to. */
  readonly columns: JazminColumn[];
  readonly rowCount: number;
  readonly table: string;
  /** Rows written from now on go to this table (declared in `tables`). Any order, each table once. */
  startTable(name: string): void;
  writeRow(row: Record<string, unknown>): void;
  writeRows(rows: Iterable<Record<string, unknown>>): void;
  /** writeRows() for async code: also takes async iterables (database cursors); never blocks the event loop. */
  writeRowsAsync(rows: Iterable<Record<string, unknown>> | AsyncIterable<Record<string, unknown>>): Promise<void>;
  /** Embeds a file; identical content is stored once. */
  addFile(file: FileInput): void;
  addFile(path: string, content: Uint8Array | string, options?: { type?: string; groups?: '*' | string[] }): void;
  finish(): Buffer | undefined;
  /** finish() for async code: waits for the compression workers without blocking. */
  finishAsync(): Promise<Buffer | undefined>;
  /** Gives the file up: what was written of it is deleted, and a file that was at the path stays as it was. After finish(), it does nothing. */
  abort(): void;
}

export class JazminError extends Error {}
/** The key's access period has ended, or the system clock appears to have been set back. */
export class JazminAccessExpiredError extends JazminKeyError {}
/** An online key needs an unlock token: send fileId and keyId to your key service. */
export class JazminUnlockRequiredError extends JazminKeyError {
  readonly fileId: string;
  readonly keyId: string;
}
export class JazminFormatError extends JazminError {}
export class JazminKeyError extends JazminError {}
/** A stored file is locked: reader.unlock(lock, ...) with what `kind` needs opens it. */
export class JazminFileLockedError extends JazminKeyError {
  readonly path: string;
  readonly lock: string;
  readonly kind: 'password' | 'online' | 'both';
}
export class JazminValidationError extends JazminError {}
/** A submission that must not be filed (fileSubmission): the message says why. */
export class JazminSubmissionRejectedError extends JazminError {}

export const TYPES: readonly JazminType[];

export function open(source: string | Uint8Array, options?: ReadOptions): JazminReader;

/**
 * What verifyPublisher concludes (spec 6.9.8). 'certified': SmithSoft certified the publisher and nothing changed;
 * 'signed': signed with a key no trusted root certifies (no name or facts shown); 'withdrawn' / 'superseded': still
 * validly signed, but the publisher took it back or replaced it; 'changed', 'invalid' (with a reason), 'none' (no
 * publisher signature), 'not-verified' (not a valid file).
 */
export type PublisherStatus = 'certified' | 'signed' | 'changed' | 'withdrawn' | 'superseded' | 'invalid' | 'none' | 'not-verified';

/** Who signed: from the publisher's (or a co-signer's) certificate, as SmithSoft verified it. */
export interface PublisherIdentity {
  name: string | null;
  organization: string | null;
  /** The registration number in the ETSI form, for example 'NTRZA-2020/123456/07'. */
  registration: string | null;
  /** ISO 3166-1 country code. */
  country: string | null;
  /** The verified domain. */
  domain: string | null;
  kind: 'company' | 'individual' | null;
}

/** Everything but `status`, `reason` and `factsNeedKey` is null ([] for cosigners) unless the result is certified, withdrawn or superseded. */
export interface PublisherResult extends PublisherIdentity {
  status: PublisherStatus;
  /** changed: 'digest' | 'coverage'; invalid: 'block' | 'algorithms' | 'signature' | 'chain' | 'timestamp' | 'log' | 'revoked' | 'facts'; not-verified: 'not-a-valid-file'. */
  reason: string | null;
  /** The document code, for example 'JZ-7F3K9-2QD40'. */
  code: string | null;
  /** The document kind: 'payslip', 'statement', 'invoice', 'certificate', 'tax-certificate' or another. */
  documentKind: string | null;
  /** Which credential signed, as SmithSoft names it. */
  credential: string | null;
  /** When the signer says it signed (RFC 3339 UTC, always with milliseconds: '2026-10-01T09:00:00.000Z'; so with the other times here. Text of one length, so it sorts by time). */
  signedAt: string | null;
  /** When it was signed, as the time-stamp proves (RFC 3339 UTC). */
  timestamp: string | null;
  cosigners: PublisherIdentity[];
  /** The signed facts; null when there are none, or the file is encrypted and no key that opens it was given. */
  facts: Record<string, string> | null;
  /** The file is encrypted: the facts need its key or password. */
  factsNeedKey: boolean;
  /** The status stored in the file at signing, when it verifies. `from` is a time as `signedAt` is. */
  statusAnswer: { status: 'valid' | 'revoked' | 'withdrawn' | 'superseded'; from: string | null } | null;
  /** How fresh the revocation check is: the time of the newest statement used about the publisher's certificate (a time as `signedAt` is). */
  checkedAt: string | null;
}

export interface VerifyPublisherOptions {
  /** The file's key, owner key or access key: reads the facts of an encrypted file. */
  key?: KeyInput;
  password?: string;
  /** A revocation list from SmithSoft (a compact JWS). One that doesn't verify is ignored. */
  revocationList?: string;
  /** A status answer from SmithSoft's status service for your own random nonce (base64url, 16 bytes or more). */
  statusAnswer?: { answer: string; nonce: string };
}

/**
 * Verifies a file's publisher signature (spec 6.9): who created the file, that it hasn't changed, and what it says. A
 * certified result rests on SmithSoft's published roots, built in: none can be added, so it can't be forged.
 */
export function verifyPublisher(source: string | Uint8Array, options?: VerifyPublisherOptions): PublisherResult;
/** open() for async code: the file's header region is read with non-blocking reads. */
export function openAsync(source: string | Uint8Array, options?: ReadOptions): Promise<JazminReader>;
/** write() for async code. With an async iterable of rows, options.columns is required. */
export function writeAsync(target: null, rows: Iterable<Record<string, unknown>> | AsyncIterable<Record<string, unknown>>, options?: WriteOptions): Promise<Buffer>;
export function writeAsync(target: string, rows: Iterable<Record<string, unknown>> | AsyncIterable<Record<string, unknown>>, options?: WriteOptions): Promise<undefined>;
/**
 * Writes rows to a file, or gives a Buffer (target = null). Over a file that is there, the new one is written beside it
 * and takes its place when it is whole: a write that is refused at a row, or whose rows fail, leaves the file that was
 * there as it was. Where no file was, a write that fails leaves none.
 */
export function write(target: null, rows: Iterable<Record<string, unknown>>, options?: WriteOptions): Buffer;
export function write(target: string, rows: Iterable<Record<string, unknown>>, options?: WriteOptions): undefined;
/** Several tables: rows by table name, in the order of options.tables. */
export function write(target: null, rows: Record<string, Iterable<Record<string, unknown>>>, options: WriteOptions & { tables: TableDefinition[] }): Buffer;
export function write(target: string, rows: Record<string, Iterable<Record<string, unknown>>>, options: WriteOptions & { tables: TableDefinition[] }): undefined;
export function inferSchema(rows: Iterable<Record<string, unknown>>, options?: { detectDates?: boolean }): JazminColumn[];

export function exportString(reader: JazminReader, format: 'json' | 'csv' | 'xml', options?: ExportOptions): string;
/**
 * A reader's rows with each masked column as one column, as viewers show it and exports give it (1.7, spec 7.6.8), for
 * tools that write rows themselves: null when the table has none. `select`: the columns as they come out, in the order
 * asked (a name the view does not have is refused: an unknown one, a shown or an unmasked column); `reveal`: an
 * unlocked masked column's values (true), what they show (false), or only these columns' values. Read `select` (the
 * columns to read) with find(), and map each row with `row`.
 */
export function maskedView(reader: JazminReader, select?: string[] | null, reveal?: boolean | string[]):
  { columns: JazminColumnInput[]; select: string[] | undefined; row: (row: Record<string, unknown>) => Record<string, unknown> } | null;
/**
 * Writes an export to a file, a piece at a time. The file is made when the export has text for it: an export that is
 * refused before then throws, makes no file, and leaves a file that was at `path` as it was. Over a file that is
 * there, the export is written beside it (`<name>.<12 hex digits>.tmp`) and takes its place when it is whole: one
 * that fails part way (a damaged chunk, a full disk) throws and leaves the file that was there as it was, and where
 * no file was it leaves none. A pipe or a device at `path` is written to as it is.
 */
export function exportFile(reader: JazminReader, format: 'json' | 'csv' | 'xml', path: string, options?: ExportOptions): void;
export function toJSON(reader: JazminReader, options?: ExportOptions): string;
/**
 * Validates a shape against the columns a reader can see; throws JazminValidationError naming the mistake. `tables`: the
 * columns of the file's other tables by name, for links ($from).
 */
export function compileShape(columns: JazminColumn[], shape: ExportShape, tables?: Record<string, JazminColumn[]>): unknown;

/** How a query runs (explain()): the reader's part and what runs in memory. */
export interface JazminQueryPlan {
  /** The filter read from the leading where functions, or null. */
  filter: Filter | null;
  /** The filter says exactly what the functions say, so they don't run again. */
  exact: boolean;
  /** The columns read (all of them when rows leave the query whole). */
  columns: string[] | null;
  offset: number;
  limit: number | null;
  /** The rows come in the file's own order (sortedBy): no sort. */
  fileOrder: boolean;
  /** The reader reads the file last first (reverse() after the filters or the file's own order). */
  reverse: boolean;
  /** The steps that run in memory. */
  inMemory: string[];
  /** What wasn't translated, and why. */
  notes: string[];
}

/**
 * A LINQ-style query with arrow functions (USER-GUIDE 8.4): where functions are read into filters where that is
 * safe, so the reader uses indexes; the functions still decide. Each method returns a new query; nothing is read until
 * the query runs (toArray, iteration, count, sum, first, …).
 */
export declare class JazminQuery<T = JazminRow> implements Iterable<T> {
  private constructor();
  /** A group's key (groupBy). */
  readonly key?: unknown;
  where(predicate: (row: T) => unknown): JazminQuery<T>;
  /** With values from outside the function, read through its second parameter: (t, $) => t.city === $.city, { city }. */
  where<V>(predicate: (row: T, values: V) => unknown, values: V): JazminQuery<T>;
  select<R>(selector: (row: T, index: number) => R): JazminQuery<R>;
  orderBy(key: (row: T) => unknown): JazminQuery<T>;
  orderByDescending(key: (row: T) => unknown): JazminQuery<T>;
  /** The rows in the other order; after the filters (or the file's own order) the reader reads the file last first. */
  reverse(): JazminQuery<T>;
  thenBy(key: (row: T) => unknown): JazminQuery<T>;
  thenByDescending(key: (row: T) => unknown): JazminQuery<T>;
  skip(count: number): JazminQuery<T>;
  take(count: number): JazminQuery<T>;
  join<I, R>(inner: JazminQuery<I> | Iterable<I>, outerKey: (row: T) => unknown, innerKey: (row: I) => unknown, result: (row: T, inner: I) => R): JazminQuery<R>;
  groupJoin<I, R>(inner: JazminQuery<I> | Iterable<I>, outerKey: (row: T) => unknown, innerKey: (row: I) => unknown, result: (row: T, matches: JazminQuery<I>) => R): JazminQuery<R>;
  groupBy<K>(key: (row: T) => K): JazminQuery<JazminQuery<T> & { readonly key: K }>;
  groupBy<K, R>(key: (row: T) => K, result: (key: K, rows: JazminQuery<T> & { readonly key: K }) => R): JazminQuery<R>;
  [Symbol.iterator](): Iterator<T>;
  toArray(): T[];
  count(predicate?: (row: T) => unknown): number;
  any(predicate?: (row: T) => unknown): boolean;
  /** Throws when there is none. */
  first(predicate?: (row: T) => unknown): T;
  firstOrDefault<D = null>(predicate?: (row: T) => unknown, fallback?: D): T | D;
  /** Decimal text and big integers are added as numbers; 0 for none. */
  sum(selector?: (row: T) => unknown): number;
  min<R = unknown>(selector?: (row: T) => R): R | null;
  max<R = unknown>(selector?: (row: T) => R): R | null;
  average(selector?: (row: T) => unknown): number | null;
  explain(): JazminQueryPlan;
}

/** A query over a table (a reader), or anything iterable (an array). */
export function from(reader: JazminReader): JazminQuery<JazminRow>;
export function from<T>(source: Iterable<T>): JazminQuery<T>;
/** JSON Schema (draft 2020-12) of a shape's JSON output. */
export function shapeSchema(reader: JazminReader, shape: ExportShape | string): Record<string, JsonValue>;
export function toCSV(reader: JazminReader, options?: ExportOptions): string;
export function toXML(reader: JazminReader, options?: ExportOptions): string;

export function fromJSON(json: string | object[], target: null, options?: WriteOptions): Buffer;
export function fromJSON(json: string | object[], target: string, options?: WriteOptions): undefined;
export function fromCSV(csv: string, target: null, options?: WriteOptions & { delimiter?: string; inferTypes?: boolean }): Buffer;
export function fromCSV(csv: string, target: string, options?: WriteOptions & { delimiter?: string; inferTypes?: boolean }): undefined;
export function fromXML(xml: string, target: null, options?: WriteOptions & { inferTypes?: boolean }): Buffer;
export function fromXML(xml: string, target: string, options?: WriteOptions & { inferTypes?: boolean }): undefined;

/**
 * Converts a JSON file of any size (JSON array of objects, or JSON Lines) to JAZMIN without
 * loading it. Read twice (schema, then rows) unless options.columns is given. The file is UTF-8 text: one with
 * bytes that are not is refused (`JSON is not UTF-8 text`), and no file is left.
 */
export function importJSONFile(inputPath: string, target: null, options?: WriteOptions): Buffer;
export function importJSONFile(inputPath: string, target: string, options?: WriteOptions): undefined;
/** Streams the objects of a JSON array or JSON Lines file one at a time. A file whose bytes are not UTF-8 text is refused. */
export function readJsonObjects(path: string, options?: { blockSize?: number }): Generator<Record<string, unknown>>;

/**
 * Converts a CSV file of any size to JAZMIN without loading it. Read twice (column types, then rows) unless
 * options.columns is given; then every header name must be one of those columns, none of them twice, and it is
 * read once.
 */
export function importCSVFile(inputPath: string, target: null, options?: WriteOptions & { delimiter?: string; inferTypes?: boolean }): Buffer;
export function importCSVFile(inputPath: string, target: string, options?: WriteOptions & { delimiter?: string; inferTypes?: boolean }): undefined;
/**
 * Converts an XML file of the canonical shape (as toXML writes it) of any size to JAZMIN without loading it. Read
 * twice (column types, then rows) unless options.columns is given; then every element must name one of those columns.
 */
export function importXMLFile(inputPath: string, target: null, options?: WriteOptions & { inferTypes?: boolean }): Buffer;
export function importXMLFile(inputPath: string, target: string, options?: WriteOptions & { inferTypes?: boolean }): undefined;
/** Streams the rows of a canonical XML file: each a Map from column position to its text; `names` fills as it reads. */
export function readXmlRows(path: string, options?: { blockSize?: number; names?: string[] }): Generator<Map<number, string>>;
/** Streams the records of a CSV file (fields as strings, null for an unquoted empty field), header first. */
export function readCsvRecords(path: string, options?: { delimiter?: string; blockSize?: number }): Generator<(string | null)[]>;

export function parseCsv(text: string, options?: { delimiter?: string; inferTypes?: boolean }): { columns: JazminColumn[]; rows: JazminRow[] };
export function parseXml(text: string, options?: { inferTypes?: boolean }): { columns: JazminColumn[]; rows: JazminRow[] };
export function parseJsonRows(input: string | object | object[]): Record<string, unknown>[];

/** Counterpart of JSON.stringify / JSON.parse for arrays of records. */
export const JAZMIN: {
  stringify(rows: Iterable<Record<string, unknown>>, options?: WriteOptions): Buffer;
  parse(bytes: Uint8Array, options?: ReadOptions): JazminRow[];
};

// ---- Server-side helpers (TASKS F-3) --------------------------------------------------------------------------------

/** A response for an embedded file: the bytes are read only when `body` or `stream()` is used. */
export interface FileResponse {
  status: 200 | 206 | 304 | 400 | 404 | 405 | 416;
  headers: Record<string, string>;
  /** The bytes (whole file, or the requested range). */
  readonly body: Buffer;
  /** The same bytes, block by block. */
  stream(): import('node:stream').Readable;
}

/** Answers a request for an embedded file by path. */
export type FileHandler = (path: string, request?: { method?: string; range?: string; ifNoneMatch?: string }) => FileResponse;

/**
 * Serves a reader's embedded files by path, for request interception or a web server: one byte range per request,
 * ETags from the files' SHA-256, and the document's security policy (sandboxed by default) on pages and SVG.
 * Only files the reader's key can see are served.
 */
export function createFileHandler(reader: JazminReader, options?: { origin?: string; sandbox?: boolean }): FileHandler;

/** A Node request handler (http.createServer, Express) serving a reader's embedded files under `prefix`. */
export function serveFiles(
  reader: JazminReader,
  options?: { prefix?: string; origin?: string },
): (req: import('node:http').IncomingMessage, res: import('node:http').ServerResponse, next?: () => void) => void;

/** The security policy the viewer gives a package's document; `self` adds the origin its files are served from. */
export function documentPolicy(settings?: PackageSettings, options?: { self?: string | null }): string;

export interface RenderPdfOptions {
  /** A path, a Buffer or an open reader. */
  file: string | Uint8Array | JazminReader;
  key?: string | JazminKey | JazminAccessKey;
  password?: string;
  unlockToken?: string;
  table?: string;
  /** The page to render (default: the package's entry). */
  entry?: string;
  /** A Puppeteer or Playwright Browser (Chromium), or a Playwright BrowserContext. */
  browser: unknown;
  /**
   * The document sees only these rows (jazmin.filter): one PDF per account, say. It limits the other tables of the
   * file too, each one it fits (one that has the columns it names); a table it doesn't fit is refused unless
   * tableFilters names it.
   */
  filter?: Filter;
  /** Another table's own filter, by table name (null reads it whole): { rates: null }. */
  tableFilters?: Record<string, Filter | null>;
  /** Page settings for documents that don't set their own (a viewer's paper size, say): under the package's. */
  pdfDefaults?: PdfSettings;
  /**
   * The browser's PDF options, over the page settings: the package's (package.pdf), the page's file's (actions.pdf),
   * the stored page's (package.pages[].pdf or file.page.pdf), and the page's own (jazmin.setActions).
   * Settings merge by field for the final visible page. Default A4, with backgrounds.
   */
  pdf?: Record<string, unknown>;
  /** Render when the document calls jazmin.ready() (default), or when it has loaded. */
  waitFor?: 'ready' | 'load';
  /** Milliseconds to wait (default 30,000). */
  timeout?: number;
  /** What the document passed to jazmin.ready(). */
  onReady?(info: unknown): void;
  /** Files the document saved with jazmin.download(). */
  onDownload?(file: { filename: string; type: string; bytes: Buffer }): void;
}

/**
 * Renders a file's document to PDF with the viewer's window.jazmin API (jazmin.mode 'print'), answered from the file:
 * one template serves the viewer and PDFs. Only the package's files and allowed origins are reachable.
 */
export function renderPdf(options: RenderPdfOptions): Promise<Buffer>;

/**
 * Page settings checked as a writer checks package.pdf: a clean copy with only the settings browsers take. Throws
 * JazminValidationError otherwise. For settings from untrusted places (a page's jazmin.savePdf) before they reach a
 * browser.
 */
export function checkPageSettings(settings: PdfSettings): PdfSettings;

export interface RenderImageOptions extends Omit<RenderPdfOptions, 'pdf' | 'pdfDefaults'> {
  /** CSS pixels (default 1200 x 800). */
  viewport?: { width: number; height: number };
  /** The browser's screenshot options (default PNG, the whole page). */
  image?: Record<string, unknown>;
}

/** Renders a file's document to an image (PNG by default), as renderPdf renders it to PDF. */
export function renderImage(options: RenderImageOptions): Promise<Buffer>;

/**
 * The web viewer as one HTML file with the .jzm inside (still encrypted): opened in a browser, from disk or offline,
 * it shows the file as the viewer does and asks for its key.
 */
export function portableHtml(file: string | Uint8Array, options?: { name?: string }): string;

/**
 * The .jzm as a script (still encrypted), for pages opened from disk: they can't read a file beside them, but they can
 * load a script, and the browser reader's `JazminBrowser.openScript(url, options)` opens it. The page holds the whole
 * file in memory: for small files. `name` defaults to the path's file name, or file.jzm.
 */
export function portableScript(file: string | Uint8Array, options?: { name?: string }): string;
