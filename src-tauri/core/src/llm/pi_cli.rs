//! The `pi` CLI, so analysis uses whatever provider and model the user set up
//! in pi. pi runs with `--no-tools` and without skills, context files, prompt
//! templates, MCP or a saved session; the transcript goes in on stdin as the
//! user message. pi's extensions stay loaded, because a provider can come from
//! one (`--no-tools` turns off their tools too).
//!
//! pi can't hold a reply to a JSON schema, so the schema goes in the system
//! prompt and `schema_check` checks the reply. A reply that fails is asked for
//! once more, with what was wrong.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow, bail};
use serde_json::Value;

use super::process::{self, EmptyDir};
use super::{Backend, Call, ModelInfo, Reply, Task, schema_check};

#[derive(Debug, Clone)]
pub struct PiCli {
    pub bin: PathBuf,
    /// Added to the app's own environment.
    pub env: Vec<(String, String)>,
}

impl PiCli {
    /// The installed `pi`, with this process's environment.
    pub fn find(home: &Path) -> anyhow::Result<PiCli> {
        let bin = super::find_bin("pi", &[home.join(".local/bin/pi"), home.join(".npm-global/bin/pi")])
            .context("Couldn't find the pi command. Install pi and set up a model provider, then try again.")?;
        Ok(PiCli { bin, env: super::agent_env(home) })
    }

    fn run(&self, call: &Call, system: &str) -> anyhow::Result<(String, String)> {
        let cwd = EmptyDir::new("pi")?;
        let mut cmd = Command::new(&self.bin);
        cmd.envs(self.env.iter().cloned())
            .current_dir(&cwd.0)
            .args(["-p", "--mode", "json", "--no-tools", "--no-session", "--no-skills", "--no-context-files"])
            .args(["--no-prompt-templates", "--no-mcp", "--no-themes", "--no-approve"])
            .args(["--system-prompt", system]);
        if !call.model.is_empty() {
            cmd.args(["--model", call.model]);
        }
        let out = process::run("pi", cmd, call.input, call.cancel)?;
        read_reply(&out)
    }
}

impl PiCli {
    /// "provider/model" from pi's settings (`PI_CODING_AGENT_DIR`, else `~/.pi/agent`).
    pub fn configured_default(&self) -> Option<String> {
        let dir = self.env.iter().rev().find(|(k, _)| k == "PI_CODING_AGENT_DIR").map(|(_, v)| PathBuf::from(v)).filter(|p| !p.as_os_str().is_empty());
        let dir = dir.unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".pi/agent"));
        let settings: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).ok()?).ok()?;
        let field = |k: &str| settings.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
        Some(match field("defaultProvider") {
            Some(provider) => format!("{provider}/{}", field("defaultModel")?),
            None => field("defaultModel")?.to_string(),
        })
    }
}

impl Backend for PiCli {
    fn check(&self) -> anyhow::Result<()> { process::check_version(&self.bin, &self.env) }
    fn name(&self) -> &str {
        "pi"
    }

    /// Empty: pi uses the default model set in pi, for both tasks.
    fn default_model(&self, _task: Task) -> &str {
        ""
    }

    /// What `pi --list-models` prints: every model of every provider pi knows.
    fn models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        let mut cmd = Command::new(&self.bin);
        cmd.envs(self.env.iter().cloned()).args(["--list-models", "--offline"]);
        let out = process::run("pi", cmd, "", &std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))?;
        if !out.status.success() {
            bail!("pi --list-models failed ({}): {}{}", out.status, out.first_error_line(), out.detail());
        }
        Ok(parse_model_list(&String::from_utf8_lossy(&out.stdout)))
    }

    fn cli_default(&self) -> Option<String> {
        self.configured_default()
    }

    /// An empty model is pi's default model, named in its settings.
    fn context_window(&self, model: &str) -> Option<u64> {
        let model = if model.is_empty() { self.configured_default()? } else { model.to_string() };
        // pi also takes a model id without its provider.
        super::window_in(&self.models().ok()?, &model)
    }

    fn ask(&self, call: &Call) -> anyhow::Result<Reply> {
        let system = format!(
            "{}\n\nReply with one JSON object and nothing else: no prose, no code fence. It must match this JSON schema:\n{}",
            call.system, call.schema
        );
        let (text, model) = self.run(call, &system)?;
        let problem = match parse(&text, call.schema) {
            Ok(structured) => return Ok(Reply { structured, model }),
            Err(problem) => problem,
        };
        let retry = format!(
            "{system}\n\nAn earlier reply to this same message was rejected ({problem}). Reply again, with only the JSON object."
        );
        let (text, model) = self.run(call, &retry)?;
        let structured = parse(&text, call.schema).map_err(|problem| {
            anyhow!("pi's reply didn't match the expected format: {problem}\nreply:\n{}", crate::runlog::head(&text, crate::runlog::MAX_OUTPUT))
        })?;
        Ok(Reply { structured, model })
    }
}

/// The text and model of the last assistant message in the events `pi --mode json` prints.
pub fn read_reply(out: &process::Output) -> anyhow::Result<(String, String)> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let end = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("agent_end"))
        .last();
    let Some(end) = end else {
        bail!("pi failed ({}): {}{}", out.status, out.first_error_line(), out.detail());
    };
    let message = end
        .get("messages")
        .and_then(Value::as_array)
        .and_then(|m| m.iter().rev().find(|m| m.get("role").and_then(Value::as_str) == Some("assistant")))
        .ok_or_else(|| anyhow!("pi's reply had no answer{}", out.detail()))?;
    let field = |k: &str| message.get(k).and_then(Value::as_str).unwrap_or("");
    if !field("errorMessage").is_empty() {
        bail!("pi reported an error: {}{}", field("errorMessage"), out.detail());
    }
    if field("stopReason") == "length" {
        bail!("pi's reply was cut off at the model's output limit. Pick a model that can write longer replies.{}", out.detail());
    }
    let text: String = message
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect();
    let model = match (field("provider"), field("model")) {
        (_, "") => "pi".to_string(),
        ("", model) => model.to_string(),
        (provider, model) => format!("{provider}/{model}"),
    };
    Ok((text, model))
}

/// The JSON object in `text`, which may sit in a code fence or among prose, checked against `schema`.
fn parse(text: &str, schema: &Value) -> Result<Value, String> {
    let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else {
        return Err("it held no JSON object".to_string());
    };
    if end < start {
        return Err("it held no JSON object".to_string());
    }
    let mut value: Value = serde_json::from_str(&text[start..=end]).map_err(|e| format!("it wasn't valid JSON: {e}"))?;
    schema_check::check(schema, &mut value)?;
    Ok(value)
}

/// Reads the table `pi --list-models` prints:
/// `provider  model  context  max-out  thinking  images`, with sizes such as 262.1K or 1M.
pub fn parse_model_list(text: &str) -> Vec<ModelInfo> {
    let size = |s: &str| -> Option<u64> {
        let (number, unit) = match s.chars().last()? {
            'K' | 'k' => (&s[..s.len() - 1], 1_000.0),
            'M' | 'm' => (&s[..s.len() - 1], 1_000_000.0),
            _ => (s, 1.0),
        };
        number.parse::<f64>().ok().map(|n| (n * unit).round() as u64)
    };
    text.lines()
        .skip_while(|line| !line.trim_start().starts_with("provider"))
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            let (provider, model) = (cols.next()?, cols.next()?);
            let id = format!("{provider}/{model}");
            Some(ModelInfo { label: id.clone(), id, context_window: cols.next().and_then(size) })
        })
        .collect()
}
