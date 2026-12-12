//! An external plugin written in Rust. It speaks the JSON protocol on
//! stdin/stdout and depends only on `habibi-ir`.
//!
//!     cargo build -p habibi-plugins --example stats_plugin
//!     habibi check prog.habibi --plugin target/debug/examples/stats_plugin
//!
//! It reports one Sunnah hint with the size of the program.
use habibi_ir::{
    diag::{Diagnostic, Level},
    hir::*,
    plugin::{PluginRequest, PluginResponse, PROTOCOL_VERSION},
    visit::*,
};

#[derive(Default)]
struct Count {
    stmts: usize,
    calls: usize,
}

impl Visitor for Count {
    fn stmt(&mut self, s: &Stmt) {
        self.stmts += 1;
        walk_stmt(self, s);
    }
    fn expr(&mut self, e: &Expr) {
        if matches!(e.kind, ExprKind::Call { .. }) {
            self.calls += 1;
        }
        walk_expr(self, e);
    }
}

fn main() {
    let req: PluginRequest =
        serde_json::from_reader(std::io::stdin()).expect("a PluginRequest on stdin");
    assert_eq!(req.protocol, PROTOCOL_VERSION, "protocol mismatch");
    let mut c = Count::default();
    walk_module(&mut c, &req.module);
    let hint = Diagnostic::new(
        Level::Sunnah,
        req.module.span,
        format!(
            "{} statements, {} calls, {} functions. Mashallah",
            c.stmts,
            c.calls,
            req.module.funcs.len()
        ),
    )
    .label("📊 STATS");
    let response = PluginResponse {
        module: None,
        diagnostics: vec![hint],
    };
    serde_json::to_writer(std::io::stdout(), &response).unwrap();
}
