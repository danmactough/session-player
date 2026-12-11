//! The `claude` CLI that Claude Code installs, so analysis uses the user's
//! own sign-in. The transcript goes to the model only on stdin, as data, and
//! `claude` runs with no tools, MCP servers, settings or project files.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};

use super::process::{self, EmptyDir};
use super::{Backend, Call, ModelInfo, Reply, Task};

/// The `claude` command and how to authenticate it.
#[derive(Debug, Clone)]
pub struct ClaudeCli {
    pub bin: PathBuf,
    /// Added to the app's own environment; see `ClaudeCli::new`.
    pub env: Vec<(String, String)>,
    /// The `apiKeyHelper` command from the Claude settings, passed to `claude`.
    pub api_key_helper: Option<String>,
}

impl ClaudeCli {
    /// The installed `claude`, with this process's environment and the Claude settings.
    pub fn find(home: &Path) -> anyhow::Result<ClaudeCli> {
        let bin = super::find_bin("claude", &[home.join(".local/bin/claude"), home.join(".claude/local/claude")])
            .context("Couldn't find the claude command. Install Claude Code and sign in, then try again.")?;
        let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".claude"));
        ClaudeCli::new(bin, super::agent_env(home), &config_dir)
    }

    /// Sets `claude` up as it is in the user's terminal, which an app opened
    /// from the Finder doesn't get: `shell_env` (the login shell's), then the
    /// `env` block and `apiKeyHelper` of the Claude settings in `config_dir`,
    /// which `claude` doesn't read itself here (see `run_in`).
    pub fn new(bin: PathBuf, shell_env: Vec<(String, String)>, config_dir: &Path) -> anyhow::Result<ClaudeCli> {
        let mut env = shell_env;
        let mut api_key_helper: Option<String> = None;
        // settings.local.json overrides settings.json, and settings override the shell.
        for file in ["settings.json", "settings.local.json"] {
            let Ok(text) = std::fs::read_to_string(config_dir.join(file)) else { continue };
            let settings: Value =
                serde_json::from_str(&text).with_context(|| format!("Couldn't read {}", config_dir.join(file).display()))?;
            for (name, value) in settings.get("env").and_then(Value::as_object).into_iter().flatten() {
                let value = match value {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                env.push((name.clone(), value));
            }
            if let Some(h) = settings.get("apiKeyHelper").and_then(Value::as_str) {
                api_key_helper = Some(h.to_string());
            }
        }
        Ok(ClaudeCli { bin, env, api_key_helper })
    }

    /// Whether the settings or shell name credentials of their own: an API
    /// key, a token (an LLM gateway such as LiteLLM), a key helper, or a
    /// cloud provider. A signed-in `claude` would use its sign-in instead, so
    /// these run it in `--bare` mode, which uses only what's configured.
    pub fn configured_credentials(&self) -> bool {
        let value = |name: &str| self.env.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        let set = |name: &str| value(name).is_some_and(|v| !v.is_empty());
        let on = |name: &str| value(name).is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
        self.api_key_helper.is_some()
            || set("ANTHROPIC_API_KEY")
            || set("ANTHROPIC_AUTH_TOKEN")
            || on("CLAUDE_CODE_USE_BEDROCK")
            || on("CLAUDE_CODE_USE_VERTEX")
            || on("CLAUDE_CODE_USE_FOUNDRY")
    }
}

impl Backend for ClaudeCli {
    fn check(&self) -> anyhow::Result<()> { process::check_version(&self.bin, &self.env) }
    fn name(&self) -> &str {
        "claude"
    }

    fn default_model(&self, task: Task) -> &str {
        match task {
            Task::Analyze => "haiku",
            Task::Report => "sonnet",
        }
    }

    /// The aliases `claude --model` takes. 200k tokens is the window `claude` runs them with
    /// unless a `[1m]` suffix asks for more.
    fn models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        Ok([("haiku", "Claude Haiku"), ("sonnet", "Claude Sonnet"), ("opus", "Claude Opus")]
            .into_iter()
            .map(|(id, label)| ModelInfo { id: id.to_string(), label: label.to_string(), context_window: Some(200_000) })
            .collect())
    }

    fn ask(&self, call: &Call) -> anyhow::Result<Reply> {
        let Call { model, system, input, schema, cancel } = *call;
        let cwd = EmptyDir::new("claude")?;
        let mut cmd = Command::new(&self.bin);
        cmd.envs(self.env.iter().cloned())
            .current_dir(&cwd.0)
            .args(["-p", "--model", model, "--output-format", "json"])
            .args(["--json-schema", &schema.to_string()])
            .args(["--tools", "", "--setting-sources", ""])
            .args(["--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence"])
            .args(["--system-prompt", system])
            .args(if self.configured_credentials() { vec!["--bare"] } else { vec![] })
            .args(match &self.api_key_helper {
                Some(helper) => vec!["--settings".to_string(), json!({ "apiKeyHelper": helper }).to_string()],
                None => vec![],
            });
        let out = process::run("claude", cmd, input, cancel)?;
        read_reply(&out, model)
    }
}

/// The reply `claude --output-format json` prints. The first line of each error is what the
/// app shows; the rest, claude's own output, goes to the log.
fn read_reply(out: &process::Output, model: &str) -> anyhow::Result<Reply> {
    let reply: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| anyhow!("claude failed ({}): {}{}", out.status, out.first_error_line(), out.detail()))?;
    if reply.get("is_error").and_then(Value::as_bool) == Some(true) {
        let message = reply.get("result").and_then(Value::as_str).unwrap_or("unknown error");
        bail!("claude reported an error: {message}{}", out.detail());
    }
    let structured = reply
        .get("structured_output")
        .filter(|v| !v.is_null())
        .cloned()
        .ok_or_else(|| anyhow!("claude's reply didn't match the expected format{}", out.detail()))?;
    let model = reply
        .get("modelUsage")
        .and_then(Value::as_object)
        .and_then(|m| m.keys().next().cloned())
        .unwrap_or_else(|| model.to_string());
    Ok(Reply { structured, model })
}
