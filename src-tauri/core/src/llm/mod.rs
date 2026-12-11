//! The language model behind Analyze and Reports. `generate` and `reports`
//! build prompts and read replies; a `Backend` only sends one prompt and
//! returns JSON that matches a schema. To use something other than Claude,
//! implement `Backend` in a module of its own and return it from
//! `Ctx::backend` (or pass it in `OpenParams::backend`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::runlog;

mod claude_cli;
mod codex_cli;
mod pi_cli;
pub mod process;
pub mod schema_check;
pub use claude_cli::ClaudeCli;
pub use codex_cli::{CodexCli, strict_schema as codex_strict_schema};
pub use pi_cli::{PiCli, parse_model_list as parse_pi_model_list};

/// What a call is for. Each backend picks its own model for each task:
/// Analyze runs once per session, so it suits a small, fast model; a
/// report reads many analyses and suits a stronger one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Analyze,
    Report,
}

/// One prompt. The transcript and notes in `input` are untrusted, so a
/// backend must send them as data (the user message), never as instructions,
/// and must not give the model tools.
pub struct Call<'a> {
    /// A model name or alias the backend understands.
    pub model: &'a str,
    pub system: &'a str,
    pub input: &'a str,
    /// The JSON schema `Reply::structured` must match.
    pub schema: &'a Value,
    /// When set, the backend stops the call and returns `Cancelled`.
    pub cancel: &'a Arc<AtomicBool>,
}

#[derive(Debug)]
pub struct Reply {
    /// The answer, already checked against `Call::schema`.
    pub structured: Value,
    /// The model that answered, such as "claude-haiku-5-5". It is saved as
    /// the author of the analysis, so it names the actual model, not an alias.
    pub model: String,
}

/// A model a backend can run, for the Settings picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// What the backend takes as `Call::model`, such as "haiku" or "ollama-cloud/glm-5.4".
    pub id: String,
    pub label: String,
    /// In tokens, when the backend says.
    pub context_window: Option<u64>,
}

/// The window of `model` in `models`, matched by id, or by the part after "provider/".
pub fn window_in(models: &[ModelInfo], model: &str) -> Option<u64> {
    let found = models.iter().find(|m| m.id == model).or_else(|| models.iter().find(|m| m.id.split_once('/').is_some_and(|(_, id)| id == model)));
    found?.context_window
}

/// The backends Settings can pick, by `Backend::name`.
pub const BACKENDS: &[&str] = &["claude", "codex", "pi"];

/// The context window assumed when neither the user nor the backend gives one, in tokens.
/// Small enough for most current models; a model with less needs the user to set its own.
pub const DEFAULT_CONTEXT_WINDOW: u64 = 200_000;

pub trait Backend: Send + Sync {
    /// A short name for logs and settings, such as "claude".
    fn name(&self) -> &str;
    /// Checks whether the backend's command can start on this machine.
    fn check(&self) -> anyhow::Result<()> { Ok(()) }
    /// The model used for `task` when the user doesn't pick one. Empty means the CLI's own
    /// default.
    fn default_model(&self, task: Task) -> &str;
    fn ask(&self, call: &Call) -> anyhow::Result<Reply>;
    /// The models to offer in Settings. Empty when the backend can't list them.
    fn models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        Ok(vec![])
    }
    /// The model the CLI uses when none is named, for a backend whose default model is empty.
    fn cli_default(&self) -> Option<String> {
        None
    }
    /// The context window of `model` in tokens, when the backend knows it.
    fn context_window(&self, model: &str) -> Option<u64> {
        self.models().ok()?.into_iter().find(|m| m.id == model)?.context_window
    }
}

#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Generation was cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub fn is_cancelled(err: &anyhow::Error) -> bool {
    err.is::<Cancelled>()
}

/// `backend.ask`, with the call's result written to `log` (see `runlog`).
pub fn ask(backend: &dyn Backend, log: Option<&Path>, call: &Call) -> anyhow::Result<Reply> {
    let started = Instant::now();
    let result = backend.ask(call);
    if let Some(log) = log {
        let who = describe(backend, call.model);
        let took = format!("{:.1}s", started.elapsed().as_secs_f64());
        let size = call.input.chars().count();
        let line = match &result {
            Ok(out) => format!(
                "{who}: answered in {took} as {}, {size} characters in\nreply:\n{}",
                out.model,
                runlog::head(&serde_json::to_string_pretty(&out.structured).unwrap_or_default(), runlog::MAX_REPLY)
            ),
            Err(e) if is_cancelled(e) => format!("{who}: cancelled after {took}"),
            Err(e) => format!("{who}: FAILED after {took}, {size} characters in\n{e:#}"),
        };
        runlog::append(log, &line);
    }
    result
}

/// The first `name` on PATH, else the first of `fallbacks` that exists. An app opened from
/// the Finder gets a short PATH, so the install folders are checked too.
pub fn find_bin(name: &str, fallbacks: &[PathBuf]) -> Option<PathBuf> {
    let path = agent_path(&dirs::home_dir().unwrap_or_default(), std::env::var_os("PATH").as_deref());
    let on_path: Vec<PathBuf> = std::env::split_paths(&path).map(|d| d.join(name)).collect();
    on_path.into_iter().chain(fallbacks.iter().cloned()).find(|p| p.is_file())
}

/// Add common user and package-manager installation directories for processes
/// started without a terminal's PATH.
pub fn agent_path(home: &Path, current: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
    let mut paths: Vec<PathBuf> = current.map(std::env::split_paths).into_iter().flatten().collect();
    for path in [
        home.join(".local/bin"),
        home.join(".npm-global/bin"),
        home.join(".fnm/aliases/default/bin"),
        home.join(".volta/bin"),
        home.join(".asdf/shims"),
        home.join(".local/share/mise/shims"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ] {
        if !paths.contains(&path) { paths.push(path); }
    }
    std::env::join_paths(paths).unwrap_or_default()
}

fn agent_env(home: &Path) -> Vec<(String, String)> {
    let mut env: Vec<_> = std::env::vars().filter(|(key, _)| key != "PATH").collect();
    env.push(("PATH".into(), agent_path(home, std::env::var_os("PATH").as_deref()).to_string_lossy().into_owned()));
    env
}

/// "claude --model haiku", or "pi with its default model" when no model is named.
pub fn describe(backend: &dyn Backend, model: &str) -> String {
    if model.is_empty() { format!("{} with its default model", backend.name()) } else { format!("{} --model {model}", backend.name()) }
}
