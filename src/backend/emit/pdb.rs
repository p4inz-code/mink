//! Program database (PDB) writer: function names, code ranges and source lines, so a Windows debugger can
//! stop on and step through MINK source.
//!
//! Only what that needs is written. The container is MSF 7.00; the streams are the PDB info stream, empty
//! type streams, the DBI stream with one module, that module's symbols and C13 line tables, the section
//! headers, the file name table, and empty global and public symbol streams. There are no types and no
//! local variables yet, so a debugger shows lines and call stacks but cannot print variables.

/// One function's machine code and the source lines it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DebugFunction {
    /// The source name.
    pub(crate) name: String,
    /// Byte offset of the function inside the code section.
    pub(crate) offset: u32,
    /// Length of the function in bytes.
    pub(crate) length: u32,
    /// `(offset from the function start, file index, line)`, ordered by offset.
    pub(crate) lines: Vec<(u32, u32, u32)>,
}

const BLOCK: usize = 4096;
const MAGIC: &[u8; 32] = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0";

// Stream numbers. 0 to 4 are fixed by the format.
const STREAM_PDB: usize = 1;
const STREAM_TPI: usize = 2;
const STREAM_DBI: usize = 3;
const STREAM_IPI: usize = 4;
const STREAM_NAMES: usize = 5;
const STREAM_GLOBALS: usize = 6;
const STREAM_PUBLICS: usize = 7;
const STREAM_SYMBOLS: usize = 8;
const STREAM_SECTIONS: usize = 9;
const STREAM_MODULE: usize = 10;
const STREAM_COUNT: usize = 11;

struct Buf(Vec<u8>);

impl Buf {
    fn new() -> Self {
        Buf(Vec::new())
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }
    fn cstr(&mut self, v: &str) {
        self.0.extend_from_slice(v.as_bytes());
        self.0.push(0);
    }
    fn align4(&mut self) {
        while self.0.len() % 4 != 0 {
            self.0.push(0);
        }
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// The string hash the PDB tables are keyed by.
fn hash_string(s: &[u8]) -> u32 {
    let mut result = 0u32;
    let mut chunks = s.chunks_exact(4);
    for c in &mut chunks {
        result ^= u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
    }
    let mut rest = chunks.remainder();
    if rest.len() >= 2 {
        result ^= u32::from(u16::from_le_bytes([rest[0], rest[1]]));
        rest = &rest[2..];
    }
    if rest.len() == 1 {
        result ^= u32::from(rest[0]);
    }
    result |= 0x2020_2020;
    result ^= result >> 11;
    result ^ (result >> 16)
}

/// A PDB string table holding `names`, and the offset of each name in it.
fn string_table(names: &[String]) -> (Vec<u8>, Vec<u32>) {
    let mut text = Buf::new();
    text.0.push(0);
    let mut offsets = Vec::with_capacity(names.len());
    for name in names {
        offsets.push(text.len() as u32);
        text.cstr(name);
    }
    let buckets = (names.len() * 2 + 1).max(1);
    let mut table = vec![0u32; buckets];
    for (name, &offset) in names.iter().zip(&offsets) {
        let mut slot = hash_string(name.as_bytes()) as usize % buckets;
        while table[slot] != 0 {
            slot = (slot + 1) % buckets;
        }
        table[slot] = offset;
    }
    let mut out = Buf::new();
    out.u32(0xEFFE_EFFE);
    out.u32(1);
    out.u32(text.len() as u32);
    out.bytes(&text.0);
    out.u32(buckets as u32);
    for slot in table {
        out.u32(slot);
    }
    out.u32(names.len() as u32);
    (out.0, offsets)
}

fn pdb_info(guid: &[u8; 16], age: u32) -> Vec<u8> {
    let mut b = Buf::new();
    b.u32(20_000_404); // format version VC70
    b.u32(u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]));
    b.u32(age);
    b.bytes(guid);
    // Named stream map with the single entry "/names".
    let name = "/names";
    b.u32(name.len() as u32 + 1);
    b.cstr(name);
    let capacity = 8u32;
    let bucket = u32::from(hash_string(name.as_bytes()) as u16) % capacity;
    b.u32(1); // entries
    b.u32(capacity);
    b.u32(1); // words in the "present" bit vector
    b.u32(1 << bucket);
    b.u32(0); // words in the "deleted" bit vector
    b.u32(0); // key: offset of the name
    b.u32(STREAM_NAMES as u32);
    b.u32(0);
    b.u32(20_140_508); // feature: VC140, there is an IPI stream
    b.0
}

fn empty_type_stream() -> Vec<u8> {
    let mut b = Buf::new();
    b.u32(20_040_203);
    b.u32(56);
    b.u32(0x1000);
    b.u32(0x1000);
    b.u32(0);
    b.u16(0xFFFF);
    b.u16(0xFFFF);
    b.u32(4);
    b.u32(0x3FFFF);
    for _ in 0..6 {
        b.u32(0);
    }
    b.0
}

/// The module stream and the sizes of its symbol and line parts.
fn module_stream(functions: &[DebugFunction], name_offsets: &[u32]) -> (Vec<u8>, u32, u32) {
    let mut b = Buf::new();
    b.u32(4); // C13 symbols
    for f in functions {
        let start = b.len();
        let mut body = Buf::new();
        body.u32(0); // parent
        body.u32(0); // end, patched below
        body.u32(0); // next
        body.u32(f.length);
        body.u32(0);
        body.u32(f.length);
        body.u32(0); // no type information
        body.u32(f.offset);
        body.u16(1); // section 1 is the code
        body.0.push(0);
        body.cstr(&f.name);
        while (body.len() + 4) % 4 != 0 {
            body.0.push(0);
        }
        let end_offset = (start + 4 + body.len()) as u32;
        body.0[4..8].copy_from_slice(&end_offset.to_le_bytes());
        b.u16(body.len() as u16 + 2);
        b.u16(0x1110); // S_GPROC32
        b.bytes(&body.0);
        b.u16(2);
        b.u16(0x0006); // S_END
    }
    let symbol_bytes = b.len() as u32;

    // File checksums: one 8-byte entry per file, no checksum.
    b.u32(0xF4);
    b.u32(name_offsets.len() as u32 * 8);
    for &offset in name_offsets {
        b.u32(offset);
        b.u32(0);
    }
    for f in functions {
        if f.lines.is_empty() {
            continue;
        }
        let mut body = Buf::new();
        body.u32(f.offset);
        body.u16(1);
        body.u16(0);
        body.u32(f.length);
        // One block per run of lines from the same file.
        let mut start = 0;
        while start < f.lines.len() {
            let file = f.lines[start].1;
            let count = f.lines[start..].iter().take_while(|l| l.1 == file).count();
            body.u32(file * 8);
            body.u32(count as u32);
            body.u32(12 + 8 * count as u32);
            for &(offset, _, line) in &f.lines[start..start + count] {
                body.u32(offset);
                body.u32((line & 0x00FF_FFFF) | 0x8000_0000);
            }
            start += count;
        }
        b.u32(0xF2);
        b.u32(body.len() as u32);
        b.bytes(&body.0);
        b.align4();
    }
    let line_bytes = b.len() as u32 - symbol_bytes;
    b.u32(0); // no global references
    (b.0, symbol_bytes, line_bytes)
}

/// `sections` is the image's section table: `(virtual size, characteristics)` per section.
fn dbi(age: u32, files: &[String], sections: &[(u32, u32)], symbol_bytes: u32, line_bytes: u32) -> Vec<u8> {
    let (code_size, code_flags) = sections.first().copied().unwrap_or((0, 0));
    let contribution = |b: &mut Buf| {
        b.u16(1);
        b.u16(0);
        b.u32(0);
        b.u32(code_size);
        b.u32(code_flags);
        b.u16(0); // module 0
        b.u16(0);
        b.u32(0);
        b.u32(0);
    };

    let mut modules = Buf::new();
    modules.u32(0);
    contribution(&mut modules);
    modules.u16(0);
    modules.u16(STREAM_MODULE as u16);
    modules.u32(symbol_bytes);
    modules.u32(0);
    modules.u32(line_bytes);
    modules.u16(files.len() as u16);
    modules.u16(0);
    modules.u32(0);
    modules.u32(0);
    modules.u32(0);
    modules.cstr("mink");
    modules.cstr("mink");
    modules.align4();

    let mut contributions = Buf::new();
    contributions.u32(0xF12E_BA2D);
    contribution(&mut contributions);

    let mut map = Buf::new();
    map.u16(sections.len() as u16 + 1);
    map.u16(sections.len() as u16 + 1);
    for (index, &(size, flags)) in sections.iter().enumerate() {
        let mut segment = 0x0008u16 | 0x0100; // 32-bit address, is a selector
        if flags & 0x4000_0000 != 0 {
            segment |= 1;
        }
        if flags & 0x8000_0000 != 0 {
            segment |= 2;
        }
        if flags & 0x2000_0000 != 0 {
            segment |= 4;
        }
        map.u16(segment);
        map.u16(0);
        map.u16(0);
        map.u16(index as u16 + 1);
        map.u16(0xFFFF);
        map.u16(0xFFFF);
        map.u32(0);
        map.u32(size);
    }
    map.u16(0x0208); // the absolute segment
    map.u16(0);
    map.u16(0);
    map.u16(sections.len() as u16 + 1);
    map.u16(0xFFFF);
    map.u16(0xFFFF);
    map.u32(0);
    map.u32(0xFFFF_FFFF);

    let mut sources = Buf::new();
    sources.u16(1);
    sources.u16(files.len() as u16);
    sources.u16(0);
    sources.u16(files.len() as u16);
    let mut at = 0u32;
    for file in files {
        sources.u32(at);
        at += file.len() as u32 + 1;
    }
    for file in files {
        sources.cstr(file);
    }
    sources.align4();

    let (mut names, _) = string_table(&[]);
    while names.len() % 4 != 0 {
        names.push(0);
    }

    let mut optional = Buf::new();
    for index in 0..11 {
        optional.u16(if index == 5 { STREAM_SECTIONS as u16 } else { 0xFFFF });
    }

    let mut b = Buf::new();
    b.u32(0xFFFF_FFFF);
    b.u32(19_990_903); // DBI V70
    b.u32(age);
    b.u16(STREAM_GLOBALS as u16);
    b.u16(0x8E00); // toolchain 14.0
    b.u16(STREAM_PUBLICS as u16);
    b.u16(0);
    b.u16(STREAM_SYMBOLS as u16);
    b.u16(0);
    b.u32(modules.len() as u32);
    b.u32(contributions.len() as u32);
    b.u32(map.len() as u32);
    b.u32(sources.len() as u32);
    b.u32(0);
    b.u32(0);
    b.u32(optional.len() as u32);
    b.u32(names.len() as u32);
    b.u16(0);
    b.u16(0x8664);
    b.u32(0);
    for part in [&modules.0, &contributions.0, &map.0, &sources.0, &names, &optional.0] {
        b.bytes(part);
    }
    b.0
}

fn hash_header() -> Vec<u8> {
    let mut b = Buf::new();
    b.u32(0xFFFF_FFFF);
    b.u32(0xF12F_091A);
    b.u32(0);
    b.u32(0);
    b.0
}

/// The public symbols, one per function, so a debugger can find a function by name: the symbol records and
/// the stream that indexes them by name hash and by address.
fn publics(functions: &[DebugFunction]) -> (Vec<u8>, Vec<u8>) {
    const BUCKETS: usize = 4096;
    let mut records = Buf::new();
    let mut at = Vec::with_capacity(functions.len());
    for f in functions {
        at.push(records.len() as u32);
        let mut body = Buf::new();
        body.u32(2); // a function
        body.u32(f.offset);
        body.u16(1);
        body.cstr(&f.name);
        while (body.len() + 4) % 4 != 0 {
            body.0.push(0);
        }
        records.u16(body.len() as u16 + 2);
        records.u16(0x110E); // S_PUB32
        records.bytes(&body.0);
    }

    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); BUCKETS];
    for (index, f) in functions.iter().enumerate() {
        buckets[hash_string(f.name.as_bytes()) as usize % BUCKETS].push(index);
    }
    let mut hash_records = Buf::new();
    let mut bitmap = [0u32; BUCKETS / 32 + 1];
    let mut starts = Buf::new();
    let mut placed = 0u32;
    for (bucket, members) in buckets.iter_mut().enumerate() {
        if members.is_empty() {
            continue;
        }
        members.sort_by_key(|&i| functions[i].name.to_ascii_lowercase());
        bitmap[bucket / 32] |= 1 << (bucket % 32);
        // Offsets are counted in the reader's in-memory records, which are 12 bytes each.
        starts.u32(placed * 12);
        for &index in members.iter() {
            hash_records.u32(at[index] + 1);
            hash_records.u32(1);
            placed += 1;
        }
    }
    let mut hash = Buf::new();
    hash.u32(0xFFFF_FFFF);
    hash.u32(0xF12F_091A);
    hash.u32(hash_records.len() as u32);
    hash.u32((bitmap.len() * 4 + starts.len()) as u32);
    hash.bytes(&hash_records.0);
    for word in bitmap {
        hash.u32(word);
    }
    hash.bytes(&starts.0);

    let mut by_address: Vec<usize> = (0..functions.len()).collect();
    by_address.sort_by_key(|&i| functions[i].offset);
    let mut stream = Buf::new();
    stream.u32(hash.len() as u32);
    stream.u32(by_address.len() as u32 * 4);
    for _ in 0..5 {
        stream.u32(0); // no thunks or sections of thunks
    }
    stream.bytes(&hash.0);
    for index in by_address {
        stream.u32(at[index]);
    }
    (records.0, stream.0)
}

/// Lays the streams out in an MSF container.
fn container(streams: &[Vec<u8>]) -> Vec<u8> {
    // Block 0 is the superblock, blocks 1 and 2 are the free block maps.
    let mut blocks: Vec<Vec<u8>> = vec![Vec::new(), Vec::new(), Vec::new()];
    fn place(blocks: &mut Vec<Vec<u8>>, data: &[u8]) -> Vec<u32> {
        let mut used = Vec::new();
        for chunk in data.chunks(BLOCK) {
            // Every BLOCK blocks, two are reserved for the free block maps.
            while blocks.len() % BLOCK == 1 || blocks.len() % BLOCK == 2 {
                blocks.push(Vec::new());
            }
            used.push(blocks.len() as u32);
            blocks.push(chunk.to_vec());
        }
        used
    }
    let mut directory = Buf::new();
    directory.u32(streams.len() as u32);
    for stream in streams {
        directory.u32(stream.len() as u32);
    }
    for stream in streams {
        for block in place(&mut blocks, stream) {
            directory.u32(block);
        }
    }
    let directory_blocks = place(&mut blocks, &directory.0);
    let mut map = Buf::new();
    for block in &directory_blocks {
        map.u32(*block);
    }
    let map_block = place(&mut blocks, &map.0)[0];

    let count = blocks.len();
    let mut superblock = Buf::new();
    superblock.bytes(MAGIC);
    superblock.u32(BLOCK as u32);
    superblock.u32(1); // the active free block map
    superblock.u32(count as u32);
    superblock.u32(directory.len() as u32);
    superblock.u32(0);
    superblock.u32(map_block);
    blocks[0] = superblock.0;
    // A set bit marks a free block; every block up to `count` is used.
    let mut free = vec![0xFFu8; BLOCK];
    for index in 0..count.min(BLOCK * 8) {
        free[index / 8] &= !(1 << (index % 8));
    }
    blocks[1] = free.clone();
    blocks[2] = free;

    let mut out = Vec::with_capacity(count * BLOCK);
    for mut block in blocks {
        block.resize(BLOCK, 0);
        out.extend_from_slice(&block);
    }
    out
}

/// Writes the whole database. `sections` holds `(virtual size, characteristics)` of each image section and
/// `section_headers` their raw 40-byte headers.
pub(crate) fn write(
    guid: &[u8; 16],
    age: u32,
    files: &[String],
    functions: &[DebugFunction],
    sections: &[(u32, u32)],
    section_headers: &[u8],
) -> Vec<u8> {
    let (names, name_offsets) = string_table(files);
    let (module, symbol_bytes, line_bytes) = module_stream(functions, &name_offsets);
    let (symbols, public_stream) = publics(functions);

    let mut streams = vec![Vec::new(); STREAM_COUNT];
    streams[STREAM_PDB] = pdb_info(guid, age);
    streams[STREAM_TPI] = empty_type_stream();
    streams[STREAM_DBI] = dbi(age, files, sections, symbol_bytes, line_bytes);
    streams[STREAM_IPI] = empty_type_stream();
    streams[STREAM_NAMES] = names;
    streams[STREAM_GLOBALS] = hash_header();
    streams[STREAM_PUBLICS] = public_stream;
    streams[STREAM_SYMBOLS] = symbols;
    streams[STREAM_SECTIONS] = section_headers.to_vec();
    streams[STREAM_MODULE] = module;
    container(&streams)
}

/// A 16-byte identity for the image and its database, derived from the code so that the same source gives
/// the same files.
pub(crate) fn identity(code: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (half, seed) in [0xCBF2_9CE4_8422_2325u64, 0x8422_2325_CBF2_9CE4].into_iter().enumerate() {
        let mut hash = seed;
        for &byte in code {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        out[half * 8..half * 8 + 8].copy_from_slice(&hash.to_le_bytes());
    }
    out
}
