//! Builtins that are plain calls into the runtime. One row per function: the checker reads
//! the parameter and result types, the lowering reads the runtime symbol. Adding a builtin
//! means adding a row here and an `extern "C" fn hb_*` in `habibi-rt`; no other crate changes.
//!
//! Builtins that depend on a type argument (list operations, maps) are handled in the
//! checker and the lowering directly.

/// The few types a table builtin can mention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum B {
    Int,
    Float,
    Bool,
    Str,
    StrList,
    IntList,
    Ptr,
}

pub struct Spec {
    /// The name in Habibi++ source. Overloads share a name and differ in `params`.
    pub name: &'static str,
    pub params: &'static [B],
    /// `None` for no result.
    pub ret: Option<B>,
    /// The `extern "C"` function in `habibi-rt`.
    pub rt: &'static str,
    /// The runtime may set the pending error; the generated code checks it after the call.
    pub raises: bool,
}

use B::*;

const fn s(
    name: &'static str,
    params: &'static [B],
    ret: Option<B>,
    rt: &'static str,
    raises: bool,
) -> Spec {
    Spec {
        name,
        params,
        ret,
        rt,
        raises,
    }
}

pub const SPECS: &[Spec] = &[
    // ---- process, environment, console
    s("args", &[], Some(StrList), "hb_args", false),
    s("exit", &[Int], None, "hb_exit", false),
    s("env", &[Str], Some(Str), "hb_env", false),
    s("hasEnv", &[Str], Some(Bool), "hb_has_env", false),
    s("print", &[Str], None, "hb_print", false),
    s("eprint", &[Str], None, "hb_eprint", false),
    s("eprintln", &[Str], None, "hb_eprintln", false),
    s("readAll", &[], Some(Str), "hb_read_all", false),
    s("exec", &[Str], Some(Int), "hb_exec", true),
    s("capture", &[Str], Some(Str), "hb_capture", true),
    // ---- time
    s("nowMs", &[], Some(Int), "hb_now_ms", false),
    s("monotonicMs", &[], Some(Int), "hb_monotonic_ms", false),
    // ---- files
    s("readFile", &[Str], Some(Str), "hb_read_file", true),
    s("writeFile", &[Str, Str], None, "hb_write_file", true),
    s("appendFile", &[Str, Str], None, "hb_append_file", true),
    s("fileExists", &[Str], Some(Bool), "hb_file_exists", false),
    s("fileSize", &[Str], Some(Int), "hb_file_size", true),
    s("deleteFile", &[Str], None, "hb_delete_file", true),
    s("makeDir", &[Str], None, "hb_make_dir", true),
    s("listDir", &[Str], Some(StrList), "hb_list_dir", true),
    // ---- sockets (IPv4; the host is a dotted address or a name the system can resolve)
    s("tcpConnect", &[Str, Int], Some(Int), "hb_tcp_connect", true),
    s("tcpListen", &[Int], Some(Int), "hb_tcp_listen", true),
    s("tcpAccept", &[Int], Some(Int), "hb_tcp_accept", true),
    s("fdRead", &[Int, Int], Some(Str), "hb_fd_read", true),
    s("fdWrite", &[Int, Str], Some(Int), "hb_fd_write", true),
    s("fdClose", &[Int], None, "hb_fd_close", false),
    // ---- math
    s("sqrt", &[Float], Some(Float), "hb_sqrt", false),
    s("sin", &[Float], Some(Float), "hb_sin", false),
    s("cos", &[Float], Some(Float), "hb_cos", false),
    s("tan", &[Float], Some(Float), "hb_tan", false),
    s("log", &[Float], Some(Float), "hb_log", false),
    s("exp", &[Float], Some(Float), "hb_exp", false),
    s("floor", &[Float], Some(Float), "hb_floor", false),
    s("ceil", &[Float], Some(Float), "hb_ceil", false),
    s("round", &[Float], Some(Float), "hb_round", false),
    s("pow", &[Float, Float], Some(Float), "hb_pow", false),
    s("truncate", &[Float], Some(Int), "hb_truncate", false),
    s("abs", &[Int], Some(Int), "hb_abs_i", false),
    s("abs", &[Float], Some(Float), "hb_abs_f", false),
    s("min", &[Int, Int], Some(Int), "hb_min_i", false),
    s("min", &[Float, Float], Some(Float), "hb_min_f", false),
    s("max", &[Int, Int], Some(Int), "hb_max_i", false),
    s("max", &[Float, Float], Some(Float), "hb_max_f", false),
    s("toFloat", &[Str], Some(Float), "hb_to_float", true),
    s("toFloat", &[Int], Some(Float), "hb_int_to_float", false),
    s("fixed", &[Float, Int], Some(Str), "hb_fixed", false),
    // ---- text
    s("trim", &[Str], Some(Str), "hb_trim", false),
    s("trimStart", &[Str], Some(Str), "hb_trim_start", false),
    s("trimEnd", &[Str], Some(Str), "hb_trim_end", false),
    s("replace", &[Str, Str, Str], Some(Str), "hb_replace", false),
    s(
        "startsWith",
        &[Str, Str],
        Some(Bool),
        "hb_starts_with",
        false,
    ),
    s("endsWith", &[Str, Str], Some(Bool), "hb_ends_with", false),
    s("indexOf", &[Str, Str], Some(Int), "hb_index_of", false),
    s("byteAt", &[Str, Int], Some(Int), "hb_byte_at", true),
    s("charAt", &[Str, Int], Some(Str), "hb_char_at", true),
    s("runeLen", &[Str], Some(Int), "hb_rune_len", false),
    s("padLeft", &[Str, Int, Str], Some(Str), "hb_pad_left", false),
    s(
        "padRight",
        &[Str, Int, Str],
        Some(Str),
        "hb_pad_right",
        false,
    ),
    s("chr", &[Int], Some(Str), "hb_chr", false),
    s("ord", &[Str], Some(Int), "hb_ord", true),
    // ---- raw memory and pointers, for talking to C
    s("nullPtr", &[], Some(Ptr), "hb_null_ptr", false),
    s("isNull", &[Ptr], Some(Bool), "hb_is_null", false),
    s("ptrOffset", &[Ptr, Int], Some(Ptr), "hb_ptr_offset", false),
    s("allocBytes", &[Int], Some(Ptr), "hb_alloc_bytes", true),
    s("freeBytes", &[Ptr], None, "hb_free_bytes", false),
    s("peekByte", &[Ptr, Int], Some(Int), "hb_peek_byte", false),
    s("peekInt32", &[Ptr, Int], Some(Int), "hb_peek_i32", false),
    s("peekInt", &[Ptr, Int], Some(Int), "hb_peek_i64", false),
    s("peekFloat", &[Ptr, Int], Some(Float), "hb_peek_f64", false),
    s("pokeByte", &[Ptr, Int, Int], None, "hb_poke_byte", false),
    s("pokeInt32", &[Ptr, Int, Int], None, "hb_poke_i32", false),
    s("pokeInt", &[Ptr, Int, Int], None, "hb_poke_i64", false),
    s("pokeFloat", &[Ptr, Int, Float], None, "hb_poke_f64", false),
    s("cstrToStr", &[Ptr], Some(Str), "hb_cstr_to_str", true),
    s("bufFromStr", &[Str], Some(Ptr), "hb_buf_from_str", false),
    s(
        "strFromBuf",
        &[Ptr, Int],
        Some(Str),
        "hb_str_from_buf",
        true,
    ),
    // ---- atomics on a one-slot `[int]` (see channels)
    s(
        "atomicAdd",
        &[IntList, Int, Int],
        Some(Int),
        "hb_atomic_add",
        true,
    ),
    s(
        "atomicLoad",
        &[IntList, Int],
        Some(Int),
        "hb_atomic_load",
        true,
    ),
    s(
        "atomicStore",
        &[IntList, Int, Int],
        None,
        "hb_atomic_store",
        true,
    ),
    s(
        "casInt",
        &[IntList, Int, Int, Int],
        Some(Bool),
        "hb_cas_int",
        true,
    ),
    // ---- threads: waiting politely
    s("sleepMs", &[Int], None, "hb_sleep_ms", false),
    s("yieldNow", &[], None, "hb_yield", false),
    s("backoff", &[Int], None, "hb_backoff", false),
    s("cpuCount", &[], Some(Int), "hb_cpu_count", false),
    s("qSend", &[IntList], Some(Int), "hb_q_send", false),
    s("qSendDone", &[IntList, Int], None, "hb_q_send_done", false),
    s("qRecv", &[IntList], Some(Int), "hb_q_recv", false),
    s("qRecvDone", &[IntList, Int], None, "hb_q_recv_done", false),
    s("qClose", &[IntList], None, "hb_q_close", false),
    s(
        "futexWait",
        &[IntList, Int, Int],
        None,
        "hb_futex_wait",
        false,
    ),
    s(
        "futexWake",
        &[IntList, Int, Int],
        Some(Int),
        "hb_futex_wake",
        false,
    ),
];

/// Overloads of `name` in table order.
pub fn overloads(name: &str) -> impl Iterator<Item = &'static Spec> + '_ {
    SPECS.iter().filter(move |s| s.name == name)
}

pub fn is_table_builtin(name: &str) -> bool {
    SPECS.iter().any(|s| s.name == name)
}

/// The spec whose runtime symbol is `rt`.
pub fn by_rt(rt: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.rt == rt)
}
