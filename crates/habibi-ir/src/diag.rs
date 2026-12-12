//! Fiqh-level diagnostics reported by plugins (and carried in the plugin JSON protocol).
use crate::Span;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Severity. `Wajib` and `Haram` stop the build; `Makruh` and `Sunnah` do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Level {
    /// Obligatory is missing (e.g. no Niyyah). Error.
    Wajib,
    /// Forbidden. Error.
    Haram,
    /// Discouraged. Warning.
    Makruh,
    /// Recommended. Hint.
    Sunnah,
}

impl Level {
    pub fn is_error(self) -> bool {
        matches!(self, Level::Wajib | Level::Haram)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Diagnostic {
    pub level: Level,
    /// Replaces the default heading, e.g. `NAZAR DETECTED`.
    #[serde(default)]
    pub label: Option<String>,
    pub message: String,
    #[serde(default)]
    pub span: Option<Span>,
}

impl Diagnostic {
    pub fn new(level: Level, span: Span, message: impl Into<String>) -> Self {
        Diagnostic {
            level,
            label: None,
            message: message.into(),
            span: Some(span),
        }
    }
    /// A diagnostic about the whole module, with no position.
    pub fn global(level: Level, message: impl Into<String>) -> Self {
        Diagnostic {
            level,
            label: None,
            message: message.into(),
            span: None,
        }
    }
    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }
}
