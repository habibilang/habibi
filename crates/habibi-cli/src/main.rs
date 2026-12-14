mod native;
mod platform;
use habibi_ast::diag::{Diagnostic, Level};
use platform::{Platform, PLATFORMS};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

const USAGE: &str = "habibi — the Habibi++ compiler (Cranelift + habibi-link, no external tools)

USAGE:
    habibi run   <file.habibi> [flags]       compile to a temp binary and run it
    habibi build <file.habibi> [-o out]      compile to a native executable
    habibi check <file.habibi>               type check and run the Haram Police
    habibi targets                           list the cross-compilation targets
    habibi schema                            print the JSON Schema of the HIR and the plugin protocol

FLAGS:
    --os <name>           target OS: linux, windows, macosx, freebsd
    --cpu <name>          target CPU: amd64, arm64
    --emit-ir             write <name>.hir.json (the typed IR, after plugins)
    --emit-lir            write <name>.lir.json (the low-level IR handed to the code generator)
    --habibi-relax        runtime errors skip the broken line and carry on
    --friday-guard        refuse to build or run during Jummah (Fri 12:30-14:00)
    --emergency-habibi    bypass --friday-guard
    --strict-fiqh         unused globals are HaramError, not just MakruhWarning
    --plugin <cmd>        run an external plugin over the HIR JSON protocol (see docs/PLUGINS.md)
";

#[derive(Default)]
struct Args {
    command: String,
    file: PathBuf,
    output: Option<PathBuf>,
    emit_lir: bool,
    emit_ir: bool,
    relax: bool,
    friday: bool,
    emergency: bool,
    strict: bool,
    plugins: Vec<String>,
    os: Option<String>,
    cpu: Option<String>,
}

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("habibi: {msg}");
    exit(2)
}

fn parse_args() -> Args {
    let mut a = Args::default();
    let mut positional = Vec::new();
    let mut it = std::env::args_os().skip(1);
    while let Some(raw) = it.next() {
        let text = raw.to_string_lossy().into_owned();
        // Both `--os linux` and `--os:linux` work.
        if let Some(v) = text.strip_prefix("--os:") {
            a.os = Some(v.into());
            continue;
        }
        if let Some(v) = text.strip_prefix("--cpu:") {
            a.cpu = Some(v.into());
            continue;
        }
        let mut value = || {
            it.next()
                .map(PathBuf::from)
                .unwrap_or_else(|| fail(format!("{text} needs a value")))
        };
        match text.as_str() {
            "--os" => a.os = Some(value().to_string_lossy().into_owned()),
            "--cpu" => a.cpu = Some(value().to_string_lossy().into_owned()),
            "--emit-lir" => a.emit_lir = true,
            "--emit-ir" => a.emit_ir = true,
            "--habibi-relax" => a.relax = true,
            "--friday-guard" => a.friday = true,
            "--emergency-habibi" => a.emergency = true,
            "--strict-fiqh" => a.strict = true,
            "--plugin" => a.plugins.push(value().to_string_lossy().into_owned()),
            "-o" => a.output = Some(value()),
            "-h" | "--help" | "help" => {
                print!("{USAGE}");
                exit(0)
            }
            t if t.starts_with('-') => fail(format!("unknown flag {t}")),
            _ => positional.push(raw),
        }
    }
    if positional.len() == 1 && positional[0] == "targets" {
        for p in PLATFORMS {
            let mark = if Platform::host() == Some(*p) {
                "  (host)"
            } else {
                ""
            };
            println!("{p}{mark}");
        }
        exit(0)
    }
    if positional.len() == 1 && positional[0] == "schema" {
        print_schema();
        exit(0)
    }
    if positional.len() != 2 {
        eprint!("{USAGE}");
        exit(2)
    }
    a.command = positional[0].to_string_lossy().into_owned();
    a.file = positional[1].clone().into();
    a
}

/// `(weekday 1-7, HHMM)` in local time. `HABIBI_FAKE_NOW="5 1300"` overrides it.
fn local_now() -> Option<(u32, u32)> {
    let text = std::env::var("HABIBI_FAKE_NOW").ok().or_else(|| {
        let out = if cfg!(windows) {
            let script = "$d = Get-Date; '{0} {1}' -f ((([int]$d.DayOfWeek + 6) % 7) + 1), $d.ToString('HHmm')";
            Command::new("powershell").args(["-NoProfile", "-Command", script]).output().ok()?
        } else {
            Command::new("date").arg("+%u %H%M").output().ok()?
        };
        String::from_utf8(out.stdout).ok()
    })?;
    let mut it = text.split_whitespace();
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

fn friday_guard(a: &Args) {
    if !a.friday || a.emergency {
        return;
    }
    match local_now() {
        Some((5, t)) if (1230..=1400).contains(&t) => {
            eprintln!("🕌 Jummah Mubarak! Drop the keyboard and pray first. Deployment paused.");
            eprintln!("   (--emergency-habibi if prod is truly on fire)");
            exit(3)
        }
        Some(_) => {}
        None => eprintln!("habibi: cannot read the clock, friday guard skipped"),
    }
}

fn report(diags: &[Diagnostic]) {
    let color = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let mut sorted: Vec<&Diagnostic> = diags.iter().collect();
    sorted.sort_by_key(|d| d.span.as_ref().map_or((0, 0), |s| (s.line, s.col)));
    for d in sorted {
        eprintln!("{}", d.render(color));
    }
}

fn abort(diags: &[Diagnostic]) -> ! {
    report(diags);
    let n = diags.iter().filter(|d| d.level.is_error()).count();
    eprintln!("💔 Astaghfirullah, {n} error(s). No binary for you habibi.");
    exit(1)
}

/// Plugin diagnostics carry IR spans; the renderer wants file names.
fn to_cli(d: habibi_ir::diag::Diagnostic, map: &habibi_ir::SourceMap) -> Diagnostic {
    use habibi_ir::diag::Level as L;
    let level = match d.level {
        L::Wajib => Level::Wajib,
        L::Haram => Level::Haram,
        L::Makruh => Level::Makruh,
        L::Sunnah => Level::Sunnah,
    };
    let span = d.span.map(|s| habibi_ast::Span {
        line: s.line,
        col: s.col,
        file: map.name(s).to_string(),
    });
    Diagnostic {
        level,
        label: d.label,
        message: d.message,
        span,
    }
}

fn write_json(path: &Path, value: &impl serde::Serialize) {
    let json = serde_json::to_string_pretty(value)
        .unwrap_or_else(|e| fail(format!("cannot serialize {}: {e}", path.display())));
    std::fs::write(path, json)
        .unwrap_or_else(|e| fail(format!("cannot write {}: {e}", path.display())));
    eprintln!("📄 {}", path.display());
}

fn print_schema() {
    let schema = schemars_bundle();
    println!("{}", serde_json::to_string_pretty(&schema).unwrap());
}

/// One document with the schema of everything a plugin or backend author reads or writes.
fn schemars_bundle() -> serde_json::Value {
    use habibi_ir::plugin::{PluginRequest, PluginResponse};
    serde_json::json!({
        "hir_module": habibi_ir::schema::<habibi_ir::hir::HirModule>(),
        "plugin_request": habibi_ir::schema::<PluginRequest>(),
        "plugin_response": habibi_ir::schema::<PluginResponse>(),
    })
}

/// One source file after the front end. Imported files come before the files that import them.
struct Unit {
    path: PathBuf,
    hir: habibi_ir::hir::HirModule,
    /// The macros an importer gets: this file's own and those of everything it imports.
    macros: Vec<std::rc::Rc<habibi_ler::Macro>>,
}

/// Where `import "std/x.hb"` finds the standard library: `$HABIBI_STD`, `std/` beside the
/// binary, `../share/habibi/std`, or the source tree's `std/` (running from `target/release`).
fn std_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("HABIBI_STD") {
        return Some(PathBuf::from(d));
    }
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    [
        bin.join("std"),
        bin.join("../share/habibi/std"),
        bin.join("../../std"),
    ]
    .into_iter()
    .find(|d| d.join("str.hb").is_file())
}

struct Loader<'a> {
    args: &'a Args,
    units: Vec<Unit>,
    /// canonical path -> index in `units`, with the interface list of its transitive dependencies
    done: std::collections::HashMap<PathBuf, usize>,
    stack: Vec<PathBuf>,
    diags: Vec<Diagnostic>,
}

impl Loader<'_> {
    /// Load `path` and everything it imports. Returns its index in `units`.
    fn load(&mut self, path: &Path, root: bool) -> usize {
        let canon = std::fs::canonicalize(path)
            .unwrap_or_else(|e| fail(format!("cannot read {}: {e}", path.display())));
        if let Some(i) = self.done.get(&canon) {
            return *i;
        }
        if let Some(at) = self.stack.iter().position(|p| *p == canon) {
            let ring: Vec<String> = self.stack[at..]
                .iter()
                .chain([&canon])
                .map(|p| {
                    p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            fail(format!(
                "imports go in a circle: {}. Even tawaf only goes round the Kaaba",
                ring.join(" -> ")
            ));
        }
        self.stack.push(canon.clone());
        let source = std::fs::read_to_string(path)
            .unwrap_or_else(|e| fail(format!("cannot read {}: {e}", path.display())));
        let name = path.display().to_string();
        // Imports are loaded first so their macros are known when this file is expanded.
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut env = habibi_ler::MacroEnv::new();
        for wanted in habibi_ler::scan_imports(&source, &name) {
            let mut file = dir.join(&wanted);
            if !file.is_file() {
                if let Some(rest) = wanted.strip_prefix("std/") {
                    if let Some(found) = std_dir().map(|d| d.join(rest)).filter(|f| f.is_file()) {
                        file = found;
                    }
                }
            }
            if file.is_file() {
                let i = self.load(&file, false);
                for m in &self.units[i].macros {
                    env.add(m.clone());
                }
            }
        }
        let (parsed, own_macros) =
            habibi_ler::parse_with(&source, &name, &mut env).unwrap_or_else(|d| abort(&[d]));

        // Imports first: their interfaces are what this file is checked against.
        let mut deps: Vec<usize> = Vec::new();
        let mut inherited: Vec<std::rc::Rc<habibi_ler::Macro>> = Vec::new();
        let mut aliases: Vec<Option<String>> = Vec::new();
        for d in parsed.kid(2).kids().iter().filter(|d| d.tag() == "import") {
            let wanted = d.kid(0).text().to_string();
            let mut file = dir.join(&wanted);
            if !file.is_file() {
                if let Some(rest) = wanted.strip_prefix("std/") {
                    if let Some(found) = std_dir().map(|d| d.join(rest)).filter(|f| f.is_file()) {
                        file = found;
                    }
                }
            }
            if !file.is_file() {
                let sp = d.span.clone();
                abort(&[Diagnostic {
                    level: Level::Wajib,
                    label: None,
                    message: format!(
                        "Cannot find '{wanted}' to import. Looked for {}",
                        file.display()
                    ),
                    span: sp,
                }]);
            }
            let i = self.load(&file, false);
            inherited.extend(self.units[i].macros.iter().cloned());
            deps.push(i);
            aliases.push(if d.kids().len() > 1 {
                Some(d.kid(1).text().to_string())
            } else {
                None
            });
        }
        let direct: Vec<(Option<String>, habibi_ir::hir::Interface)> = deps
            .iter()
            .zip(aliases)
            .map(|(i, a)| (a, self.units[*i].hir.interface()))
            .collect();
        let mut imports: Vec<habibi_ir::hir::Import> = Vec::new();
        for i in deps {
            for imp in self.closure(i) {
                if !imports.iter().any(|x| x.path == imp.path) {
                    imports.push(imp);
                }
            }
        }
        let mut stem = path
            .file_stem()
            .map_or("main".into(), |s| s.to_string_lossy().into_owned());
        // The standard library gets its own namespace so `std/math.hb` and your `math.hb` can coexist.
        if std_dir()
            .and_then(|d| std::fs::canonicalize(d).ok())
            .is_some_and(|d| canon.starts_with(d))
        {
            stem = format!("std_{stem}");
        }
        if let Some(clash) = self.units.iter().find(|u| u.hir.name == stem) {
            fail(format!(
                "two modules are both called '{stem}' ({} and {}). Rename one",
                clash.path.display(),
                path.display()
            ));
        }

        let interfaces: Vec<_> = imports.iter().map(|i| i.interface.clone()).collect();
        let stem_for_sem = stem.clone();
        let direct_refs: Vec<(Option<String>, &habibi_ir::hir::Interface)> =
            direct.iter().map(|(a, i)| (a.clone(), i)).collect();
        let checked =
            habibi_sem::check_module(&parsed, &stem_for_sem, &interfaces, &direct_refs, !root);
        if checked.diags.iter().any(|d| d.level.is_error()) {
            abort(&checked.diags);
        }
        if !root && !parsed.kid(3).is_empty() {
            abort(&[Diagnostic { level: Level::Wajib, label: None, message: "An imported file cannot have a Bismillah block. Put the program in the file you run".into(), span: parsed.kid(3).span.clone() }]);
        }
        self.diags.extend(checked.diags);
        let mut sources = habibi_ir::SourceMap::default();
        let mut hir =
            habibi_sem::to_hir::to_hir_with(&checked.tree, &stem, &mut sources, imports, !root);
        if sources.files.is_empty() {
            sources.add(&name);
        }
        let mut found = Vec::new();
        habibi_plugins::Pipeline::builtin(&habibi_plugins::Options {
            strict_fiqh: self.args.strict,
        })
        .run(&mut hir, &mut found);
        self.diags
            .extend(found.drain(..).map(|d| to_cli(d, &sources)));
        for spec in &self.args.plugins {
            let (m, extra) = habibi_plugins::run_external(spec, &hir, &sources, self.args.strict)
                .unwrap_or_else(|e| fail(e));
            hir = m;
            self.diags
                .extend(extra.into_iter().map(|d| to_cli(d, &sources)));
        }
        if self.args.emit_ir {
            write_json(&path.with_extension("hir.json"), &hir);
        }
        self.stack.pop();
        let mut macros = own_macros;
        macros.extend(inherited);
        self.units.push(Unit {
            path: path.to_path_buf(),
            hir,
            macros,
        });
        self.done.insert(canon, self.units.len() - 1);
        self.units.len() - 1
    }

    /// The module itself plus everything it imports, as importers see them.
    fn closure(&self, i: usize) -> Vec<habibi_ir::hir::Import> {
        let m = &self.units[i].hir;
        let mut out = m.imports.clone();
        out.push(habibi_ir::hir::Import {
            path: m.name.clone(),
            interface: m.interface(),
        });
        out
    }
}

struct Front {
    units: Vec<Unit>,
    diags: Vec<Diagnostic>,
}

fn frontend(a: &Args) -> Front {
    let mut l = Loader {
        args: a,
        units: vec![],
        done: Default::default(),
        stack: vec![],
        diags: vec![],
    };
    l.load(&a.file, true);
    if l.diags.iter().any(|d| d.level.is_error()) {
        abort(&l.diags);
    }
    Front {
        units: l.units,
        diags: l.diags,
    }
}

fn celebrate(diags: &[Diagnostic]) {
    report(diags);
    let warnings = diags.iter().filter(|d| d.level != Level::Sunnah).count();
    if warnings == 0 {
        eprintln!("✨ Mashallah! Build succeeded with 0 errors! (Protected from evil eye)");
    } else {
        eprintln!("🤲 Alhamdulillah, build succeeded with 0 errors and {warnings} warning(s).");
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("habibi-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| fail(format!("cannot create temp dir: {e}")));
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn platform(a: &Args) -> Platform {
    Platform::parse(a.os.as_deref(), a.cpu.as_deref()).unwrap_or_else(|e| fail(e))
}

/// How to execute a binary built for `target` on this machine: natively, or
/// through an emulator. `HABIBI_RUNNER` overrides the choice.
fn runner(target: Platform, program: &Path) -> Command {
    let wrapper = std::env::var("HABIBI_RUNNER").ok().filter(|s| !s.is_empty()).or_else(|| {
        let host = Platform::host()?;
        match (host.os, target.os, target.cpu) {
            _ if host == target => None,
            ("linux", "linux", "arm64") => Some("qemu-aarch64".into()),
            ("linux", "linux", "amd64") => Some("qemu-x86_64".into()),
            (_, "windows", _) => Some("wine".into()),
            _ => fail(format!("cannot run a {target} program on {host}. Use `habibi build`, or set HABIBI_RUNNER")),
        }
    });
    match wrapper {
        None => Command::new(program),
        Some(w) => {
            let mut c = Command::new(w);
            c.arg(program);
            // Keep Wine's own chatter out of the program's stderr.
            if target.os == "windows" && std::env::var_os("WINEDEBUG").is_none() {
                c.env("WINEDEBUG", "-all");
            }
            c
        }
    }
}

fn compile(a: &Args, output: &Path) {
    let front = frontend(a);
    let target = platform(a);
    if target.os == "macosx"
        && front
            .units
            .iter()
            .any(|u| u.hir.foreign.iter().any(|f| f.variadic))
    {
        fail("C variadic functions (`...`) are not supported on macosx/arm64: Apple passes the variadic arguments on the stack, which the code generator does not do yet");
    }
    if a.emit_lir {
        let threads = front
            .units
            .iter()
            .any(|u| habibi_ir::visit::uses_tasks(&u.hir));
        for u in &front.units {
            let lir = habibi_lower::lower(
                &u.hir,
                &habibi_lower::Options {
                    relax: a.relax,
                    threads,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| fail(e));
            write_json(&u.path.with_extension("lir.json"), &lir);
        }
    }
    let cache = a
        .file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join(".habibi-cache");
    let host = Platform::host() == Some(target);
    let modules: Vec<&habibi_ir::hir::HirModule> = front.units.iter().map(|u| &u.hir).collect();
    let stats = native::build(
        &modules, a.relax, target.os, target.cpu, host, &cache, output,
    )
    .unwrap_or_else(|e| fail(e));
    if modules.len() > 1 {
        eprintln!(
            "⚡ {} of {} modules reused from the cache, {} rebuilt",
            stats.hits,
            modules.len(),
            stats.misses
        );
    }
    celebrate(&front.diags);
}

fn main() {
    let a = parse_args();
    match a.command.as_str() {
        "check" => {
            let front = frontend(&a);
            celebrate(&front.diags);
        }
        "build" => {
            friday_guard(&a);
            let output = a.output.clone().unwrap_or_else(|| {
                let mut name = a.file.file_stem().unwrap_or_default().to_os_string();
                name.push(platform(&a).exe_suffix());
                name.into()
            });
            if std::path::absolute(&output).ok() == std::path::absolute(&a.file).ok() {
                fail("refusing to overwrite the source file, pick another -o");
            }
            compile(&a, &output);
            eprintln!("📦 {}", output.display());
        }
        "run" => {
            friday_guard(&a);
            let status = {
                let work = TempDir::new();
                let target = platform(&a);
                let output = work.0.join(format!("program{}", target.exe_suffix()));
                let mut command = runner(target, &output);
                compile(&a, &output);
                command
                    .status()
                    .unwrap_or_else(|e| fail(format!("cannot run the binary: {e}")))
            };
            exit(status.code().unwrap_or_else(|| {
                eprintln!("💥 The program was killed by a signal ({status})");
                134
            }))
        }
        other => fail(format!("unknown command '{other}'. Try --help")),
    }
}
