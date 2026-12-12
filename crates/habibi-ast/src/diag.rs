//! Fiqh-level diagnostics shared by every compiler stage.
use crate::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Wajib,
    Haram,
    Makruh,
    Sunnah,
}

impl Level {
    pub fn is_error(self) -> bool {
        matches!(self, Level::Wajib | Level::Haram)
    }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub level: Level,
    /// Overrides the default label, e.g. `NAZAR DETECTED`.
    pub label: Option<String>,
    pub message: String,
    pub span: Option<Span>,
}

impl Diagnostic {
    pub fn new(level: Level, span: Option<Span>, message: impl Into<String>) -> Self {
        Diagnostic {
            level,
            label: None,
            message: message.into(),
            span,
        }
    }
    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }
    pub fn render(&self, color: bool) -> String {
        let (icon, name, code) = match self.level {
            Level::Wajib => ("📛", "WajibError", "1;35"),
            Level::Haram => ("⛔", "HaramError", "1;31"),
            Level::Makruh => ("⚠️ ", "MakruhWarning", "1;33"),
            Level::Sunnah => ("💡", "SunnahHint", "1;36"),
        };
        let name = self.label.as_deref().unwrap_or(name);
        let head = if color {
            format!("\x1b[{code}m{name}\x1b[0m")
        } else {
            name.to_string()
        };
        let at = match &self.span {
            Some(s) if s.line > 0 => format!("{}:{}:{}: ", s.file, s.line, s.col),
            Some(s) if !s.file.is_empty() => format!("{}: ", s.file),
            _ => String::new(),
        };
        format!("{icon} {at}{head}: {}", self.message)
    }
}
