//! habibi-ler: lexer and parser. `.habibi` source to a syntax tree.
mod lexer;
pub mod macros;

use habibi_ast::{
    diag::{Diagnostic, Level},
    Atom, Node, Span,
};
use lexer::{Tok, Token};

use lexer::RESERVED;

const MAX_DEPTH: usize = 200;

type R<T> = Result<T, Diagnostic>;

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    depth: usize,
}

fn t(tag: &str, span: &Span, kids: Vec<Node>) -> Node {
    Node::tree(tag, kids).at(Some(span.clone()))
}

impl Parser<'_> {
    fn peek(&self) -> &Token {
        &self.toks[self.pos]
    }
    fn span(&self) -> Span {
        self.peek().span.clone()
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn err<T>(&self, m: impl std::fmt::Display) -> R<T> {
        let found = match &self.peek().tok {
            Tok::Eof => "end of file".to_string(),
            _ => format!("'{}'", &self.src[self.peek().start..self.peek().end]),
        };
        Err(Diagnostic::new(
            Level::Wajib,
            Some(self.span()),
            format!("Syntax error: {m}, found {found}"),
        ))
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(&self.peek().tok, Tok::Ident(s) if s == w)
    }
    fn is_punct(&self, p: &str) -> bool {
        matches!(&self.peek().tok, Tok::Punct(s) if *s == p)
    }
    fn eat_word(&mut self, w: &str) -> bool {
        let y = self.is_word(w);
        if y {
            self.bump();
        }
        y
    }
    fn eat(&mut self, p: &str) -> bool {
        let y = self.is_punct(p);
        if y {
            self.bump();
        }
        y
    }
    fn expect(&mut self, p: &str) -> R<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.err(format!("expected '{p}'"))
        }
    }
    fn name(&mut self) -> R<(String, Span)> {
        match &self.peek().tok {
            Tok::Ident(s) if !RESERVED.contains(&s.as_str()) => {
                let s = s.clone();
                Ok((s, self.bump().span))
            }
            _ => self.err("expected a name"),
        }
    }
    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.err("code is nested deeper than any human can follow");
        }
        Ok(())
    }

    fn ty(&mut self) -> R<Node> {
        self.enter()?;
        let sp = self.span();
        let r = if self.eat("?") {
            let inner = self.ty()?;
            t("nullable", &sp, vec![inner])
        } else if self.eat("[") {
            let inner = self.ty()?;
            self.expect("]")?;
            t("list", &sp, vec![inner])
        } else if self.eat("{") {
            let key = self.ty()?;
            self.expect(":")?;
            let val = self.ty()?;
            self.expect("}")?;
            t("map", &sp, vec![key, val])
        } else {
            let (n, sp) = self.name()?;
            Node::ident(&n).at(Some(sp))
        };
        self.depth -= 1;
        Ok(r)
    }

    fn block(&mut self) -> R<Node> {
        let sp = self.span();
        self.expect("{")?;
        self.enter()?;
        let mut out = Vec::new();
        loop {
            while self.eat(";") {}
            if self.eat("}") {
                break;
            }
            if self.peek().tok == Tok::Eof {
                return self.err("expected '}'");
            }
            out.push(self.stmt()?);
            self.end_of_stmt()?;
        }
        self.depth -= 1;
        Ok(t("stmts", &sp, out))
    }

    fn end_of_stmt(&mut self) -> R<()> {
        if self.peek().nl || self.is_punct(";") || self.is_punct("}") {
            Ok(())
        } else {
            self.err("expected a new line or ';' after statement")
        }
    }

    fn var_decl(&mut self, tag: &str) -> R<Node> {
        let sp = self.bump().span;
        let (n, nsp) = self.name()?;
        let ty = if self.eat(":") {
            self.ty()?
        } else {
            Node::empty()
        };
        let init = if self.eat("=") {
            self.expr_stmt_value()?
        } else {
            Node::empty()
        };
        if init.is_empty() && (ty.is_empty() || tag == "const") {
            return self.err(format!("'{n}' needs a value"));
        }
        Ok(t(tag, &sp, vec![Node::def(&n).at(Some(nsp)), ty, init]))
    }

    /// An expression optionally followed by `withWasta`, which covers all of it.
    fn expr_stmt_value(&mut self) -> R<Node> {
        let e = self.expr()?;
        if self.is_word("withWasta") {
            let sp = self.bump().span;
            return Ok(t("wasta", &sp, vec![e]));
        }
        Ok(e)
    }

    fn stmt(&mut self) -> R<Node> {
        let sp = self.span();
        let word = match &self.peek().tok {
            Tok::Ident(s) => s.clone(),
            _ => String::new(),
        };
        let next_is_name = matches!(
            self.toks.get(self.pos + 1),
            Some(Token {
                tok: Tok::Ident(_),
                ..
            })
        );
        Ok(match word.as_str() {
            "habibi" => self.var_decl("var")?,
            "wallah" if next_is_name => self.var_decl("const")?,
            "CheckHabibi" => {
                self.bump();
                let mut arms = Vec::new();
                let c = self.expr()?;
                let b = self.block()?;
                arms.push(t("elif", &sp, vec![c, b]));
                loop {
                    let asp = self.span();
                    if self.eat_word("WaitHabibi") {
                        let c = self.expr()?;
                        let b = self.block()?;
                        arms.push(t("elif", &asp, vec![c, b]));
                    } else if self.eat_word("KhalasThen") {
                        let b = self.block()?;
                        arms.push(t("else", &asp, vec![b]));
                        break;
                    } else {
                        break;
                    }
                }
                t("if", &sp, arms)
            }
            "SabrWhile" => {
                self.bump();
                let c = self.expr()?;
                let b = self.block()?;
                t("while", &sp, vec![c, b])
            }
            "YallaFor" => {
                self.bump();
                let paren = self.eat("(");
                let (n, nsp) = self.name()?;
                if !self.eat_word("in") {
                    return self.err("expected 'in'");
                }
                let a = self.expr()?;
                let range = if self.eat("..") {
                    Some(self.expr()?)
                } else {
                    None
                };
                if paren {
                    self.expect(")")?;
                }
                let body = self.block()?;
                let def = Node::def(&n).at(Some(nsp));
                match range {
                    Some(b) => t("forrange", &sp, vec![def, a, b, body]),
                    None => t("forin", &sp, vec![def, a, body]),
                }
            }
            "YallaRepeat" => {
                // `YallaRepeat n { }` is a counting loop whose counter you never see.
                self.bump();
                let times = self.expr()?;
                let body = self.block()?;
                let hidden = Node::def(&format!("_lap{}", self.pos)).at(Some(sp.clone()));
                t(
                    "forrange",
                    &sp,
                    vec![hidden, Node::int(0).at(Some(sp.clone())), times, body],
                )
            }
            "Bukra" => {
                self.bump();
                let what = match self.peek().tok.clone() {
                    Tok::Str(s) if !self.peek().nl => {
                        self.bump();
                        s
                    }
                    _ => return self.err("Bukra needs a string saying what you are postponing"),
                };
                t("bukra", &sp, vec![Node::str(&what)])
            }
            "Khalas" => {
                self.bump();
                t("break", &sp, vec![])
            }
            "YallaNext" => {
                self.bump();
                t("continue", &sp, vec![])
            }
            "ReturnHabibi" => {
                self.bump();
                let v = if self.peek().nl || self.is_punct("}") || self.is_punct(";") {
                    Node::empty()
                } else {
                    self.expr_stmt_value()?
                };
                t("return", &sp, vec![v])
            }
            "YaAllah" => {
                self.bump();
                self.expect("(")?;
                let v = self.expr()?;
                self.expect(")")?;
                t("raise", &sp, vec![v])
            }
            "Inshallah" => {
                self.bump();
                let body = self.block()?;
                let hsp = self.span();
                let handler = if self.eat_word("Astaghfirullah") {
                    let name = if self.eat("(") {
                        let (n, nsp) = self.name()?;
                        self.expect(")")?;
                        Node::def(&n).at(Some(nsp))
                    } else {
                        Node::empty()
                    };
                    let b = self.block()?;
                    t("catch", &hsp, vec![name, b])
                } else if self.eat_word("NoProblemHabibi") {
                    t("swallow", &hsp, vec![])
                } else {
                    Node::empty()
                };
                // `Alhamdulillah {` is a finally block; a bare `Alhamdulillah` ends the program.
                let braces = matches!(
                    self.toks.get(self.pos + 1),
                    Some(Token {
                        tok: Tok::Punct("{"),
                        ..
                    })
                );
                let fin = if self.is_word("Alhamdulillah") && braces {
                    self.bump();
                    self.block()?
                } else {
                    Node::empty()
                };
                if handler.is_empty() && fin.is_empty() {
                    return self.err(
                        "Inshallah needs Astaghfirullah, NoProblemHabibi or Alhamdulillah { }",
                    );
                }
                t("try", &sp, vec![body, handler, fin])
            }
            "HabibiFn" | "Sabr" | "AjnabiFn" => {
                return self.err("functions and types belong at the top level")
            }
            _ => {
                let e = self.expr()?;
                let op = ["=", "+=", "-="].into_iter().find(|p| self.is_punct(p));
                match op {
                    Some(op) => {
                        self.bump();
                        let v = self.expr_stmt_value()?;
                        let op = match op {
                            "=" => "set",
                            "+=" => "add",
                            _ => "sub",
                        };
                        t("asgn", &sp, vec![Node::ident(op), e, v])
                    }
                    None => {
                        if self.is_word("withWasta") {
                            let w = self.bump().span;
                            t("discard", &sp, vec![t("wasta", &w, vec![e])])
                        } else {
                            t("discard", &sp, vec![e])
                        }
                    }
                }
            }
        })
    }

    fn expr(&mut self) -> R<Node> {
        self.binary(0)
    }

    fn binary(&mut self, min: u8) -> R<Node> {
        self.enter()?;
        let mut lhs = self.unary()?;
        let mut chain = 0;
        loop {
            let Tok::Punct(p) = self.peek().tok else {
                break;
            };
            // An operator at the start of a line does not continue the previous one.
            if self.peek().nl {
                break;
            }
            let (prec, tag) = match p {
                "||" => (1, "or"),
                "&&" => (2, "and"),
                "|" => (5, "bor"),
                "^" => (6, "bxor"),
                "&" => (7, "band"),
                "==" => (3, "eq"),
                "!=" => (3, "neq"),
                "<" => (4, "lt"),
                "<=" => (4, "le"),
                ">" => (4, "gt"),
                ">=" => (4, "ge"),
                "<<" => (8, "shl"),
                ">>" => (8, "shr"),
                "+" => (9, "add"),
                "-" => (9, "sub"),
                "*" => (10, "mul"),
                "/" => (10, "div"),
                "%" => (10, "mod"),
                _ => break,
            };
            if prec <= min {
                break;
            }
            chain += 1;
            if chain > MAX_DEPTH {
                return self.err("expression is too long, split it up habibi");
            }
            let sp = self.bump().span;
            let rhs = self.binary(prec)?;
            lhs = t(tag, &sp, vec![lhs, rhs]);
        }
        self.depth -= 1;
        Ok(lhs)
    }

    fn unary(&mut self) -> R<Node> {
        let sp = self.span();
        let tag = if self.is_punct("-") {
            "neg"
        } else if self.is_punct("!") {
            "not"
        } else if self.is_punct("~") {
            "bnot"
        } else if self.is_word("Tawakkul") {
            "await"
        } else if self.is_word("wallah") {
            // prefix form: `wallah! expr`
            self.bump();
            self.expect("!")?;
            self.enter()?;
            let start = self.peek().start;
            let e = self.unary()?;
            self.depth -= 1;
            let text = self.src[start..self.toks[self.pos - 1].end]
                .trim()
                .to_string();
            return Ok(t("wallah", &sp, vec![e, Node::str(&text)]));
        } else {
            return self.postfix();
        };
        self.bump();
        self.enter()?;
        let e = self.unary()?;
        self.depth -= 1;
        Ok(t(tag, &sp, vec![e]))
    }

    fn args(&mut self, close: &str) -> R<Vec<Node>> {
        let mut out = Vec::new();
        while !self.eat(close) {
            let named = matches!(&self.peek().tok, Tok::Ident(_))
                && matches!(
                    self.toks.get(self.pos + 1),
                    Some(Token {
                        tok: Tok::Punct(":"),
                        ..
                    })
                );
            if named {
                let (n, sp) = self.name()?;
                self.bump();
                let v = self.expr()?;
                out.push(t("kv", &sp, vec![Node::ident(&n), v]));
            } else {
                out.push(self.expr_stmt_value()?);
            }
            if !self.eat(",") {
                self.expect(close)?;
                break;
            }
        }
        Ok(out)
    }

    fn postfix(&mut self) -> R<Node> {
        let start = self.peek().start;
        let mut e = self.primary()?;
        let mut chain = 0;
        loop {
            chain += 1;
            if chain > MAX_DEPTH {
                return self.err("that chain is longer than a wedding guest list");
            }
            let sp = self.span();
            let same_line = !self.peek().nl;
            if self.eat(".") {
                let (n, _) = self.name()?;
                e = t("dot", &sp, vec![e, Node::ident(&n)]);
            } else if same_line && self.eat("[") {
                let i = self.expr()?;
                self.expect("]")?;
                e = t("at", &sp, vec![e, i]);
            } else if same_line && self.is_word("wallah") {
                let text = self.src[start..self.toks[self.pos - 1].end]
                    .trim()
                    .to_string();
                self.bump();
                e = t("wallah", &sp, vec![e, Node::str(&text)]);
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> R<Node> {
        let sp = self.span();
        let tok = self.peek().tok.clone();
        let node = match tok {
            Tok::Int(i) => Node::int(i),
            Tok::Float(f) => Node::atom(Atom::Float(f)),
            Tok::Str(s) => Node::str(&s),
            Tok::Punct("(") => {
                self.bump();
                let e = self.expr_stmt_value()?;
                self.expect(")")?;
                return Ok(e);
            }
            Tok::Punct("[") => {
                self.bump();
                let items = self.args("]")?;
                return Ok(t("arr", &sp, items));
            }
            // `{key: value, ...}`; the pairs are stored flat, key then value.
            Tok::Punct("{") => {
                self.bump();
                self.enter()?;
                let mut kids = Vec::new();
                while !self.eat("}") {
                    kids.push(self.expr()?);
                    self.expect(":")?;
                    kids.push(self.expr()?);
                    if !self.eat(",") {
                        self.expect("}")?;
                        break;
                    }
                }
                self.depth -= 1;
                return Ok(t("maplit", &sp, kids));
            }
            Tok::Ident(w) => match w.as_str() {
                "Halal" => Node::leaf("true"),
                "Haram" => Node::leaf("false"),
                "NothingHabibi" => Node::leaf("nothing"),
                "WallahuAlam" => Node::leaf("wallahualam"),
                "YallaYalla" => {
                    self.bump();
                    self.expect("(")?;
                    self.expect("[")?;
                    let items = self.args("]")?;
                    self.expect(")")?;
                    return Ok(t("parallel", &sp, items));
                }
                _ if RESERVED.contains(&w.as_str()) => return self.err("expected an expression"),
                _ => {
                    self.bump();
                    // `ns.name(...)`: a call into an `import "x.hb" as ns`.
                    let qualified = !self.peek().nl
                        && self.is_punct(".")
                        && matches!(
                            self.toks.get(self.pos + 1),
                            Some(Token {
                                tok: Tok::Ident(_),
                                ..
                            })
                        )
                        && matches!(
                            self.toks.get(self.pos + 2),
                            Some(Token {
                                tok: Tok::Punct("("),
                                nl: false,
                                ..
                            })
                        );
                    if qualified {
                        self.bump();
                        let (member, _) = self.name()?;
                        self.bump();
                        let mut kids =
                            vec![Node::ident(&format!("{w}.{member}")).at(Some(sp.clone()))];
                        kids.extend(self.args(")")?);
                        return Ok(t("call", &sp, kids));
                    }
                    if !self.peek().nl && self.eat("(") {
                        let mut kids = vec![Node::ident(&w).at(Some(sp.clone()))];
                        kids.extend(self.args(")")?);
                        return Ok(t("call", &sp, kids));
                    }
                    return Ok(Node::ident(&w).at(Some(sp)));
                }
            },
            _ => return self.err("expected an expression"),
        };
        self.bump();
        Ok(node.at(Some(sp)))
    }

    fn function(&mut self) -> R<Node> {
        let sp = self.span();
        let is_async = self.eat_word("Sabr");
        if !self.eat_word("HabibiFn") {
            return self.err("expected HabibiFn");
        }
        let (n, nsp) = self.name()?;
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.eat(")") {
            let (p, psp) = self.name()?;
            self.expect(":")?;
            let ty = self.ty()?;
            params.push(t("param", &psp, vec![Node::def(&p), ty]));
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        let ret = if self.eat("->") {
            self.ty()?
        } else {
            Node::empty()
        };
        let body = self.block()?;
        let end = self.toks[self.pos - 1].span.line;
        Ok(t(
            "fn",
            &sp,
            vec![
                Node::def(&n).at(Some(nsp)),
                if is_async {
                    Node::ident("async")
                } else {
                    Node::empty()
                },
                t("params", &sp, params),
                ret,
                body,
                Node::int(end as i64),
            ],
        ))
    }

    /// `AjnabiFn("m") cos(x: float) -> float`  =>  `(foreign (str lib) def (params ...) ret)`
    fn foreign(&mut self) -> R<Node> {
        let sp = self.span();
        self.bump();
        self.expect("(")?;
        let lib =
            match self.peek().tok.clone() {
                Tok::Str(s) => {
                    self.bump();
                    s
                }
                _ => return self.err(
                    "AjnabiFn(\"library\"): put the library name in quotes, like AjnabiFn(\"m\")",
                ),
            };
        self.expect(")")?;
        let (n, nsp) = self.name()?;
        self.expect("(")?;
        let mut params = Vec::new();
        let mut variadic = Node::empty();
        while !self.eat(")") {
            if self.is_punct("..") {
                // `...` after the fixed parameters: a C variadic such as printf.
                let vsp = self.bump().span;
                self.expect(".")?;
                variadic = t("variadic", &vsp, vec![]);
                self.expect(")")?;
                break;
            }
            let (p, psp) = self.name()?;
            self.expect(":")?;
            let ty = self.ty()?;
            params.push(t("param", &psp, vec![Node::def(&p), ty]));
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        let ret = if self.eat("->") {
            self.ty()?
        } else {
            Node::empty()
        };
        Ok(t(
            "foreign",
            &sp,
            vec![
                Node::str(&lib),
                Node::def(&n).at(Some(nsp)),
                t("params", &sp, params),
                ret,
                variadic,
            ],
        ))
    }

    fn record(&mut self) -> R<Node> {
        let sp = self.bump().span;
        let (n, nsp) = self.name()?;
        self.expect("{")?;
        let mut kids = vec![Node::def(&n).at(Some(nsp))];
        while !self.eat("}") {
            let (f, fsp) = self.name()?;
            self.expect(":")?;
            let ty = self.ty()?;
            kids.push(t("fld", &fsp, vec![Node::ident(&f), ty]));
            let _ = self.eat(",") || self.eat(";");
        }
        Ok(t("record", &sp, kids))
    }

    /// `import "other.hb"`
    fn import(&mut self) -> R<Node> {
        let sp = self.bump().span;
        match self.bump().tok {
            Tok::Str(s) => {
                // `import "x.hb" as ns` keeps x's functions behind `ns.`
                if !self.peek().nl && self.is_word("as") {
                    self.bump();
                    let (alias, _) = self.name()?;
                    return Ok(t("import", &sp, vec![Node::str(&s), Node::ident(&alias)]));
                }
                Ok(t("import", &sp, vec![Node::str(&s)]))
            }
            _ => self.err("import needs a file name in quotes, like import \"util.hb\""),
        }
    }

    fn module(&mut self) -> R<(Node, Node, Node)> {
        let mut niyyah = Node::empty();
        if self.is_word("Niyyah") {
            let sp = self.bump().span;
            self.expect(":")?;
            match self.bump().tok {
                Tok::Str(s) => niyyah = t("niyyah", &sp, vec![Node::str(&s)]),
                _ => return self.err("Niyyah needs a string"),
            }
        }
        let mut decls = Vec::new();
        let mut main = Node::empty();
        loop {
            while self.eat(";") {}
            if self.peek().tok == Tok::Eof {
                break;
            }
            if self.is_word("import") {
                decls.push(self.import()?);
            } else if self.is_word("HabibiFn") || self.is_word("Sabr") {
                decls.push(self.function()?);
            } else if self.is_word("AjnabiFn") {
                decls.push(self.foreign()?);
            } else if self.is_word("HabibiType") {
                decls.push(self.record()?);
            } else if self.is_word("Bismillah") && main.is_empty() {
                let sp = self.bump().span;
                let mut body = Vec::new();
                loop {
                    while self.eat(";") {}
                    if self.eat_word("Alhamdulillah") {
                        break;
                    }
                    if self.peek().tok == Tok::Eof {
                        return self.err("every Bismillah needs a closing Alhamdulillah");
                    }
                    if self.is_word("HabibiFn") || self.is_word("Sabr") {
                        decls.push(self.function()?);
                    } else if self.is_word("AjnabiFn") {
                        decls.push(self.foreign()?);
                    } else if self.is_word("HabibiType") {
                        decls.push(self.record()?);
                    } else {
                        body.push(self.stmt()?);
                        self.end_of_stmt()?;
                    }
                }
                main = t("bismillah", &sp, vec![t("stmts", &sp, body)]);
                if self.peek().tok != Tok::Eof {
                    return self.err("nothing may follow the final Alhamdulillah");
                }
            } else if main.is_empty() {
                return self.err("code must live between Bismillah and Alhamdulillah");
            } else {
                return self.err("unexpected code");
            }
        }
        Ok((niyyah, t("decls", &self.toks[0].span.clone(), decls), main))
    }
}

pub use macros::{Macro, MacroEnv};

/// Parse one source file into a syntax tree:
/// `(module niyyah (comments ...) (decls ...) (bismillah ...))`
pub fn parse(src: &str, file: &str) -> Result<Node, Diagnostic> {
    parse_with(src, file, &mut MacroEnv::new()).map(|(n, _)| n)
}

/// The files `import "..."` names, in order, without parsing the rest (the loader needs them
/// before it can expand macros that come from those files).
pub fn scan_imports(src: &str, file: &str) -> Vec<String> {
    let Ok(lexed) = lexer::lex(src.strip_prefix('\u{feff}').unwrap_or(src), file) else {
        return vec![];
    };
    let t = &lexed.tokens;
    (0..t.len().saturating_sub(1))
        .filter_map(|i| match (&t[i].tok, &t[i + 1].tok) {
            (Tok::Ident(w), Tok::Str(s)) if w == "import" && t[i].nl => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// Like [`parse`], with the macros of the imported files in `env`. Returns the tree and the
/// macros this file defines (an importer sees them).
pub fn parse_with(
    src: &str,
    file: &str,
    env: &mut MacroEnv,
) -> Result<(Node, Vec<std::rc::Rc<Macro>>), Diagnostic> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let lexed = lexer::lex(src, file)?;
    let comments_in = lexed.comments;
    let (tokens, changed, defs) = macros::expand(lexed.tokens, env)?;
    // Expanded code is written out and lexed again, keeping the call-site spans, so the parser
    // reads one ordinary text.
    let text;
    let (src, tokens) = if changed {
        text = macros::render(&tokens);
        let mut again = lexer::lex(&text, file)?.tokens;
        if again.len() != tokens.len() {
            return Err(Diagnostic::new(
                Level::Wajib,
                None,
                "internal error: macro output did not read back the same. Please report this",
            ));
        }
        for (new, old) in again.iter_mut().zip(&tokens) {
            new.span = old.span.clone();
        }
        (text.as_str(), again)
    } else {
        (src, tokens)
    };
    let mut p = Parser {
        src,
        toks: tokens,
        pos: 0,
        depth: 0,
    };
    let (niyyah, decls, main) = p.module()?;
    let top = Span {
        line: 1,
        col: 1,
        file: file.to_string(),
    };
    let comments = comments_in
        .into_iter()
        .map(|(sp, c)| t("comment", &sp, vec![Node::str(&c)]))
        .collect();
    Ok((
        t(
            "module",
            &top,
            vec![niyyah, t("comments", &top, comments), decls, main],
        ),
        defs,
    ))
}
