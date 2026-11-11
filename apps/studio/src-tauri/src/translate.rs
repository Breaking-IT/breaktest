//! One-shot translation of an imported JMeter script (Groovy, BeanShell, JMeter JavaScript)
//! into the plan's JavaScript by the user's own coding-agent CLI.
//!
//! Unlike the chat, the agent gets no tools and no MCP server: it receives the source, the
//! script API and the script's role, and answers with the JavaScript. Studio writes the file
//! itself, and only over the import's untranslated placeholder.

use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The script API the translation must use (the same file the agent server serves).
const SCRIPT_API: &str = include_str!("../../src/lib/bt.d.ts");
/// The first line the importer writes into a script it could not translate.
const PLACEHOLDER: &str = "// Not translated yet.";
const MAX_SOURCE: u64 = 256 * 1024;
const MAX_REPLY: usize = 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(240);

#[derive(Serialize)]
pub struct Translated {
    /// The JavaScript file, relative to the plan, as the plan refers to it.
    pub file: String,
    pub text: String,
}

/// The original script and its JavaScript file, both inside the plan's folder. `original` is
/// the report's path, such as `scripts/login-1a2b3c4d.groovy`.
fn script_paths(plan: &Path, original: &str) -> Result<(PathBuf, PathBuf, String), String> {
    let relative = Path::new(original);
    if !original.starts_with("scripts/") || relative.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("`{original}` is not an imported script of this plan"));
    }
    let stem = original.rsplit_once('.').map(|(stem, _)| stem.trim_end_matches(".jmeter")).ok_or("The script has no extension")?;
    let js = format!("{stem}.js");
    let folder = plan.parent().ok_or("The plan has no folder")?;
    Ok((folder.join(relative), folder.join(&js), js))
}

/// What the script is in the plan, read from the lines above its `file:` reference.
fn role(plan_text: &str, js: &str) -> &'static str {
    let lines: Vec<&str> = plan_text.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let Some(at) = lines.iter().position(|l| {
        let t = l.trim_start().trim_start_matches("- ");
        t.strip_prefix("file:").is_some_and(|v| v.trim().trim_matches(['"', '\'']) == js)
    }) else {
        return "a script (its place in the plan was not found)";
    };
    let mut level = indent(lines[at]);
    for line in lines[..at].iter().rev() {
        if line.trim().is_empty() || indent(line) >= level {
            continue;
        }
        level = indent(line);
        match line.trim_start().trim_start_matches("- ").trim_end() {
            "after:" => return "an `after` hook: it runs once the response arrived, with `response` (JMeter's JSR223 PostProcessor and its `prev`)",
            "before:" => return "a `before` hook: it runs before the request is sent, with `request` (JMeter's JSR223 PreProcessor)",
            "sample:" => return "a `sample` step: its own timed sample, reported through `result` (JMeter's JSR223 Sampler and its `SampleResult`)",
            "steps:" | "flows:" => break,
            _ => {}
        }
    }
    "a `script` step: it runs between requests, with `vars` and no response"
}

fn prompt(language: &str, role: &str, file: &str, source: &str) -> String {
    format!(
        "Translate this JMeter {language} script into JavaScript for BreakTest Engine.\n\n\
The script is {role}.\n\n\
Rules:\n\
- Use only the API declared below and standard JavaScript; there is no Java, `require`, `fetch` or timer.\n\
- JMeter names map to: `vars` → `vars`, `props` → `shared`, `log` → `log` (one message argument, no `{{}}` placeholders; use template strings), \
`prev.getResponseDataAsString()` → `response.body`, `prev.getResponseCode()` → `response.status`, `prev.setSuccessful(false)` / `AssertionResult` → `response.ok = false` with `response.message`, \
`SampleResult` → `result`, Jsoup `select` → `response.select` (elements are `{{ text, html }}`; select inside an element with `response.select(selector, element.html)`), \
JSON parsing → `response.json()` or `JSON.parse`, `ctx.getThreadNum()` → `vu.number`, `ctx.getVariables()` → `vars`.\n\
- Keep the behaviour, the variable names and the log messages; drop imports and Java types.\n\
- If something cannot be translated, keep the closest behaviour and add a `// TODO:` comment saying what differs.\n\
- Reply with only the complete JavaScript file in one ```js code block, nothing else.\n\n\
Script API (TypeScript declarations):\n```ts\n{SCRIPT_API}\n```\n\n\
The {language} source (from `{file}`):\n```{language}\n{source}\n```\n"
    )
}

/// The JavaScript in an agent's reply: its last fenced block, or the whole reply.
fn extract(reply: &str) -> Result<String, String> {
    let mut blocks = Vec::new();
    let mut current: Option<Vec<&str>> = None;
    for line in reply.lines() {
        if line.trim_start().starts_with("```") {
            match current.take() {
                Some(block) => blocks.push(block.join("\n")),
                None => current = Some(Vec::new()),
            }
        } else if let Some(block) = current.as_mut() {
            block.push(line);
        }
    }
    let code = blocks.pop().unwrap_or_else(|| reply.to_owned());
    let code = code.trim();
    if code.is_empty() {
        return Err("The agent returned no JavaScript".into());
    }
    if code.contains("script not translated yet") {
        return Err("The agent returned the untranslated placeholder".into());
    }
    Ok(format!("{code}\n"))
}

fn executable(agent: &str) -> Result<PathBuf, String> {
    if !["codex", "claude"].contains(&agent) {
        return Err("Choose Codex or Claude Code".into());
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|p| p.join(agent))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("`{agent}` was not found on PATH"))
}

/// Runs the agent once, without tools, and returns its final answer.
fn ask(agent: &str, folder: &Path, prompt: &str) -> Result<String, String> {
    let program = executable(agent)?;
    let answer = folder.join(format!(".bt/translation-{}.txt", uuid::Uuid::new_v4()));
    let mut command = Command::new(program);
    match agent {
        "codex" => {
            std::fs::create_dir_all(folder.join(".bt")).map_err(|e| e.to_string())?;
            command.args(["exec", "--skip-git-repo-check", "--ephemeral", "--sandbox", "read-only", "--output-last-message"]).arg(&answer);
        }
        _ => {
            command.args(["-p", "--output-format", "text", "--tools", "", "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"]);
        }
    }
    command.current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|e| format!("cannot start {agent}: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let text = prompt.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.by_ref().take(MAX_REPLY as u64 + 1).read_to_end(&mut buffer);
        buffer
    });
    let err = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stderr.by_ref().take(64 * 1024).read_to_end(&mut buffer);
        buffer
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > TIME_LIMIT {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&answer);
            return Err(format!("{agent} did not answer within {} seconds", TIME_LIMIT.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let _ = writer.join();
    let stdout = out.join().unwrap_or_default();
    let stderr = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
    let reply = if agent == "codex" {
        let text = std::fs::read_to_string(&answer).unwrap_or_default();
        let _ = std::fs::remove_file(&answer);
        text
    } else {
        String::from_utf8_lossy(&stdout).into_owned()
    };
    if !status.success() || reply.trim().is_empty() {
        let detail = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output");
        return Err(format!("{agent} failed: {detail}"));
    }
    if reply.len() > MAX_REPLY {
        return Err(format!("{agent}'s answer is too large"));
    }
    Ok(reply)
}

/// Translates one imported script and writes its JavaScript file, replacing the placeholder.
pub fn translate(plan: &Path, original: &str, language: &str, agent: &str) -> Result<Translated, String> {
    let (source_path, js_path, js) = script_paths(plan, original)?;
    let current = std::fs::read_to_string(&js_path).map_err(|e| format!("cannot read {js}: {e}"))?;
    if !current.starts_with(PLACEHOLDER) {
        return Err(format!("`{js}` is already translated or edited; it was left as it is"));
    }
    if std::fs::metadata(&source_path).map_err(|e| format!("cannot read {original}: {e}"))?.len() > MAX_SOURCE {
        return Err(format!("`{original}` is too large to translate in one request"));
    }
    let source = std::fs::read_to_string(&source_path).map_err(|e| format!("cannot read {original}: {e}"))?;
    let plan_text = std::fs::read_to_string(plan).unwrap_or_default();
    let folder = plan.parent().ok_or("The plan has no folder")?;
    let reply = ask(agent, folder, &prompt(language, role(&plan_text, &js), original, source.trim_end()))?;
    let code = extract(&reply)?;
    let name = if agent == "codex" { "Codex" } else { "Claude Code" };
    let text = format!("// Translated from {} by {name}. Review it, then validate the plan.\n{code}", original.trim_start_matches("scripts/"));
    // Written only if the placeholder is still there, so an edit made meanwhile is kept.
    if std::fs::read_to_string(&js_path).map_err(|e| e.to_string())? != current {
        return Err(format!("`{js}` changed while it was being translated; it was left as it is"));
    }
    std::fs::write(&js_path, &text).map_err(|e| format!("cannot write {js}: {e}"))?;
    Ok(Translated { file: js, text })
}

#[tauri::command]
pub async fn translate_script(plan: String, file: String, language: String, agent: String) -> Result<Translated, String> {
    tauri::async_runtime::spawn_blocking(move || translate(Path::new(&plan), &file, &language, &agent))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "flows:\n  main:\n    steps:\n      - request:\n          url: /a\n          after:\n            - script:\n                file: scripts/log-1.js\n          before:\n            - script:\n                file: \"scripts/pre-2.js\"\n      - sample:\n          name: Login\n          script:\n            file: scripts/login-3.js\n      - script:\n          file: scripts/plain-4.js\n";

    #[test]
    fn role_follows_where_the_plan_uses_the_script() {
        assert!(role(PLAN, "scripts/log-1.js").starts_with("an `after` hook"));
        assert!(role(PLAN, "scripts/pre-2.js").starts_with("a `before` hook"));
        assert!(role(PLAN, "scripts/login-3.js").starts_with("a `sample` step"));
        assert!(role(PLAN, "scripts/plain-4.js").starts_with("a `script` step"));
        assert!(role(PLAN, "scripts/missing.js").contains("not found"));
    }

    #[test]
    fn script_paths_stay_in_the_plans_scripts_folder() {
        let plan = Path::new("/plans/shop/plan.yaml");
        let (source, js, reference) = script_paths(plan, "scripts/log-1.groovy").unwrap();
        assert_eq!(source, Path::new("/plans/shop/scripts/log-1.groovy"));
        assert_eq!(js, Path::new("/plans/shop/scripts/log-1.js"));
        assert_eq!(reference, "scripts/log-1.js");
        assert_eq!(script_paths(plan, "scripts/old-1.jmeter.js").unwrap().2, "scripts/old-1.js");
        for bad in ["../x.groovy", "scripts/../../x.groovy", "/etc/x.groovy", "other/x.groovy"] {
            assert!(script_paths(plan, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn extract_takes_the_last_code_block_and_rejects_placeholders() {
        assert_eq!(extract("Here:\n```js\nlog.info('a');\n```\nDone").unwrap(), "log.info('a');\n");
        assert_eq!(extract("```\nfirst\n```\n```javascript\nsecond\n```").unwrap(), "second\n");
        assert_eq!(extract("vars.put('a', '1');").unwrap(), "vars.put('a', '1');\n");
        assert!(extract("```js\n```").is_err());
        assert!(extract("```js\nfail(\"script not translated yet: x.groovy\");\n```").is_err());
    }

    #[test]
    fn prompt_carries_role_api_and_source() {
        let p = prompt("groovy", "an `after` hook", "scripts/log-1.groovy", "log.info(\"x\")");
        assert!(p.contains("an `after` hook") && p.contains("declare const response") && p.contains("```groovy\nlog.info(\"x\")\n```"));
    }

    /// Runs a real agent: `BT_TRANSLATE_PLAN=/copy/of/plan.yaml BT_TRANSLATE_SCRIPT=scripts/x.groovy
    /// BT_TRANSLATE_AGENT=claude cargo test -p bt-studio live_translation -- --ignored --nocapture`.
    /// It overwrites that copy's placeholder.
    #[test]
    #[ignore]
    fn live_translation() {
        let var = |name| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let done = translate(Path::new(&var("BT_TRANSLATE_PLAN")), &var("BT_TRANSLATE_SCRIPT"), "groovy", &var("BT_TRANSLATE_AGENT")).unwrap();
        println!("{}\n{}", done.file, done.text);
    }

    #[test]
    fn translate_refuses_files_that_are_no_longer_placeholders() {
        let dir = std::env::temp_dir().join(format!("bt-translate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("plan.yaml"), PLAN).unwrap();
        std::fs::write(dir.join("scripts/log-1.groovy"), "log.info('x')\n").unwrap();
        std::fs::write(dir.join("scripts/log-1.js"), "log.info('done by hand');\n").unwrap();
        let error = translate(&dir.join("plan.yaml"), "scripts/log-1.groovy", "groovy", "claude").err().unwrap();
        assert!(error.contains("already translated"), "{error}");
        assert_eq!(std::fs::read_to_string(dir.join("scripts/log-1.js")).unwrap(), "log.info('done by hand');\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
