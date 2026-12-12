//! habibi-sem: type checker. Takes the parsed tree and produces the typed tree.
//!
//! Every expression in the output is `(tag TYPE operands...)`, and every name is
//! a unique symbol. Nilability is explicit: a `?T` only becomes a `T` through
//! `wallah` (`assert`) or a `!= NothingHabibi` check (`unbox`).
pub mod to_hir;
pub mod types;

use habibi_ast::{
    diag::{Diagnostic, Level},
    Atom, Kind, Node, Span,
};
use std::collections::{HashMap, HashSet};
pub use types::Type;

type R<T> = Result<T, Diagnostic>;

#[derive(Clone)]
struct Var {
    sym: String,
    ty: Type,
    constant: bool,
    global: bool,
}

#[derive(Clone)]
struct Func {
    sym: String,
    params: Vec<Type>,
    ret: Type,
    is_async: bool,
}

#[derive(Default)]
struct Sem {
    /// Name of the module being checked; part of every function symbol.
    module: String,
    records: HashMap<String, Vec<(String, Type)>>,
    funcs: HashMap<String, Func>,
    /// `AjnabiFn`: C symbol -> (library, parameter types, return type)
    foreign: HashMap<String, (String, Vec<Type>, Type)>,
    /// `AjnabiFn` declared with `...`
    variadic: HashSet<String>,
    globals: HashMap<String, Var>,
    scopes: Vec<HashMap<String, Var>>,
    narrowed: HashSet<String>,
    counter: u32,
    loops: u32,
    ret: Type_,
    in_main: bool,
    cur_fn: Option<String>,
    touches: HashSet<String>,
    calls: HashMap<String, HashSet<String>>,
    spawns: Vec<(String, Diagnostic)>,
    diags: Vec<Diagnostic>,
}

#[derive(Default)]
struct Type_(Option<Type>);

fn haram(n: &Node, m: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Level::Haram, n.span.clone(), m)
}

fn mk(tag: &str, ty: &Type, mut rest: Vec<Node>, span: &Option<Span>) -> Node {
    rest.insert(0, ty.to_node());
    Node::tree(tag, rest).at(span.clone())
}

fn type_of(n: &Node) -> Type {
    Type::from_node(n.kid(0))
}

/// Does any statement below `n` assign to the plain name `name`?
fn assigns(n: &Node, name: &str) -> bool {
    (n.tag() == "asgn" && n.kid(1).text() == name) || n.kids().iter().any(|k| assigns(k, name))
}

fn always_returns(n: &Node) -> bool {
    match n.tag() {
        "return" | "raise" => true,
        "stmts" => n.kids().iter().any(always_returns),
        "if" => {
            n.kids().iter().any(|a| a.tag() == "else")
                && n.kids()
                    .iter()
                    .all(|a| a.kids().last().is_some_and(always_returns))
        }
        "try" => {
            let fin = n.kid(2);
            if !fin.is_empty() && always_returns(fin) {
                return true;
            }
            let h = n.kid(1);
            always_returns(n.kid(0))
                && (h.is_empty() || (h.tag() == "catch" && always_returns(h.kid(1))))
        }
        _ => false,
    }
}

impl Sem {
    fn fresh(&mut self, name: &str) -> String {
        self.counter += 1;
        format!("{name}.{}", self.counter)
    }

    fn resolve_type(&self, n: &Node) -> R<Type> {
        Ok(match n.tag() {
            "nullable" => match self.resolve_type(n.kid(0))? {
                t @ (Type::Opt(_) | Type::Void) => {
                    return Err(haram(n, format!("?{} makes no sense habibi", t.show())))
                }
                t => Type::Opt(Box::new(t)),
            },
            "list" => Type::List(Box::new(self.resolve_type(n.kid(0))?)),
            "map" => {
                let key = self.resolve_type(n.kid(0))?;
                if !matches!(key, Type::Int | Type::Str) {
                    return Err(haram(n, "Map keys must be int or string habibi"));
                }
                Type::Map(Box::new(key), Box::new(self.resolve_type(n.kid(1))?))
            }
            _ => match n.text() {
                "int" => Type::Int,
                "float" => Type::Float,
                "bool" => Type::Bool,
                "string" => Type::Str,
                "void" => Type::Void,
                "int32" => Type::Int32,
                "float32" => Type::Float32,
                "ptr" => Type::Ptr,
                "cstring" => Type::CStr,
                other if self.records.contains_key(other) => Type::Rec(other.to_string()),
                other => return Err(haram(n, format!("Unknown type '{other}'"))),
            },
        })
    }

    fn lookup(&self, name: &str) -> Option<&Var> {
        self.scopes
            .iter()
            .rev()
            .find_map(|s| s.get(name))
            .or_else(|| self.globals.get(name))
    }

    fn declare(&mut self, def: &Node, ty: Type, constant: bool) -> R<Var> {
        let name = def.text().to_string();
        if is_builtin(&name) || self.funcs.contains_key(&name) || self.records.contains_key(&name) {
            return Err(haram(def, format!("'{name}' is already taken")));
        }
        let global = self.in_main && self.scopes.len() == 1;
        let sym = self.fresh(&name);
        let var = Var {
            sym,
            ty,
            constant,
            global,
        };
        let scope = if global {
            &mut self.globals
        } else {
            self.scopes.last_mut().expect("scope")
        };
        if scope.insert(name.clone(), var.clone()).is_some() {
            return Err(haram(
                def,
                format!("'{name}' is declared twice. One is enough habibi"),
            ));
        }
        Ok(var)
    }

    /// Convert typed expression `e` to type `want`, or explain why that is haram.
    fn coerce(&mut self, e: Node, want: &Type, at: &Node) -> R<Node> {
        let have = type_of(&e);
        if have == *want {
            return Ok(e);
        }
        let sp = e.span.clone();
        Ok(match (&have, want) {
            (Type::Int, Type::Float) => mk("conv", want, vec![e], &sp),
            (Type::Int32, Type::Int)
            | (Type::Int, Type::Int32)
            | (Type::Float32, Type::Float)
            | (Type::Float, Type::Float32) => mk("conv", want, vec![e], &sp),
            (Type::Int32, Type::Float)
            | (Type::Int, Type::Float32)
            | (Type::Int32, Type::Float32) => {
                let mid = if matches!(have, Type::Int32) {
                    Type::Int
                } else {
                    have.clone()
                };
                let step = if mid == have {
                    e
                } else {
                    mk("conv", &mid, vec![e], &sp)
                };
                mk("conv", want, vec![step], &sp)
            }
            (Type::Str, Type::CStr) => mk("cstr", want, vec![e], &sp),
            (Type::Nil, Type::Ptr | Type::CStr) => mk("nil", want, vec![], &sp),
            (Type::Nil, Type::Opt(_)) => mk("nil", want, vec![], &sp),
            (_, Type::Opt(inner)) if !matches!(have, Type::Opt(_) | Type::Nil | Type::Void) => {
                let v = self.coerce(e, inner, at)?;
                mk("some", want, vec![v], &sp)
            }
            (Type::Opt(inner), _) if **inner == *want => {
                return Err(haram(
                    at,
                    format!(
                        "This {} might be NothingHabibi. Check it first, or swear with `wallah`",
                        have.show()
                    ),
                ))
            }
            (Type::Nil, _) => {
                return Err(haram(
                    at,
                    format!(
                        "NothingHabibi cannot go into a {}. Make it ?{}",
                        want.show(),
                        want.show()
                    ),
                ))
            }
            _ => {
                return Err(haram(
                    at,
                    format!("Expected {}, got {}", want.show(), have.show()),
                ))
            }
        })
    }

    fn value(&mut self, p: &Node) -> R<Node> {
        let e = self.expr(p, None)?;
        if type_of(&e) == Type::Void {
            return Err(haram(
                p,
                "This gives back nothing, you cannot use it as a value",
            ));
        }
        Ok(e)
    }

    fn expect(&mut self, p: &Node, want: &Type) -> R<Node> {
        let e = self.expr(p, Some(want))?;
        self.coerce(e, want, p)
    }

    /// C-sized numbers take part in arithmetic as int / float.
    fn widen(&mut self, e: Node) -> Node {
        let sp = e.span.clone();
        match type_of(&e) {
            Type::Int32 => mk("conv", &Type::Int, vec![e], &sp),
            Type::Float32 => mk("conv", &Type::Float, vec![e], &sp),
            _ => e,
        }
    }

    fn to_str(&mut self, e: Node, at: &Node) -> R<Node> {
        let ty = type_of(&e);
        let printable = |t: &Type| matches!(t, Type::Int | Type::Float | Type::Bool | Type::Str);
        let ok = printable(&ty) || ty == Type::Nil || matches!(&ty, Type::Opt(i) if printable(i));
        if !ok {
            return Err(haram(at, format!("Cannot turn {} into text", ty.show())));
        }
        if ty == Type::Str {
            return Ok(e);
        }
        let sp = e.span.clone();
        Ok(mk("tostr", &Type::Str, vec![e], &sp))
    }

    fn expr(&mut self, p: &Node, hint: Option<&Type>) -> R<Node> {
        let sp = p.span.clone();
        match &p.kind {
            Kind::Atom(Atom::Int(i)) => return Ok(mk("int", &Type::Int, vec![Node::int(*i)], &sp)),
            Kind::Atom(Atom::Float(f)) => {
                return Ok(mk(
                    "flt",
                    &Type::Float,
                    vec![Node::atom(Atom::Float(*f))],
                    &sp,
                ))
            }
            Kind::Atom(Atom::Str(s)) => return Ok(mk("str", &Type::Str, vec![Node::str(s)], &sp)),
            Kind::Atom(Atom::Ident(name)) => {
                let Some(v) = self.lookup(name).cloned() else {
                    return Err(haram(
                        p,
                        format!("Who is '{name}'? Never heard of them habibi"),
                    ));
                };
                if v.global && !v.constant {
                    if let Some(f) = self.cur_fn.clone() {
                        self.touches.insert(f);
                    }
                }
                let tag = if v.global { "gsym" } else { "sym" };
                let node = mk(tag, &v.ty, vec![Node::sym(&v.sym)], &sp);
                if self.narrowed.contains(&v.sym) {
                    if let Type::Opt(inner) = &v.ty {
                        return Ok(mk("unbox", inner, vec![node], &sp));
                    }
                }
                return Ok(node);
            }
            _ => {}
        }
        Ok(match p.tag() {
            "true" => mk("bool", &Type::Bool, vec![Node::int(1)], &sp),
            "false" => mk("bool", &Type::Bool, vec![Node::int(0)], &sp),
            "nothing" | "wallahualam" => mk("nil", &Type::Nil, vec![], &sp),
            "wasta" => {
                let e = self.expr(p.kid(0), hint)?;
                let ty = type_of(&e);
                mk("wasta", &ty, vec![e], &sp)
            }
            "wallah" => {
                // Swearing about something already narrowed is allowed, just unnecessary.
                let e = self.value(p.kid(0))?;
                match type_of(&e) {
                    Type::Opt(inner) => mk("assert", &inner, vec![e, p.kid(1).clone()], &sp),
                    _ => {
                        self.diags.push(Diagnostic::new(
                            Level::Sunnah,
                            sp.clone(),
                            format!(
                                "No need to swear, '{}' can never be NothingHabibi",
                                p.kid(1).text()
                            ),
                        ));
                        e
                    }
                }
            }
            op @ ("band" | "bor" | "bxor" | "shl" | "shr") => {
                let a = self.expect(p.kid(0), &Type::Int)?;
                let b = self.expect(p.kid(1), &Type::Int)?;
                mk(op, &Type::Int, vec![a, b], &sp)
            }
            "bnot" => {
                let e = self.expect(p.kid(0), &Type::Int)?;
                mk("bnot", &Type::Int, vec![e], &sp)
            }
            "neg" => {
                let e = self.value(p.kid(0))?;
                let ty = type_of(&e);
                if !matches!(ty, Type::Int | Type::Float) {
                    return Err(haram(
                        p,
                        "Only numbers can be negative. Stay positive habibi",
                    ));
                }
                mk("neg", &ty, vec![e], &sp)
            }
            "not" => {
                let e = self.expect(p.kid(0), &Type::Bool)?;
                mk("not", &Type::Bool, vec![e], &sp)
            }
            "and" | "or" => {
                let a = self.expect(p.kid(0), &Type::Bool)?;
                let b = self.expect(p.kid(1), &Type::Bool)?;
                mk(p.tag(), &Type::Bool, vec![a, b], &sp)
            }
            op @ ("add" | "sub" | "mul" | "div" | "mod" | "lt" | "le" | "gt" | "ge" | "eq"
            | "neq") => {
                let a = self.value(p.kid(0))?;
                let b = self.value(p.kid(1))?;
                let (a, b) = (self.widen(a), self.widen(b));
                let (ta, tb) = (type_of(&a), type_of(&b));
                if op == "add" && (ta == Type::Str || tb == Type::Str) {
                    for t in [&ta, &tb] {
                        if matches!(t, Type::Opt(_) | Type::Nil) {
                            return Err(haram(
                                p,
                                "Gluing a maybe-NothingHabibi onto a string. Swear `wallah` first",
                            ));
                        }
                    }
                    let a = self.to_str(a, p)?;
                    let b = self.to_str(b, p)?;
                    return Ok(mk("concat", &Type::Str, vec![a, b], &sp));
                }
                let numeric = |t: &Type| matches!(t, Type::Int | Type::Float);
                let common = if numeric(&ta) && numeric(&tb) {
                    if ta == Type::Float || tb == Type::Float {
                        Type::Float
                    } else {
                        Type::Int
                    }
                } else if matches!(op, "eq" | "neq") && (ta == Type::Nil || tb == Type::Nil) {
                    let other = if ta == Type::Nil { &tb } else { &ta };
                    if !matches!(other, Type::Opt(_) | Type::Nil) {
                        return Err(haram(
                            p,
                            format!("A {} is never NothingHabibi, why you asking?", other.show()),
                        ));
                    }
                    other.clone()
                } else if matches!(op, "eq" | "neq")
                    && (ta == tb || matches!(&ta, Type::Opt(i) if **i == tb))
                {
                    ta.clone()
                } else if matches!(op, "eq" | "neq") && matches!(&tb, Type::Opt(i) if **i == ta) {
                    tb.clone()
                } else if matches!(op, "lt" | "le" | "gt" | "ge")
                    && ta == Type::Str
                    && tb == Type::Str
                {
                    Type::Str
                } else {
                    return Err(haram(
                        p,
                        format!("Cannot '{op}' a {} with a {}", ta.show(), tb.show()),
                    ));
                };
                if matches!(op, "eq" | "neq") {
                    if let Type::Opt(inner) = &common {
                        if **inner != Type::Str && ta != Type::Nil && tb != Type::Nil {
                            return Err(haram(
                                p,
                                "Swear `wallah` before comparing a nullable value",
                            ));
                        }
                    }
                }
                if op == "mod" && common != Type::Int {
                    return Err(haram(p, "'%' only works on int"));
                }
                let (a, b) = if common == Type::Nil {
                    (a, b)
                } else {
                    (self.coerce(a, &common, p)?, self.coerce(b, &common, p)?)
                };
                let result = if matches!(op, "add" | "sub" | "mul" | "div" | "mod") {
                    common
                } else {
                    Type::Bool
                };
                mk(op, &result, vec![a, b], &sp)
            }
            "arr" => {
                let want = match hint {
                    Some(Type::List(t)) => Some((**t).clone()),
                    Some(Type::Opt(o)) => match &**o {
                        Type::List(t) => Some((**t).clone()),
                        _ => None,
                    },
                    _ => None,
                };
                let mut items = Vec::new();
                let mut elem = want;
                for k in p.kids() {
                    let e = match &elem {
                        Some(t) => {
                            let t = t.clone();
                            self.expect(k, &t)?
                        }
                        None => {
                            let e = self.value(k)?;
                            elem = Some(type_of(&e));
                            e
                        }
                    };
                    items.push(e);
                }
                let Some(elem) = elem.filter(|t| *t != Type::Nil) else {
                    return Err(haram(
                        p,
                        "What goes in this list? Write the type, like `habibi xs: [int] = []`",
                    ));
                };
                mk("arr", &Type::List(Box::new(elem)), items, &sp)
            }
            "maplit" => {
                let want = match hint {
                    Some(Type::Map(k, v)) => Some(((**k).clone(), (**v).clone())),
                    Some(Type::Opt(o)) => match &**o {
                        Type::Map(k, v) => Some(((**k).clone(), (**v).clone())),
                        _ => None,
                    },
                    _ => None,
                };
                let mut items = Vec::new();
                let mut kv = want;
                for pair in p.kids().chunks(2) {
                    let (k, v) = match &kv {
                        Some((kt, vt)) => {
                            let (kt, vt) = (kt.clone(), vt.clone());
                            (self.expect(&pair[0], &kt)?, self.expect(&pair[1], &vt)?)
                        }
                        None => {
                            let (k, v) = (self.value(&pair[0])?, self.value(&pair[1])?);
                            kv = Some((type_of(&k), type_of(&v)));
                            (k, v)
                        }
                    };
                    items.push(k);
                    items.push(v);
                }
                let Some((kt, vt)) = kv.filter(|(_, v)| *v != Type::Nil) else {
                    return Err(haram(p, "What goes in this map? Write the type, like `habibi m: {string: int} = {}`"));
                };
                if !matches!(kt, Type::Int | Type::Str) {
                    return Err(haram(p, "Map keys must be int or string habibi"));
                }
                mk("maplit", &Type::Map(Box::new(kt), Box::new(vt)), items, &sp)
            }
            "at" if matches!(type_of(&self.value(p.kid(0))?), Type::Map(..)) => {
                let base = self.value(p.kid(0))?;
                let Type::Map(k, v) = type_of(&base) else {
                    unreachable!()
                };
                let key = self.expect(p.kid(1), &k)?;
                mk("idx", &v, vec![base, key], &sp)
            }
            "at" => {
                let base = self.value(p.kid(0))?;
                let idx = self.expect(p.kid(1), &Type::Int)?;
                let Type::List(elem) = type_of(&base) else {
                    return Err(haram(
                        p,
                        format!("Cannot index into {}", type_of(&base).show()),
                    ));
                };
                mk("idx", &elem, vec![base, idx], &sp)
            }
            "dot" => {
                let base = self.value(p.kid(0))?;
                let field = p.kid(1).text();
                let ty = type_of(&base);
                if field == "len" && matches!(ty, Type::Str | Type::List(_) | Type::Map(..)) {
                    return Ok(mk(
                        "builtin",
                        &Type::Int,
                        vec![Node::ident("len"), base],
                        &sp,
                    ));
                }
                let Type::Rec(rec) = &ty else {
                    return Err(match ty {
                        Type::Opt(_) => haram(
                            p,
                            format!(
                                "It might be NothingHabibi. Write `wallah .{field}` if you swear"
                            ),
                        ),
                        _ => haram(p, format!("{} has no field '{field}'", ty.show())),
                    });
                };
                let fields = &self.records[rec];
                let Some(i) = fields.iter().position(|f| f.0 == field) else {
                    return Err(haram(p, format!("{rec} has no field '{field}'")));
                };
                let fty = fields[i].1.clone();
                mk("field", &fty, vec![base, Node::int(i as i64)], &sp)
            }
            "await" => {
                let e = self.value(p.kid(0))?;
                let Type::Task(inner) = type_of(&e) else {
                    return Err(haram(p, "Tawakkul only waits for Sabr tasks"));
                };
                mk("await", &inner, vec![e], &sp)
            }
            "parallel" => {
                let mut items = Vec::new();
                let mut elem: Option<Type> = None;
                for k in p.kids() {
                    let mut e = self.expr(k, None)?;
                    if e.tag() == "call" {
                        // Plain calls are run on their own thread too.
                        let r = match type_of(&e) {
                            Type::Task(t) => *t,
                            t => t,
                        };
                        if let Some(callee) = e.kid(1).text().strip_suffix(".0") {
                            if self.funcs.contains_key(callee) {
                                let callee = callee.to_string();
                                self.note_spawn(&callee, k);
                            }
                        }
                        let mut kids = e.kids().to_vec();
                        kids[0] = Type::Task(Box::new(r)).to_node();
                        e = Node::tree("spawn", kids).at(e.span.clone());
                    }
                    let Type::Task(r) = type_of(&e) else {
                        return Err(haram(k, "YallaYalla wants function calls or tasks"));
                    };
                    match &elem {
                        None => elem = Some(*r),
                        Some(t) if *t == *r => {}
                        Some(t) => {
                            return Err(haram(
                                k,
                                format!(
                                    "YallaYalla results must match: {} vs {}",
                                    t.show(),
                                    r.show()
                                ),
                            ))
                        }
                    }
                    items.push(e);
                }
                let ty = match elem {
                    None | Some(Type::Void) => Type::Void,
                    Some(t) => Type::List(Box::new(t)),
                };
                mk("parallel", &ty, items, &sp)
            }
            "call" => self.call(p)?,
            other => return Err(haram(p, format!("Cannot understand '{other}' here"))),
        })
    }

    fn call(&mut self, p: &Node) -> R<Node> {
        let sp = p.span.clone();
        let name = p.kid(0).text().to_string();
        let args = &p.kids()[1..];
        if let Some(fields) = self.records.get(&name).cloned() {
            let mut slots: Vec<Option<Node>> = vec![None; fields.len()];
            for a in args {
                if a.tag() != "kv" {
                    return Err(haram(a, format!("Name your fields: {name}(field: value)")));
                }
                let f = a.kid(0).text();
                let Some(i) = fields.iter().position(|x| x.0 == f) else {
                    return Err(haram(a, format!("{name} has no field '{f}'")));
                };
                let v = self.expect(a.kid(1), &fields[i].1.clone())?;
                if slots[i].replace(v).is_some() {
                    return Err(haram(a, format!("Field '{f}' given twice")));
                }
            }
            let mut out = Vec::new();
            for (i, s) in slots.into_iter().enumerate() {
                match s {
                    Some(v) => out.push(v),
                    None if matches!(fields[i].1, Type::Opt(_)) => {
                        out.push(mk("nil", &fields[i].1, vec![], &sp))
                    }
                    None => {
                        return Err(haram(
                            p,
                            format!("{name} is missing field '{}'", fields[i].0),
                        ))
                    }
                }
            }
            return Ok(mk("new", &Type::Rec(name), out, &sp));
        }
        if let Some(a) = args.iter().find(|a| a.tag() == "kv") {
            return Err(haram(
                a,
                "Named arguments are only for HabibiType constructors",
            ));
        }
        if let Some((_, params, ret)) = self.foreign.get(&name).cloned() {
            let variadic = self.variadic.contains(&name);
            if args.len() < params.len() || (!variadic && args.len() != params.len()) {
                let more = if variadic { "at least " } else { "" };
                return Err(haram(
                    p,
                    format!(
                        "'{name}' wants {more}{} arguments, got {}",
                        params.len(),
                        args.len()
                    ),
                ));
            }
            let mut out = vec![Node::ident(&name)];
            for (a, t) in args.iter().zip(&params) {
                out.push(self.expect(a, t)?);
            }
            // Arguments past the `...`: C promises nothing about their types, so they must be
            // plain C values. Floats are refused because the x86-64 variadic convention
            // needs a vector-register count that the code generator cannot supply.
            for a in &args[params.len()..] {
                let v = self.expr(a, None)?;
                let v = match type_of(&v) {
                    Type::Str => self.coerce(v, &Type::CStr, a)?,
                    Type::Int | Type::Int32 | Type::Bool | Type::Ptr | Type::CStr => v,
                    Type::Nil => self.coerce(v, &Type::Ptr, a)?,
                    t => {
                        return Err(haram(a, format!("A {} cannot go through the `...` of '{name}'. Variadic C calls take int, int32, bool, ptr, cstring and text", t.show())))
                    }
                };
                out.push(v);
            }
            return Ok(mk("fcall", &ret, out, &sp));
        }
        if let Some(f) = self.funcs.get(&name).cloned() {
            if args.len() != f.params.len() {
                return Err(haram(
                    p,
                    format!(
                        "'{name}' wants {} arguments, got {}",
                        f.params.len(),
                        args.len()
                    ),
                ));
            }
            let mut out = vec![Node::sym(&f.sym)];
            for (a, t) in args.iter().zip(&f.params) {
                out.push(self.expect(a, t)?);
            }
            if let Some(me) = self.cur_fn.clone() {
                self.calls.entry(me).or_default().insert(name.clone());
            }
            if f.is_async {
                self.note_spawn(&name, p);
            }
            return Ok(if f.is_async {
                mk("spawn", &Type::Task(Box::new(f.ret)), out, &sp)
            } else {
                mk("call", &f.ret, out, &sp)
            });
        }
        let arity = |lo: usize, hi: usize| {
            if args.len() < lo || args.len() > hi {
                Err(haram(
                    p,
                    format!("'{name}' got the wrong number of arguments"),
                ))
            } else {
                Ok(())
            }
        };
        let mut out = vec![Node::ident(&name)];
        let ret = match name.as_str() {
            "YallaSay" | "Mabrook" => {
                arity(1, 20)?;
                // Several arguments are glued together.
                let mut text: Option<Node> = None;
                for a in args {
                    let v = self.value(a)?;
                    let v = self.to_str(v, a)?;
                    text = Some(match text {
                        None => v,
                        Some(l) => mk("concat", &Type::Str, vec![l, v], &sp),
                    });
                }
                out.extend(text);
                Type::Void
            }
            "TrustButVerify" => {
                arity(1, 2)?;
                out.push(self.expect(&args[0], &Type::Bool)?);
                match args.get(1) {
                    Some(a) => out.push(self.expect(a, &Type::Str)?),
                    None => out.push(mk(
                        "str",
                        &Type::Str,
                        vec![Node::str("you said it was fine")],
                        &sp,
                    )),
                }
                Type::Void
            }
            "Dice" => {
                arity(1, 1)?;
                out.push(self.expect(&args[0], &Type::Int)?);
                Type::Int
            }
            "shout" | "whisper" => {
                arity(1, 1)?;
                out.push(self.expect(&args[0], &Type::Str)?);
                Type::Str
            }
            "has" => {
                arity(2, 2)?;
                let first = self.value(&args[0])?;
                if let Type::Map(k, _) = type_of(&first) {
                    out.push(first);
                    out.push(self.expect(&args[1], &k)?);
                } else {
                    out.push(self.coerce(first, &Type::Str, &args[0])?);
                    out.push(self.expect(&args[1], &Type::Str)?);
                }
                Type::Bool
            }
            "del" | "keys" | "values" => {
                arity(
                    if name == "del" { 2 } else { 1 },
                    if name == "del" { 2 } else { 1 },
                )?;
                let m = self.value(&args[0])?;
                let Type::Map(k, v) = type_of(&m) else {
                    return Err(haram(p, format!("{name} wants a map")));
                };
                out.push(m);
                match name.as_str() {
                    "del" => {
                        out.push(self.expect(&args[1], &k)?);
                        Type::Void
                    }
                    "keys" => Type::List(k),
                    _ => Type::List(v),
                }
            }
            "slice" => {
                arity(3, 3)?;
                out.push(self.expect(&args[0], &Type::Str)?);
                out.push(self.expect(&args[1], &Type::Int)?);
                out.push(self.expect(&args[2], &Type::Int)?);
                Type::Str
            }
            "split" => {
                arity(2, 2)?;
                out.push(self.expect(&args[0], &Type::Str)?);
                out.push(self.expect(&args[1], &Type::Str)?);
                Type::List(Box::new(Type::Str))
            }
            "join" => {
                arity(2, 2)?;
                out.push(self.expect(&args[0], &Type::List(Box::new(Type::Str)))?);
                out.push(self.expect(&args[1], &Type::Str)?);
                Type::Str
            }
            "echo" => {
                arity(2, 2)?;
                out.push(self.expect(&args[0], &Type::Str)?);
                out.push(self.expect(&args[1], &Type::Int)?);
                Type::Str
            }
            "str" => {
                arity(1, 1)?;
                let v = self.value(&args[0])?;
                return self.to_str(v, p);
            }
            "Sawal" => {
                arity(0, 1)?;
                match args.first() {
                    Some(a) => out.push(self.expect(a, &Type::Str)?),
                    None => out.push(mk("str", &Type::Str, vec![Node::str("")], &sp)),
                }
                Type::Str
            }
            "ChillHabibi" => {
                arity(1, 1)?;
                out.push(self.expect(&args[0], &Type::Int)?);
                Type::Void
            }
            "BargainDown" => {
                arity(1, 1)?;
                out.push(self.expect(&args[0], &Type::Float)?);
                Type::Int
            }
            "Naseeb" => {
                arity(0, 0)?;
                Type::Float
            }
            "HabibiComeToPort" => {
                arity(1, 3)?;
                out.push(self.expect(&args[0], &Type::Int)?);
                match args.get(1) {
                    Some(a) => out.push(self.expect(a, &Type::Str)?),
                    None => out.push(mk("str", &Type::Str, vec![Node::str("Ahlan habibi!")], &sp)),
                }
                match args.get(2) {
                    Some(a) => out.push(self.expect(a, &Type::Int)?),
                    None => out.push(mk("int", &Type::Int, vec![Node::int(0)], &sp)),
                }
                Type::Void
            }
            "len" => {
                arity(1, 1)?;
                let v = self.value(&args[0])?;
                if !matches!(type_of(&v), Type::Str | Type::List(_) | Type::Map(..)) {
                    return Err(haram(p, "len wants a string, a list or a map"));
                }
                out.push(v);
                Type::Int
            }
            "push" => {
                arity(2, 2)?;
                let l = self.value(&args[0])?;
                let Type::List(elem) = type_of(&l) else {
                    return Err(haram(p, "push wants a list first"));
                };
                out.push(l);
                out.push(self.expect(&args[1], &elem)?);
                Type::Void
            }
            "toInt" => {
                arity(1, 1)?;
                let a = self.value(&args[0])?;
                if type_of(&a) == Type::Float {
                    // `toInt(2.9)` truncates; it cannot fail.
                    out.push(a);
                } else {
                    out.push(self.expect(&args[0], &Type::Str)?);
                }
                Type::Int
            }
            "eval" => {
                arity(1, 1)?;
                out.push(self.expect(&args[0], &Type::Str)?);
                Type::Void
            }
            "pop" | "clear" | "reverse" | "sort" => {
                arity(1, 1)?;
                let l = self.value(&args[0])?;
                let Type::List(elem) = type_of(&l) else {
                    return Err(haram(p, format!("{name} wants a list")));
                };
                if name == "sort"
                    && !matches!(*elem, Type::Int | Type::Float | Type::Str | Type::Bool)
                {
                    return Err(haram(p, "sort works on lists of int, float, bool or text"));
                }
                out.push(l);
                if name == "pop" {
                    *elem
                } else {
                    Type::Void
                }
            }
            "removeAt" => {
                arity(2, 2)?;
                let l = self.value(&args[0])?;
                let Type::List(elem) = type_of(&l) else {
                    return Err(haram(p, "removeAt wants a list first"));
                };
                out.push(l);
                out.push(self.expect(&args[1], &Type::Int)?);
                *elem
            }
            "insert" => {
                arity(3, 3)?;
                let l = self.value(&args[0])?;
                let Type::List(elem) = type_of(&l) else {
                    return Err(haram(p, "insert wants a list first"));
                };
                out.push(l);
                out.push(self.expect(&args[1], &Type::Int)?);
                out.push(self.expect(&args[2], &elem)?);
                Type::Void
            }
            "extend" => {
                arity(2, 2)?;
                let l = self.value(&args[0])?;
                let ty = type_of(&l);
                if !matches!(ty, Type::List(_)) {
                    return Err(haram(p, "extend wants a list first"));
                }
                out.push(l);
                out.push(self.expect(&args[1], &ty)?);
                Type::Void
            }
            "contains" => {
                arity(2, 2)?;
                let l = self.value(&args[0])?;
                let Type::List(elem) = type_of(&l) else {
                    return Err(haram(p, "contains wants a list first"));
                };
                if !matches!(*elem, Type::Int | Type::Float | Type::Str | Type::Bool) {
                    return Err(haram(
                        p,
                        "contains works on lists of int, float, bool or text",
                    ));
                }
                out.push(l);
                out.push(self.expect(&args[1], &elem)?);
                Type::Bool
            }
            _ if habibi_ir::builtins::is_table_builtin(&name) => {
                let vals = args.iter().map(|a| self.value(a)).collect::<R<Vec<_>>>()?;
                // `indexOf(list, x)` is the list form of the text `indexOf`.
                if name == "indexOf" && vals.len() == 2 {
                    if let Type::List(elem) = type_of(&vals[0]) {
                        if !matches!(*elem, Type::Int | Type::Float | Type::Str | Type::Bool) {
                            return Err(haram(
                                p,
                                "indexOf works on lists of int, float, bool or text",
                            ));
                        }
                        let mut vals = vals.into_iter();
                        out.push(vals.next().expect("two args"));
                        out.push(self.expect(&args[1], &elem)?);
                        return Ok(mk("builtin", &Type::Int, out, &sp));
                    }
                }
                let types: Vec<Type> = vals.iter().map(type_of).collect();
                let want = |b: &habibi_ir::builtins::B| -> Type { from_b(*b) };
                // First overload whose parameters match; an int may stand in for a float.
                let fits = |s: &&habibi_ir::builtins::Spec| {
                    s.params.len() == types.len()
                        && s.params.iter().zip(&types).all(|(b, t)| {
                            let w = want(b);
                            *t == w
                                || (w == Type::Float && *t == Type::Int)
                                || (w == Type::Ptr && *t == Type::Nil)
                        })
                };
                let Some(spec) = habibi_ir::builtins::overloads(&name).find(fits) else {
                    let first = habibi_ir::builtins::overloads(&name)
                        .next()
                        .expect("is_table_builtin");
                    let shown = |ts: &mut dyn Iterator<Item = Type>| {
                        ts.map(|t| t.show()).collect::<Vec<_>>().join(", ")
                    };
                    let have = shown(&mut types.iter().cloned());
                    let wants: Vec<String> = habibi_ir::builtins::overloads(&name)
                        .map(|s| shown(&mut s.params.iter().map(want)))
                        .map(|w| format!("({w})"))
                        .collect();
                    let _ = first;
                    return Err(haram(
                        p,
                        format!(
                            "'{name}' does not take ({have}). It takes {}",
                            wants.join(" or ")
                        ),
                    ));
                };
                for ((v, b), a) in vals.into_iter().zip(spec.params).zip(args) {
                    let w = want(b);
                    out.push(if type_of(&v) == w {
                        v
                    } else {
                        self.coerce(v, &w, a)?
                    });
                }
                spec.ret.map_or(Type::Void, from_b)
            }
            _ => {
                return Err(haram(
                    p,
                    format!("No function called '{name}'. Did you dream it habibi?"),
                ))
            }
        };
        Ok(mk("builtin", &ret, out, &sp))
    }

    fn block(&mut self, p: &Node) -> R<Node> {
        self.scopes.push(HashMap::new());
        let r = self.stmts(p);
        self.scopes.pop();
        r
    }

    fn stmts(&mut self, p: &Node) -> R<Node> {
        let mut out = Vec::new();
        for s in p.kids() {
            match self.stmt(s) {
                Ok(n) => out.push(n),
                // Keep going so one run reports as many sins as possible.
                Err(d) => self.diags.push(d),
            }
        }
        Ok(Node::tree("stmts", out).at(p.span.clone()))
    }

    fn stmt(&mut self, p: &Node) -> R<Node> {
        let sp = p.span.clone();
        let t = |tag: &str, kids: Vec<Node>| Node::tree(tag, kids).at(sp.clone());
        Ok(match p.tag() {
            tag @ ("var" | "const") => {
                let declared = if p.kid(1).is_empty() {
                    None
                } else {
                    Some(self.resolve_type(p.kid(1))?)
                };
                let init = match (&declared, p.kid(2).is_empty()) {
                    (Some(ty), false) => Some(self.expect(p.kid(2), ty)),
                    (None, false) => Some(self.value(p.kid(2))),
                    (_, true) => None,
                };
                let ty = match (&declared, &init) {
                    (Some(t), _) => t.clone(),
                    (None, Some(Ok(e))) => type_of(e),
                    _ => Type::Int,
                };
                if ty == Type::Nil {
                    return Err(haram(
                        p,
                        "NothingHabibi of what? Give a type like `?string`",
                    ));
                }
                let init = match init {
                    Some(r) => r,
                    None => match &ty {
                        Type::Int => Ok(mk("int", &ty, vec![Node::int(0)], &sp)),
                        Type::Float => Ok(mk("flt", &ty, vec![Node::atom(Atom::Float(0.0))], &sp)),
                        Type::Bool => Ok(mk("bool", &ty, vec![Node::int(0)], &sp)),
                        Type::Str => Ok(mk("str", &ty, vec![Node::str("")], &sp)),
                        Type::Opt(_) => Ok(mk("nil", &ty, vec![], &sp)),
                        Type::List(_) => Ok(mk("arr", &ty, vec![], &sp)),
                        Type::Map(..) => Ok(mk("maplit", &ty, vec![], &sp)),
                        _ => Err(haram(p, format!("A {} needs a starting value", ty.show()))),
                    },
                };
                // Declare even when the initializer failed, to avoid follow-up noise.
                let v = self.declare(p.kid(0), ty.clone(), tag == "const")?;
                let kind = if v.global { "global" } else { "local" };
                let def = Node::def(&v.sym).at(p.kid(0).span.clone());
                t(kind, vec![def, Node::ident(tag), ty.to_node(), init?])
            }
            "asgn" => {
                let op = p.kid(0).text().to_string();
                let target = p.kid(1);
                if let Some(v) = self.lookup(target.text()) {
                    if v.constant {
                        return Err(haram(
                            p,
                            format!(
                                "You swore `wallah {}`. A promise is a promise, no reassigning",
                                target.text()
                            ),
                        ));
                    }
                    self.narrowed.remove(&v.sym.clone());
                }
                let lhs = self.expr(target, None)?;
                if !matches!(lhs.tag(), "sym" | "gsym" | "field" | "idx") {
                    return Err(haram(p, "You cannot assign to that"));
                }
                let ty = type_of(&lhs);
                let rhs = if op == "set" {
                    self.expect(p.kid(2), &ty)?
                } else {
                    let combined =
                        Node::tree(&op, vec![target.clone(), p.kid(2).clone()]).at(sp.clone());
                    let combined = if p.kid(2).tag() == "wasta" {
                        let inner = Node::tree(&op, vec![target.clone(), p.kid(2).kid(0).clone()])
                            .at(sp.clone());
                        Node::tree("wasta", vec![inner]).at(sp.clone())
                    } else {
                        combined
                    };
                    self.expect(&combined, &ty)?
                };
                t("asgn", vec![lhs, rhs])
            }
            "discard" => {
                let e = self.expr(p.kid(0), None)?;
                t("discard", vec![e])
            }
            "if" => {
                let mut arms = Vec::new();
                for a in p.kids() {
                    if a.tag() == "else" {
                        arms.push(
                            Node::tree("else", vec![self.block(a.kid(0))?]).at(a.span.clone()),
                        );
                        continue;
                    }
                    let cond = self.expect(a.kid(0), &Type::Bool)?;
                    let added = self.narrow(a.kid(0), a.kid(1));
                    let body = self.block(a.kid(1));
                    if let Some(s) = added {
                        self.narrowed.remove(&s);
                    }
                    arms.push(Node::tree("elif", vec![cond, body?]).at(a.span.clone()));
                }
                t("if", arms)
            }
            "while" => {
                let cond = self.expect(p.kid(0), &Type::Bool)?;
                let added = self.narrow(p.kid(0), p.kid(1));
                self.loops += 1;
                let body = self.block(p.kid(1));
                self.loops -= 1;
                if let Some(s) = added {
                    self.narrowed.remove(&s);
                }
                t("while", vec![cond, body?])
            }
            tag @ ("forrange" | "forin") => {
                let (head, elem) = if tag == "forrange" {
                    (
                        vec![
                            self.expect(p.kid(1), &Type::Int)?,
                            self.expect(p.kid(2), &Type::Int)?,
                        ],
                        Type::Int,
                    )
                } else {
                    let l = self.value(p.kid(1))?;
                    let Type::List(e) = type_of(&l) else {
                        return Err(haram(p, "YallaFor needs a list or a range a..b"));
                    };
                    (vec![l], *e)
                };
                self.scopes.push(HashMap::new());
                let was_main = std::mem::replace(&mut self.in_main, false);
                let var = self.declare(p.kid(0), elem.clone(), true);
                self.in_main = was_main;
                self.loops += 1;
                let body = self.block(p.kids().last().unwrap_or(p));
                self.loops -= 1;
                self.scopes.pop();
                let mut kids = vec![Node::def(&var?.sym), elem.to_node()];
                kids.extend(head);
                kids.push(body?);
                t(tag, kids)
            }
            tag @ ("break" | "continue") => {
                if self.loops == 0 {
                    return Err(haram(
                        p,
                        "Khalas/YallaNext outside a loop. Escape from what?",
                    ));
                }
                t(tag, vec![])
            }
            "return" => {
                let Some(want) = self.ret.0.clone() else {
                    return Err(haram(p, "ReturnHabibi only works inside a HabibiFn"));
                };
                if p.kid(0).is_empty() {
                    if want != Type::Void {
                        return Err(haram(p, format!("ReturnHabibi needs a {}", want.show())));
                    }
                    t("return", vec![Node::empty()])
                } else {
                    if want == Type::Void {
                        return Err(haram(p, "This function promised to return nothing"));
                    }
                    t("return", vec![self.expect(p.kid(0), &want)?])
                }
            }
            "bukra" => t("bukra", vec![p.kid(0).clone()]),
            "raise" => t("raise", vec![self.expect(p.kid(0), &Type::Str)?]),
            "try" => {
                let body = self.block(p.kid(0))?;
                let h = p.kid(1);
                let handler = match h.tag() {
                    "catch" => {
                        self.scopes.push(HashMap::new());
                        let was_main = std::mem::replace(&mut self.in_main, false);
                        let var = if h.kid(0).is_empty() {
                            Ok(None)
                        } else {
                            self.declare(h.kid(0), Type::Str, true).map(Some)
                        };
                        self.in_main = was_main;
                        let b = self.block(h.kid(1));
                        self.scopes.pop();
                        let def = var?.map_or_else(Node::empty, |v| Node::def(&v.sym));
                        Node::tree("catch", vec![def, b?]).at(h.span.clone())
                    }
                    _ => h.clone(),
                };
                let fin = if p.kid(2).is_empty() {
                    Node::empty()
                } else {
                    self.block(p.kid(2))?
                };
                t("try", vec![body, handler, fin])
            }
            other => return Err(haram(p, format!("Unexpected statement '{other}'"))),
        })
    }

    /// `x != NothingHabibi` makes a local `x` non-null inside the body, as long
    /// as the body never reassigns it.
    fn narrow(&mut self, cond: &Node, body: &Node) -> Option<String> {
        if cond.tag() != "neq" {
            return None;
        }
        let (a, b) = (cond.kid(0), cond.kid(1));
        let name = match (a.tag(), b.tag()) {
            (_, "nothing") => a.text(),
            ("nothing", _) => b.text(),
            _ => return None,
        };
        let v = self.lookup(name)?;
        // A function could reassign a mutable global behind our back.
        if (v.global && !v.constant && self.runs_user_code(body)) || assigns(body, name) {
            return None;
        }
        let s = v.sym.clone();
        self.narrowed.insert(s.clone()).then_some(s)
    }

    fn runs_user_code(&self, n: &Node) -> bool {
        matches!(n.tag(), "await" | "parallel")
            || (n.tag() == "call" && self.funcs.contains_key(n.kid(0).text()))
            || n.kids().iter().any(|k| self.runs_user_code(k))
    }

    fn note_spawn(&mut self, callee: &str, at: &Node) {
        let d = haram(at, format!("'{callee}' runs on its own thread but touches a global (a `habibi` declared in Bismillah). Threads and shared variables are a family argument: pass the data in as arguments"));
        self.spawns.push((callee.to_string(), d));
    }

    fn signature(&mut self, f: &Node) -> R<()> {
        let name = f.kid(0).text().to_string();
        if is_builtin(&name)
            || self.records.contains_key(&name)
            || self.funcs.contains_key(&name)
            || self.foreign.contains_key(&name)
        {
            return Err(haram(f.kid(0), format!("'{name}' is already taken")));
        }
        let mut params = Vec::new();
        for p in f.kid(2).kids() {
            params.push(self.resolve_type(p.kid(1))?);
        }
        if params.len() > 50 {
            return Err(haram(
                f,
                "More than 50 parameters? That is not a function, that is a wedding",
            ));
        }
        let ret = if f.kid(3).is_empty() {
            Type::Void
        } else {
            self.resolve_type(f.kid(3))?
        };
        // The module name keeps two files' `helper` apart at link time.
        let sym = if self.module.is_empty() {
            format!("{name}.0")
        } else {
            format!("{name}.0.{}", self.module)
        };
        self.funcs.insert(
            name,
            Func {
                sym,
                params,
                ret,
                is_async: f.kid(1).text() == "async",
            },
        );
        Ok(())
    }

    fn function(&mut self, f: &Node) -> R<Node> {
        let info = self.funcs[f.kid(0).text()].clone();
        self.cur_fn = Some(f.kid(0).text().to_string());
        self.ret = Type_(Some(info.ret.clone()));
        self.scopes = vec![HashMap::new()];
        self.narrowed.clear();
        self.loops = 0;
        let mut params = Vec::new();
        for (p, ty) in f.kid(2).kids().iter().zip(&info.params) {
            let v = self.declare(p.kid(0), ty.clone(), false)?;
            params.push(
                Node::tree("param", vec![Node::def(&v.sym), ty.to_node()]).at(p.span.clone()),
            );
        }
        let body = self.block(f.kid(4))?;
        if info.ret != Type::Void && !always_returns(f.kid(4)) {
            self.diags.push(haram(
                f,
                format!(
                    "'{}' promises a {} but some paths return nothing",
                    f.kid(0).text(),
                    info.ret.show()
                ),
            ));
        }
        Ok(Node::tree(
            "proc",
            vec![
                Node::def(&info.sym).at(f.kid(0).span.clone()),
                f.kid(1).clone(),
                Node::tree("params", params),
                info.ret.to_node(),
                body,
                f.kid(5).clone(),
            ],
        )
        .at(f.span.clone()))
    }
}

pub fn is_builtin(n: &str) -> bool {
    matches!(
        n,
        "YallaSay"
            | "Sawal"
            | "ChillHabibi"
            | "BargainDown"
            | "Naseeb"
            | "HabibiComeToPort"
            | "len"
            | "push"
            | "toInt"
            | "str"
            | "eval"
            | "Mabrook"
            | "TrustButVerify"
            | "Dice"
            | "shout"
            | "whisper"
            | "has"
            | "slice"
            | "split"
            | "join"
            | "echo"
            | "habibiMain"
            | "int"
            | "float"
            | "bool"
            | "string"
            | "void"
    )
}

pub struct Checked {
    /// The typed tree; only meaningful when `diags` has no errors.
    pub tree: Node,
    pub diags: Vec<Diagnostic>,
}

/// `(module niyyah comments (types ...) (procs ...) (main stmts))`
pub fn check(module: &Node) -> Checked {
    check_with(module, &[], false)
}

fn from_b(b: habibi_ir::builtins::B) -> Type {
    use habibi_ir::builtins::B;
    match b {
        B::Int => Type::Int,
        B::Float => Type::Float,
        B::Bool => Type::Bool,
        B::Str => Type::Str,
        B::StrList => Type::List(Box::new(Type::Str)),
        B::IntList => Type::List(Box::new(Type::Int)),
        B::Ptr => Type::Ptr,
    }
}

fn from_ty(t: &habibi_ir::hir::Ty) -> Type {
    use habibi_ir::hir::Ty;
    match t {
        Ty::Int => Type::Int,
        Ty::Int32 => Type::Int32,
        Ty::Float => Type::Float,
        Ty::Float32 => Type::Float32,
        Ty::Bool => Type::Bool,
        Ty::Str => Type::Str,
        Ty::CStr => Type::CStr,
        Ty::Ptr => Type::Ptr,
        Ty::Void => Type::Void,
        Ty::Nil => Type::Nil,
        Ty::Opt(x) => Type::Opt(Box::new(from_ty(x))),
        Ty::List(x) => Type::List(Box::new(from_ty(x))),
        Ty::Map(k, v) => Type::Map(Box::new(from_ty(k)), Box::new(from_ty(v))),
        Ty::Task(x) => Type::Task(Box::new(from_ty(x))),
        Ty::Rec(n) => Type::Rec(n.clone()),
    }
}

/// Check one module. `deps` are the interfaces of everything it imports (transitively);
/// their types and functions are usable as if declared here. A `library` may omit `Bismillah`.
pub fn check_with(module: &Node, deps: &[habibi_ir::hir::Interface], library: bool) -> Checked {
    let direct: Vec<(Option<String>, &habibi_ir::hir::Interface)> =
        deps.iter().map(|d| (None, d)).collect();
    check_module(module, "", deps, &direct, library)
}

/// Like `check_with`, for a module with a name. `deps` are every module reachable through
/// imports (their record types are visible); `direct` are the imports written in this file:
/// `None` puts a module's functions in scope by name, `Some(ns)` behind `ns.`.
/// Functions of modules that are only imported indirectly stay out of scope.
pub fn check_module(
    module: &Node,
    name: &str,
    deps: &[habibi_ir::hir::Interface],
    direct: &[(Option<String>, &habibi_ir::hir::Interface)],
    library: bool,
) -> Checked {
    let mut s = Sem::default();
    s.module = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    for d in deps {
        for (name, fields, _) in &d.records {
            s.records.insert(
                name.clone(),
                fields
                    .iter()
                    .map(|f| (f.name.clone(), from_ty(&f.ty)))
                    .collect(),
            );
        }
    }
    for (alias, d) in direct {
        for (sym, params, ret, is_async) in &d.funcs {
            let fname = sym.split('.').next().unwrap_or(sym).to_string();
            let key = match alias {
                Some(a) => format!("{a}.{fname}"),
                None => fname,
            };
            s.funcs.insert(
                key,
                Func {
                    sym: sym.clone(),
                    params: params.iter().map(|p| from_ty(&p.ty)).collect(),
                    ret: from_ty(ret),
                    is_async: *is_async,
                },
            );
        }
    }
    let decls = module.kid(2);
    let records: Vec<&Node> = decls
        .kids()
        .iter()
        .filter(|d| d.tag() == "record")
        .collect();
    for r in &records {
        let name = r.kid(0).text().to_string();
        if is_builtin(&name) || s.records.insert(name.clone(), Vec::new()).is_some() {
            s.diags
                .push(haram(r, format!("Type '{name}' is already taken")));
        }
    }
    let mut types = Vec::new();
    for r in &records {
        let name = r.kid(0).text().to_string();
        let mut fields: Vec<(String, Type)> = Vec::new();
        for f in &r.kids()[1..] {
            match s.resolve_type(f.kid(1)) {
                Ok(t) if fields.iter().all(|x| x.0 != f.kid(0).text()) => {
                    fields.push((f.kid(0).text().into(), t))
                }
                Ok(_) => s.diags.push(haram(f, "Field declared twice")),
                Err(d) => s.diags.push(d),
            }
        }
        if fields.len() > 60 {
            s.diags
                .push(haram(r, "More than 60 fields? Split this type habibi"));
        }
        let kids = fields
            .iter()
            .map(|(n, t)| Node::tree("fld", vec![Node::ident(n), t.to_node()]));
        types.push(
            Node::tree(
                "record",
                std::iter::once(Node::def(&name)).chain(kids).collect(),
            )
            .at(r.span.clone()),
        );
        s.records.insert(name, fields);
    }
    let mut foreign_nodes = Vec::new();
    for d in decls.kids().iter().filter(|d| d.tag() == "foreign") {
        let name = d.kid(1).text().to_string();
        if is_builtin(&name) || s.records.contains_key(&name) || s.foreign.contains_key(&name) {
            s.diags
                .push(haram(d.kid(1), format!("'{name}' is already taken")));
            continue;
        }
        let mut params = Vec::new();
        let mut ok = true;
        let allowed = |t: &Type| {
            matches!(
                t,
                Type::Int
                    | Type::Int32
                    | Type::Float
                    | Type::Float32
                    | Type::Bool
                    | Type::Ptr
                    | Type::CStr
            )
        };
        for p in d.kid(2).kids() {
            match s.resolve_type(p.kid(1)) {
                Ok(t) if allowed(&t) => params.push(t),
                Ok(t) => {
                    s.diags.push(haram(p, format!("C functions cannot take a {} habibi. Use int, int32, float, float32, bool, ptr or cstring", t.show())));
                    ok = false;
                }
                Err(e) => {
                    s.diags.push(e);
                    ok = false;
                }
            }
        }
        let ret = if d.kid(3).is_empty() {
            Ok(Type::Void)
        } else {
            s.resolve_type(d.kid(3))
        };
        let ret = match ret {
            Ok(t) if allowed(&t) || t == Type::Void => t,
            Ok(t) => {
                s.diags.push(haram(
                    d.kid(3),
                    format!("C functions cannot return a {} habibi", t.show()),
                ));
                continue;
            }
            Err(e) => {
                s.diags.push(e);
                continue;
            }
        };
        if !ok {
            continue;
        }
        let lib = d.kid(0).text().to_string();
        let ptys: Vec<Node> = params.iter().map(|t| t.to_node()).collect();
        foreign_nodes.push(
            Node::tree(
                "fdecl",
                vec![
                    Node::str(&lib),
                    Node::ident(&name),
                    Node::tree("params", ptys),
                    ret.to_node(),
                    d.kid(4).clone(),
                ],
            )
            .at(d.span.clone()),
        );
        if d.kid(4).tag() == "variadic" {
            s.variadic.insert(name.clone());
        }
        s.foreign.insert(name, (lib, params, ret));
    }
    let funcs: Vec<&Node> = decls.kids().iter().filter(|d| d.tag() == "fn").collect();
    let mut ok_funcs = Vec::new();
    for f in funcs {
        match s.signature(f) {
            Ok(()) => ok_funcs.push(f),
            Err(d) => s.diags.push(d),
        }
    }
    // Main goes first so that every global is known inside function bodies.
    let main = module.kid(3);
    let main_body = if main.is_empty() && library {
        Node::leaf("stmts")
    } else if main.is_empty() {
        s.diags.push(Diagnostic::new(
            Level::Wajib,
            module.span.clone(),
            "Missing Bismillah. A program must begin properly",
        ));
        Node::leaf("stmts")
    } else {
        s.in_main = true;
        s.scopes = vec![HashMap::new()];
        let b = s.stmts(main.kid(0)).unwrap_or_else(|_| Node::leaf("stmts"));
        s.in_main = false;
        b
    };
    let mut procs = Vec::new();
    for f in ok_funcs {
        match s.function(f) {
            Ok(n) => procs.push(n),
            Err(d) => s.diags.push(d),
        }
    }
    s.cur_fn = None;
    let spawns = std::mem::take(&mut s.spawns);
    for (callee, d) in spawns {
        let mut seen = HashSet::new();
        let mut todo = vec![callee];
        let mut bad = false;
        while let Some(f) = todo.pop() {
            if !seen.insert(f.clone()) {
                continue;
            }
            bad |= s.touches.contains(&f);
            todo.extend(s.calls.get(&f).into_iter().flatten().cloned());
        }
        if bad {
            s.diags.push(d);
        }
    }
    let tree = Node::tree(
        "module",
        vec![
            module.kid(0).clone(),
            module.kid(1).clone(),
            Node::tree("types", types),
            Node::tree("procs", procs),
            Node::tree("main", vec![main_body]).at(main.span.clone()),
            Node::tree("foreign", foreign_nodes),
        ],
    )
    .at(module.span.clone());
    Checked {
        tree,
        diags: s.diags,
    }
}
