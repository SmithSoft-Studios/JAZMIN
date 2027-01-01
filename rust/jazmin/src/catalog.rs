//! The catalog (spec 6): the header and the sections that say where the data is, as messages of `spec/jazmin.proto`.

use crate::bytes::MAX_SAFE;
use crate::error::{bad, Result};
use crate::proto::read_message;
use crate::value::Type;

/// Columns may be nested this many levels below their column (spec 5.4).
const MAX_NESTING_DEPTH: usize = 64;

/// The SHA-256 of a whole section, envelope included (spec 7.6.5).
pub(crate) type Digest = [u8; 32];

/// Where a section is: its offset and its length, envelope included. In an access-controlled file, also its digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SectionRef {
    pub offset: u64,
    pub length: u32,
    pub digest: Option<Digest>,
}

impl SectionRef {
    pub(crate) fn at(offset: u64, length: u32) -> SectionRef {
        SectionRef { offset, length, digest: None }
    }
}

fn read_digest(bytes: &[u8]) -> Result<Digest> {
    bytes.try_into().map_err(|_| bad("Catalog: a section digest is not 32 bytes"))
}

/// Digests stored one after the other, 32 bytes each: `count` of them, or none at all.
fn read_digests(bytes: &[u8], count: usize) -> Result<Vec<Digest>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if count.checked_mul(32) != Some(bytes.len()) {
        return Err(bad("Catalog: section digests do not match their sections"));
    }
    Ok(bytes.as_chunks::<32>().0.to_vec())
}

fn read_ref(buf: &[u8]) -> Result<SectionRef> {
    let mut r = SectionRef::at(0, 0);
    read_message(buf, |f, v| {
        match f {
            1 => r.offset = v.num()?,
            2 => r.length = v.num32()?,
            3 => r.digest = Some(read_digest(v.bytes()?)?),
            _ => {}
        }
        Ok(())
    })?;
    Ok(r)
}

/// A column as the catalog holds it.
#[derive(Debug, Clone)]
pub(crate) struct ColumnDef {
    pub position: u64,
    pub name: String,
    pub column_type: Type,
    pub required: bool,
    pub description: String,
    pub attributes: String,
    pub fields: Vec<ColumnDef>,
    pub item: Option<Box<ColumnDef>>,
}

fn read_column(buf: &[u8], depth: usize) -> Result<ColumnDef> {
    if depth > MAX_NESTING_DEPTH {
        return Err(bad(format!("Catalog: columns are nested more than {MAX_NESTING_DEPTH} levels deep")));
    }
    let mut c = ColumnDef {
        position: 0,
        name: String::new(),
        column_type: Type::Bool,
        required: false,
        description: String::new(),
        attributes: String::new(),
        fields: Vec::new(),
        item: None,
    };
    let mut column_type = None;
    let mut unit = 0;
    let mut has_fields = false;
    read_message(buf, |f, v| {
        match f {
            1 => c.position = v.num()?,
            2 => c.name = v.text()?,
            3 => column_type = Type::from_id(v.num()?),
            4 => c.required = v.num()? != 0,
            5 => c.description = v.text()?,
            6 => c.attributes = v.text()?,
            7 => unit = v.num()?,
            8 => {
                has_fields = true;
                c.fields.push(read_column(v.bytes()?, depth + 1)?);
            }
            9 => c.item = Some(Box::new(read_column(v.bytes()?, depth + 1)?)),
            _ => {}
        }
        Ok(())
    })?;
    c.column_type = column_type.ok_or_else(|| bad(format!("Catalog: column '{}' has an unknown type", c.name)))?;
    if unit != 0 {
        return Err(bad(format!("Catalog: column '{}' uses an unknown time unit", c.name)));
    }
    // Spec 5.4: a list has exactly its item, an object its fields (positions in order, names unique), nothing else.
    let shaped = match c.column_type {
        Type::List => c.item.is_some() && !has_fields,
        Type::Object => {
            c.item.is_none()
                && !c.fields.is_empty()
                && c.fields.iter().enumerate().all(|(i, f)| f.position == i as u64)
                && c.fields.iter().enumerate().all(|(i, f)| c.fields[..i].iter().all(|g| g.name != f.name))
        }
        _ => c.item.is_none() && !has_fields,
    };
    if !shaped {
        return Err(bad(format!("Catalog: column '{}' has an invalid structure", c.name)));
    }
    Ok(c)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Partition {
    pub id: Vec<u8>,
    pub segments: Vec<SectionRef>,
}

fn read_partition(buf: &[u8]) -> Result<Partition> {
    let mut p = Partition::default();
    read_message(buf, |f, v| {
        match f {
            1 => p.id = v.bytes()?.to_vec(),
            2 => p.segments.push(read_ref(v.bytes()?)?),
            _ => {}
        }
        Ok(())
    })?;
    Ok(p)
}

#[derive(Debug, Clone)]
pub(crate) struct IndexRef {
    pub column: String,
    pub kind: String,
    pub section: SectionRef,
    pub segment: u64,
}

fn read_index_ref(buf: &[u8]) -> Result<IndexRef> {
    let mut column = String::new();
    let mut kind = String::new();
    let mut section = None;
    let mut segment = 0;
    read_message(buf, |f, v| {
        match f {
            1 => column = v.text()?,
            2 => kind = v.text()?,
            3 => section = Some(read_ref(v.bytes()?)?),
            4 => segment = v.num()?,
            _ => {}
        }
        Ok(())
    })?;
    let section = section.ok_or_else(|| bad(format!("Catalog: index on '{column}' has no section")))?;
    Ok(IndexRef {
        column,
        kind,
        section,
        segment,
    })
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ColumnGroup {
    pub name: String,
    pub columns: Vec<ColumnDef>,
    pub column_count: u64,
    pub definitions: Option<SectionRef>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TableDef {
    pub name: String,
    pub column_count: u64,
    pub column_groups: Vec<ColumnGroup>,
    pub sorted_by: Vec<String>,
    pub row_count: u64,
    pub deleted_count: u64,
    pub chunk_count: u64,
    pub partitions: Vec<Partition>,
    pub partition_table: Option<SectionRef>,
    pub indexes: Vec<IndexRef>,
    pub deletes: Option<SectionRef>,
    /// The partition column of a table of an access-controlled file (spec 7.6.2).
    pub partition_by: Option<String>,
    /// The table's order with other text comparisons (`sort`, spec 6.7): all its keys. Empty when its order is
    /// `sorted_by`'s.
    pub sort: Vec<crate::SortKey>,
}

fn read_table(buf: &[u8]) -> Result<TableDef> {
    let mut t = TableDef::default();
    read_message(buf, |f, v| {
        match f {
            1 => t.name = v.text()?,
            2 => t.column_count = v.num()?,
            3 => {
                let mut g = ColumnGroup::default();
                read_message(v.bytes()?, |gf, gv| {
                    match gf {
                        1 => g.name = gv.text()?,
                        2 => g.columns.push(read_column(gv.bytes()?, 0)?),
                        3 => g.column_count = gv.num()?,
                        4 => g.definitions = Some(read_ref(gv.bytes()?)?),
                        _ => {}
                    }
                    Ok(())
                })?;
                t.column_groups.push(g);
            }
            4 => t.sorted_by.push(v.text()?),
            5 => t.partition_by = Some(v.text()?),
            6 => t.row_count = v.num()?,
            7 => t.deleted_count = v.num()?,
            8 => t.chunk_count = v.num()?,
            9 => t.partitions.push(read_partition(v.bytes()?)?),
            10 => t.partition_table = Some(read_ref(v.bytes()?)?),
            11 => t.indexes.push(read_index_ref(v.bytes()?)?),
            12 => t.deletes = Some(read_ref(v.bytes()?)?),
            13 => {
                // sort: a key of the order with other text comparisons (spec 6.7).
                let mut key = crate::SortKey::new(String::new());
                read_message(v.bytes()?, |kf, kv| {
                    match kf {
                        1 => key.column = kv.text()?,
                        2 => key.nocase = kv.num()? != 0,
                        3 => key.natural = kv.num()? != 0,
                        _ => {}
                    }
                    Ok(())
                })?;
                t.sort.push(key);
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(t)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FilesInfo {
    /// Each directory's group (`*`, or a file group's id in an access-controlled file) and its section.
    pub directories: Vec<(String, SectionRef)>,
    /// The id the next stored content gets: ids are never used twice in a file.
    pub next_content: u64,
    pub package: String,
    pub segment: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Header {
    pub keyring: Keyring,
    pub reader_features: Vec<String>,
    pub writer_features: Vec<String>,
    pub created: i64,
    pub modified: i64,
    pub append_count: u64,
    pub metadata: String,
    pub tables: Vec<TableDef>,
    pub files: Option<FilesInfo>,
    /// An access-controlled file's sections that only its owner reads (spec 7.6.5).
    pub access: Option<AccessInfo>,
    pub deltas: Vec<SectionRef>,
    /// The offset of the previous version's trailer (spec 11.3), or 0 on a file's first version.
    pub previous: u64,
    /// This version's optional note (spec 11.3); empty when there is none.
    pub note: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AccessInfo {
    pub owner_directory: Option<SectionRef>,
    pub owner_catalog: Option<SectionRef>,
}

/// A table's entry in the owner catalog (spec 7.6.5): its indexes, and where its chunk map is.
#[derive(Debug, Clone, Default)]
pub(crate) struct OwnerTable {
    pub table: u64,
    pub indexes: Vec<IndexRef>,
    pub chunk_map: Option<SectionRef>,
    pub chunk_map_appended: Option<SectionRef>,
    pub chunk_map_segment: u64,
}

/// An `OwnerCatalog` section.
pub(crate) fn decode_owner_catalog(buf: &[u8]) -> Result<Vec<OwnerTable>> {
    let mut tables = Vec::new();
    read_message(buf, |f, v| {
        if f == 1 {
            let mut t = OwnerTable::default();
            read_message(v.bytes()?, |tf, tv| {
                match tf {
                    1 => t.table = tv.num()?,
                    2 => t.indexes.push(read_index_ref(tv.bytes()?)?),
                    3 => t.chunk_map = Some(read_ref(tv.bytes()?)?),
                    4 => t.chunk_map_appended = Some(read_ref(tv.bytes()?)?),
                    5 => t.chunk_map_segment = tv.num()?,
                    _ => {}
                }
                Ok(())
            })?;
            tables.push(t);
        }
        Ok(())
    })?;
    Ok(tables)
}

/// A table's chunk map (spec 7.6.5): for each chunk, by ordinal, its rows and its partition. Only the owner reads
/// it. It says where to look, and no more: what is read after it is checked against it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ChunkMap {
    pub row_counts: Vec<u64>,
    /// Partition ids, each once.
    pub partitions: Vec<Vec<u8>>,
    /// For each chunk, its partition's place in `partitions`.
    pub partition_of: Vec<u64>,
}

/// A `ChunkMap` section.
pub(crate) fn decode_chunk_map(buf: &[u8]) -> Result<ChunkMap> {
    let mut map = ChunkMap::default();
    read_message(buf, |f, v| {
        match f {
            1 => v.packed(&mut map.row_counts)?,
            2 => map.partitions.push(v.bytes()?.to_vec()),
            3 => v.packed(&mut map.partition_of)?,
            _ => {}
        }
        Ok(())
    })?;
    Ok(map)
}

impl ChunkMap {
    /// This map with the chunks appended since the full write after it: the two sections of a table as one map,
    /// with one list of partitions. `None` when the appended chunks name a partition their section does not list.
    pub(crate) fn join(mut self, appended: &ChunkMap) -> Option<ChunkMap> {
        for p in &appended.partition_of {
            let id = appended.partitions.get(usize::try_from(*p).ok()?)?;
            let at = self.partitions.iter().position(|known| known == id).unwrap_or_else(|| {
                self.partitions.push(id.clone());
                self.partitions.len() - 1
            });
            self.partition_of.push(at as u64);
        }
        self.row_counts.extend_from_slice(&appended.row_counts);
        Some(self)
    }
}

/// A `ColumnDefinitions` section: the columns of a restricted column group (spec 7.6.5).
pub(crate) fn decode_column_definitions(buf: &[u8]) -> Result<Vec<ColumnDef>> {
    let mut columns = Vec::new();
    read_message(buf, |f, v| {
        if f == 1 {
            columns.push(read_column(v.bytes()?, 0)?);
        }
        Ok(())
    })?;
    Ok(columns)
}

/// The keyring of a file encrypted with a key or a password (spec 7.3): a random secret per group, empty when the
/// file has none. Never printed.
#[derive(Clone, Default)]
pub(crate) struct Keyring {
    pub data: Vec<u8>,
    pub index: Vec<u8>,
    pub files: Vec<u8>,
}

impl std::fmt::Debug for Keyring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keyring(..)")
    }
}

/// The header message (spec 6.1).
pub(crate) fn decode_header(buf: &[u8]) -> Result<Header> {
    let mut h = Header::default();
    read_message(buf, |f, v| {
        match f {
            1 => h.reader_features.push(v.text()?),
            2 => h.writer_features.push(v.text()?),
            3 => h.created = v.int64()?,
            4 => h.modified = v.int64()?,
            5 => h.append_count = v.num()?,
            6 => h.metadata = v.text()?,
            7 => h.tables.push(read_table(v.bytes()?)?),
            8 => read_message(v.bytes()?, |kf, kv| {
                match kf {
                    1 => h.keyring.data = kv.bytes()?.to_vec(),
                    2 => h.keyring.index = kv.bytes()?.to_vec(),
                    3 => h.keyring.files = kv.bytes()?.to_vec(),
                    _ => {}
                }
                Ok(())
            })?,
            9 => {
                let mut files = FilesInfo::default();
                read_message(v.bytes()?, |ff, fv| {
                    match ff {
                        1 => {
                            let mut section = None;
                            let mut group = String::new();
                            read_message(fv.bytes()?, |df, dv| {
                                match df {
                                    1 => group = dv.text()?,
                                    2 => section = Some(read_ref(dv.bytes()?)?),
                                    _ => {}
                                }
                                Ok(())
                            })?;
                            files
                                .directories
                                .push((group, section.ok_or_else(|| bad("Catalog: file directory without a section"))?));
                        }
                        2 => files.next_content = fv.num()?,
                        3 => files.package = fv.text()?,
                        4 => files.segment = fv.num()?,
                        _ => {}
                    }
                    Ok(())
                })?;
                h.files = Some(files);
            }
            10 => {
                let mut access = AccessInfo::default();
                read_message(v.bytes()?, |af, av| {
                    match af {
                        1 => access.owner_directory = Some(read_ref(av.bytes()?)?),
                        2 => access.owner_catalog = Some(read_ref(av.bytes()?)?),
                        _ => {}
                    }
                    Ok(())
                })?;
                h.access = Some(access);
            }
            11 => h.deltas.push(read_ref(v.bytes()?)?),
            12 => h.previous = v.num()?,
            13 => h.note = v.text()?,
            _ => {}
        }
        Ok(())
    })?;
    if h.tables.is_empty() {
        return Err(bad("Catalog: the header lists no table"));
    }
    Ok(h)
}

/// A `PartitionTable` section (spec 6.3).
pub(crate) fn decode_partition_table(buf: &[u8]) -> Result<Vec<Partition>> {
    let mut partitions = Vec::new();
    read_message(buf, |f, v| {
        if f == 1 {
            partitions.push(read_partition(v.bytes()?)?);
        }
        Ok(())
    })?;
    Ok(partitions)
}

/// A `Delta` section (spec 11.2): per table number, the partitions an append added or added segments to.
pub(crate) fn decode_delta(buf: &[u8]) -> Result<Vec<(u64, Vec<Partition>)>> {
    let mut tables = Vec::new();
    read_message(buf, |f, v| {
        if f == 1 {
            let mut table = 0;
            let mut partitions = Vec::new();
            read_message(v.bytes()?, |tf, tv| {
                match tf {
                    1 => table = tv.num()?,
                    2 => partitions.push(read_partition(tv.bytes()?)?),
                    _ => {}
                }
                Ok(())
            })?;
            tables.push((table, partitions));
        }
        Ok(())
    })?;
    Ok(tables)
}

/// Numbers stored as differences (spec 6): the first as it is, each later one added to the one before.
fn cumulative(values: &mut [u64]) -> Result<()> {
    let mut total: u64 = 0;
    for v in values.iter_mut() {
        total = total
            .checked_add(*v)
            .filter(|t| *t <= MAX_SAFE)
            .ok_or_else(|| bad("Catalog: value out of range"))?;
        *v = total;
    }
    Ok(())
}

fn all_u32(values: Vec<u64>) -> Result<Vec<u32>> {
    values
        .into_iter()
        .map(|v| u32::try_from(v).map_err(|_| bad("Catalog: value out of range")))
        .collect()
}

/// A statistics block of a directory segment (spec 6.4): the columns it covers, by position, and its section.
#[derive(Debug, Clone)]
pub(crate) struct StatisticsBlock {
    pub columns: Vec<u64>,
    pub section: SectionRef,
}

/// A column's statistics in a `Statistics` section (spec 6.4): one entry per chunk of the segment. A bound is in
/// key-form bytes (spec 6.5), and empty when there is none.
#[derive(Debug, Default)]
pub(crate) struct ColumnStatistics<'a> {
    pub null_counts: Vec<u64>,
    pub min: Vec<&'a [u8]>,
    pub max: Vec<&'a [u8]>,
}

/// A `Statistics` section: its columns, in the order of the block that points to it. The statistics of the fields
/// inside lists and objects (`leaves`) are not read by this version.
pub(crate) fn decode_statistics(buf: &[u8]) -> Result<Vec<ColumnStatistics<'_>>> {
    let mut columns = Vec::new();
    read_message(buf, |f, v| {
        if f == 1 {
            let mut c = ColumnStatistics::default();
            read_message(v.bytes()?, |cf, cv| {
                match cf {
                    1 => cv.packed(&mut c.null_counts)?,
                    2 => c.min.push(cv.bytes()?),
                    3 => c.max.push(cv.bytes()?),
                    _ => {}
                }
                Ok(())
            })?;
            columns.push(c);
        }
        Ok(())
    })?;
    Ok(columns)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ChunkDirectory {
    pub ordinals: Vec<u64>,
    pub row_starts: Vec<u64>,
    pub row_counts: Vec<u32>,
    /// One part per column group per chunk, chunk by chunk.
    pub offsets: Vec<u64>,
    pub lengths: Vec<u32>,
    /// Each part's digest, in an access-controlled file; empty otherwise.
    pub digests: Vec<Digest>,
    /// The segment's statistics blocks (spec 6.4).
    pub statistics: Vec<StatisticsBlock>,
}

/// A `ChunkDirectory` section (spec 6.3) of a table with `group_count` column groups.
pub(crate) fn decode_chunk_directory(buf: &[u8], group_count: usize) -> Result<ChunkDirectory> {
    let mut d = ChunkDirectory::default();
    let mut row_counts = Vec::new();
    let mut lengths = Vec::new();
    let mut digests: &[u8] = &[];
    read_message(buf, |f, v| {
        match f {
            1 => v.packed(&mut d.ordinals)?,
            2 => v.packed(&mut d.row_starts)?,
            3 => v.packed(&mut row_counts)?,
            4 => v.packed(&mut d.offsets)?,
            5 => v.packed(&mut lengths)?,
            6 => digests = v.bytes()?,
            7 => {
                let mut section = None;
                let mut columns = Vec::new();
                read_message(v.bytes()?, |sf, sv| {
                    match sf {
                        1 => sv.packed(&mut columns)?,
                        2 => section = Some(read_ref(sv.bytes()?)?),
                        _ => {}
                    }
                    Ok(())
                })?;
                d.statistics.push(StatisticsBlock {
                    columns,
                    section: section.ok_or_else(|| bad("Catalog: statistics block without a section"))?,
                });
            }
            _ => {}
        }
        Ok(())
    })?;
    cumulative(&mut d.ordinals)?;
    cumulative(&mut d.row_starts)?;
    cumulative(&mut d.offsets)?;
    let n = d.ordinals.len();
    let parts = n.checked_mul(group_count);
    if d.row_starts.len() != n || row_counts.len() != n || Some(d.offsets.len()) != parts || Some(lengths.len()) != parts {
        return Err(bad("Catalog: chunk directory lists are inconsistent"));
    }
    d.row_counts = all_u32(row_counts)?;
    d.lengths = all_u32(lengths)?;
    d.digests = read_digests(digests, d.offsets.len())?;
    Ok(d)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct IndexDirectory {
    pub pages: Vec<SectionRef>,
    /// Each page's lowest key, in key-form bytes (spec 6.5), and how many keys it holds.
    pub first_keys: Vec<Vec<u8>>,
    pub entry_counts: Vec<u64>,
    pub nulls: Option<SectionRef>,
}

/// An `IndexDirectory` section (spec 8.1): where a sorted index's pages are.
pub(crate) fn decode_index_directory(buf: &[u8]) -> Result<IndexDirectory> {
    let mut first_keys = Vec::new();
    let mut counts = Vec::new();
    let mut offsets = Vec::new();
    let mut lengths = Vec::new();
    let mut nulls = None;
    let mut digests: &[u8] = &[];
    read_message(buf, |f, v| {
        match f {
            1 => first_keys.push(v.bytes()?.to_vec()),
            2 => v.packed(&mut counts)?,
            3 => v.packed(&mut offsets)?,
            4 => v.packed(&mut lengths)?,
            5 => digests = v.bytes()?,
            6 => nulls = Some(read_ref(v.bytes()?)?),
            _ => {}
        }
        Ok(())
    })?;
    cumulative(&mut offsets)?;
    let firsts = first_keys.len();
    if counts.len() != firsts || offsets.len() != firsts || lengths.len() != firsts {
        return Err(bad("Catalog: index directory lists are inconsistent"));
    }
    if counts.iter().any(|c| *c > MAX_SAFE) {
        return Err(bad("Catalog: value out of range"));
    }
    let lengths = all_u32(lengths)?;
    let digests = read_digests(digests, firsts)?;
    let pages = offsets.iter().zip(lengths).enumerate().map(|(n, (&offset, length))| SectionRef {
        offset,
        length,
        digest: digests.get(n).copied(),
    });
    Ok(IndexDirectory {
        pages: pages.collect(),
        first_keys,
        entry_counts: counts,
        nulls,
    })
}
