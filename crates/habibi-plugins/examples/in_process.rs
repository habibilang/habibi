//! A Rust plugin used as a library: no process, no JSON.
//!
//!     cargo run -p habibi-plugins --example in_process
//!
//! It bans the number 13 (unlucky) and adds a hint for every function that has
//! no parameters. Everything a plugin needs is in `habibi_ir`.
use habibi_ir::{
    diag::{Diagnostic, Level},
    hir::*,
    visit::*,
};
use habibi_plugins::{Options, Pipeline, Plugin};

struct Superstition;

struct Find13(Vec<habibi_ir::Span>);

impl Visitor for Find13 {
    fn expr(&mut self, e: &Expr) {
        if e.kind == ExprKind::Int(13) {
            self.0.push(e.span);
        }
        walk_expr(self, e);
    }
}

impl Plugin for Superstition {
    fn name(&self) -> &str {
        "Superstition"
    }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        let mut v = Find13(vec![]);
        walk_module(&mut v, m);
        for span in v.0 {
            diags.push(Diagnostic::new(
                Level::Makruh,
                span,
                "13? Bold. Knock on wood first",
            ));
        }
        for f in m.funcs.iter().filter(|f| f.params.is_empty()) {
            diags.push(Diagnostic::new(
                Level::Sunnah,
                f.span,
                format!(
                    "'{}' takes nothing. Selfless",
                    f.name.split('.').next().unwrap()
                ),
            ));
        }
    }
}

fn main() {
    let source = "Niyyah: \"demo\"\nHabibiFn quiet() {\n}\nBismillah\nYallaSay(13)\nquiet()\nAlhamdulillah\n";
    let tree = habibi_ler::parse(source, "demo.habibi").unwrap();
    let checked = habibi_sem::check(&tree);
    let mut map = habibi_ir::SourceMap::default();
    let mut hir = habibi_sem::to_hir::to_hir(&checked.tree, "demo", &mut map);

    let pipeline = Pipeline::builtin(&Options::default()).with(Superstition);
    println!("plugins: {:?}", pipeline.names());
    let mut diags = Vec::new();
    pipeline.run(&mut hir, &mut diags);
    for d in diags {
        println!(
            "{:?} line {}: {}",
            d.level,
            d.span.map_or(0, |s| s.line),
            d.message
        );
    }
}
