//! Byte transforms, streaming reads and archive extraction.
use super::request::FileEntry;
use super::Owner;
use crate::{
    block_decode, decode_pack_index, decode_rho5_payload, deflate, encode_reply, err, inflate,
    name_key, offsets, payload_key, repeating, rho5, rho5_key, rho5_table, seed, word, words, xor,
    Digest, InflateState, Result, RhoBlock, RhoBlockTable, RhoState, Sha256,
};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextEncoding {
    encoding: &'static str,
    offset: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RhoReadRange {
    id: u32,
    read: [u64; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LegacyFallback {
    fallback: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RhoPlan<'a> {
    block: &'a RhoBlock,
    continuation: Option<&'a RhoBlock>,
    legacy: bool,
    partial: bool,
    ranges: Vec<[u64; 2]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Rho5Offsets {
    file_table: usize,
    header: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Rho5Header {
    file_count: u32,
    file_table_offset: usize,
}

pub(super) fn xor_bytes(o: &mut Owner, d: &[u8], key: u32) -> Result<Vec<u8>> {
    o.output = xor(d, key);
    encode_reply(())
}

pub(super) fn decode_words(o: &mut Owner, d: &[u8], key: u32) -> Result<Vec<u8>> {
    o.output = words(d, key)?;
    encode_reply(())
}

pub(super) fn repeating_key(o: &mut Owner, d: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    o.output = repeating(d, key)?;
    encode_reply(())
}

pub(super) fn inflate_bytes(o: &mut Owner, d: &[u8], limit: usize) -> Result<Vec<u8>> {
    o.output = inflate(d, limit, "RHO_ZLIB")?;
    encode_reply(())
}

pub(super) fn deflate_bytes(o: &mut Owner, d: &[u8], level: u32) -> Result<Vec<u8>> {
    o.output = deflate(d, level)?;
    encode_reply(())
}

pub(super) fn inflate_start(o: &mut Owner, limit: usize) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.inflaters.insert(id, InflateState::new(limit));
    encode_reply(id)
}

pub(super) fn inflate_push(o: &mut Owner, d: &[u8], id: u32, final_chunk: bool) -> Result<Vec<u8>> {
    o.output = o
        .inflaters
        .get_mut(&id)
        .ok_or_else(|| err("RESOURCE_INFLATER_DISPOSED"))?
        .push(d, final_chunk)?;
    encode_reply(())
}

pub(super) fn inflate_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.inflaters.remove(&id);
    encode_reply(())
}

pub(super) fn text_encoding(d: &[u8], loose: bool) -> Result<Vec<u8>> {
    let mut encoding = "utf-8";
    let mut offset = 0;
    if d.starts_with(&[255, 254]) {
        encoding = "utf-16le";
        offset = 2;
    } else if d.starts_with(&[254, 255]) {
        encoding = "utf-16be";
        offset = 2;
    } else if loose {
        let length = d.len().min(128) / 2 * 2;
        let (pairs, _) = d[..length].as_chunks::<2>();
        let zeros = pairs.iter().filter(|c| c[1] == 0).count();
        if length >= 8 && zeros > length / 8 {
            encoding = "utf-16le";
        }
    }
    encode_reply(TextEncoding { encoding, offset })
}

pub(super) fn pack_payload(o: &mut Owner, d: &[u8]) -> Result<Vec<u8>> {
    o.output = decode_pack_index(d)?;
    encode_reply(())
}

pub(super) fn sha_start(o: &mut Owner) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    o.hashes.insert(id, Sha256::new());
    encode_reply(id)
}

pub(super) fn sha_update(o: &mut Owner, d: &[u8], id: u32) -> Result<Vec<u8>> {
    o.hashes
        .get_mut(&id)
        .ok_or_else(|| err("RESOURCE_HASH_DISPOSED"))?
        .update(d);
    encode_reply(())
}

pub(super) fn sha_digest(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    let hash = o
        .hashes
        .remove(&id)
        .ok_or_else(|| err("RESOURCE_HASH_DISPOSED"))?;
    let digest = hash.finalize();
    encode_reply(
        digest
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect::<String>(),
    )
}

pub(super) fn sha_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.hashes.remove(&id);
    encode_reply(())
}

pub(super) fn verify_download(size: bool, sha256: bool) -> Result<Vec<u8>> {
    if !size {
        return Err(err("RESOURCE_DOWNLOAD_SIZE"));
    }
    if !sha256 {
        return Err(err("RESOURCE_DOWNLOAD_SHA256"));
    }
    encode_reply(())
}

pub(super) fn validate_block(block: Result<RhoBlock>, size: u64) -> Result<Vec<u8>> {
    block?.validate(size)?;
    encode_reply(())
}

pub(super) fn validate_decoded_block(d: &[u8], block: Result<RhoBlock>) -> Result<Vec<u8>> {
    block?.validate_decoded(d)?;
    encode_reply(())
}

pub(super) fn rho_start(
    o: &mut Owner,
    size: u64,
    name: &str,
    key: Option<u32>,
    max: u64,
) -> Result<Vec<u8>> {
    if !(256..=512 * 1024 * 1024).contains(&size) {
        return Err(err("RHO_SIZE"));
    }
    o.next += 1;
    let id = o.next;
    o.rho.insert(
        id,
        RhoState {
            name: name.into(),
            size,
            key: key.unwrap_or_else(|| name_key(name)),
            max,
            ..RhoState::default()
        },
    );
    encode_reply(RhoReadRange { id, read: [0, 256] })
}

pub(super) fn rho_next(o: &mut Owner, d: &[u8], id: u32) -> Result<Vec<u8>> {
    let state = o.rho.get_mut(&id).ok_or_else(|| err("RHO_STATE"))?;
    encode_reply(state.advance(d)?)
}

pub(super) fn rho_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.rho.remove(&id);
    encode_reply(())
}

pub(super) fn rho_block(
    o: &mut Owner,
    d: &[u8],
    block: Result<RhoBlock>,
    key: u32,
) -> Result<Vec<u8>> {
    o.output = block_decode(d, &block?, key)?;
    encode_reply(())
}

pub(super) fn rho_blocks_create(o: &mut Owner, rows: Vec<Result<RhoBlock>>) -> Result<Vec<u8>> {
    o.next += 1;
    let id = o.next;
    let mut blocks = RhoBlockTable::default();
    for row in rows {
        blocks.push(row?)?;
    }
    o.block_tables.insert(id, blocks);
    encode_reply(id)
}

pub(super) fn rho_blocks_drop(o: &mut Owner, id: u32) -> Result<Vec<u8>> {
    o.block_tables.remove(&id);
    encode_reply(())
}

pub(super) fn rho_extract_plan(
    o: &Owner,
    id: u32,
    entry: FileEntry,
    legacy: bool,
) -> Result<Vec<u8>> {
    let blocks = o
        .block_tables
        .get(&id)
        .ok_or_else(|| err("RHO_MISSING_BLOCK"))?;
    let block = blocks
        .get(entry.data_index)
        .ok_or_else(|| err("RHO_MISSING_BLOCK"))?;
    if legacy && (block.processing_flags & 4 == 0 || block.processing_flags == 4) {
        return encode_reply(LegacyFallback { fallback: true });
    }
    let mut ranges = vec![block.range()?];
    let partial = block.processing_flags == 4;
    let mut continuation = None;
    if partial && entry.size > block.stored_size as usize
        || legacy
            && entry.file_property == 5
            && block.processing_flags == 5
            && u64::from(block.logical_size) < entry.wire_size
    {
        let next = blocks
            .get(entry.data_index.wrapping_add(1))
            .filter(|b| {
                if legacy {
                    b.processing_flags <= 3
                } else {
                    b.processing_flags == 0
                }
            })
            .ok_or_else(|| {
                err(if legacy {
                    "RHO_V0_CONTINUATION"
                } else {
                    "RHO_PARTIAL_CONTINUATION"
                })
            })?;
        ranges.push(next.range()?);
        continuation = Some(next);
    }
    encode_reply(RhoPlan {
        block,
        continuation,
        legacy,
        partial,
        ranges,
    })
}

pub(super) fn rho_extract_legacy(
    o: &mut Owner,
    d: &[u8],
    entry: FileEntry,
    block: Result<RhoBlock>,
    continuation: Option<Result<RhoBlock>>,
) -> Result<Vec<u8>> {
    let b = block?;
    let first = (b.stored_size as usize).min(d.len());
    let key = if entry.file_property == 1 {
        0
    } else {
        entry.data_key
    };
    let mut out = block_decode(&d[..first], &b, key)?;
    if let Some(continuation) = continuation {
        out.extend(block_decode(&d[first..], &continuation?, entry.data_key)?);
    }
    if out.len() != entry.size {
        return Err(err("RHO_V0_FILE_LENGTH"));
    }
    o.output = out;
    encode_reply(())
}

pub(super) fn rho_extract(
    o: &mut Owner,
    d: &[u8],
    entry: FileEntry,
    block: Result<RhoBlock>,
    partial: bool,
) -> Result<Vec<u8>> {
    let b = block?;
    let out = if partial {
        let first = (b.stored_size as usize).min(d.len());
        let mut out = xor(&d[..first], entry.data_key);
        out.extend_from_slice(&d[first..]);
        out
    } else {
        block_decode(d, &b, entry.data_key)?
    };
    if out.len() != entry.size {
        return Err(err("RHO_FILE_LENGTH"));
    }
    o.output = out;
    encode_reply(())
}

pub(super) fn rho5_offsets(name: &str, size: Option<u64>) -> Result<Vec<u8>> {
    let (h, t) = offsets(name);
    if let Some(size) = size {
        if h as u64 + 9 > size || t as u64 >= size {
            return Err(err("RHO5_HEADER_RANGE"));
        }
    }
    encode_reply(Rho5Offsets {
        file_table: t,
        header: h,
    })
}

pub(super) fn rho5_read_plan(
    size: usize,
    offset: usize,
    previous: Option<u64>,
    error: &str,
    count: usize,
) -> Result<Vec<u8>> {
    let available = size.saturating_sub(offset);
    let limit = available.min(64 * 1024 * 1024);
    if let Some(previous) = previous {
        let previous = previous as usize;
        if error != "RHO5_TABLE_TRUNCATED" || previous >= limit {
            return encode_reply(());
        }
        encode_reply(previous.saturating_mul(2).min(limit))
    } else {
        let length = available.min((count * 192 + 1024).max(64 * 1024));
        if length > limit {
            return Err(err("RHO5_TABLE_SIZE"));
        }
        encode_reply(length)
    }
}

pub(super) fn rho5_header_key(o: &mut Owner, name: &str, seed: &str) -> Result<Vec<u8>> {
    o.output = rho5_key(name, seed, false);
    encode_reply(())
}

pub(super) fn rho5_table_key(o: &mut Owner, name: &str, seed: &str) -> Result<Vec<u8>> {
    o.output = rho5_key(name, seed, true);
    encode_reply(())
}

pub(super) fn rho5_payload_key(
    o: &mut Owner,
    md5: &[u8],
    seed: &str,
    path: &str,
) -> Result<Vec<u8>> {
    o.output = payload_key(md5, seed, path)?;
    encode_reply(())
}

pub(super) fn rho5_seed_hash(seed: &str) -> Result<Vec<u8>> {
    let mut hash = 0x811c9dc5u32;
    for c in seed.encode_utf16() {
        hash = (hash ^ c as u32).wrapping_mul(0x1000193);
    }
    encode_reply(hash)
}

pub(super) fn rho5_decrypt(o: &mut Owner, d: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    o.output = rho5(d, key)?;
    encode_reply(())
}

pub(super) fn rho5_header(d: &[u8], region: &str, name: &str) -> Result<Vec<u8>> {
    let region = seed(region)?;
    let decoded = rho5(d, &rho5_key(name, region, false))?;
    if decoded.len() < 9 {
        return Err(err("RHO5_HEADER_RANGE"));
    }
    let check = word(&decoded, 0)?;
    let version = decoded[4];
    let count = word(&decoded, 5)?;
    if version != 2 || count > 100000 {
        return Err(err("RHO5_HEADER"));
    }
    if check != (version as u32).wrapping_add(count) {
        return Err(err("RHO5_HEADER_CHECKSUM"));
    }
    encode_reply(Rho5Header {
        file_count: count,
        file_table_offset: offsets(name).1,
    })
}

pub(super) fn read_rho5_table(
    d: &[u8],
    decoded: bool,
    name: &str,
    region: &str,
    file_count: usize,
    table_offset: usize,
    size: usize,
) -> Result<Vec<u8>> {
    let decoded = if decoded {
        d.to_vec()
    } else {
        rho5(d, &rho5_key(name, seed(region)?, true))?
    };
    let entries = rho5_table(&decoded, file_count, table_offset, size).map_err(|e| {
        if e == "RHO_TRUNCATED" {
            "RHO5_TABLE_TRUNCATED".into()
        } else {
            e
        }
    })?;
    encode_reply(entries)
}

pub(super) fn rho5_payload(
    o: &mut Owner,
    d: &[u8],
    md5: &[u8],
    seed: &str,
    path: &str,
    pipeline_flags: u32,
    decompressed_size: usize,
) -> Result<Vec<u8>> {
    o.output = decode_rho5_payload(d, md5, seed, path, pipeline_flags, decompressed_size)?;
    encode_reply(())
}
