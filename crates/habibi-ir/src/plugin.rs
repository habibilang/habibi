//! The external plugin protocol: one JSON request on stdin, one JSON response on stdout.
//!
//! A plugin is any executable. The compiler runs it once per build, writes a
//! [`PluginRequest`] to its stdin, closes stdin and reads a [`PluginResponse`]
//! from its stdout. Anything on stderr is passed through to the user.
//! Exit code 0 means success; anything else fails the build.
use crate::{diag::Diagnostic, hir::HirModule, SourceMap};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PluginRequest {
    /// Always [`PROTOCOL_VERSION`].
    pub protocol: u32,
    /// The program, after sem and the built-in plugins.
    pub module: HirModule,
    /// File names; `Span::file_id` indexes this list.
    pub sources: SourceMap,
    /// `--strict-fiqh` and friends, so plugins can match the user's strictness.
    pub strict_fiqh: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PluginResponse {
    /// The rewritten module. Leave it out to keep the module unchanged.
    #[serde(default)]
    pub module: Option<HirModule>,
    /// Warnings, hints and errors to show the user.
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
}
