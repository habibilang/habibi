use habibi_ir::{diag::Level, hir::*, SourceMap};
use habibi_plugins::{run_external, Options, Pipeline, Plugin};
use std::path::PathBuf;

fn hir(body: &str) -> HirModule {
    let src = format!("Niyyah: \"t\"\nBismillah\n{body}\nAlhamdulillah\n");
    let tree = habibi_ler::parse(&src, "t.habibi").unwrap();
    let checked = habibi_sem::check(&tree);
    assert!(
        checked.diags.iter().all(|d| !d.level.is_error()),
        "{:?}",
        checked.diags.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    habibi_sem::to_hir::to_hir(&checked.tree, "t", &mut SourceMap::default())
}

fn messages(m: &mut HirModule, strict: bool) -> Vec<(Level, String)> {
    let mut d = Vec::new();
    Pipeline::builtin(&Options {
        strict_fiqh: strict,
    })
    .run(m, &mut d);
    d.into_iter().map(|d| (d.level, d.message)).collect()
}

#[test]
fn builtin_pipeline_order() {
    assert_eq!(
        Pipeline::builtin(&Options::default()).names(),
        ["NiyyahValidator", "WastaPass", "HaramPolice", "NazarShield"]
    );
}

#[test]
fn missing_niyyah_is_wajib() {
    let mut m = hir("YallaSay(\"x\")");
    m.niyyah_span = None;
    let d = messages(&mut m, false);
    assert!(
        d.iter()
            .any(|(l, t)| *l == Level::Wajib && t.contains("Missing `Niyyah")),
        "{d:?}"
    );
}

#[test]
fn div_by_zero_is_haram_but_wasta_rewrites_it() {
    let mut m = hir("wallah Z = 2 - 2\nYallaSay(5 % Z)");
    assert!(messages(&mut m, false)
        .iter()
        .any(|(l, t)| *l == Level::Haram && t.contains("Dividing by zero")));
    let mut m = hir("wallah Z = 2 - 2\nYallaSay((5 % Z) withWasta)");
    let d = messages(&mut m, false);
    assert!(d.iter().all(|(l, _)| !l.is_error()), "{d:?}");
    assert!(format!("{m:?}").contains("vipmod"));
}

#[test]
fn nazar_shield_sets_humility() {
    let mut m = hir("// this is bug free\nYallaSay(\"x\")");
    messages(&mut m, false);
    assert_eq!(m.humility_ms, 500);
}

struct Counter;
impl Plugin for Counter {
    fn name(&self) -> &str {
        "Counter"
    }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<habibi_ir::diag::Diagnostic>) {
        m.humility_ms = 7;
        diags.push(habibi_ir::diag::Diagnostic::global(
            Level::Sunnah,
            "counted",
        ));
    }
}

#[test]
fn custom_rust_plugins_join_the_pipeline() {
    let mut m = hir("YallaSay(\"x\")");
    let mut d = Vec::new();
    Pipeline::new().with(Counter).run(&mut m, &mut d);
    assert_eq!((m.humility_ms, d.len(), d[0].span), (7, 1, None));
}

#[test]
fn external_rust_plugin_round_trip() {
    // cargo builds examples before integration tests; they sit next to deps/.
    let exe = std::env::current_exe().unwrap();
    let mut path: PathBuf = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join("stats_plugin");
    if cfg!(windows) {
        path.set_extension("exe");
    }
    if !path.exists() {
        eprintln!("skipping: {} is not built", path.display());
        return;
    }
    let m = hir("YallaSay(\"x\")");
    let (out, diags) =
        run_external(path.to_str().unwrap(), &m, &SourceMap::default(), false).unwrap();
    assert_eq!(out, m, "no module in the response means unchanged");
    assert!(diags[0].message.contains("1 calls"), "{diags:?}");
    assert_eq!(diags[0].label.as_deref(), Some("📊 STATS"));
}

#[test]
fn external_garbage_is_reported() {
    let m = hir("YallaSay(\"x\")");
    let err = run_external("echo", &m, &SourceMap::default(), false).unwrap_err();
    assert!(err.contains("invalid JSON"), "{err}");
}
