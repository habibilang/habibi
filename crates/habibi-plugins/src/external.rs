//! Running a plugin executable over the JSON protocol in `habibi_ir::plugin`.
use habibi_ir::{
    diag::Diagnostic,
    hir::HirModule,
    plugin::{PluginRequest, PluginResponse, PROTOCOL_VERSION},
    SourceMap,
};
use std::io::Write;
use std::process::{Command, Stdio};

/// `spec` is a command line: a program and optional arguments, split on
/// whitespace. A bare `*.py` runs under `python3`, a `*.js` under `node`.
pub fn run_external(
    spec: &str,
    module: &HirModule,
    sources: &SourceMap,
    strict_fiqh: bool,
) -> Result<(HirModule, Vec<Diagnostic>), String> {
    let mut parts = spec.split_whitespace();
    let program = parts.next().ok_or("empty --plugin command")?;
    let mut cmd = match program.rsplit('.').next() {
        Some("py") => {
            let mut c = Command::new("python3");
            c.arg(program);
            c
        }
        Some("js") => {
            let mut c = Command::new("node");
            c.arg(program);
            c
        }
        _ => Command::new(program),
    };
    cmd.args(parts)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot run plugin '{spec}': {e}"))?;
    let request = PluginRequest {
        protocol: PROTOCOL_VERSION,
        module: module.clone(),
        sources: sources.clone(),
        strict_fiqh,
    };
    let json = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().expect("piped");
    // Write from a thread so a plugin that answers before reading cannot deadlock us.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&json);
    });
    let out = child
        .wait_with_output()
        .map_err(|e| format!("plugin '{spec}': {e}"))?;
    let _ = writer.join();
    if !out.status.success() {
        return Err(format!("plugin '{spec}' failed with {}", out.status));
    }
    let resp: PluginResponse = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("plugin '{spec}' wrote invalid JSON ({e}). Expected {{\"module\": ..., \"diagnostics\": [...]}}"))?;
    Ok((
        resp.module.unwrap_or_else(|| module.clone()),
        resp.diagnostics,
    ))
}
