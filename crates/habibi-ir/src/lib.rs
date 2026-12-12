//! Habibi++ intermediate representations, Rust-native.
//!
//! Two layers:
//! * [`hir`]: the typed tree produced by `habibi-sem` and rewritten by plugins.
//!   It keeps every source-level construct and real [`Span`]s.
//! * [`lir`]: flat procedures, basic blocks and typed temporaries, produced by
//!   `habibi-lower` and consumed by the code generator.
//!
//! Both derive serde, so `--emit-ir`, external plugins and the build cache can
//! read and write them as JSON.

pub mod builtins;
pub mod diag;
pub mod hir;
pub mod lir;
pub mod plugin;
pub mod visit;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A source location. `len` is in bytes; `line` and `col` start at 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Span {
    pub file_id: u32,
    pub line: u32,
    pub col: u32,
    pub len: u32,
}

/// File names, indexed by `Span::file_id`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceMap {
    pub files: Vec<String>,
}

impl SourceMap {
    pub fn add(&mut self, name: &str) -> u32 {
        self.files.push(name.to_string());
        (self.files.len() - 1) as u32
    }
    pub fn name(&self, span: Span) -> &str {
        self.files
            .get(span.file_id as usize)
            .map_or("<unknown>", |s| s.as_str())
    }
    pub fn show(&self, span: Span) -> String {
        format!("{}:{}:{}", self.name(span), span.line, span.col)
    }
}

/// The JSON Schema of any IR type, for documentation and plugin generators.
pub fn schema<T: JsonSchema>() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("schemas are JSON")
}

/// A stable content hash, used for incremental compilation.
pub fn content_hash<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).expect("IR is always serializable");
    blake3::hash(&bytes).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::hir::*;
    use super::*;

    fn sample() -> HirModule {
        let sp = Span {
            file_id: 0,
            line: 3,
            col: 5,
            len: 4,
        };
        HirModule {
            name: "demo".into(),
            niyyah: "test".into(),
            niyyah_span: None,
            span: Span::default(),
            comments: vec![],
            records: vec![],
            foreign: vec![ForeignFn {
                variadic: false,
                lib: "m".into(),
                name: "cos".into(),
                params: vec![Param {
                    name: "x".into(),
                    ty: Ty::Float,
                }],
                ret: Ty::Float,
                span: sp,
            }],
            funcs: vec![],
            main: vec![Stmt {
                span: sp,
                kind: StmtKind::Expr(Expr::new(
                    Ty::Float,
                    sp,
                    ExprKind::Call {
                        callee: Callee::Foreign("cos".into()),
                        args: vec![Expr::new(Ty::Float, sp, ExprKind::Float(0.0))],
                    },
                )),
            }],
            humility_ms: 0,
            imports: vec![],
            library: false,
        }
    }

    #[test]
    fn hir_round_trips_through_json() {
        let m = sample();
        let text = serde_json::to_string_pretty(&m).unwrap();
        let back: HirModule = serde_json::from_str(&text).unwrap();
        assert_eq!(m, back);
    }

    #[test]
    fn body_changes_do_not_change_the_interface_hash() {
        let a = sample();
        let mut b = sample();
        b.main.clear();
        assert_ne!(content_hash(&a), content_hash(&b));
        assert_eq!(content_hash(&a.interface()), content_hash(&b.interface()));
    }

    #[test]
    fn spans_resolve_to_file_names() {
        let mut map = SourceMap::default();
        let id = map.add("a.habibi");
        assert_eq!(
            map.show(Span {
                file_id: id,
                line: 2,
                col: 7,
                len: 1
            }),
            "a.habibi:2:7"
        );
    }
}
