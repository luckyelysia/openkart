//! Archive command dispatch and state for one resource owner.
use super::*;

mod descriptor;
mod package;
mod payload;
mod query;
mod request;

use query::{Cache, FileIndex, SavedArchives};
pub(super) use request::decode;
use request::Command;

#[derive(Default)]
pub(super) struct Owner {
    pub(super) command: Vec<u8>,
    pub(super) input: Vec<u8>,
    pub(super) output: Vec<u8>,
    pub(super) json: Vec<u8>,
    // Internal command buffers only. Commands/input temporarily leave Owner
    // while dispatch runs; keep their capacities visible to the stats operation.
    pub(super) in_flight_capacities: [usize; 2],
    pub(super) last_capacities: [usize; 3],
    pub(super) max_capacities: [usize; 3],
    pub(super) next: u32,
    pub(super) rho: HashMap<u32, RhoState>,
    pub(super) lookups: HashMap<u32, Lookup>,
    caches: HashMap<u32, Cache>,
    pub(super) hashes: HashMap<u32, Sha256>,
    block_tables: HashMap<u32, RhoBlockTable>,
    file_indexes: HashMap<u32, FileIndex>,
    inflaters: HashMap<u32, InflateState>,
    namespaces: HashMap<u32, HashSet<String>>,
    mount_paths: HashMap<u32, Vec<String>>,
    saved: HashMap<u32, SavedArchives>,
    pub(super) vfs_micro: vfs::pack::MicroCache,
    pub(super) vfs_manifests: HashMap<u32, vfs::manifest::Manifest>,
    pub(super) vfs_recipes: HashMap<u32, (u32, vfs::ingest::Recipe)>,
}

pub(super) fn dispatch(o: &mut Owner, command: Command<'_>, d: &[u8]) -> Result<Vec<u8>> {
    match command {
        Command::SourceLabel { name, kind } => package::source_label(name, kind),
        Command::SourceProgress { current, total } => encode_reply(current.min(total)),
        Command::SourceMounts(rows) => encode_reply(rows),
        Command::Schema(reply) => encode_reply(reply?),
        Command::ResourceVersion { value, change } => package::version(value, change),
        Command::LibraryPartition { names } => package::library_partition(names),
        Command::LibrarySchedule { files, mounts } => package::library_schedule(files, mounts),
        Command::ArchiveSourcePlan { mounts, rho, rho5 } => {
            package::archive_source_plan(mounts, rho, rho5)
        }

        Command::PackMountsAt {
            folder,
            parent,
            depth,
        } => package::pack_mounts_at(folder, parent, depth),
        Command::PackMounts { root } => package::pack_mounts(root),
        Command::MountCreate { paths } => package::mount_create(o, paths),
        Command::MountFor { id, path } => package::mount_for(o, id, path),
        Command::MountDrop { id } => package::mount_drop(o, id),
        Command::NamespaceStart => package::namespace_start(o),
        Command::NamespaceAllocate { id, path, source } => {
            package::namespace_allocate(o, id, path, source)
        }
        Command::NamespaceMountEntries {
            id,
            kind,
            root,
            entries,
        } => package::namespace_mount_entries(o, id, kind, root, entries),
        Command::NamespaceDrop { id } => package::namespace_drop(o, id),

        Command::RhoSourceCheck { matches } => package::rho_source_check(matches),
        Command::RhoMountCheck { size, hash } => package::rho_mount_check(size, hash),
        Command::Rho5Region { matches } => package::rho5_region(matches),
        Command::Rho5Groups { names } => package::rho5_groups(names),
        Command::Rho5Missing { ids } => package::rho5_missing(ids),
        Command::Rho5Plan(files) => package::rho5_plan(files),
        Command::Rho5Match { files, parts } => package::rho5_match(files, parts),
        Command::Rho5Merge {
            parts,
            name,
            region,
        } => package::rho5_merge(parts, name, region),

        Command::Checksum { seed } => encode_reply(checksum(d, seed)),
        Command::Xor { key } => payload::xor_bytes(o, d, key),
        Command::Words { key } => payload::decode_words(o, d, key),
        Command::Repeating { key } => payload::repeating_key(o, d, &key),
        Command::Inflate { limit } => payload::inflate_bytes(o, d, limit),
        Command::Deflate { level } => payload::deflate_bytes(o, d, level),
        Command::InflateStart { limit } => payload::inflate_start(o, limit),
        Command::InflatePush { id, final_chunk } => payload::inflate_push(o, d, id, final_chunk),
        Command::InflateDrop { id } => payload::inflate_drop(o, id),
        Command::TextEncoding { loose } => payload::text_encoding(d, loose),
        Command::PackPayload => payload::pack_payload(o, d),

        Command::ShaStart => payload::sha_start(o),
        Command::ShaUpdate { id } => payload::sha_update(o, d, id),
        Command::ShaDigest { id } => payload::sha_digest(o, id),
        Command::ShaDrop { id } => payload::sha_drop(o, id),
        Command::VerifyDownload { size, sha256 } => payload::verify_download(size, sha256),

        Command::RhoNameKey { name } => encode_reply(name_key(name)),
        Command::ValidateBlock { block, size } => payload::validate_block(block, size),
        Command::ValidateDecodedBlock { block } => payload::validate_decoded_block(d, block),
        Command::RhoStart {
            size,
            name,
            key,
            max,
        } => payload::rho_start(o, size, name, key, max),
        Command::RhoNext { id } => payload::rho_next(o, d, id),
        Command::RhoDrop { id } => payload::rho_drop(o, id),
        Command::RhoBlock { block, key } => payload::rho_block(o, d, block, key),
        Command::RhoBlocksCreate { rows } => payload::rho_blocks_create(o, rows),
        Command::RhoBlocksDrop { id } => payload::rho_blocks_drop(o, id),
        Command::RhoExtractPlan { id, entry, legacy } => {
            payload::rho_extract_plan(o, id, entry, legacy)
        }
        Command::RhoExtractLegacy {
            entry,
            block,
            continuation,
        } => payload::rho_extract_legacy(o, d, entry, block, continuation),
        Command::RhoExtract {
            entry,
            block,
            partial,
        } => payload::rho_extract(o, d, entry, block, partial),

        Command::Rho5Offsets { name, size } => payload::rho5_offsets(name, size),
        Command::Rho5ReadPlan {
            size,
            offset,
            previous,
            error,
            count,
        } => payload::rho5_read_plan(size, offset, previous, error, count),
        Command::Rho5HeaderKey { name, seed } => payload::rho5_header_key(o, name, seed),
        Command::Rho5TableKey { name, seed } => payload::rho5_table_key(o, name, seed),
        Command::Rho5PayloadKey { md5, seed, path } => {
            payload::rho5_payload_key(o, &md5, seed, path)
        }
        Command::Rho5SeedHash { seed } => payload::rho5_seed_hash(seed),
        Command::Rho5Decrypt { key } => payload::rho5_decrypt(o, d, &key),
        Command::Rho5Header { region, name } => payload::rho5_header(d, region, name),
        Command::Rho5Table {
            decoded,
            name,
            region,
            file_count,
            table_offset,
            size,
        } => payload::read_rho5_table(d, decoded, name, region, file_count, table_offset, size),
        Command::Rho5Payload {
            md5,
            seed,
            path,
            pipeline_flags,
            decompressed_size,
        } => payload::rho5_payload(o, d, &md5, seed, path, pipeline_flags, decompressed_size),

        Command::Normalize { path } => encode_reply(normalize(path)),
        Command::Join { parent, path } => encode_reply(join(parent, path)),
        Command::SafePath {
            path,
            rho5,
            empty,
            filename,
            code,
        } => query::validate_path(path, rho5, empty, filename, code),
        Command::RhoExtension { word } => query::rho_extension(word),
        Command::Path { path, request } => query::path(path, request),

        Command::RhoFilesCreate { paths } => query::rho_files_create(o, paths),
        Command::RhoFilesFind {
            id,
            path,
            mount,
            folded,
        } => query::rho_files_find(o, id, path, mount, folded),
        Command::RhoFilesDrop { id } => query::rho_files_drop(o, id),
        Command::SavedCreate { rho, rho5 } => query::saved_create(o, rho, rho5),
        Command::SavedFind { id, kind, name } => query::saved_find(o, id, kind, name),
        Command::SavedDrop { id } => query::saved_drop(o, id),

        Command::CacheSizeValid { valid } => encode_reply(valid),
        Command::CacheCreate { names } => query::cache_create(o, names),
        Command::Cache { id, key, operation } => query::cache(o, id, key, operation),
        Command::CacheDrop { id } => query::cache_drop(o, id),
        Command::Quota { quota, usage, size } => query::quota(quota, usage, size),

        Command::LookupCreate { entries, mounts } => query::lookup_create(o, entries, mounts),
        Command::Lookup { id, query } => query::lookup(o, id, query),
        Command::LookupDrop { id } => query::lookup_drop(o, id),
        Command::ApplicationLibraryRule(request) => request.dispatch(),
        Command::ApplicationMountHas { id, path } => query::application_mount_has(o, id, path),
        Command::ApplicationFolder { id, path } => query::application_folder(o, id, path),
        Command::Stats => query::stats(o),
        Command::Unknown => Err(err("RESOURCE_ARCHIVE_OPERATION")),
    }
}
