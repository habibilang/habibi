use habibi_ast::{
    diag::{Diagnostic, Level},
    Span,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    Punct(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// A line break separates this token from the previous one.
    pub nl: bool,
    pub start: usize,
    pub end: usize,
}

const PUNCT: &[&str] = &[
    "->", "<<", ">>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "..", "{", "}", "(", ")",
    "[", "]", ",", ":", ";", ".", "+", "-", "*", "/", "%", "<", ">", "=", "!", "?", "&", "|", "^",
    "~", "@", "$",
];

/// Every keyword in its canonical spelling. Keywords are not case sensitive:
/// `bismillah`, `BISMILLAH` and `Bismillah` are the same word.
pub const RESERVED: &[&str] = &[
    "Niyyah",
    "Bismillah",
    "Alhamdulillah",
    "habibi",
    "wallah",
    "Halal",
    "Haram",
    "NothingHabibi",
    "WallahuAlam",
    "HabibiFn",
    "ReturnHabibi",
    "CheckHabibi",
    "WaitHabibi",
    "KhalasThen",
    "SabrWhile",
    "YallaFor",
    "Khalas",
    "YallaNext",
    "Inshallah",
    "Astaghfirullah",
    "NoProblemHabibi",
    "YaAllah",
    "Sabr",
    "Tawakkul",
    "YallaYalla",
    "withWasta",
    "AjnabiFn",
    "HabibiType",
    "in",
    "YallaRepeat",
    "Bukra",
    "import",
];

/// Shorter and friendlier spellings. Each one means exactly the same as the keyword it maps to.
pub const ALIASES: &[(&str, &str)] = &[
    // plain English
    ("if", "CheckHabibi"),
    ("elif", "WaitHabibi"),
    ("else", "KhalasThen"),
    ("while", "SabrWhile"),
    ("for", "YallaFor"),
    ("repeat", "YallaRepeat"),
    ("return", "ReturnHabibi"),
    ("break", "Khalas"),
    ("continue", "YallaNext"),
    ("fn", "HabibiFn"),
    ("type", "HabibiType"),
    ("try", "Inshallah"),
    ("catch", "Astaghfirullah"),
    ("ignore", "NoProblemHabibi"),
    ("finally", "Alhamdulillah"),
    ("throw", "YaAllah"),
    ("async", "Sabr"),
    ("await", "Tawakkul"),
    ("parallel", "YallaYalla"),
    ("wasta", "withWasta"),
    ("extern", "AjnabiFn"),
    ("true", "Halal"),
    ("false", "Haram"),
    ("say", "YallaSay"),
    ("Say", "YallaSay"),
    ("Ask", "Sawal"),
    // the fun spellings
    ("IfHabibi", "CheckHabibi"),
    ("OrMaybe", "WaitHabibi"),
    ("ElseHabibi", "KhalasThen"),
    ("GiveBack", "ReturnHabibi"),
    ("Iftar", "Khalas"), // break (the fast)
    ("SkipHabibi", "YallaNext"),
    ("Relax", "ChillHabibi"),
];

/// The canonical keyword for `word`. The plain lowercase words and the core keywords
/// ignore case; the fun spellings (`Say`, `Ask`, `GiveBack`...) must be written as shown.
pub fn canonical(word: &str) -> Option<&'static str> {
    let lower_alias = |a: &&(&str, &str)| {
        a.0.eq_ignore_ascii_case(word) && a.0.bytes().all(|b| b.is_ascii_lowercase())
    };
    ALIASES
        .iter()
        .find(|a| a.0 == word)
        .or_else(|| ALIASES.iter().find(lower_alias))
        .map(|a| a.1)
        .or_else(|| {
            RESERVED
                .iter()
                .find(|k| k.eq_ignore_ascii_case(word))
                .copied()
        })
}

pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<(Span, String)>,
}

pub fn lex(src: &str, file: &str) -> Result<Lexed, Diagnostic> {
    let b = src.as_bytes();
    let (mut i, mut line, mut line_start, mut nl) = (0usize, 1u32, 0usize, true);
    let mut tokens = Vec::new();
    let mut comments = Vec::new();
    loop {
        let span = Span {
            line,
            col: (i - line_start) as u32 + 1,
            file: file.to_string(),
        };
        let Some(&c) = b.get(i) else {
            tokens.push(Token {
                tok: Tok::Eof,
                span,
                nl: true,
                start: i,
                end: i,
            });
            return Ok(Lexed { tokens, comments });
        };
        let err = |m: &str| {
            Diagnostic::new(
                Level::Wajib,
                Some(span.clone()),
                format!("Syntax error: {m}"),
            )
        };
        if c == b'\n' {
            i += 1;
            line += 1;
            line_start = i;
            nl = true;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"//") || (c == b'#') {
            let end = b[i..]
                .iter()
                .position(|&c| c == b'\n')
                .map_or(b.len(), |p| i + p);
            let skip = if c == b'#' { 1 } else { 2 };
            comments.push((span, src[i + skip..end].trim().to_string()));
            i = end;
            continue;
        }
        if b[i..].starts_with(b"/*") {
            let Some(len) = src[i + 2..].find("*/") else {
                return Err(err("unterminated /* comment"));
            };
            let body = &src[i + 2..i + 2 + len];
            comments.push((span, body.trim().to_string()));
            for (k, ch) in b[i..i + len + 4].iter().enumerate() {
                if *ch == b'\n' {
                    line += 1;
                    line_start = i + k + 1;
                    nl = true;
                }
            }
            i += len + 4;
            continue;
        }
        let start = i;
        let tok = if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            Tok::Ident(canonical(word).unwrap_or(word).to_string())
        } else if c.is_ascii_digit() {
            let digits = |i: &mut usize| {
                while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'_') {
                    *i += 1;
                }
            };
            digits(&mut i);
            let float = b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit);
            if float {
                i += 1;
                digits(&mut i);
            }
            let text = src[start..i].replace('_', "");
            if float {
                match text.parse::<f64>() {
                    Ok(f) if f.is_finite() => Tok::Float(f),
                    _ => return Err(err("float literal is too big")),
                }
            } else {
                Tok::Int(
                    text.parse()
                        .map_err(|_| err("integer literal is too big"))?,
                )
            }
        } else if c == b'"' {
            i += 1;
            let mut s = String::new();
            loop {
                let Some(ch) = src[i..].chars().next() else {
                    return Err(err("unterminated string"));
                };
                i += ch.len_utf8();
                match ch {
                    '"' => break,
                    '\n' => return Err(err("unterminated string")),
                    '\\' => {
                        let Some(e) = src[i..].chars().next() else {
                            return Err(err("unterminated string"));
                        };
                        i += e.len_utf8();
                        s.push(match e {
                            'n' => '\n',
                            't' => '\t',
                            'r' => '\r',
                            '"' => '"',
                            '\\' => '\\',
                            _ => return Err(err("unknown escape in string")),
                        });
                    }
                    ch => s.push(ch),
                }
            }
            Tok::Str(s)
        } else if let Some(p) = PUNCT.iter().find(|p| b[i..].starts_with(p.as_bytes())) {
            i += p.len();
            Tok::Punct(p)
        } else {
            let ch = src[i..].chars().next().unwrap_or('?');
            return Err(err(&format!("unexpected character '{ch}'")));
        };
        tokens.push(Token {
            tok,
            span,
            nl,
            start,
            end: i,
        });
        nl = false;
    }
}
