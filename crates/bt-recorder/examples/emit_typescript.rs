//! Internal migration utility: resolved YAML input -> structured TypeScript output.
//! Usage: cargo run -p bt-recorder --example emit_typescript -- input.yaml output.ts
use std::{fs::OpenOptions, io::Write, path::PathBuf};
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: emit_typescript INPUT_YAML OUTPUT_TS (output must not exist)".into());
    }
    let source = PathBuf::from(&args[0]);
    let output = PathBuf::from(&args[1]);
    if output.exists() {
        return Err(format!(
            "{} exists; refusing to overwrite",
            output.display()
        ));
    }
    let loaded = bt_plan::check(&source);
    if loaded.has_errors() {
        return Err(loaded
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let plan = loaded.plan.ok_or("No valid plan")?;
    let typescript = bt_recorder::typescript::emit(&plan)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .map_err(|e| format!("cannot create {}: {e}", output.display()))?;
    file.write_all(typescript.as_bytes())
        .map_err(|e| e.to_string())?;
    println!(
        "Wrote {} ({} flows). Referenced assets remain relative to the original plan folder; place/copy them beside the output before running.",
        output.display(),
        plan.flows.len()
    );
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
