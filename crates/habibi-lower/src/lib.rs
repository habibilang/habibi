//! habibi-lower: typed HIR -> flat LIR.
//!
//! Lowering for the Rust-native pipeline:
//! * expressions are flattened into typed virtual registers,
//! * exceptions become the thread-local error flag plus branches,
//! * `Sabr` / `YallaYalla` become task thunks run by `hb_spawn`,
//! * Zakat: managed values are reference counted, with releases inserted at
//!   scope ends, statement ends and the single exit of every procedure,
//! * `AjnabiFn` calls become `Callee::Ajnabi`, with strings marshaled to C strings.
//!
//! Conventions the code generator can rely on:
//! * every `Reg` is assigned exactly once and its definition dominates all uses;
//! * mutable variables are `Local` stack slots, zeroed at procedure entry;
//! * the entry point is the exported procedure `main` (returns `I32`);
//! * user procedures are named `fn.<name>`, task thunks `task.<name>`;
//! * `Retain`/`Release` are null-safe.

pub mod coro;
pub mod interp;
mod lower;
pub mod opt;
mod rt;

pub use lower::{lower, Error, Options};
