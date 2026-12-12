//! Tiny command line front end for experiments: link <target> <out> <inputs...> [-l lib]...
use habibi_link::{link, Input, LinkOpts, Target};
fn main() {
    let mut args = std::env::args().skip(1);
    let triple = args.next().expect("target triple");
    let out = args.next().expect("output");
    let target = Target::from_triple(&triple).expect("known triple");
    let mut opts = LinkOpts::new(target, out);
    let mut inputs = vec![];
    while let Some(a) = args.next() {
        if a == "-l" {
            opts.needed_libs.push(args.next().expect("lib"));
        } else {
            inputs.push(Input::from_path(std::path::Path::new(&a)).expect("read input"));
        }
    }
    link(&inputs, &opts).unwrap_or_else(|e| panic!("{e}"));
}
