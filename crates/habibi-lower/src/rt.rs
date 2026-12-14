//! The runtime ABI as seen by generated code: name -> signature.
use habibi_ir::lir::{LTy, Signature};
use LTy::*;

/// Parameter and return types of every `hb_*` function lowering may call.
pub fn sig(name: &str) -> Option<Signature> {
    let (params, ret): (&[LTy], Option<LTy>) = match name {
        "hb_str_lit" => (&[Ptr, I64], Some(Ptr)),
        "hb_str_concat" => (&[Ptr, Ptr], Some(Ptr)),
        "hb_note_store" => (&[Ptr, Ptr], None),
        "hb_str_append" => (&[Ptr, Ptr], Some(Ptr)),
        "hb_str_eq" => (&[Ptr, Ptr], Some(I8)),
        "hb_str_cmp" => (&[Ptr, Ptr], Some(I64)),
        "hb_str_from_int" => (&[I64], Some(Ptr)),
        "hb_str_from_float" => (&[F64], Some(Ptr)),
        "hb_str_from_bool" => (&[I8], Some(Ptr)),
        "hb_str_to_cstr" => (&[Ptr], Some(Ptr)),
        "hb_nothing" => (&[], Some(Ptr)),
        "hb_str_or_nothing" => (&[Ptr], Some(Ptr)),
        "hb_println" | "hb_mabrook" | "hb_bukra" | "hb_distrust" => (&[Ptr], None),
        "hb_read_line" => (&[Ptr], Some(Ptr)),
        "hb_sleep_ms" => (&[I64], None),
        "hb_set_args" => (&[I32, Ptr], None),
        "hb_alloc_record" => (&[I64, I64], Some(Ptr)),
        "hb_alloc_list" => (&[I32], Some(Ptr)),
        "hb_len" => (&[Ptr], Some(I64)),
        "hb_get" => (&[Ptr, I64, I32], Some(I64)),
        "hb_set" => (&[Ptr, I64, I64], None),
        "hb_set_ref" => (&[Ptr, I64, Ptr], None),
        "hb_push" => (&[Ptr, I64], None),
        "hb_push_ref" => (&[Ptr, Ptr], None),
        "hb_list_remove_at" => (&[Ptr, I64], Some(I64)),
        "hb_list_remove_at_f" => (&[Ptr, I64], Some(F64)),
        "hb_list_pop" => (&[Ptr], Some(I64)),
        "hb_list_pop_f" => (&[Ptr], Some(F64)),
        "hb_list_insert" => (&[Ptr, I64, I64], None),
        "hb_list_insert_ref" => (&[Ptr, I64, Ptr], None),
        "hb_list_insert_f" => (&[Ptr, I64, F64], None),
        "hb_list_clear" | "hb_list_reverse" => (&[Ptr], None),
        "hb_list_sort" => (&[Ptr, I64], None),
        "hb_list_extend" => (&[Ptr, Ptr], None),
        "hb_list_index_of" => (&[Ptr, I64, I64], Some(I64)),
        "hb_list_index_of_f" => (&[Ptr, F64, I64], Some(I64)),
        "hb_map_new" => (&[I32, I32], Some(Ptr)),
        "hb_map_get" => (&[Ptr, I64, I64, I32], Some(I64)),
        "hb_map_get_f" => (&[Ptr, I64, I64], Some(F64)),
        "hb_map_set" => (&[Ptr, I64, I64, I64], None),
        "hb_map_set_ref" => (&[Ptr, I64, I64, Ptr], None),
        "hb_map_set_f" => (&[Ptr, I64, I64, F64], None),
        "hb_map_has" => (&[Ptr, I64, I64], Some(I8)),
        "hb_map_len" => (&[Ptr], Some(I64)),
        "hb_map_del" => (&[Ptr, I64, I64], None),
        "hb_map_keys" | "hb_map_values" => (&[Ptr], Some(Ptr)),
        "hb_get_float" => (&[Ptr, I64], Some(F64)),
        "hb_set_float" => (&[Ptr, I64, F64], None),
        "hb_push_float" => (&[Ptr, F64], None),
        "hb_retain" => (&[Ptr], Some(Ptr)),
        "hb_release" => (&[Ptr], None),
        "hb_error_check" => (&[], Some(I8)),
        "hb_error_clear" => (&[], Some(Ptr)),
        "hb_raise" | "hb_error_restore" | "hb_kaffarah_panic" => (&[Ptr], None),
        "hb_relax_skip" | "hb_wasta" | "hb_uncaught" | "hb_report" => (&[], None),
        "hb_spawn" | "hb_spawn_fn" => (&[Ptr, Ptr], Some(Ptr)),
        "hb_spawn_co" => (&[Ptr, Ptr, Ptr], Some(Ptr)),
        "hb_await" | "hb_join" => (&[Ptr], None),
        "hb_serve_port" => (&[I64, Ptr, I64], None),
        "hb_div_int" | "hb_mod_int" => (&[I64, I64], Some(I64)),
        "hb_div_float" => (&[F64, F64], Some(F64)),
        "hb_bargain" => (&[F64], Some(I64)),
        "hb_naseeb" => (&[], Some(F64)),
        "hb_dice" | "hb_to_int" => (&[I64], Some(I64)),
        "hb_upper" | "hb_lower" => (&[Ptr], Some(Ptr)),
        "hb_has" => (&[Ptr, Ptr], Some(I8)),
        "hb_slice" => (&[Ptr, I64, I64], Some(Ptr)),
        "hb_split" | "hb_join_text" => (&[Ptr, Ptr], Some(Ptr)),
        "hb_echo" => (&[Ptr, I64], Some(Ptr)),
        _ => {
            // Table builtins carry their own signature.
            let spec = habibi_ir::builtins::by_rt(name)?;
            let l = |b: &habibi_ir::builtins::B| match b {
                habibi_ir::builtins::B::Int => I64,
                habibi_ir::builtins::B::Float => F64,
                habibi_ir::builtins::B::Bool => I8,
                _ => Ptr,
            };
            return Some(Signature {
                name: name.to_string(),
                params: spec.params.iter().map(l).collect(),
                ret: spec.ret.as_ref().map(l),
            });
        }
    };
    // hb_dice takes an int and hb_to_int takes a string: fix the one outlier.
    let params: Vec<LTy> = if name == "hb_to_int" {
        vec![Ptr]
    } else {
        params.to_vec()
    };
    Some(Signature {
        name: name.to_string(),
        params,
        ret,
    })
}
