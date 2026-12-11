//! The `codex` CLI, so analysis uses the user's own Codex sign-in (ChatGPT or
//! an API key). The transcript goes in on stdin as the user message and the
//! system prompt as developer instructions.
//!
//! Codex has no switch that removes every tool, unlike `claude --tools ""`.
//! Instead each call turns off the features that run commands, read files,
//! search the web or load anything from the user's setup: the shell, code
//! mode (which can call tools from a script), hooks, plugins, apps, MCP
//! servers (through `--ignore-user-config`), memories, skills' instructions
//! and project docs. What's left (apply_patch, a clock, agent messaging)
//! can't read the machine: the sandbox is read-only, the folder is empty and
//! the session is ephemeral, so a spawned agent fails to start.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow, bail};
use serde_json::Value;

use super::process::{self, EmptyDir};
use super::{Backend, Call, ModelInfo, Reply, Task};

/// Features turned off for every call; see the module comment.
const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "code_mode_host",
    "hooks",
    "plugins",
    "apps",
    "browser_use",
    "computer_use",
    "image_generation",
    "view_image",
    "sleep_tool",
    "tool_suggest",
    "memories",
    "goals",
    "multi_agent",
];

#[derive(Debug, Clone)]
pub struct CodexCli {
    pub bin: PathBuf,
    /// Added to the app's own environment.
    pub env: Vec<(String, String)>,
}

impl CodexCli {
    /// The installed `codex`, with this process's environment.
    pub fn find(home: &Path) -> anyhow::Result<CodexCli> {
        let bin = super::find_bin("codex", &[home.join(".local/bin/codex"), home.join(".codex/bin/codex"), home.join(".npm-global/bin/codex")])
            .context("Couldn't find the codex command. Install Codex and sign in, then try again.")?;
        Ok(CodexCli { bin, env: super::agent_env(home) })
    }
}

impl Backend for CodexCli {
    fn check(&self) -> anyhow::Result<()> { process::check_version(&self.bin, &self.env) }
    fn name(&self) -> &str {
        "codex"
    }

    fn default_model(&self, task: Task) -> &str {
        match task {
            Task::Analyze => "gpt-6-luna",
            Task::Report => "gpt-6.2-sol",
        }
    }

    /// The models Codex lists in its own picker, from the catalog it caches in `CODEX_HOME`.
    /// The window is the part Codex lets a conversation use.
    fn models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        let home = self.env.iter().rev().find(|(k, _)| k == "CODEX_HOME").map(|(_, v)| PathBuf::from(v)).filter(|p| !p.as_os_str().is_empty());
        let home = home.unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
        let file = home.join("models_cache.json");
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e).with_context(|| format!("Couldn't read {}", file.display())),
        };
        let cache: Value = serde_json::from_str(&text).with_context(|| format!("Couldn't read {}", file.display()))?;
        Ok(cache
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|m| m.get("visibility").and_then(Value::as_str) != Some("hide"))
            .filter_map(|m| {
                let id = m.get("slug")?.as_str()?.to_string();
                let label = m.get("display_name").and_then(Value::as_str).unwrap_or(&id).to_string();
                let percent = m.get("effective_context_window_percent").and_then(Value::as_u64).unwrap_or(100);
                let context_window = m.get("context_window").and_then(Value::as_u64).map(|w| w * percent / 100);
                Some(ModelInfo { id, label, context_window })
            })
            .collect())
    }

    fn ask(&self, call: &Call) -> anyhow::Result<Reply> {
        let Call { model, system, input, schema, cancel } = *call;
        let cwd = EmptyDir::new("codex")?;
        let schema_file = cwd.0.join("schema.json");
        std::fs::write(&schema_file, strict_schema(schema).to_string())?;
        // A JSON string is also a TOML basic string, which is how `-c` reads its value.
        let instructions = serde_json::to_string(system)?;
        let mut cmd = Command::new(&self.bin);
        cmd.envs(self.env.iter().cloned())
            .current_dir(&cwd.0)
            .args(["exec", "--json", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules"])
            .args(["--sandbox", "read-only", "--model", model])
            .arg("--output-schema")
            .arg(&schema_file)
            .args(["-c", "approval_policy=\"never\"", "-c", "web_search=\"disabled\""])
            .args(["-c", "include_apps_instructions=false", "-c", "include_permissions_instructions=false"])
            .args(["-c", "include_environment_context=false", "-c", "project_doc_max_bytes=0"])
            .args(["-c", &format!("developer_instructions={instructions}")]);
        for feature in DISABLED_FEATURES {
            cmd.args(["--disable", feature]);
        }
        // "-" reads the prompt from stdin.
        cmd.arg("-");
        let out = process::run("codex", cmd, input, cancel)?;
        read_reply(&out, model)
    }
}

/// Reads the events `codex exec --json` prints, one JSON object per line: the
/// answer is the last agent message, and a failed turn carries the error.
pub fn read_reply(out: &process::Output, model: &str) -> anyhow::Result<Reply> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut answer: Option<String> = None;
    let mut failure: Option<String> = None;
    for line in stdout.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else { continue };
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        match event.get("type").and_then(Value::as_str) {
            Some("item.completed") => {
                let item = &event["item"];
                if item.get("type").and_then(Value::as_str) == Some("agent_message") {
                    answer = text(item, "text");
                }
            }
            Some("turn.failed") => failure = event.get("error").and_then(|e| text(e, "message")),
            Some("error") => failure = failure.or_else(|| text(&event, "message")),
            _ => {}
        }
    }
    if let Some(message) = failure {
        bail!("codex reported an error: {message}{}", out.detail());
    }
    let Some(answer) = answer else {
        bail!("codex failed ({}): {}{}", out.status, out.first_error_line(), out.detail());
    };
    let mut structured: Value =
        serde_json::from_str(answer.trim()).map_err(|_| anyhow!("codex's reply didn't match the expected format{}", out.detail()))?;
    drop_nulls(&mut structured);
    // `codex exec` doesn't say which model answered; it is the one asked for, or the call fails.
    Ok(Reply { structured, model: model.to_string() })
}

/// `schema` in the form OpenAI's structured outputs require: every object lists all its
/// properties as required and allows no others. A property that wasn't required may be null
/// instead, and `drop_nulls` removes those nulls from the reply, so the caller gets what its
/// own schema describes.
pub fn strict_schema(schema: &Value) -> Value {
    let mut schema = schema.clone();
    make_strict(&mut schema);
    schema
}

fn make_strict(node: &mut Value) {
    let Some(obj) = node.as_object_mut() else { return };
    if obj.get("properties").is_some_and(Value::is_object) {
        let required: Vec<String> = match obj.get("required") {
            Some(Value::Array(r)) => r.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => vec![],
        };
        let Some(Value::Object(props)) = obj.get_mut("properties") else { unreachable!() };
        for (name, prop) in props.iter_mut() {
            make_strict(prop);
            if !required.contains(name) {
                *prop = serde_json::json!({ "anyOf": [prop.take(), { "type": "null" }] });
            }
        }
        let all: Vec<Value> = props.keys().cloned().map(Value::String).collect();
        obj.insert("required".to_string(), Value::Array(all));
        obj.insert("additionalProperties".to_string(), Value::Bool(false));
    }
    for key in ["items", "anyOf", "oneOf", "allOf"] {
        match obj.get_mut(key) {
            Some(Value::Array(list)) => list.iter_mut().for_each(make_strict),
            Some(item @ Value::Object(_)) => make_strict(item),
            _ => {}
        }
    }
}

/// Removes every null-valued field, at any depth.
pub fn drop_nulls(value: &mut Value) {
    match value {
        Value::Object(obj) => {
            obj.retain(|_, v| !v.is_null());
            obj.values_mut().for_each(drop_nulls);
        }
        Value::Array(list) => list.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}
