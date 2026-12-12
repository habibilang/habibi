//! The syntax tree shared by the front-end crates (`habibi-ler` parses into it,
//! `habibi-sem` checks and rewrites it, `to_hir` lowers it to the HIR).
//!
//! It is an in-memory tree of [`Node`]s: either an atom or a tagged list of
//! children. Plugins do not see this tree; they work on the typed HIR in
//! `habibi-ir`.

pub mod diag;

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub line: u32,
    pub col: u32,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Atom {
    Empty,
    Ident(String),
    Symbol(String),
    SymbolDef(String),
    Str(String),
    Int(i64),
    /// Unsigned integer, written `42u`.
    UInt(u64),
    /// Character literal, written `'a'`.
    Char(u8),
    Float(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Atom(Atom),
    Tree(String, Vec<Node>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub span: Option<Span>,
}

impl Node {
    pub fn atom(a: Atom) -> Node {
        Node {
            kind: Kind::Atom(a),
            span: None,
        }
    }
    pub fn tree(tag: &str, kids: Vec<Node>) -> Node {
        Node {
            kind: Kind::Tree(tag.to_string(), kids),
            span: None,
        }
    }
    pub fn leaf(tag: &str) -> Node {
        Node::tree(tag, vec![])
    }
    pub fn empty() -> Node {
        Node::atom(Atom::Empty)
    }
    pub fn ident(s: &str) -> Node {
        Node::atom(Atom::Ident(s.into()))
    }
    pub fn sym(s: &str) -> Node {
        Node::atom(Atom::Symbol(s.into()))
    }
    pub fn def(s: &str) -> Node {
        Node::atom(Atom::SymbolDef(s.into()))
    }
    pub fn str(s: &str) -> Node {
        Node::atom(Atom::Str(s.into()))
    }
    pub fn int(i: i64) -> Node {
        Node::atom(Atom::Int(i))
    }
    pub fn at(mut self, span: Option<Span>) -> Node {
        self.span = span;
        self
    }
    pub fn tag(&self) -> &str {
        match &self.kind {
            Kind::Tree(t, _) => t,
            _ => "",
        }
    }
    pub fn kids(&self) -> &[Node] {
        match &self.kind {
            Kind::Tree(_, k) => k,
            _ => &[],
        }
    }
    pub fn kids_mut(&mut self) -> Option<&mut Vec<Node>> {
        match &mut self.kind {
            Kind::Tree(_, k) => Some(k),
            _ => None,
        }
    }
    /// Child `i`; a missing child reads as empty so malformed input cannot panic.
    pub fn kid(&self, i: usize) -> &Node {
        static EMPTY: Node = Node {
            kind: Kind::Atom(Atom::Empty),
            span: None,
        };
        self.kids().get(i).unwrap_or(&EMPTY)
    }
    pub fn is_empty(&self) -> bool {
        matches!(self.kind, Kind::Atom(Atom::Empty))
    }
    /// The text of an identifier, symbol, symbol definition or string.
    pub fn text(&self) -> &str {
        match &self.kind {
            Kind::Atom(Atom::Ident(s) | Atom::Symbol(s) | Atom::SymbolDef(s) | Atom::Str(s)) => s,
            _ => "",
        }
    }
    pub fn int_value(&self) -> i64 {
        match &self.kind {
            Kind::Atom(Atom::Int(i)) => *i,
            _ => 0,
        }
    }
    pub fn line(&self) -> u32 {
        self.span.as_ref().map_or(0, |s| s.line)
    }
}
