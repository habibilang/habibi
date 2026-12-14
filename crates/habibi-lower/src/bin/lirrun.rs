//! `lirrun [--habibi-relax] file.habibi`: front end -> HIR -> LIR -> interpreter.
use std::process::exit;

fn main() {
    let mut relax = false;
    let mut dump = false;
    let mut file = None;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--habibi-relax" => relax = true,
            "--dump" => dump = true,
            _ => file = Some(a),
        }
    }
    let Some(file) = file else {
        eprintln!("usage: lirrun [--habibi-relax] [--dump] file.habibi");
        exit(2)
    };
    let source = std::fs::read_to_string(&file).unwrap_or_else(|e| {
        eprintln!("cannot read {file}: {e}");
        exit(2)
    });
    let parsed = habibi_ler::parse(&source, &file).unwrap_or_else(|d| {
        eprintln!("{}", d.render(false));
        exit(1)
    });
    let checked = habibi_sem::check(&parsed);
    for d in &checked.diags {
        eprintln!("{}", d.render(false));
    }
    if checked.diags.iter().any(|d| d.level.is_error()) {
        exit(1)
    }
    let mut map = habibi_ir::SourceMap::default();
    let stem = std::path::Path::new(&file)
        .file_stem()
        .map_or("main".into(), |s| s.to_string_lossy().into_owned());
    let mut hir = habibi_sem::to_hir::to_hir(&checked.tree, &stem, &mut map);
    let mut diags = Vec::new();
    habibi_plugins::Pipeline::builtin(&habibi_plugins::Options::default())
        .run(&mut hir, &mut diags);
    for d in &diags {
        eprintln!(
            "{}: {:?} {}: {}",
            map.show(d.span.unwrap_or_default()),
            d.level,
            d.label.as_deref().unwrap_or(""),
            d.message
        );
    }
    if diags.iter().any(|d| d.level.is_error()) {
        exit(1)
    }
    let lir = habibi_lower::lower(
        &hir,
        &habibi_lower::Options {
            relax,
            threads: true,
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| {
        eprintln!("{e}");
        exit(3)
    });
    if dump {
        println!("{lir:#?}");
        return;
    }
    exit(habibi_lower::interp::run(lir));
}
