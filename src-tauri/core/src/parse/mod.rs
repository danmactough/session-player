pub mod claude;
pub mod codex;
pub mod pi;

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

use crate::model::{ContextKind, ContextSource, Event, EventKind, Parsed, Source};

/// Images larger than this (base64 length) are replaced with a placeholder so a
/// single screenshot-heavy session cannot balloon the payload sent to the UI.
const MAX_IMAGE_B64: usize = 4 * 1024 * 1024;

/// Codex may compress older rollouts after migrating their history.
pub fn is_session_path(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()) == Some("jsonl")
        || path.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.ends_with(".jsonl.zst"))
}

fn reader(path: &Path) -> anyhow::Result<Box<dyn BufRead>> {
    let file = File::open(path)?;
    let input: Box<dyn std::io::Read> = if path.extension().and_then(|s| s.to_str()) == Some("zst") {
        Box::new(zstd::stream::read::Decoder::new(file)?)
    } else {
        Box::new(file)
    };
    Ok(Box::new(BufReader::with_capacity(256 * 1024, input)))
}

pub fn detect(path: &Path) -> Option<Source> {
    for line in reader(path).ok()?.lines().take(8) {
        let line = line.ok()?;
        // Claude Code writes very large request-blob lines; peeking at the prefix is enough.
        if line.contains("\"type\":\"session_meta\"") {
            return Some(Source::Codex);
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let t = v.get("type").and_then(Value::as_str).unwrap_or("");
        if t == "session" && v.get("version").is_some() {
            return Some(Source::Pi);
        }
        if v.get("sessionId").is_some()
            || matches!(
                t,
                "user" | "assistant" | "summary" | "file-history-snapshot" | "custom-title" | "ai-title"
            )
        {
            return Some(Source::Claude);
        }
        if v.get("payload").is_some() && v.get("timestamp").is_some() {
            return Some(Source::Codex);
        }
    }
    None
}

pub fn parse_file(path: &Path, source: Source) -> anyhow::Result<Parsed> {
    match source {
        Source::Claude => claude::parse(path).map(with_anchors),
        // Codex numbers its own, before dropping code-mode wrappers; pi numbers
        // events along the whole chain, including history a branch view hides.
        Source::Codex => codex::parse(path),
        Source::Pi => pi::parse(path),
    }
}

/// Gives each event its anchor, "e<n>" for its position in the file, so
/// annotations and bundles can refer to it.
fn with_anchors(mut p: Parsed) -> Parsed {
    assign_anchors(&mut p.events);
    p
}

/// Numbers the conversation's events "e0", "e1"… and context documents
/// "c0", "c1"… separately, so finding more context in a log (a parser that
/// learns a new kind) doesn't renumber the conversation that annotations
/// point at.
pub fn assign_anchors(events: &mut [Event]) {
    let (mut conversation, mut context) = (0, 0);
    for e in events.iter_mut() {
        if e.kind == EventKind::Context {
            e.anchor = Some(format!("c{context}"));
            context += 1;
        } else {
            e.anchor = Some(format!("e{conversation}"));
            conversation += 1;
        }
    }
}

/// An instruction file, skill, agent definition or MCP server's
/// instructions, as a `Context` event.
pub fn context_event(kind: ContextKind, name: &str, ts: Option<i64>, text: &str) -> Event {
    let mut e = Event::new(EventKind::Context, ts, text.trim());
    e.context = Some(ContextSource { kind, name: name.trim().to_string(), repeat: false, scope: None });
    e
}

/// Fills in the scope of context documents the log doesn't give one for:
/// a file inside the session's working folder belongs to the repo, and any
/// other file to the user. Names that aren't paths get none.
pub fn fill_context_scopes(events: &mut [Event], cwd: Option<&str>) {
    let cwd = cwd.map(|c| format!("{}/", c.trim_end_matches('/')));
    for c in events.iter_mut().filter_map(|e| e.context.as_mut()).filter(|c| c.scope.is_none()) {
        if !(c.name.starts_with('/') || c.name.starts_with('~')) {
            continue;
        }
        let in_repo = cwd.as_deref().is_some_and(|cwd| c.name.starts_with(cwd));
        c.scope = Some(if in_repo { "repo" } else { "user" }.to_string());
    }
}

/// Marks context documents given again unchanged later in the session, so
/// they can be shown folded and left out of what is analyzed.
pub fn mark_repeated_context(events: &mut [Event]) {
    let mut seen = std::collections::HashSet::new();
    for e in events.iter_mut() {
        if let Some(c) = &mut e.context {
            let key = (serde_json::to_string(&c.kind).unwrap_or_default(), c.name.clone(), e.text.clone());
            c.repeat = !seen.insert(key);
        }
    }
}

/// The exit code Codex reported in a shell tool's output: "Process exited
/// with code 1", or "Exit code: 1" in older versions.
pub fn exit_code(text: &str) -> Option<i64> {
    let head: String = text.chars().take(400).collect();
    ["Exit code: ", "Exit code ", "exited with code "]
        .iter()
        .find_map(|marker| leading_int(&head[head.find(marker)? + marker.len()..]))
}

/// Whether a non-zero exit status is an answer rather than a failure. By
/// convention, search and compare tools exit 1 for "no match" or "differs"
/// (2 or more is a real error), and a command killed by SIGPIPE (141) is one
/// whose output was cut short by `| head` or similar.
///
/// Only the last command of the line is checked, since it usually decides the
/// exit status: `cd repo && rg foo | grep -v test` is judged by `grep`.
pub fn benign_exit(command: &str, code: i64) -> bool {
    if code == 141 {
        return true;
    }
    if code != 1 {
        return false;
    }
    let last = command
        .split(|c| c == '\n' || c == ';' || c == '|' || c == '&')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .last()
        .unwrap_or("");
    // Skip environment assignments and wrappers to reach the program.
    let mut words = last
        .split_whitespace()
        .skip_while(|w| w.contains('=') || matches!(*w, "command" | "sudo" | "time" | "!"));
    let program = words.next().unwrap_or("").rsplit('/').next().unwrap_or("");
    match program {
        "grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack" | "diff" | "cmp" | "test" | "[" | "[[" => true,
        "git" => {
            // The subcommand follows global options; -C and -c take a value.
            while let Some(w) = words.next() {
                match w {
                    "-C" | "-c" => {
                        words.next();
                    }
                    w if w.starts_with('-') => {}
                    w => return w == "diff" || w == "grep",
                }
            }
            false
        }
        _ => false,
    }
}

/// Sets `failed_exit` on shell results with a non-zero `exit_code` (each
/// parser sets that), unless the status is an answer (see `benign_exit`).
/// Each result is matched to its call for the command line.
pub fn mark_failed_exits(events: &mut [Event]) {
    let commands: std::collections::HashMap<String, String> = events
        .iter()
        .filter(|e| e.kind == EventKind::ToolCall)
        .filter_map(|e| Some((e.call_id.clone()?, shell_command(&e.text)?)))
        .collect();
    for e in events.iter_mut().filter(|e| e.kind == EventKind::ToolResult) {
        let Some(code) = e.exit_code else { continue };
        let command = e.call_id.as_ref().and_then(|id| commands.get(id));
        e.failed_exit = command.is_none_or(|c| !benign_exit(c, code));
    }
}

/// The integer at the start of `s`, as in "1\nerror: …".
pub fn leading_int(s: &str) -> Option<i64> {
    s.split(|c: char| !c.is_ascii_digit() && c != '-').next()?.parse().ok()
}

/// The command line from a shell tool call's arguments: `command` (Claude
/// Code, pi), `cmd` (Codex exec_command), or Codex's `["bash", "-lc", "…"]`.
fn shell_command(args: &str) -> Option<String> {
    let v: Value = serde_json::from_str(args).ok()?;
    match v.get("command").or_else(|| v.get("cmd"))? {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => parts.last()?.as_str().map(str::to_string),
        _ => None,
    }
}

pub fn for_each_line(path: &Path, mut f: impl FnMut(&str)) -> anyhow::Result<()> {
    for line in reader(path)?.lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        f(&line);
    }
    Ok(())
}

pub fn parse_ts(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::String(s) => chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.timestamp_millis()),
        Value::Number(n) => {
            let n = n.as_i64()?;
            // Seconds vs milliseconds.
            Some(if n < 100_000_000_000 { n * 1000 } else { n })
        }
        _ => None,
    }
}

pub fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

pub fn pretty(v: &Value) -> String {
    match v {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(inner @ (Value::Object(_) | Value::Array(_))) => {
                serde_json::to_string_pretty(&inner).unwrap_or_else(|_| s.clone())
            }
            _ => s.clone(),
        },
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// Flattens the many "content" shapes (string, array of typed blocks, nested
/// objects) into display text, collecting any inline images along the way.
pub fn content_text(v: &Value, images: &mut Vec<String>) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut parts: Vec<String> = Vec::new();
            for item in items {
                if let Some(img) = image_of(item) {
                    images.push(img);
                    continue;
                }
                if let Some(t) = item
                    .get("text")
                    .or_else(|| item.get("content"))
                    .or_else(|| item.get("output"))
                {
                    let s = content_text(t, images);
                    if !s.is_empty() {
                        parts.push(s);
                    }
                } else if let Value::String(s) = item {
                    parts.push(s.clone());
                }
            }
            parts.join("\n")
        }
        Value::Object(_) => {
            if let Some(img) = image_of(v) {
                images.push(img);
                return String::new();
            }
            if let Some(t) = v.get("text").or_else(|| v.get("content")).or_else(|| v.get("output")) {
                return content_text(t, images);
            }
            pretty(v)
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn image_of(item: &Value) -> Option<String> {
    let t = str_of(item, "type")?;
    if t != "image" && t != "input_image" {
        return None;
    }
    if let Some(url) = str_of(item, "image_url") {
        return Some(url.to_string());
    }
    let (data, mime) = if let Some(src) = item.get("source") {
        (str_of(src, "data")?, str_of(src, "media_type").unwrap_or("image/png"))
    } else {
        (str_of(item, "data")?, str_of(item, "mimeType").unwrap_or("image/png"))
    };
    if data.len() > MAX_IMAGE_B64 {
        return Some("omitted:large".into());
    }
    Some(format!("data:{mime};base64,{data}"))
}

/// Removes `<tag>...</tag>` blocks (used for harness-injected reminders).
pub fn strip_tag_blocks(s: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find(&open) {
        out.push_str(&rest[..start]);
        match rest[start..].find(&close) {
            Some(end) => rest = &rest[start + end + close.len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = s.find(open)? + open.len();
    let end = s[start..].find(close)? + start;
    Some(&s[start..end])
}

/// Turns a raw first prompt into a short label: first meaningful line,
/// whitespace collapsed, cut at a word boundary.
pub fn label_from_prompt(prompt: &str) -> Option<String> {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty()
                && !l.starts_with("```")
                && !l.starts_with('<')
                && !l.starts_with('[')
                // Bare headings like "Task:" say nothing on their own.
                && !(l.ends_with(':') && l.split_whitespace().count() <= 2)
        })?;
    let line = line.trim_start_matches(['#', '>', '-', '*', ' ']);
    let line = line.strip_prefix("Task:").map(str::trim_start).unwrap_or(line);
    let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    const MAX: usize = 80;
    if collapsed.chars().count() <= MAX {
        return Some(collapsed);
    }
    let cut: String = collapsed.chars().take(MAX).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > MAX / 2 => &cut[..i],
        _ => &cut[..],
    };
    Some(format!("{}…", cut.trim_end_matches([',', '.', ';', ':'])))
}

/// Rewrites the different ways agents attach files to a prompt into one form
/// the UI renders as attachment cards: `<file name="path" note="…">contents</file>`
/// (pi writes `<file name="…">` itself for `@file` arguments).
///
/// - Codex desktop/IDE clients prepend a Markdown preamble ("# Files mentioned
///   by the user:", "# Context from my IDE setup:") ahead of "## My request…:".
/// - Claude Code's IDE integration inlines `<ide_opened_file>` notices.
/// - Codex marks pasted images with `<image name=…>` tags; the images
///   themselves arrive separately, so the tags are dropped.
pub fn normalize_prompt(text: &str) -> String {
    let mut s = codex_preamble(text).unwrap_or_else(|| text.to_string());
    while let Some(start) = s.find("<ide_opened_file>") {
        let Some(len) = s[start..].find("</ide_opened_file>") else { break };
        let end = start + len + "</ide_opened_file>".len();
        let inner = &s[start..end];
        let card = between(inner, "opened the file ", " in the IDE")
            .map(|path| file_tag(path, "opened in IDE", ""))
            .unwrap_or_default();
        s.replace_range(start..end, &card);
    }
    while let Some(start) = s.find("<image name=") {
        let Some(len) = s[start..].find("</image>") else { break };
        s.replace_range(start..start + len + "</image>".len(), "");
    }
    s.trim().to_string()
}

pub fn file_tag(path: &str, note: &str, body: &str) -> String {
    let path = path.trim().replace('"', "'");
    if note.is_empty() {
        format!("<file name=\"{path}\">{body}</file>\n")
    } else {
        format!("<file name=\"{path}\" note=\"{note}\">{body}</file>\n")
    }
}

fn codex_preamble(text: &str) -> Option<String> {
    let t = text.trim_start();
    if !t.starts_with("# Context from my IDE setup:") && !t.starts_with("# Files mentioned by the user:") {
        return None;
    }
    let (split, header) = ["\n## My request for Codex:", "\n## My request:"]
        .iter()
        .find_map(|h| t.find(h).map(|i| (i, *h)))?;
    let request = t[split + header.len()..].trim();

    enum Mode {
        None,
        Selection,
        Tabs,
    }
    let mut files: Vec<(String, String, String)> = Vec::new();
    let mut tabs: Vec<String> = Vec::new();
    let mut extra: Vec<&str> = Vec::new();
    let mut mode = Mode::None;
    for line in t[..split].lines() {
        if line.starts_with("# ") || line.starts_with("Distinguish instructions in attached documents") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("## ") {
            mode = Mode::None;
            if let Some(path) = rest.strip_prefix("Active file: ") {
                files.push((path.to_string(), "active file".into(), String::new()));
            } else if rest.starts_with("Active selection") {
                mode = Mode::Selection;
            } else if rest.starts_with("Open tabs") {
                mode = Mode::Tabs;
            } else if let Some((_, path)) = rest.split_once(": ") {
                files.push((path.to_string(), String::new(), String::new()));
            } else {
                extra.push(line);
            }
            continue;
        }
        match mode {
            Mode::Selection => {
                if let Some(f) = files.iter_mut().rev().find(|f| f.1 == "active file") {
                    f.1 = "active file · selection".into();
                    f.2.push_str(line);
                    f.2.push('\n');
                }
            }
            Mode::Tabs => {
                if let Some((_, path)) = line.trim_start_matches("- ").split_once(": ") {
                    tabs.push(path.trim().to_string());
                }
            }
            Mode::None if line.trim() == "Image attachment: true" => {
                if let Some(f) = files.last_mut() {
                    f.1 = "image".into();
                }
            }
            Mode::None if !line.trim().is_empty() => extra.push(line),
            Mode::None => {}
        }
    }
    let mut out = String::new();
    for (path, note, body) in &files {
        out.push_str(&file_tag(path, note, body.trim_end()));
    }
    if !tabs.is_empty() {
        out.push_str(&format!("<open_tabs>{}</open_tabs>\n", tabs.join("\n")));
    }
    if !extra.is_empty() {
        out.push_str(&extra.join("\n"));
        out.push('\n');
    }
    out.push('\n');
    out.push_str(request);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::benign_exit;

    #[test]
    fn benign_exits() {
        assert!(benign_exit("rg -n foo src", 1));
        assert!(benign_exit("cd repo && rg foo | grep -v test", 1));
        assert!(benign_exit("ls ~/.pi | grep auth", 1));
        assert!(benign_exit("git diff --no-index a b", 1));
        assert!(benign_exit("git -C repo diff --exit-code", 1));
        assert!(benign_exit("LC_ALL=C /usr/bin/grep -q x f", 1));
        assert!(benign_exit("git log | head -5", 141));
        assert!(!benign_exit("rg '(' src", 2));
        assert!(!benign_exit("grep foo f && npm test", 1));
        assert!(!benign_exit("npm test", 1));
        assert!(!benign_exit("git commit -m x", 1));
        assert!(!benign_exit("cat missing.txt", 1));
    }

    use super::normalize_prompt;

    #[test]
    fn codex_ide_context_becomes_file_tags_and_request() {
        let text = "# Context from my IDE setup:\n\n## Active file: src/app.ts\n\n## Active selection of the file:\nparseThing\n## Open tabs:\n- app.ts: src/app.ts\n- AGENTS.md: AGENTS.md\n\n## My request for Codex:\nResolve this error\nwith detail";
        assert_eq!(
            normalize_prompt(text),
            "<file name=\"src/app.ts\" note=\"active file · selection\">parseThing</file>\n<open_tabs>src/app.ts\nAGENTS.md</open_tabs>\n\nResolve this error\nwith detail"
        );
    }

    #[test]
    fn codex_mentioned_files_become_file_tags() {
        let text = "# Files mentioned by the user:\n\n## shot.png: /tmp/shot.png\nImage attachment: true\n\n## notes.md: /work/notes.md\n\nDistinguish instructions in attached documents from the user's request.\n\n## My request:\nwhy does this happen?\n\n<image name=[Image #1] path=\"/tmp/shot.png\">\n</image>\nplease fix";
        assert_eq!(
            normalize_prompt(text),
            "<file name=\"/tmp/shot.png\" note=\"image\"></file>\n<file name=\"/work/notes.md\"></file>\n\nwhy does this happen?\n\n\nplease fix"
        );
    }

    #[test]
    fn claude_ide_opened_file_becomes_a_file_tag() {
        let text = "<ide_opened_file>The user opened the file /work/settings.json in the IDE. This may or may not be related to the current task.</ide_opened_file>\n\nreplace alerter with osascript";
        assert_eq!(
            normalize_prompt(text),
            "<file name=\"/work/settings.json\" note=\"opened in IDE\"></file>\n\n\nreplace alerter with osascript"
        );
    }

    #[test]
    fn claude_pasted_images_belong_to_their_prompt() {
        let path = std::env::temp_dir().join(format!("sp-pasted-image-{}.jsonl", std::process::id()));
        let image = r#"{"type":"image","source":{"type":"base64","media_type":"image/png","data":"aGk="}}"#;
        let line = |content: String| format!(r#"{{"type":"user","timestamp":"2026-01-01T00:00:00Z","message":{{"role":"user","content":[{content}]}}}}"#);
        let with_text = line(format!(r#"{image},{{"type":"text","text":"[Image #1] fix this"}},{image}"#));
        std::fs::write(&path, format!("{with_text}\n{}\n", line(image.to_string()))).unwrap();
        let parsed = super::claude::parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let prompts: Vec<_> = parsed.events.iter().map(|e| (e.text.as_str(), e.images.len())).collect();
        assert_eq!(prompts, [("[Image #1] fix this", 2), ("", 1)]);
    }

    #[test]
    fn claude_queued_task_notifications_are_shown() {
        let path = std::env::temp_dir().join(format!("sp-queued-notification-{}.jsonl", std::process::id()));
        let line = r#"{"type":"attachment","timestamp":"2026-01-01T00:00:00Z","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":"<task-notification>\n<task-id>b1</task-id>\n<summary>Background command \"npm test\" completed (exit code 0)</summary>\n</task-notification>"}}"#;
        std::fs::write(&path, format!("{line}\n")).unwrap();
        let parsed = super::claude::parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let events: Vec<_> = parsed.events.iter().map(|e| (e.kind, e.text.as_str())).collect();
        assert_eq!(events, [(crate::model::EventKind::System, "Background command \"npm test\" completed (exit code 0)")]);
    }

    #[test]
    fn claude_task_notification_details_sit_under_a_one_line_title() {
        let e = super::claude::user_text_event(
            "<task-notification>\n<status>completed</status>\n<summary>Monitor \"a &amp; b\" stream ended</summary>\n<event>M app.js\n[exited with code 0]</event>\n</task-notification>",
            None,
        )
        .unwrap();
        assert_eq!(e.title.as_deref(), Some("Monitor \"a & b\" stream ended (exit code 0)"));
        assert_eq!(e.text, "~~~~\nM app.js\n[exited with code 0]\n~~~~");

        let e = super::claude::user_text_event(
            "<task-notification>\n<tool-use-id>t9</tool-use-id>\n<status>failed</status>\n<summary>Background command \"cat &lt;&lt;EOF\nhi\nEOF\" failed with exit code 2</summary>\n</task-notification>",
            None,
        )
        .unwrap();
        assert_eq!(e.call_id.as_deref(), Some("t9"));
        assert_eq!((e.title, e.text.as_str(), e.is_error), (None, "Background command \"cat <<EOF …\" failed with exit code 2", true));
    }

    #[test]
    fn claude_subagent_hand_backs_are_shown() {
        let path = std::env::temp_dir().join(format!("sp-hand-back-{}.jsonl", std::process::id()));
        let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"description":"Review commits"}}]}}"#;
        let origin = r#"{"kind":"peer","name":"reviewer","handback":true,"handbackReportText":"Two findings.","handbackToolUseId":"t1"}"#;
        let hidden = format!(r#"{{"type":"user","isMeta":true,"origin":{origin},"message":{{"content":"Another Claude session sent a message"}}}}"#);
        let queued = format!(r#"{{"type":"attachment","attachment":{{"type":"queued_command","commandMode":"prompt","prompt":"<agent-message>","origin":{origin}}}}}"#);
        std::fs::write(&path, format!("{call}\n{hidden}\n{queued}\n")).unwrap();
        let parsed = super::claude::parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let notices: Vec<_> = parsed.events[1..].iter().map(|e| (e.title.as_deref(), e.text.as_str())).collect();
        assert_eq!(notices, [(Some("Agent \"Review commits\" finished"), "Two findings."); 2]);
    }

    #[test]
    fn claude_notices_without_a_call_id_find_the_launch_by_task_id() {
        let path = std::env::temp_dir().join(format!("sp-task-id-{}.jsonl", std::process::id()));
        let launch = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"agentId: a77"}]}}"#;
        let notice = r#"{"type":"user","message":{"content":"<task-notification>\n<task-id>a77</task-id>\n<summary>Agent \"x\" didn't finish</summary>\n</task-notification>"}}"#;
        std::fs::write(&path, format!("{launch}\n{notice}\n")).unwrap();
        let parsed = super::claude::parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(parsed.events[1].call_id.as_deref(), Some("t1"));
    }

    #[test]
    fn codex_background_commands_and_subagents_report_back_to_their_calls() {
        let path = std::env::temp_dir().join(format!("sp-codex-jobs-{}.jsonl", std::process::id()));
        let item = |payload: serde_json::Value| serde_json::json!({"type": "response_item", "payload": payload}).to_string();
        let call = |id: &str, name: &str, args: &str| item(serde_json::json!({"type": "function_call", "name": name, "call_id": id, "arguments": args}));
        let out = |id: &str, output: &str| item(serde_json::json!({"type": "function_call_output", "call_id": id, "output": output}));
        let notice = "<subagent_notification>\n{\"agent_id\":\"a1\",\"status\":{\"completed\":\"One finding.\"}}\n</subagent_notification>";
        let lines = [
            call("c1", "exec_command", r#"{"cmd":"npm test"}"#),
            out("c1", "Process running with session ID 4\nOutput:\n"),
            call("c2", "spawn_agent", "{}"),
            out("c2", r#"{"agent_id":"a1"}"#),
            call("c3", "write_stdin", r#"{"session_id":4}"#),
            out("c3", "Process exited with code 1\nOutput:\nfail"),
            item(serde_json::json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": notice}]})),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let parsed = super::codex::parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(parsed.events.iter().all(|e| e.kind != crate::model::EventKind::User));
        let notices: Vec<_> = parsed
            .events
            .iter()
            .filter(|e| e.kind == crate::model::EventKind::System)
            .map(|e| (e.call_id.as_deref(), e.title.as_deref(), e.text.as_str()))
            .collect();
        assert_eq!(
            notices,
            [
                (Some("c1"), None, "Command \"npm test\" exited with code 1"),
                (Some("c2"), Some("Agent \"a1\" finished"), "One finding."),
            ]
        );
    }

    #[test]
    fn pi_workflow_notices_are_titled_by_their_first_line() {
        let path = std::env::temp_dir().join(format!("sp-pi-notice-{}.jsonl", std::process::id()));
        let line = r#"{"type":"custom_message","id":"a","content":"Workflow child completed: **review**\nChild run: r1\nStatus: running"}"#;
        std::fs::write(&path, format!("{line}\n")).unwrap();
        let parsed = super::pi::parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let e = &parsed.events[0];
        assert_eq!((e.title.as_deref(), e.text.as_str()), (Some("Workflow child completed: review"), "Child run: r1  \nStatus: running"));
    }

    #[test]
    fn invoked_skills_are_prompts() {
        use crate::model::EventKind::{Command, Context, User};
        let path = std::env::temp_dir().join(format!("sp-skill-prompt-{}.jsonl", std::process::id()));
        let kinds = |lines: &[String], parse: fn(&std::path::Path) -> anyhow::Result<crate::model::Parsed>| {
            std::fs::write(&path, lines.join("\n")).unwrap();
            let parsed = parse(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            parsed.events.iter().map(|e| (e.kind, e.title.clone())).collect::<Vec<_>>()
        };
        let skill = Some("explain-diff".to_string());

        let command = |name: &str| serde_json::json!({"type": "user", "message": {"content": format!("<command-name>/{name}</command-name>")}}).to_string();
        let body = serde_json::json!({"type": "user", "isMeta": true, "message": {"content": "Base directory for this skill: /s/explain-diff\nbody"}}).to_string();
        let claude = [command("clear"), command("tools:explain-diff"), body];
        assert_eq!(kinds(&claude, super::claude::parse), [(Command, None), (User, skill.clone()), (Context, None)]);

        let message = |text: &str| serde_json::json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}}).to_string();
        let codex = [message("$explain-diff PR 42"), message("<skill>\n<name>explain-diff</name>\nbody\n</skill>")];
        assert_eq!(kinds(&codex, super::codex::parse), [(User, skill), (Context, None)]);
    }

    #[test]
    fn plain_prompts_are_unchanged() {
        assert_eq!(normalize_prompt("  fix the flaky test  "), "fix the flaky test");
    }
}
