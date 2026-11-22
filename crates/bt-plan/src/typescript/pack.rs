//! Packing a resolved project: its plan, sources, maps and assets in one archive.
use super::{Project, hash};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

impl Project {
    /// Packs resolved native data, source files and maps. Listing the archive executes no JS.
    pub fn pack(
        &self,
        evaluated: &str,
        output: &Path,
    ) -> Result<crate::pack::Packed, crate::Error> {
        self.pack_with(evaluated, output, &crate::pack::Options::default())
    }
    /// [`Project::pack`] with `--include` globs and `--include-secrets` from `options`
    /// (`evaluated` is already evaluated with the `--param-file` values; `options.output` is not read).
    pub fn pack_with(
        &self,
        evaluated: &str,
        output: &Path,
        options: &crate::pack::Options,
    ) -> Result<crate::pack::Packed, crate::Error> {
        let mut warnings = Vec::new();
        let mut external = std::collections::BTreeSet::new();
        let loaded = self.resolve(evaluated).map_err(crate::Error::Diagnostics)?;
        let plan =
            serde_json::to_vec_pretty(loaded.plan.as_ref().unwrap()).map_err(|e| e.to_string())?;
        let mut files = BTreeMap::new();
        for module in &self.files {
            files.insert(module.path.clone(), module.source.as_bytes().to_vec());
            files.insert(
                format!("{}.map", module.path),
                module.source_map.as_bytes().to_vec(),
            );
            for asset in &module.assets {
                let path = crate::load::normalise(&self.root.join(asset));
                if !path.starts_with(&self.root) {
                    return Err(format!("asset {asset} escapes project folder").into());
                }
                if let Ok(real) = path.canonicalize()
                    && !real.starts_with(self.root.canonicalize().map_err(|e| e.to_string())?)
                {
                    return Err(format!("asset {asset} symlink escapes project folder").into());
                }
                // `csv(...)` paths: data files, left out with `exclude_data`.
                if options.exclude_data {
                    external.insert(asset.clone());
                    continue;
                }
                let bytes = crate::archive::read(&path).map_err(|e| e.to_string())?;
                files.insert(asset.clone(), bytes.to_vec());
            }
        }
        for reference in &loaded.references {
            if reference.relative.contains("${") {
                return Err(format!(
                    "dynamic resource {} cannot be packed; use a literal project-relative path",
                    reference.relative
                )
                .into());
            }
            let path = crate::load::normalise(&self.root.join(&reference.relative));
            if !path.starts_with(&self.root) {
                return Err(
                    format!("resource {} escapes project folder", reference.relative).into(),
                );
            }
            if !options.include_secrets
                && matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("key" | "pem" | "p12" | "pfx" | "jks")
                )
            {
                return Err(format!(
                    "refusing to embed private-key/certificate resource {} in a TypeScript package",
                    reference.relative
                )
                .into());
            }
            let real = path.canonicalize().map_err(|e| e.to_string())?;
            if !real.starts_with(self.root.canonicalize().map_err(|e| e.to_string())?) {
                return Err(format!(
                    "resource {} symlink escapes project folder",
                    reference.relative
                )
                .into());
            }
            if options.exclude_data && reference.what == "CSV file" {
                external.insert(reference.relative.clone());
                continue;
            }
            files.insert(
                reference.relative.clone(),
                crate::archive::read(&path)
                    .map_err(|e| e.to_string())?
                    .to_vec(),
            );
        }
        for pattern in &options.include {
            crate::pack::include(&self.root, pattern, Some(output), &mut files, &mut warnings)?;
        }
        // A data file an `--include` glob names explicitly is packed after all.
        external.retain(|path| !files.contains_key(path));
        let external: Vec<String> = external.into_iter().collect();
        for (path, bytes) in &files {
            if crate::pack::looks_secret(path, bytes) {
                if !options.include_secrets {
                    return Err(format!(
                        "refusing to embed private-key/certificate material from {path}; pass --include-secrets to pack it"
                    ).into());
                }
                warnings.push(format!("{path} looks like a private key or certificate and is packed (--include-secrets): whoever has the archive has it"));
            }
            if ["breaktest.project.json", "breaktest.resolved.json"].contains(&path.as_str()) {
                return Err(format!("asset {path} collides with reserved package metadata").into());
            }
        }
        let original: Value = serde_json::from_str(evaluated).map_err(|e| e.to_string())?;
        let original_config = original.get("__btProject").unwrap_or(&original);
        let explicit_inputs = original.get("__btInputs").cloned().unwrap_or(json!({}));
        let mut flow_identities = Vec::new();
        fn flow_refs(value: &Value, out: &mut Vec<Value>) {
            match value {
                Value::Object(object) => {
                    if let Some(reference) = object.get("__btFlow")
                        && !out.contains(reference)
                    {
                        out.push(reference.clone());
                    }
                    for child in object.values() {
                        flow_refs(child, out);
                    }
                }
                Value::Array(values) => {
                    for child in values {
                        flow_refs(child, out);
                    }
                }
                _ => {}
            }
        }
        flow_refs(original_config, &mut flow_identities);
        for reference in &mut flow_identities {
            if let Some(module) = reference
                .get("module")
                .and_then(Value::as_str)
                .and_then(|id| self.files.iter().find(|m| m.path == id))
            {
                reference
                    .as_object_mut()
                    .unwrap()
                    .insert("sourceSha256".into(), json!(module.source_sha256));
            }
        }
        let entries: Vec<_> = files.iter().map(|(path, bytes)| {
            let role = if self.files.iter().any(|m| &m.path == path) { "module" } else if path.ends_with(".map") { "sourceMap" } else { "asset" };
            json!({"path":path,"sha256":hash(bytes),"size":bytes.len(),"role":role})
        }).chain(std::iter::once(json!({"path":"breaktest.resolved.json","sha256":hash(&plan),"size":plan.len(),"role":"resolvedConfiguration"}))).collect();
        let metadata = json!({"schemaVersion":1,"requiredSecretBindings":loaded.required_secrets,"apiVersion":"0.1","entryModule":self.entry,"resolvedConfig":serde_json::from_slice::<Value>(&plan).unwrap(),"resolvedConfigurationSha256":hash(&plan),"originalConfigurationSha256":hash(&serde_json::to_vec(original_config).unwrap()),"nonsecretInputsSha256":hash(&serde_json::to_vec(&explicit_inputs).unwrap()),"inputs":explicit_inputs,"flows":flow_identities,"files":entries,"externalData":external});
        files.insert(
            "breaktest.project.json".into(),
            serde_json::to_vec_pretty(&metadata).unwrap(),
        );
        let bytes = crate::archive::write_with_external(
            "breaktest.resolved.json",
            &plan,
            &files,
            env!("CARGO_PKG_VERSION"),
            external.clone(),
        )?;
        let temporary = output.with_extension("btz.part");
        std::fs::write(&temporary, &bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, output).map_err(|e| e.to_string())?;
        Ok(crate::pack::Packed {
            output: output.into(),
            files: std::iter::once("breaktest.resolved.json".into())
                .chain(files.keys().cloned())
                .collect(),
            total_size: plan.len() as u64 + files.values().map(|v| v.len() as u64).sum::<u64>(),
            archive_size: bytes.len() as u64,
            sha256: hash(&bytes),
            warnings,
            external,
        })
    }
}
