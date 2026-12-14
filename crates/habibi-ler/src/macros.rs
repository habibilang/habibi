//! Macros: compile-time code generation that runs on tokens, before the parser.
//!
//! * **Template macros**: `macro name(a, b, rest...) { body }` and `name!(x, y)`. The body is a
//!   token template; `$a` pastes an argument, `$$t` is a fresh name (hygiene), `$cat(a, b)` builds
//!   one identifier, `$str(a)` the source text of `a` as a string, `$len(rest)` a count and
//!   `$for item, i in rest { ... }` repeats its block for each argument of a variadic parameter.
//! * **Derive**: `@derive(debug, eq, json)` before a `HabibiType` adds `Name_debug`, `Name_eq`
//!   and `Name_json` functions written from the field list.
//! * **select!**: waits on several channels at once (see `std/sync.hb`).
//!
//! Everything works on tokens, so a macro can never produce half a token and every diagnostic
//! points at the call, not at the macro body. The expanded tokens are written out as text and
//! lexed again (keeping the call-site spans), so the parser needs no special case.
use crate::lexer::{canonical, Tok, Token};
use habibi_ast::{
    diag::{Diagnostic, Level},
    Span,
};
use std::collections::HashMap;
use std::rc::Rc;

/// How deep one macro may call another, and how many tokens one file may grow to.
const MAX_DEPTH: usize = 48;
const MAX_TOKENS: usize = 4_000_000;

#[derive(Debug)]
pub struct Macro {
    pub name: String,
    params: Vec<String>,
    variadic: bool,
    body: Vec<Token>,
}

/// The macros visible while one file is expanded.
#[derive(Clone, Default)]
pub struct MacroEnv {
    macros: HashMap<String, Rc<Macro>>,
    counter: u32,
}

impl MacroEnv {
    /// An environment holding the prelude (`swap!`, `check!`, `dbg!`, ...).
    pub fn new() -> MacroEnv {
        let mut env = MacroEnv::default();
        let lexed = crate::lexer::lex(PRELUDE, "<prelude>").expect("the prelude lexes");
        let (_, defs) = take_definitions(lexed.tokens).expect("the prelude parses");
        for m in defs {
            env.macros.insert(m.name.clone(), m);
        }
        env
    }
    /// Make `m` callable (a macro from an imported file).
    pub fn add(&mut self, m: Rc<Macro>) {
        self.macros.insert(m.name.clone(), m);
    }
}

const PRELUDE: &str = r#"
macro stringify(x) { $str(x) }
macro swap(a, b) {
    habibi $$t = $a
    $a = $b
    $b = $$t
}
macro check(cond) { TrustButVerify($cond, "check failed: " + $str(cond)) }
macro dbg(e) { Say($str(e), " = ", $e) }
macro assert_eq(a, b) {
    TrustButVerify(($a) == ($b), "assert_eq failed: " + $str(a) + " is not " + $str(b))
}
"#;

fn diag(span: &Span, msg: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Level::Wajib, Some(span.clone()), msg.into())
}

fn is_p(t: &Token, p: &str) -> bool {
    matches!(&t.tok, Tok::Punct(q) if *q == p)
}
fn is_word(t: &Token, w: &str) -> bool {
    matches!(&t.tok, Tok::Ident(s) if s == w)
}
fn open_of(t: &Token) -> Option<&'static str> {
    match &t.tok {
        Tok::Punct("(") => Some(")"),
        Tok::Punct("[") => Some("]"),
        Tok::Punct("{") => Some("}"),
        _ => None,
    }
}
fn is_open(t: &Token) -> bool {
    open_of(t).is_some()
}
fn is_close(t: &Token) -> bool {
    matches!(&t.tok, Tok::Punct(")" | "]" | "}"))
}

/// Index of the token that closes the bracket opened at `at`.
fn matching(toks: &[Token], at: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, t) in toks.iter().enumerate().skip(at) {
        if is_open(t) {
            depth += 1;
        } else if is_close(t) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Split at top-level commas.
fn split_commas(toks: &[Token]) -> Vec<Vec<Token>> {
    let mut out: Vec<Vec<Token>> = Vec::new();
    let mut cur: Vec<Token> = Vec::new();
    let mut depth = 0i32;
    for t in toks {
        if is_open(t) {
            depth += 1;
        } else if is_close(t) {
            depth -= 1;
        }
        if depth == 0 && is_p(t, ",") {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(t.clone());
        }
    }
    if !cur.is_empty() || !out.is_empty() {
        out.push(cur);
    }
    out
}

fn eof_like(toks: &[Token]) -> bool {
    matches!(toks.last().map(|t| &t.tok), Some(Tok::Eof))
}

/// Pull `macro name(params) { body }` definitions out of a token stream.
fn take_definitions(toks: Vec<Token>) -> Result<(Vec<Token>, Vec<Rc<Macro>>), Diagnostic> {
    let mut out = Vec::with_capacity(toks.len());
    let mut defs = Vec::new();
    let mut i = 0;
    let mut depth = 0i32;
    while i < toks.len() {
        let t = &toks[i];
        if is_open(t) {
            depth += 1;
        } else if is_close(t) {
            depth -= 1;
        }
        let starts = depth == 0 && is_word(t, "macro") && t.nl;
        if starts && matches!(toks.get(i + 1).map(|t| &t.tok), Some(Tok::Ident(_))) {
            let Tok::Ident(name) = toks[i + 1].tok.clone() else {
                unreachable!()
            };
            if !toks.get(i + 2).is_some_and(|t| is_p(t, "(")) {
                return Err(diag(
                    &t.span,
                    "A macro looks like: macro name(a, b) { ... }",
                ));
            }
            let close = matching(&toks, i + 2)
                .ok_or_else(|| diag(&t.span, "The parameter list of this macro never closes"))?;
            let mut params = Vec::new();
            let mut variadic = false;
            for p in split_commas(&toks[i + 3..close]) {
                match p.as_slice() {
                    [a] if matches!(a.tok, Tok::Ident(_)) => {
                        let Tok::Ident(n) = &a.tok else {
                            unreachable!()
                        };
                        params.push(n.clone());
                    }
                    // `rest...` is the identifier followed by `..` and `.`
                    [a, b, c]
                        if matches!(a.tok, Tok::Ident(_)) && is_p(b, "..") && is_p(c, ".") =>
                    {
                        let Tok::Ident(n) = &a.tok else {
                            unreachable!()
                        };
                        params.push(n.clone());
                        variadic = true;
                    }
                    _ => {
                        return Err(diag(
                            &t.span,
                            "Macro parameters are names; the last one may end in `...`",
                        ))
                    }
                }
            }
            if variadic && params.last().is_none() {
                return Err(diag(&t.span, "Nothing is variadic here"));
            }
            if !toks.get(close + 1).is_some_and(|t| is_p(t, "{")) {
                return Err(diag(
                    &toks[close].span,
                    "Put the macro body in braces: { ... }",
                ));
            }
            let end = matching(&toks, close + 1)
                .ok_or_else(|| diag(&t.span, "The body of this macro never closes"))?;
            let mut body: Vec<Token> = toks[close + 2..end].to_vec();
            if let Some(f) = body.first_mut() {
                f.nl = true;
            }
            defs.push(Rc::new(Macro {
                name,
                params,
                variadic,
                body,
            }));
            i = end + 1;
            continue;
        }
        out.push(t.clone());
        i += 1;
    }
    Ok((out, defs))
}

/// Text of a token, for `$str` and `$cat`.
fn text_of(t: &Token) -> String {
    match &t.tok {
        Tok::Ident(s) => s.clone(),
        Tok::Int(i) => i.to_string(),
        Tok::Float(f) => float_text(*f),
        Tok::Str(s) => format!("\"{}\"", escape(s)),
        Tok::Punct(p) => (*p).to_string(),
        Tok::Eof => String::new(),
    }
}

fn float_text(f: f64) -> String {
    let s = format!("{f:?}");
    if s.contains('e') || s.contains('E') {
        format!("{f:.12}")
    } else {
        s
    }
}

fn escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

/// Readable source for a token run (`a + b`, `f(x, y)`).
fn pretty(toks: &[Token]) -> String {
    let mut s = String::new();
    for (i, t) in toks.iter().enumerate() {
        let x = text_of(t);
        if i > 0 {
            let prev = &toks[i - 1];
            let glue = is_p(t, ",")
                || is_p(t, ")")
                || is_p(t, "]")
                || is_p(t, ".")
                || is_p(t, ";")
                || is_p(prev, "(")
                || is_p(prev, "[")
                || is_p(prev, ".")
                || is_p(prev, "!")
                || is_p(prev, "~")
                || (is_p(t, "(") && matches!(prev.tok, Tok::Ident(_)))
                || (is_p(t, "[") && matches!(prev.tok, Tok::Ident(_) | Tok::Punct("]")))
                || (is_p(t, "(") && is_p(prev, ")"));
            if !glue {
                s.push(' ');
            }
        }
        s.push_str(&x);
    }
    s
}

fn at(span: &Span, tok: Tok, nl: bool) -> Token {
    Token {
        tok,
        span: span.clone(),
        nl,
        start: 0,
        end: 0,
    }
}

// ---------------------------------------------------------------- template expansion

struct Binding {
    items: Vec<Vec<Token>>,
}

struct Call<'a> {
    span: &'a Span,
    macro_name: &'a str,
    id: u32,
    fresh: HashMap<String, String>,
}

fn substitute(
    tpl: &[Token],
    binds: &HashMap<String, Binding>,
    call: &mut Call,
    out: &mut Vec<Token>,
) -> Result<(), Diagnostic> {
    let mut i = 0;
    while i < tpl.len() {
        let t = &tpl[i];
        if !is_p(t, "$") {
            let mut c = t.clone();
            c.span = call.span.clone();
            out.push(c);
            i += 1;
            continue;
        }
        let nl = t.nl;
        let start = out.len();
        let next = tpl.get(i + 1);
        let bad = || {
            diag(
                call.span,
                format!("Macro '{}' has a stray `$`", call.macro_name),
            )
        };
        let Some(next) = next else {
            return Err(bad());
        };
        // $$name: a fresh name
        if is_p(next, "$") {
            let Some(Token {
                tok: Tok::Ident(n), ..
            }) = tpl.get(i + 2)
            else {
                return Err(bad());
            };
            let id = call.id;
            let fresh = call
                .fresh
                .entry(n.clone())
                .or_insert_with(|| format!("__hb{id}_{n}"))
                .clone();
            out.push(at(call.span, Tok::Ident(fresh), false));
            i += 3;
        } else if let Tok::Ident(word) = &next.tok {
            match word.as_str() {
                "cat" | "str" | "len" => {
                    let open = i + 2;
                    if !tpl.get(open).is_some_and(|t| is_p(t, "(")) {
                        return Err(bad());
                    }
                    let close = matching(tpl, open).ok_or_else(bad)?;
                    // Inside $cat and $str a bare parameter name stands for its argument.
                    let mut inner = Vec::new();
                    let mut pieces: Vec<Vec<Token>> = Vec::new();
                    for piece in split_commas(&tpl[open + 1..close]) {
                        let mut got = Vec::new();
                        match piece.as_slice() {
                            [Token {
                                tok: Tok::Ident(p), ..
                            }] if binds.contains_key(p) => {
                                for (k, item) in binds[p].items.iter().enumerate() {
                                    if k > 0 {
                                        got.push(at(call.span, Tok::Punct(","), false));
                                    }
                                    got.extend(item.iter().cloned());
                                }
                            }
                            _ => substitute(&piece, binds, call, &mut got)?,
                        }
                        pieces.push(got);
                    }
                    for (k, p) in pieces.iter().enumerate() {
                        if k > 0 {
                            inner.push(at(call.span, Tok::Punct(","), false));
                        }
                        inner.extend(p.iter().cloned());
                    }
                    match word.as_str() {
                        "cat" => {
                            let name: String =
                                pieces.iter().flat_map(|p| p.iter().map(text_of)).collect();
                            let ok = name
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                            if !ok {
                                return Err(diag(
                                    call.span,
                                    format!("$cat built '{name}', which is not a name"),
                                ));
                            }
                            let tok = Tok::Ident(canonical(&name).unwrap_or(&name).to_string());
                            out.push(at(call.span, tok, false));
                        }
                        "str" => out.push(at(call.span, Tok::Str(pretty(&inner)), false)),
                        _ => {
                            // $len(x): how many arguments the parameter holds
                            let n = match tpl[open + 1..close] {
                                [Token {
                                    tok: Tok::Ident(ref p),
                                    ..
                                }] => binds.get(p).map(|b| b.items.len()),
                                _ => None,
                            };
                            let Some(n) = n else {
                                return Err(diag(call.span, "$len wants a parameter name"));
                            };
                            out.push(at(call.span, Tok::Int(n as i64), false));
                        }
                    }
                    i = close + 1;
                }
                "YallaFor" => {
                    // $for item[, index] in list { body }
                    let mut j = i + 2;
                    let Some(Token {
                        tok: Tok::Ident(item),
                        ..
                    }) = tpl.get(j)
                    else {
                        return Err(bad());
                    };
                    j += 1;
                    let mut index: Option<String> = None;
                    if tpl.get(j).is_some_and(|t| is_p(t, ",")) {
                        let Some(Token {
                            tok: Tok::Ident(ix),
                            ..
                        }) = tpl.get(j + 1)
                        else {
                            return Err(bad());
                        };
                        index = Some(ix.clone());
                        j += 2;
                    }
                    if !tpl.get(j).is_some_and(|t| is_word(t, "in")) {
                        return Err(bad());
                    }
                    let Some(Token {
                        tok: Tok::Ident(list),
                        ..
                    }) = tpl.get(j + 1)
                    else {
                        return Err(bad());
                    };
                    if !tpl.get(j + 2).is_some_and(|t| is_p(t, "{")) {
                        return Err(bad());
                    }
                    let end = matching(tpl, j + 2).ok_or_else(bad)?;
                    let Some(b) = binds.get(list) else {
                        return Err(diag(
                            call.span,
                            format!("$for loops over a parameter, and '{list}' is not one"),
                        ));
                    };
                    for (k, item_toks) in b.items.iter().enumerate() {
                        let mut inner = HashMap::new();
                        for (n, v) in binds {
                            inner.insert(
                                n.clone(),
                                Binding {
                                    items: v.items.clone(),
                                },
                            );
                        }
                        inner.insert(
                            item.clone(),
                            Binding {
                                items: vec![item_toks.clone()],
                            },
                        );
                        if let Some(ix) = &index {
                            inner.insert(
                                ix.clone(),
                                Binding {
                                    items: vec![vec![at(call.span, Tok::Int(k as i64), false)]],
                                },
                            );
                        }
                        substitute(&tpl[j + 3..end], &inner, call, out)?;
                    }
                    i = end + 1;
                }
                name => {
                    let Some(b) = binds.get(name) else {
                        return Err(diag(
                            call.span,
                            format!("Macro '{}' has no parameter '{name}'", call.macro_name),
                        ));
                    };
                    for (k, item) in b.items.iter().enumerate() {
                        if k > 0 {
                            out.push(at(call.span, Tok::Punct(","), false));
                        }
                        out.extend(item.iter().cloned());
                    }
                    i += 2;
                }
            }
        } else {
            return Err(bad());
        }
        // The `$` sat at the start of a line, so what replaced it does too.
        if nl {
            if let Some(f) = out.get_mut(start) {
                f.nl = true;
            }
        }
    }
    Ok(())
}

fn run_template(
    m: &Macro,
    args: &[Vec<Token>],
    span: &Span,
    id: u32,
) -> Result<Vec<Token>, Diagnostic> {
    let mut binds: HashMap<String, Binding> = HashMap::new();
    let fixed = if m.variadic {
        m.params.len() - 1
    } else {
        m.params.len()
    };
    let enough = if m.variadic {
        args.len() >= fixed
    } else {
        args.len() == fixed
    };
    if !enough {
        let more = if m.variadic { "at least " } else { "" };
        return Err(diag(
            span,
            format!(
                "Macro '{}' wants {more}{fixed} argument{}, got {}",
                m.name,
                if fixed == 1 { "" } else { "s" },
                args.len()
            ),
        ));
    }
    for (p, a) in m.params.iter().zip(args).take(fixed) {
        binds.insert(
            p.clone(),
            Binding {
                items: vec![a.clone()],
            },
        );
    }
    if m.variadic {
        binds.insert(
            m.params[fixed].clone(),
            Binding {
                items: args[fixed..].to_vec(),
            },
        );
    }
    let mut call = Call {
        span,
        macro_name: &m.name,
        id,
        fresh: HashMap::new(),
    };
    let mut out = Vec::new();
    substitute(&m.body, &binds, &mut call, &mut out)?;
    Ok(out)
}

// ---------------------------------------------------------------- the expander

struct Expander<'a> {
    env: &'a mut MacroEnv,
    changed: bool,
    emitted: usize,
}

impl Expander<'_> {
    fn stream(&mut self, toks: &[Token], depth: usize) -> Result<Vec<Token>, Diagnostic> {
        let mut out: Vec<Token> = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            // @derive(a, b) before a HabibiType
            if is_p(t, "@") {
                if let Some(next) = self.derive(toks, i, depth)? {
                    out.extend(next.0);
                    i = next.1;
                    self.changed = true;
                    continue;
                }
            }
            if let Tok::Ident(name) = &t.tok {
                let bang = toks.get(i + 1).is_some_and(|b| is_p(b, "!") && !b.nl);
                let open = toks.get(i + 2).is_some_and(|b| is_open(b) && !b.nl);
                if bang && open {
                    let is_select = name == "select" && !self.env.macros.contains_key("select");
                    let known = self.env.macros.get(name).cloned();
                    if known.is_some() || is_select {
                        let close = matching(toks, i + 2).ok_or_else(|| {
                            diag(&t.span, format!("The call to {name}! never closes"))
                        })?;
                        if depth >= MAX_DEPTH {
                            return Err(diag(
                                &t.span,
                                format!("{name}! keeps expanding into more macros. {MAX_DEPTH} levels is the limit"),
                            ));
                        }
                        self.env.counter += 1;
                        let id = self.env.counter;
                        let inner = &toks[i + 3..close];
                        let mut produced = if let Some(m) = known {
                            let args = split_commas(inner);
                            let args = if args.len() == 1 && args[0].is_empty() {
                                vec![]
                            } else {
                                args
                            };
                            run_template(&m, &args, &t.span, id)?
                        } else {
                            select(inner, &t.span, id)?
                        };
                        if let Some(f) = produced.first_mut() {
                            f.nl = t.nl;
                        }
                        self.changed = true;
                        let expanded = self.stream(&produced, depth + 1)?;
                        self.emitted += expanded.len();
                        if self.emitted > MAX_TOKENS {
                            return Err(diag(
                                &t.span,
                                "Macros made more than four million tokens. Even Zakat has limits",
                            ));
                        }
                        out.extend(expanded);
                        i = close + 1;
                        continue;
                    }
                }
            }
            out.push(t.clone());
            i += 1;
        }
        Ok(out)
    }

    /// `@derive(...)` followed by a type: the type, then the generated functions.
    #[allow(clippy::type_complexity)]
    fn derive(
        &mut self,
        toks: &[Token],
        i: usize,
        depth: usize,
    ) -> Result<Option<(Vec<Token>, usize)>, Diagnostic> {
        let t = &toks[i];
        if !toks.get(i + 1).is_some_and(|x| is_word(x, "derive")) {
            return Err(diag(
                &t.span,
                "Only @derive(...) is known. Did you mean @derive(debug, eq, json)?",
            ));
        }
        if !toks.get(i + 2).is_some_and(|x| is_p(x, "(")) {
            return Err(diag(&t.span, "Write @derive(debug, eq, json)"));
        }
        let close = matching(toks, i + 2).ok_or_else(|| diag(&t.span, "@derive( never closes"))?;
        let mut wanted: Vec<String> = Vec::new();
        for p in split_commas(&toks[i + 3..close]) {
            match p.as_slice() {
                [Token {
                    tok: Tok::Ident(n), ..
                }] => wanted.push(n.clone()),
                _ => return Err(diag(&t.span, "@derive takes names: debug, eq, json")),
            }
        }
        let ty = close + 1;
        if !toks.get(ty).is_some_and(|x| is_word(x, "HabibiType")) {
            return Err(diag(&t.span, "@derive goes right before a HabibiType"));
        }
        let Some(Token {
            tok: Tok::Ident(name),
            ..
        }) = toks.get(ty + 1)
        else {
            return Err(diag(&t.span, "This type needs a name"));
        };
        if !toks.get(ty + 2).is_some_and(|x| is_p(x, "{")) {
            return Err(diag(&t.span, "Put the fields of this type in braces"));
        }
        let end = matching(toks, ty + 2).ok_or_else(|| diag(&t.span, "This type never closes"))?;
        let fields = parse_fields(&toks[ty + 3..end], &t.span)?;
        let mut src = String::new();
        for w in &wanted {
            match w.as_str() {
                "debug" => derive_debug(&mut src, name, &fields, &t.span)?,
                "eq" => derive_eq(&mut src, name, &fields, &t.span)?,
                "json" => derive_json(&mut src, name, &fields, &t.span)?,
                other => {
                    return Err(diag(
                        &t.span,
                        format!("Cannot derive '{other}'. The known ones are debug, eq and json"),
                    ))
                }
            }
        }
        let mut generated = crate::lexer::lex(&src, &t.span.file)
            .map_err(|e| diag(&t.span, format!("derive wrote bad code: {}", e.message)))?
            .tokens;
        generated.pop(); // Eof
        for g in &mut generated {
            g.span = t.span.clone();
        }
        if let Some(f) = generated.first_mut() {
            f.nl = true;
        }
        let mut out: Vec<Token> = toks[ty..=end].to_vec();
        if let Some(f) = out.first_mut() {
            f.nl = t.nl;
        }
        let rest = self.stream(&generated, depth + 1)?;
        out.extend(rest);
        Ok(Some((out, end + 1)))
    }
}

/// Expand every macro call in `toks`. Definitions are removed and registered in `env`.
/// Returns the new tokens, whether anything changed, and this file's own macros.
#[allow(clippy::type_complexity)]
pub fn expand(
    toks: Vec<Token>,
    env: &mut MacroEnv,
) -> Result<(Vec<Token>, bool, Vec<Rc<Macro>>), Diagnostic> {
    let (toks, defs) = take_definitions(toks)?;
    let mut changed = !defs.is_empty();
    for d in &defs {
        env.macros.insert(d.name.clone(), d.clone());
    }
    let has_calls = toks.iter().enumerate().any(|(i, t)| {
        is_p(t, "@")
            || (matches!(t.tok, Tok::Ident(_)) && toks.get(i + 1).is_some_and(|b| is_p(b, "!")))
    });
    if !has_calls {
        return Ok((toks, changed, defs));
    }
    let mut ex = Expander {
        env,
        changed: false,
        emitted: 0,
    };
    let out = ex.stream(&toks, 0)?;
    changed |= ex.changed;
    debug_assert!(eof_like(&out) || out.is_empty());
    Ok((out, changed, defs))
}

/// Write tokens back out as source text.
pub fn render(toks: &[Token]) -> String {
    let mut s = String::new();
    for (i, t) in toks.iter().enumerate() {
        if i > 0 {
            s.push(if t.nl { '\n' } else { ' ' });
        }
        s.push_str(&text_of(t));
    }
    s.push('\n');
    s
}

// ---------------------------------------------------------------- derive

#[derive(Clone, Debug)]
enum Ty {
    Int,
    Float,
    Bool,
    Str,
    List(Box<Ty>),
    Opt(Box<Ty>),
    Rec(String),
}

struct Field {
    name: String,
    ty: Ty,
}

fn parse_ty(toks: &[Token], span: &Span) -> Result<Ty, Diagnostic> {
    match toks {
        [Token {
            tok: Tok::Ident(n), ..
        }] => Ok(match n.as_str() {
            "int" => Ty::Int,
            "float" => Ty::Float,
            "bool" => Ty::Bool,
            "string" | "text" => Ty::Str,
            other => Ty::Rec(other.to_string()),
        }),
        [a, rest @ .., z] if is_p(a, "[") && is_p(z, "]") => {
            Ok(Ty::List(Box::new(parse_ty(rest, span)?)))
        }
        [a, rest @ ..] if is_p(a, "?") => Ok(Ty::Opt(Box::new(parse_ty(rest, span)?))),
        _ => Err(diag(
            span,
            "derive understands int, float, bool, string, [list], ?optional and other types that derive the same thing",
        )),
    }
}

fn parse_fields(toks: &[Token], span: &Span) -> Result<Vec<Field>, Diagnostic> {
    let mut fields = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if is_p(&toks[i], ",") || is_p(&toks[i], ";") {
            i += 1;
            continue;
        }
        let Tok::Ident(name) = &toks[i].tok else {
            return Err(diag(span, "Expected a field name"));
        };
        if !toks.get(i + 1).is_some_and(|t| is_p(t, ":")) {
            return Err(diag(
                span,
                format!("Field '{name}' needs a type: {name}: int"),
            ));
        }
        let mut j = i + 2;
        let mut depth = 0i32;
        let first = j;
        while j < toks.len() {
            if is_open(&toks[j]) {
                depth += 1;
            } else if is_close(&toks[j]) {
                depth -= 1;
            } else if depth == 0 && (is_p(&toks[j], ",") || (j > first && toks[j].nl)) {
                break;
            }
            j += 1;
        }
        fields.push(Field {
            name: name.clone(),
            ty: parse_ty(&toks[first..j], span)?,
        });
        i = j;
    }
    Ok(fields)
}

struct Gen {
    n: u32,
}

impl Gen {
    fn id(&mut self) -> u32 {
        self.n += 1;
        self.n
    }
}

/// Statements that leave a string describing `e` in the returned name.
fn show(g: &mut Gen, e: &str, ty: &Ty, o: &mut String) -> String {
    match ty {
        Ty::Int | Ty::Float | Ty::Bool => format!("str({e})"),
        Ty::Str => format!("(\"\\\"\" + {e} + \"\\\"\")"),
        Ty::Rec(n) => format!("{n}_debug({e})"),
        Ty::List(inner) => {
            let (s, i) = (g.id(), g.id());
            o.push_str(&format!(
                "habibi d{s} = \"[\"\nhabibi d{i} = 0\nwhile d{i} < len({e}) {{\n"
            ));
            o.push_str(&format!("if d{i} > 0 {{ d{s} = d{s} + \", \" }}\n"));
            let item = format!("{e}[d{i}]");
            let shown = show(g, &item, inner, o);
            o.push_str(&format!(
                "d{s} = d{s} + {shown}\nd{i} += 1\n}}\nd{s} = d{s} + \"]\"\n"
            ));
            format!("d{s}")
        }
        Ty::Opt(inner) => {
            let s = g.id();
            o.push_str(&format!(
                "habibi d{s} = \"NothingHabibi\"\nif {e} != NothingHabibi {{\n"
            ));
            let item = format!("({e} wallah)");
            let shown = show(g, &item, inner, o);
            o.push_str(&format!("d{s} = {shown}\n}}\n"));
            format!("d{s}")
        }
    }
}

fn derive_debug(
    src: &mut String,
    name: &str,
    fields: &[Field],
    _sp: &Span,
) -> Result<(), Diagnostic> {
    let mut g = Gen { n: 0 };
    src.push_str(&format!(
        "\nfn {name}_debug(x: {name}) -> string {{\nhabibi out = \"{name}{{\"\n"
    ));
    for (k, f) in fields.iter().enumerate() {
        let sep = if k > 0 { ", " } else { "" };
        let e = format!("x.{}", f.name);
        let shown = show(&mut g, &e, &f.ty, src);
        src.push_str(&format!("out = out + \"{sep}{}: \" + {shown}\n", f.name));
    }
    src.push_str("GiveBack out + \"}\"\n}\n");
    Ok(())
}

/// Statements that `GiveBack Haram` unless `a` equals `b`.
fn same(g: &mut Gen, a: &str, b: &str, ty: &Ty, o: &mut String) {
    match ty {
        Ty::Int | Ty::Float | Ty::Bool | Ty::Str => {
            o.push_str(&format!("if {a} != {b} {{ GiveBack Haram }}\n"))
        }
        Ty::Rec(n) => o.push_str(&format!("if !{n}_eq({a}, {b}) {{ GiveBack Haram }}\n")),
        Ty::List(inner) => {
            let i = g.id();
            o.push_str(&format!("if len({a}) != len({b}) {{ GiveBack Haram }}\nhabibi e{i} = 0\nwhile e{i} < len({a}) {{\n"));
            same(g, &format!("{a}[e{i}]"), &format!("{b}[e{i}]"), inner, o);
            o.push_str(&format!("e{i} += 1\n}}\n"));
        }
        Ty::Opt(inner) => {
            o.push_str(&format!(
                "if ({a} == NothingHabibi) != ({b} == NothingHabibi) {{ GiveBack Haram }}\nif {a} != NothingHabibi {{\n"
            ));
            same(
                g,
                &format!("({a} wallah)"),
                &format!("({b} wallah)"),
                inner,
                o,
            );
            o.push_str("}\n");
        }
    }
}

fn derive_eq(src: &mut String, name: &str, fields: &[Field], _sp: &Span) -> Result<(), Diagnostic> {
    let mut g = Gen { n: 0 };
    src.push_str(&format!(
        "\nfn {name}_eq(a: {name}, b: {name}) -> bool {{\n"
    ));
    for f in fields {
        same(
            &mut g,
            &format!("a.{}", f.name),
            &format!("b.{}", f.name),
            &f.ty,
            src,
        );
    }
    src.push_str("GiveBack Halal\n}\n");
    Ok(())
}

/// Statements that leave JSON text for `e` in the returned name.
fn json(g: &mut Gen, e: &str, ty: &Ty, name: &str, o: &mut String) -> String {
    match ty {
        Ty::Int | Ty::Float => format!("str({e})"),
        Ty::Bool => {
            let s = g.id();
            o.push_str(&format!(
                "habibi j{s} = \"false\"\nif {e} {{ j{s} = \"true\" }}\n"
            ));
            format!("j{s}")
        }
        Ty::Str => format!("{name}__quote({e})"),
        Ty::Rec(n) => format!("{n}_json({e})"),
        Ty::List(inner) => {
            let (s, i) = (g.id(), g.id());
            o.push_str(&format!(
                "habibi j{s} = \"[\"\nhabibi j{i} = 0\nwhile j{i} < len({e}) {{\n"
            ));
            o.push_str(&format!("if j{i} > 0 {{ j{s} = j{s} + \",\" }}\n"));
            let item = format!("{e}[j{i}]");
            let v = json(g, &item, inner, name, o);
            o.push_str(&format!(
                "j{s} = j{s} + {v}\nj{i} += 1\n}}\nj{s} = j{s} + \"]\"\n"
            ));
            format!("j{s}")
        }
        Ty::Opt(inner) => {
            let s = g.id();
            o.push_str(&format!(
                "habibi j{s} = \"null\"\nif {e} != NothingHabibi {{\n"
            ));
            let item = format!("({e} wallah)");
            let v = json(g, &item, inner, name, o);
            o.push_str(&format!("j{s} = {v}\n}}\n"));
            format!("j{s}")
        }
    }
}

fn derive_json(
    src: &mut String,
    name: &str,
    fields: &[Field],
    _sp: &Span,
) -> Result<(), Diagnostic> {
    // One quoting helper per type, so two files never define the same function twice.
    src.push_str(&format!(
        "\nfn {name}__quote(s: string) -> string {{\nhabibi out = \"\\\"\"\nhabibi i = 0\nwhile i < len(s) {{\nhabibi c = byteAt(s, i)\nif c == 34 {{ out = out + \"\\\\\\\"\" }} elif c == 92 {{ out = out + \"\\\\\\\\\" }} elif c == 10 {{ out = out + \"\\\\n\" }} elif c == 13 {{ out = out + \"\\\\r\" }} elif c == 9 {{ out = out + \"\\\\t\" }} elif c < 32 {{ out = out + \"?\" }} else {{ out = out + charAt(s, i) }}\ni += 1\n}}\nGiveBack out + \"\\\"\"\n}}\n"
    ));
    let mut g = Gen { n: 0 };
    src.push_str(&format!(
        "\nfn {name}_json(x: {name}) -> string {{\nhabibi out = \"{{\"\n"
    ));
    for (k, f) in fields.iter().enumerate() {
        let sep = if k > 0 { "," } else { "" };
        let e = format!("x.{}", f.name);
        let v = json(&mut g, &e, &f.ty, name, src);
        src.push_str(&format!("out = out + \"{sep}\\\"{}\\\":\" + {v}\n", f.name));
    }
    src.push_str("GiveBack out + \"}\"\n}\n");
    Ok(())
}

// ---------------------------------------------------------------- select!

enum Arm {
    Recv {
        ty: String,
        ch: String,
        var: String,
        body: String,
    },
    Send {
        ty: String,
        ch: String,
        value: String,
        body: String,
    },
    Closed {
        ty: String,
        ch: String,
        body: String,
    },
    Default {
        body: String,
    },
    Timeout {
        ms: String,
        body: String,
    },
}

/// `select! { recv T ch as v { } send T ch value { } closed T ch { } timeout 50 { } default { } }`
fn select(inner: &[Token], span: &Span, id: u32) -> Result<Vec<Token>, Diagnostic> {
    let bad = |m: &str| diag(span, format!("select!: {m}"));
    let arms_toks = inner;
    let mut arms: Vec<Arm> = Vec::new();
    let mut i = 0;
    let word = |t: Option<&Token>| match t.map(|t| &t.tok) {
        Some(Tok::Ident(s)) => Some(s.clone()),
        _ => None,
    };
    // tokens up to the `{` that opens an arm body
    let upto_brace = |from: usize| -> Option<usize> {
        let mut d = 0i32;
        for (k, t) in arms_toks.iter().enumerate().skip(from) {
            if d == 0 && is_p(t, "{") {
                return Some(k);
            }
            if matches!(t.tok, Tok::Punct("(" | "[")) {
                d += 1;
            } else if matches!(t.tok, Tok::Punct(")" | "]")) {
                d -= 1;
            }
        }
        None
    };
    while i < arms_toks.len() {
        let kind = word(arms_toks.get(i))
            .ok_or_else(|| bad("each arm starts with recv, send, closed, timeout or default"))?;
        let brace = upto_brace(i).ok_or_else(|| bad("every arm needs a { body }"))?;
        let close = matching(arms_toks, brace).ok_or_else(|| bad("an arm body never closes"))?;
        let body = render(&arms_toks[brace + 1..close]);
        let head = &arms_toks[i + 1..brace];
        match kind.as_str() {
            "recv" => {
                // recv Type ch as v
                let ok = head.len() >= 4 && is_word(&head[head.len() - 2], "as");
                if !ok {
                    return Err(bad("recv looks like: recv Type channel as name { ... }"));
                }
                let ty =
                    word(head.first()).ok_or_else(|| bad("recv needs the channel type name"))?;
                let var = word(head.last()).ok_or_else(|| bad("recv needs a name after `as`"))?;
                arms.push(Arm::Recv {
                    ty,
                    ch: pretty(&head[1..head.len() - 2]),
                    var,
                    body,
                });
            }
            "send" => {
                let ty =
                    word(head.first()).ok_or_else(|| bad("send needs the channel type name"))?;
                if head.len() < 3 {
                    return Err(bad("send looks like: send Type channel value { ... }"));
                }
                // the channel is one expression (a name or a field), the value is the rest
                let mut k = 2;
                while k < head.len() && (is_p(&head[k], ".") || is_p(&head[k - 1], ".")) {
                    k += 1;
                }
                if k >= head.len() {
                    return Err(bad("send needs a value after the channel"));
                }
                arms.push(Arm::Send {
                    ty,
                    ch: pretty(&head[1..k]),
                    value: pretty(&head[k..]),
                    body,
                });
            }
            "closed" => {
                let ty =
                    word(head.first()).ok_or_else(|| bad("closed needs the channel type name"))?;
                arms.push(Arm::Closed {
                    ty,
                    ch: pretty(&head[1..]),
                    body,
                });
            }
            "default" => {
                if !head.is_empty() {
                    return Err(bad("default has no arguments"));
                }
                arms.push(Arm::Default { body });
            }
            "timeout" => arms.push(Arm::Timeout {
                ms: pretty(head),
                body,
            }),
            other => return Err(bad(&format!("unknown arm '{other}'"))),
        }
        i = close + 1;
    }
    if arms.is_empty() {
        return Err(bad("nothing to wait for"));
    }
    let p = format!("__sel{id}");
    let mut s = format!("habibi {p}_done = Haram\nhabibi {p}_spins = 0\n");
    if arms.iter().any(|a| matches!(a, Arm::Timeout { .. })) {
        s.push_str(&format!("wallah {p}_t0 = monotonicMs()\n"));
    }
    s.push_str(&format!("while !{p}_done {{\n"));
    for (k, a) in arms.iter().enumerate() {
        match a {
            Arm::Recv { ty, ch, var, body } => s.push_str(&format!(
                "if !{p}_done {{\nwallah {p}_r{k} = {ty}_tryRecv({ch})\nif {p}_r{k} != NothingHabibi {{\n{p}_done = Halal\nwallah {var} = {p}_r{k}\n{body}\n}}\n}}\n"
            )),
            Arm::Send { ty, ch, value, body } => s.push_str(&format!(
                "if !{p}_done {{\nif {ty}_trySend({ch}, {value}) {{\n{p}_done = Halal\n{body}\n}}\n}}\n"
            )),
            Arm::Closed { ty, ch, body } => s.push_str(&format!(
                "if !{p}_done {{\nif {ty}_drained({ch}) {{\n{p}_done = Halal\n{body}\n}}\n}}\n"
            )),
            Arm::Timeout { ms, body } => s.push_str(&format!(
                "if !{p}_done {{\nif monotonicMs() - {p}_t0 >= {ms} {{\n{p}_done = Halal\n{body}\n}}\n}}\n"
            )),
            Arm::Default { body } => s.push_str(&format!(
                "if !{p}_done {{\n{p}_done = Halal\n{body}\n}}\n"
            )),
        }
    }
    s.push_str(&format!(
        "if !{p}_done {{\n{p}_spins += 1\nbackoff({p}_spins)\n}}\n}}\n"
    ));
    let mut toks = crate::lexer::lex(&s, &span.file)
        .map_err(|e| bad(&format!("generated bad code: {}", e.message)))?
        .tokens;
    toks.pop();
    for t in &mut toks {
        t.span = span.clone();
    }
    Ok(toks)
}
