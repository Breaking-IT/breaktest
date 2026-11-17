//! Explicit execution boundary: static checking never evaluates project code.
use std::path::Path;

pub fn load_for_execution(
    path: &Path,
    inputs: &std::collections::HashMap<String, String>,
) -> Result<bt_plan::Loaded, Vec<String>> {
    if !bt_plan::typescript::is_typescript(path) {
        return Ok(bt_plan::check(path));
    }
    let project = bt_plan::typescript::prepare(path)
        .map_err(|errors| errors.iter().map(ToString::to_string).collect::<Vec<_>>())?;
    let json = bt_engine::script::evaluate_project(&project.evaluation_script_with_inputs(
        &inputs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    ))
    .map_err(|error| {
        vec![format!(
            "{}: configuration evaluation failed: {error}",
            path.display()
        )]
    })?;
    project
        .resolve(&json)
        .map_err(|errors| errors.iter().map(ToString::to_string).collect())
}

pub fn pack(
    path: &Path,
    options: &bt_plan::pack::Options,
) -> Result<bt_plan::pack::Packed, bt_plan::pack::Refused> {
    if bt_plan::archive::is_archive(path) {
        return Err(bt_plan::pack::Refused { errors: vec![format!("{} is already an archive", path.display())], warnings: vec![] });
    }
    if let Err(message) = bt_plan::load::refuse_legacy(path) {
        return Err(bt_plan::pack::Refused { errors: vec![message], warnings: vec![] });
    }
    if !bt_plan::typescript::is_typescript(path) {
        return Err(bt_plan::pack::Refused {
            errors: vec![format!("{} is not a TypeScript project ({})", path.display(), bt_plan::typescript::MANIFEST)],
            warnings: vec![],
        });
    }
    let result = (|| -> Result<_, String> {
        // `--params`: the configuration is evaluated with these values, so `env(...)` gives
        // them in the archive. Secrets are never parameters.
        let inputs = crate::parameters::load(options.params.as_deref(), &[])?;
        if inputs.keys().any(|key| key.starts_with("__bt_secret_")) {
            return Err("reserved parameter prefix; secrets are supplied when the archive runs (--secret or --secrets), never packed".into());
        }
        let project = bt_plan::typescript::prepare(path).map_err(|errors| {
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        let json = bt_engine::script::evaluate_project(&project.evaluation_script_with_inputs(&inputs.into_iter().collect()))?;
        let output = options
            .output
            .clone()
            .unwrap_or_else(|| bt_plan::load::resolve(path).with_extension("btz"));
        project.pack_with(&json, &output, options)
    })();
    result.map_err(|error| bt_plan::pack::Refused {
        errors: vec![error],
        warnings: vec![],
    })
}

pub fn init_types(directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let files = [
        ("breaktest.d.ts", include_str!("../../../packages/breaktest/index.d.ts").to_owned()),
        ("native.d.ts", include_str!("../../../packages/breaktest/native.d.ts").to_owned()),
        ("vars.d.ts", bt_plan::typescript::vars_declaration_of(directory)),
        ("tsconfig.json", serde_json::to_string_pretty(&serde_json::json!({
            "compilerOptions":{"target":"ES2022","module":"ESNext","moduleResolution":"Bundler","strict":true,"noEmit":true,"paths":{"breaktest":["./breaktest.d.ts"]}},
            "include":["**/*.ts"],"exclude":["node_modules"]
        })).unwrap()+"\n"),
    ];
    for (name, _) in &files {
        if directory.join(name).exists() {
            return Err(format!(
                "{} already exists; no files were overwritten",
                directory.join(name).display()
            ));
        }
    }
    for (name, text) in files {
        std::fs::write(directory.join(name), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn typecheck(path: &Path) -> Result<(), String> {
    let path = bt_plan::load::resolve(path);
    let root = path.parent().unwrap_or(Path::new("."));
    let config = root
        .ancestors()
        .map(|p| p.join("tsconfig.json"))
        .find(|p| p.is_file())
        .ok_or("No tsconfig.json found; use bt init-types in the project folder")?;
    let root = config.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // The generated declaration of the project's variables follows its code.
    let vars = root.join("vars.d.ts");
    if std::fs::read_to_string(&vars).is_ok_and(|text| text.starts_with(bt_plan::typescript::VARS_MARKER) || text.starts_with(bt_plan::typescript::VARS_MARKER_OLD)) {
        let text = bt_plan::typescript::vars_declaration_of(root);
        if std::fs::read_to_string(&vars).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&vars, text).map_err(|e| format!("{}: {e}", vars.display()))?;
        }
    }
    let local = root.join("node_modules/typescript/bin/tsc");
    let mut command = if local.is_file() {
        let mut command = std::process::Command::new("node");
        command.arg(local);
        command
    } else {
        std::process::Command::new("tsc")
    };
    let status=command.arg("--noEmit").arg("--project").arg(&config).status()
        .map_err(|e|format!("Cannot run TypeScript checking: install typescript in the project (npm install --save-dev typescript) or put tsc on PATH: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("TypeScript checking failed".into())
    }
}
