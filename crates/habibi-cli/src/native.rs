//! The native pipeline: HIR -> LIR -> Cranelift object -> habibi-link executable.
//! A Rust compiler toolchain only.
use habibi_ir::hir::HirModule;
use std::path::{Path, PathBuf};

fn triple(os: &str, cpu: &str) -> Result<&'static str, String> {
    Ok(match (os, cpu) {
        ("linux", "amd64") => "x86_64-unknown-linux-gnu",
        ("linux", "arm64") => "aarch64-unknown-linux-gnu",
        ("windows", "amd64") => "x86_64-pc-windows-msvc",
        ("macosx", "arm64") => "aarch64-apple-darwin",
        ("freebsd", "amd64") => "x86_64-unknown-freebsd",
        _ => return Err(format!("no native backend for {os}/{cpu}")),
    })
}

/// Where `libhabibi_rt.a` for `triple` lives: `HABIBI_RT_LIB`, next to the compiler, or in
/// the cargo target directory the compiler was built in (`target/rt`, `target/<triple>/rt`).
fn runtime_lib(triple: &str, host: bool) -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("HABIBI_RT_LIB") {
        return Ok(p.into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().unwrap_or(Path::new("."));
    let mut candidates = vec![dir.join(format!("libhabibi_rt.{triple}.a"))];
    if host {
        candidates.push(dir.join("libhabibi_rt.a"));
        candidates.push(dir.join("../rt/libhabibi_rt.a"));
    }
    candidates.push(dir.join(format!("../{triple}/rt/libhabibi_rt.a")));
    // MSVC targets name a static library `habibi_rt.lib`.
    candidates.push(dir.join(format!("../{triple}/rt/habibi_rt.lib")));
    candidates.push(dir.join(format!("habibi_rt.{triple}.lib")));
    candidates.iter().find(|c| c.exists()).cloned().ok_or_else(|| {
        format!(
            "the runtime library for {triple} was not found. Build it with:\n  cargo build --profile rt -p habibi-rt-static{}\nor set HABIBI_RT_LIB",
            if host { String::new() } else { format!(" --target {triple}") }
        )
    })
}

pub struct Stats {
    pub hits: usize,
    pub misses: usize,
}

/// Compile every module (unchanged ones come from the cache) and link them with the runtime.
/// `modules` lists imported modules before the modules that import them; the last one is the program.
pub fn build(
    modules: &[&HirModule],
    relax: bool,
    os: &str,
    cpu: &str,
    host: bool,
    cache_dir: &Path,
    output: &Path,
) -> Result<Stats, String> {
    let triple = triple(os, cpu)?;
    let target = habibi_cranelift::Target::parse(triple).map_err(|e| e.0)?;
    let link_target = habibi_link::Target::from_triple(triple).ok_or("unknown link target")?;
    let rt = std::fs::read(runtime_lib(triple, host)?)
        .map_err(|e| format!("cannot read the runtime library: {e}"))?;
    let cache = habibi_cranelift::Cache::new(cache_dir);

    let threads = modules.iter().any(|m| habibi_ir::visit::uses_tasks(m));
    // Tasks are coroutines on a worker pool unless HABIBI_NO_CO is set (one OS thread per task).
    // Windows keeps one OS thread per task until the coroutine pool has been verified there
    // (HABIBI_CO=1 turns it on to experiment).
    let coro_default = os != "windows" || std::env::var_os("HABIBI_CO").is_some();
    let coro = threads && coro_default && std::env::var_os("HABIBI_NO_CO").is_none();
    let blocking = if coro {
        habibi_ir::visit::blocking_funcs(modules)
    } else {
        Default::default()
    };
    let mut opts = habibi_link::LinkOpts::new(link_target, output);
    let mut inputs = Vec::new();
    for hir in modules {
        let hir_bytes = serde_json::to_vec(hir).map_err(|e| e.to_string())?;
        // `relax` changes the generated code, so it is part of the key. The imported modules'
        // interfaces are already inside the HIR (`imports`), so a library edit that keeps its
        // interface leaves every importer's key, and so its object, untouched.
        let mut keyed = hir_bytes;
        keyed.extend_from_slice(if relax { b"relax" } else { b"strict" });
        // A different compiler binary may lower or generate code differently.
        keyed.extend_from_slice(compiler_id().as_bytes());
        keyed.extend_from_slice(if threads { b"threads" } else { b"single" });
        // Which functions are state machines depends on the whole program.
        keyed.extend_from_slice(if coro { b"coro" } else { b"nocoro" });
        for n in &blocking {
            keyed.extend_from_slice(n.as_bytes());
            keyed.push(0);
        }
        let key = habibi_cranelift::CacheKey {
            module: &hir.name,
            hir: &keyed,
            import_interface_hashes: &[],
        };
        let object = cache
            .compile_cached(&key, &target, || {
                habibi_lower::lower(
                    hir,
                    &habibi_lower::Options {
                        relax,
                        threads,
                        coro,
                        blocking: blocking.clone(),
                    },
                )
            })
            .map_err(|e| e.0)?;
        if let Some(dump) = std::env::var_os("HABIBI_DUMP_OBJ") {
            let _ = std::fs::write(dump, &object);
        }
        for f in &hir.foreign {
            if !opts.needed_libs.contains(&f.lib) {
                opts.needed_libs.push(f.lib.clone());
            }
        }
        inputs.push(habibi_link::Input::new(format!("{}.o", hir.name), object));
    }
    if !opts.needed_libs.iter().any(|l| l == "m") {
        opts.needed_libs.push("m".to_string());
    }
    inputs.push(habibi_link::Input::new("libhabibi_rt.a", rt));
    habibi_link::link(&inputs, &opts).map_err(|e| format!("link failed: {e:?}"))?;
    use std::sync::atomic::Ordering::Relaxed;
    Ok(Stats {
        hits: cache.hits.load(Relaxed),
        misses: cache.misses.load(Relaxed),
    })
}

/// Identifies this compiler build (size and modification time of the executable), so editing the
/// compiler never serves objects the old one made.
fn compiler_id() -> String {
    std::env::current_exe()
        .and_then(std::fs::metadata)
        .map(|m| {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}-{t}", m.len())
        })
        .unwrap_or_default()
}
