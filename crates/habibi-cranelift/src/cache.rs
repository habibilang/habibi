//! Module-level incremental compilation cache.
//!
//! Layout: `<dir>/<target-triple>/<module>.key` (blake3 hex of the key),
//! `<module>.hir.bin` (the HIR bytes the key was made from, for inspection) and
//! `<module>.o` (the object). On a hit neither lowering nor code generation runs.
use crate::{compile, Error, Target, BACKEND_VERSION};
use habibi_ir::lir::LirModule;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Everything the object depends on.
pub struct CacheKey<'a> {
    pub module: &'a str,
    /// Serialized `HirModule` (e.g. `serde_json::to_vec`).
    pub hir: &'a [u8],
    /// `content_hash` of each imported module's interface, in a stable order.
    pub import_interface_hashes: &'a [String],
}

pub struct Cache {
    dir: PathBuf,
    pub hits: AtomicUsize,
    pub misses: AtomicUsize,
}

impl Cache {
    /// Usually `Path::new(".habibi-cache")`.
    pub fn new(dir: impl Into<PathBuf>) -> Cache {
        Cache {
            dir: dir.into(),
            hits: AtomicUsize::new(0),
            misses: AtomicUsize::new(0),
        }
    }

    fn key_hash(key: &CacheKey, target: &Target) -> String {
        let mut h = blake3::Hasher::new();
        let mut part = |label: &str, bytes: &[u8]| {
            h.update(label.as_bytes());
            h.update(&(bytes.len() as u64).to_le_bytes());
            h.update(bytes);
        };
        part("backend", BACKEND_VERSION.as_bytes());
        part("target", target.name().as_bytes());
        part("module", key.module.as_bytes());
        part("hir", key.hir);
        for i in key.import_interface_hashes {
            part("import", i.as_bytes());
        }
        h.finalize().to_hex().to_string()
    }

    fn paths(&self, key: &CacheKey, target: &Target) -> (PathBuf, PathBuf, PathBuf) {
        let d = self.dir.join(target.name());
        let safe: String = key
            .module
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        (
            d.join(format!("{safe}.key")),
            d.join(format!("{safe}.hir.bin")),
            d.join(format!("{safe}.o")),
        )
    }

    /// Return the cached object when `key` is unchanged, else call `lower` and compile.
    /// `lower` is not called on a hit.
    pub fn compile_cached<E: std::fmt::Display>(
        &self,
        key: &CacheKey,
        target: &Target,
        lower: impl FnOnce() -> Result<LirModule, E>,
    ) -> Result<Vec<u8>, Error> {
        let hash = Self::key_hash(key, target);
        let (kp, hp, op) = self.paths(key, target);
        if fs::read_to_string(&kp).is_ok_and(|s| s == hash) {
            if let Ok(obj) = fs::read(&op) {
                self.hits.fetch_add(1, Relaxed);
                return Ok(obj);
            }
        }
        self.misses.fetch_add(1, Relaxed);
        let lir = lower().map_err(|e| Error(format!("lowering {}: {e}", key.module)))?;
        let obj = compile(&lir, target)?;
        let io = |e: std::io::Error| Error(format!("cache write failed: {e}"));
        fs::create_dir_all(kp.parent().unwrap_or(Path::new("."))).map_err(io)?;
        // The key is written last: a crash mid-write can only cause a miss.
        let _ = fs::remove_file(&kp);
        write_atomic(&hp, key.hir).map_err(io)?;
        write_atomic(&op, &obj).map_err(io)?;
        write_atomic(&kp, hash.as_bytes()).map_err(io)?;
        Ok(obj)
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}
