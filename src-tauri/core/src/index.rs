use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::model::{EventKind, Parsed, SessionRow, Source};
use crate::parse;

/// Bump when parsing changes so existing indexes are rebuilt on launch.
pub const INDEX_VERSION: &str = "36";
const FTS_BODY_LIMIT: usize = 400_000;
const SKIP_DIRS: &[&str] = &["memory", "tool-results", "subagent-artifacts", "node_modules", ".git"];

pub fn open(db_path: &Path) -> anyhow::Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS roots (path TEXT PRIMARY KEY, added_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS project_moves (source TEXT PRIMARY KEY, target TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS files (
            path TEXT PRIMARY KEY, root TEXT NOT NULL, mtime INTEGER NOT NULL,
            size INTEGER NOT NULL, source TEXT, error TEXT);
         CREATE TABLE IF NOT EXISTS sessions (
            path TEXT PRIMARY KEY, root TEXT NOT NULL, source TEXT NOT NULL,
            native_id TEXT NOT NULL, cwd TEXT, project TEXT NOT NULL,
            title TEXT NOT NULL, title_source TEXT NOT NULL, first_prompt TEXT,
            started_at INTEGER, updated_at INTEGER,
            user_turns INTEGER NOT NULL, assistant_msgs INTEGER NOT NULL,
            tool_calls INTEGER NOT NULL, input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL, cache_read_tokens INTEGER NOT NULL,
            models TEXT NOT NULL, git_branch TEXT, is_subagent INTEGER NOT NULL,
            parent_id TEXT, size INTEGER NOT NULL, imported_from TEXT,
            branches TEXT NOT NULL DEFAULT '[]', fork_entry TEXT, fork_turn INTEGER,
            error_count INTEGER NOT NULL DEFAULT 0, exit_count INTEGER NOT NULL DEFAULT 0,
            from_bundle INTEGER NOT NULL DEFAULT 0, entrypoint TEXT, project_name TEXT, is_automation INTEGER NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS sessions_updated ON sessions(updated_at);
         CREATE VIRTUAL TABLE IF NOT EXISTS session_fts USING fts5(
            path UNINDEXED, title, body, tokenize='porter unicode61');",
    )?;
    crate::annotations::create_tables(&conn)?;
    crate::reports::create_tables(&conn)?;
    crate::sync::create_tables(&conn)?;
    let version: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key='index_version'", [], |r| r.get(0))
        .optional()?;
    if version.as_deref() != Some(INDEX_VERSION) {
        // Dropping the table lets schema changes take effect: reopening
        // recreates it with the current columns.
        conn.execute_batch(
            "DELETE FROM files; DROP TABLE sessions; DELETE FROM session_fts;",
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO settings(key, value) VALUES('index_version', ?1)",
            [INDEX_VERSION],
        )?;
        drop(conn);
        return open(db_path);
    }
    Ok(conn)
}

pub fn default_roots() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    [
        ".claude/projects",
        ".codex/sessions",
        ".codex/archived_sessions",
        ".pi/agent/sessions",
    ]
    .iter()
    .map(|p| home.join(p))
    .filter(|p| p.is_dir())
    .collect()
}

/// Adds the default agent directories the first time the app runs.
pub fn seed_roots(conn: &Connection) -> anyhow::Result<()> {
    let seeded: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key='seeded'", [], |r| r.get(0))
        .optional()?;
    if seeded.is_some() {
        return Ok(());
    }
    for root in default_roots() {
        add_root(conn, &root.to_string_lossy())?;
    }
    conn.execute("INSERT INTO settings(key, value) VALUES('seeded', '1')", [])?;
    Ok(())
}

pub fn roots(conn: &Connection) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT path FROM roots ORDER BY added_at")?;
    let rows = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok(rows)
}

/// Whether a folder has ever been removed, which makes an empty list the user's choice.
pub fn any_root_removed(conn: &Connection) -> anyhow::Result<bool> {
    let removed: Option<String> = conn.query_row("SELECT value FROM settings WHERE key='roots.removed'", [], |r| r.get(0)).optional()?;
    Ok(removed.is_some())
}

pub fn add_root(conn: &Connection, path: &str) -> anyhow::Result<()> {
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("INSERT OR IGNORE INTO roots(path, added_at) VALUES(?1, ?2)", params![path, now])?;
    Ok(())
}

pub fn remove_root(conn: &mut Connection, path: &str) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM roots WHERE path=?1", [path])?;
    tx.execute(
        "DELETE FROM session_fts WHERE path IN (SELECT path FROM sessions WHERE root=?1)",
        [path],
    )?;
    tx.execute("DELETE FROM sessions WHERE root=?1", [path])?;
    tx.execute("DELETE FROM files WHERE root=?1", [path])?;
    tx.execute("INSERT OR IGNORE INTO settings(key, value) VALUES('roots.removed', '1')", [])?;
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct IndexStats {
    pub scanned: usize,
    pub updated: usize,
    pub removed: usize,
    pub failed: usize,
    pub elapsed_ms: u128,
    /// Files and folders under the roots that couldn't be read.
    #[serde(default)]
    pub unreadable: Vec<String>,
}

/// A path that is gone is not unreadable: its sessions are dropped.
fn is_unreadable(error: Option<&std::io::Error>) -> bool {
    error.is_some_and(|e| e.kind() != std::io::ErrorKind::NotFound)
}

struct FileInfo {
    path: String,
    root: String,
    mtime: i64,
    size: i64,
}

struct Indexed {
    file: FileInfo,
    source: Option<Source>,
    row: Option<(SessionRow, String)>,
    error: Option<String>,
}

/// Indexes every session file under the roots, plus the bundles imported
/// into `library` (the app's own folder, not a root the user manages).
pub fn run(
    conn: &mut Connection,
    full: bool,
    library: Option<&Path>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> anyhow::Result<IndexStats> {
    let started = std::time::Instant::now();
    let roots = roots(conn)?;
    let mut files: Vec<FileInfo> = Vec::new();
    let mut unreadable: Vec<PathBuf> = Vec::new();
    for root in &roots {
        let walker = WalkDir::new(root).follow_links(true).into_iter().filter_entry(|e| {
            !(e.file_type().is_dir()
                && e.file_name().to_str().is_some_and(|n| SKIP_DIRS.contains(&n)))
        });
        for entry in walker {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    if is_unreadable(e.io_error()) {
                        unreadable.extend(e.path().map(Path::to_path_buf));
                    }
                    continue;
                }
            };
            if !entry.file_type().is_file()
                || !parse::is_session_path(entry.path())
            {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(e) => {
                    if is_unreadable(e.io_error()) {
                        unreadable.push(entry.into_path());
                    }
                    continue;
                }
            };
            // Checked even when unchanged: changing permissions leaves the size and mtime alone.
            if let Err(e) = std::fs::File::open(entry.path()) {
                if is_unreadable(Some(&e)) {
                    unreadable.push(entry.into_path());
                }
                continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            files.push(FileInfo {
                path: entry.path().to_string_lossy().into_owned(),
                root: root.clone(),
                mtime,
                size: meta.len() as i64,
            });
        }
    }

    if let Some(library) = library.filter(|l| l.is_dir()) {
        let root = library.to_string_lossy().into_owned();
        for entry in std::fs::read_dir(library)?.filter_map(Result::ok) {
            let path = entry.path();
            if !crate::bundle::is_bundle_path(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            files.push(FileInfo { path: path.to_string_lossy().into_owned(), root: root.clone(), mtime, size: meta.len() as i64 });
        }
    }

    let known: HashMap<String, (i64, i64)> = {
        let mut stmt = conn.prepare("SELECT path, mtime, size FROM files")?;
        stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<Result<_, _>>()?
    };
    let seen: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    // What couldn't be read keeps its rows, so a later pass finds it as it was.
    let removed: Vec<String> = known
        .keys()
        .filter(|p| !seen.contains(p.as_str()) && !unreadable.iter().any(|u| Path::new(p).starts_with(u)))
        .cloned()
        .collect();
    let scanned = files.len();
    // A pi subagent's title is in its parent's log, which can change after the
    // subagent's own log last did, so a changed parent re-reads its subagents.
    let changed_pi_session_dirs: Vec<PathBuf> = files
        .iter()
        .filter(|f| known.get(&f.path) != Some(&(f.mtime, f.size)))
        .map(|f| Path::new(&f.path))
        .filter(|p| p.parent().and_then(Path::file_name).and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("--")))
        .map(|p| p.with_extension(""))
        .collect();
    let changed: Vec<FileInfo> = files
        .into_iter()
        .filter(|f| {
            full || known.get(&f.path) != Some(&(f.mtime, f.size))
                || changed_pi_session_dirs.iter().any(|d| Path::new(&f.path).starts_with(d))
        })
        .collect();

    let total = changed.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let sidecars = CodexSidecars::default();
    progress(0, total);
    let results: Vec<Indexed> = changed
        .into_par_iter()
        .map(|file| {
            let out = index_file(file, &sidecars);
            let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if n % 10 == 0 || n == total {
                progress(n, total);
            }
            out
        })
        .collect();

    let mut unreadable: Vec<String> = unreadable.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    unreadable.sort();
    unreadable.dedup();
    let mut stats = IndexStats { scanned, removed: removed.len(), unreadable, ..Default::default() };
    let pulled = crate::sync::pulled_projects(conn)?;
    let tx = conn.transaction()?;
    for path in &removed {
        tx.execute("DELETE FROM files WHERE path=?1", [path])?;
        tx.execute("DELETE FROM sessions WHERE path=?1", [path])?;
        tx.execute("DELETE FROM session_fts WHERE path=?1", [path])?;
    }
    for r in results {
        tx.execute(
            "INSERT OR REPLACE INTO files(path, root, mtime, size, source, error) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                r.file.path,
                r.file.root,
                r.file.mtime,
                r.file.size,
                r.source.map(|s| s.as_str()),
                r.error
            ],
        )?;
        tx.execute("DELETE FROM session_fts WHERE path=?1", [&r.file.path])?;
        tx.execute("DELETE FROM sessions WHERE path=?1", [&r.file.path])?;
        if r.error.is_some() {
            stats.failed += 1;
        }
        let Some((mut row, body)) = r.row else { continue };
        // A session pulled from another machine records that machine's folder. Its file is in the
        // agent's folder for the local checkout, which is also where resuming it has to run.
        if let Some(project) = pulled.get(&row.path) {
            row.project = project.clone();
            row.cwd = Some(project.clone());
            row.project_name = None;
        }
        stats.updated += 1;
        tx.execute(
            "INSERT INTO sessions(path, root, source, native_id, cwd, project, title, title_source,
                first_prompt, started_at, updated_at, user_turns, assistant_msgs, tool_calls,
                input_tokens, output_tokens, cache_read_tokens, models, git_branch, is_subagent,
                parent_id, size, imported_from, branches, fork_entry, fork_turn, error_count, exit_count, from_bundle, entrypoint, project_name, is_automation)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32)",
            params![
                row.path,
                r.file.root,
                row.source,
                row.native_id,
                row.cwd,
                row.project,
                row.title,
                row.title_source,
                row.first_prompt,
                row.started_at,
                row.updated_at,
                row.user_turns,
                row.assistant_msgs,
                row.tool_calls,
                row.input_tokens,
                row.output_tokens,
                row.cache_read_tokens,
                serde_json::to_string(&row.models)?,
                row.git_branch,
                row.is_subagent,
                row.parent_id,
                row.size,
                row.imported_from,
                serde_json::to_string(&row.branches)?,
                row.fork_entry,
                row.fork_turn,
                row.error_count,
                row.exit_count,
                row.from_bundle,
                row.entrypoint,
                row.project_name,
                row.is_automation,
            ],
        )?;
        tx.execute(
            "INSERT INTO session_fts(path, title, body) VALUES(?1, ?2, ?3)",
            params![row.path, row.title, body],
        )?;
    }
    tx.commit()?;

    // Codex keeps thread names in a separate file that changes without touching
    // the rollout, so re-apply them on every pass.
    apply_codex_titles(conn)?;
    regroup_deleted_worktrees(conn)?;
    apply_project_moves(conn)?;

    stats.elapsed_ms = started.elapsed().as_millis();
    Ok(stats)
}

#[doc(hidden)]
pub fn index_parsed(path: &str, source: Source, mut parsed: Parsed) -> Option<(SessionRow, String)> {
    enrich(Path::new(path), source, &mut parsed, &CodexSidecars::default());
    let file = FileInfo { path: path.to_string(), root: String::new(), mtime: 0, size: 0 };
    build_row(&file, parsed)
}

/// Applies what lives outside the session file: Codex thread names and import
/// records, then title cleanup.
fn enrich(path: &Path, source: Source, parsed: &mut Parsed, sidecars: &CodexSidecars) {
    if source == Source::Codex {
        if let Some(t) = sidecars.title(path, &parsed.native_id) {
            parsed.title = Some((t, "thread"));
        }
        parsed.imported_from = sidecars.imported_from(path, &parsed.native_id);
        if parsed.project.is_none() {
            if let Some(root) = sidecars.projectless_root(path, &parsed.native_id, parsed.cwd.as_deref()) {
                parsed.project = Some(root);
                if !parsed.is_automation {
                    parsed.project_name = Some("Chats".to_string());
                }
            }
        }
    }
    if source == Source::Pi {
        parse::pi::title_subagent(path, parsed);
    }
    parsed.title = parsed
        .title
        .take()
        .and_then(|(t, s)| clean_title(&t).map(|t| (t, s)));
}

fn index_file(file: FileInfo, sidecars: &CodexSidecars) -> Indexed {
    let path = PathBuf::from(&file.path);
    if crate::bundle::is_bundle_path(&path) {
        return index_bundle(file, &path);
    }
    let Some(source) = parse::detect(&path) else {
        return Indexed { file, source: None, row: None, error: None };
    };
    match parse::parse_file(&path, source) {
        Ok(mut parsed) => {
            enrich(&path, source, &mut parsed, sidecars);
            let row = build_row(&file, parsed);
            Indexed { file, source: Some(source), row, error: None }
        }
        Err(e) => Indexed { file, source: Some(source), row: None, error: Some(e.to_string()) },
    }
}

/// A library bundle keeps the title and project its sender saw, so they are
/// used as-is rather than derived again.
fn index_bundle(file: FileInfo, path: &Path) -> Indexed {
    let session = match crate::bundle::read(path) {
        Ok(mut b) => b.sessions.swap_remove(0),
        Err(e) => return Indexed { file, source: None, row: None, error: Some(e.to_string()) },
    };
    let source = session.source;
    let (title, title_source) = (session.title.clone(), session.title_source.clone());
    let branch = session.branch_leaf.clone();
    let row = build_row(&file, crate::bundle::to_parsed(session)).map(|(mut row, body)| {
        // An imported pi branch is a session of its own here, with its own notes.
        if let Some(leaf) = branch {
            row.native_id = format!("{}@{leaf}", row.native_id);
        }
        row.title = title;
        row.title_source = title_source;
        row.from_bundle = true;
        (row, body)
    });
    Indexed { file, source: Some(source), row, error: None }
}

/// Collapses a parsed session into its index row plus the text used for search.
/// Sessions with no conversation at all (e.g. a file that only holds a title
/// record) are dropped.
fn build_row(file: &FileInfo, p: Parsed) -> Option<(SessionRow, String)> {
    if p.cwd.as_deref().or(p.project.as_deref()).is_some_and(is_temporary_directory) {
        return None;
    }
    let mut user_turns = 0;
    let mut assistant_msgs = 0;
    let mut tool_calls = 0;
    let mut error_count = 0;
    let mut exit_count = 0;
    let mut first_prompt: Option<String> = None;
    let mut label_prompt: Option<String> = None;
    let mut prompts_seen = 0;
    let mut first_command: Option<String> = None;
    let mut last_ts: Option<i64> = None;
    let mut first_ts: Option<i64> = None;
    let mut body = String::new();
    for e in &p.events {
        if let Some(ts) = e.ts {
            last_ts = Some(last_ts.map_or(ts, |l: i64| l.max(ts)));
            first_ts = Some(first_ts.map_or(ts, |f: i64| f.min(ts)));
        }
        if e.is_error {
            error_count += 1;
        }
        if e.failed_exit {
            exit_count += 1;
        }
        match e.kind {
            // Every entry in a subagent's own log is marked as a sidechain.
            EventKind::User if !e.sidechain || p.is_subagent => {
                user_turns += 1;
                if !e.text.is_empty() {
                    prompts_seen += 1;
                    if first_prompt.is_none() {
                        first_prompt = Some(e.text.chars().take(2000).collect());
                    }
                    // A one- or two-word opener ("add", "hooks") makes a poor label;
                    // look a couple of prompts further for something descriptive.
                    if label_prompt.is_none()
                        && prompts_seen <= 3
                        && e.text.split_whitespace().count() >= 3
                    {
                        label_prompt = Some(e.text.chars().take(2000).collect());
                    }
                }
            }
            EventKind::Command if first_command.is_none() => first_command = Some(e.text.clone()),
            EventKind::Assistant if !e.sidechain || p.is_subagent => assistant_msgs += 1,
            EventKind::ToolCall => tool_calls += 1,
            _ => {}
        }
        if body.len() < FTS_BODY_LIMIT {
            match e.kind {
                EventKind::User | EventKind::Assistant | EventKind::Command => {
                    body.push_str(&e.text);
                    body.push('\n');
                }
                EventKind::ToolCall => {
                    body.push_str(e.tool_name.as_deref().unwrap_or(""));
                    body.push(' ');
                    body.extend(e.text.chars().take(300));
                    body.push('\n');
                }
                _ => {}
            }
        }
    }
    if user_turns == 0 && assistant_msgs == 0 && tool_calls == 0 {
        return None;
    }

    let fallback_label = label_prompt
        .as_deref()
        .or(first_prompt.as_deref())
        .and_then(parse::label_from_prompt)
        .map(|l| (l, "prompt"))
        .or_else(|| first_command.map(|c| (c, "command")))
        .or_else(|| p.agent_type.map(|a| (a, "agent")));
    let (title, title_source) = match (p.title, fallback_label) {
        (Some((t, s)), _) => (t, s),
        (None, Some((t, s))) => (t, s),
        (None, None) => ("Untitled session".to_string(), "none"),
    };
    let project = p.project.unwrap_or_else(|| project_of(p.cwd.as_deref()));
    let row = SessionRow {
        path: file.path.clone(),
        source: p.source.as_str().into(),
        native_id: p.native_id,
        cwd: p.cwd,
        project,
        project_name: p.project_name,
        is_automation: p.is_automation,
        title,
        title_source: title_source.into(),
        first_prompt,
        started_at: p.started_at.or(first_ts),
        updated_at: last_ts.or(Some(file.mtime)),
        user_turns,
        assistant_msgs,
        tool_calls,
        input_tokens: p.tokens.input,
        output_tokens: p.tokens.output,
        cache_read_tokens: p.tokens.cache_read,
        models: p.models,
        git_branch: p.git_branch,
        is_subagent: p.is_subagent,
        parent_id: p.parent_id,
        size: file.size,
        imported_from: p.imported_from,
        branches: p.branches,
        fork_entry: p.fork_entry,
        fork_turn: p.fork_turn,
        error_count,
        exit_count,
        from_bundle: false,
        entrypoint: p.entrypoint,
    };
    Some((row, body))
}

fn is_temporary_directory(cwd: &str) -> bool {
    let path = Path::new(cwd);
    if !path.is_absolute() {
        return false;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => { normalized.pop(); }
            std::path::Component::CurDir => {}
            component => normalized.push(component.as_os_str()),
        }
    }
    let is_temp = |path: &Path| {
        let system_temp = std::env::temp_dir();
        if system_temp.is_absolute() && system_temp.parent().is_some() && path.starts_with(&system_temp) {
            return true;
        }
        if ["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"].iter().any(|root| path.starts_with(root)) {
            return true;
        }
        ["/var/folders", "/private/var/folders"].iter().any(|root| {
            path.strip_prefix(root).ok().is_some_and(|rest| rest.components().nth(2).is_some_and(|part| part.as_os_str() == "T"))
        })
    };
    is_temp(&normalized) || std::fs::canonicalize(&normalized).is_ok_and(|resolved| is_temp(&resolved))
}

/// Unwraps slash-command markup into "/command args". Otherwise the agent's
/// title is used as given, even a bare slash command or a hyphenated slug.
fn clean_title(t: &str) -> Option<String> {
    let t = if t.contains("<command-name>") {
        parse::claude::command_label(t)
    } else {
        t.trim().to_string()
    };
    if t.is_empty() {
        return None;
    }
    Some(t)
}

/// The directory a session is grouped under: the main checkout of the git
/// repository containing `cwd`. The path markers come first because they still
/// identify the repository after a worktree has been deleted from disk.
pub fn project_of(cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|c| !c.is_empty()) else {
        return "(unknown)".into();
    };
    let dir = ["/.claude/worktrees/", "/.worktrees/"]
        .iter()
        .find_map(|marker| cwd.find(marker).map(|i| &cwd[..i]))
        .unwrap_or_else(|| cwd.trim_end_matches('/'));
    repo_root(Path::new(dir)).unwrap_or_else(|| dir.to_string())
}

/// Walks up from `dir` to the nearest `.git`. It is a directory in a main
/// checkout and a file in a linked worktree or submodule. Ancestors are checked
/// even when `dir` itself is gone, so a deleted subdirectory still groups.
fn repo_root(dir: &Path) -> Option<String> {
    if !dir.is_absolute() {
        return None;
    }
    for ancestor in dir.ancestors() {
        let dot_git = ancestor.join(".git");
        let Ok(meta) = std::fs::metadata(&dot_git) else { continue };
        let root = if meta.is_file() {
            linked_worktree_repo(ancestor, &dot_git).unwrap_or_else(|| ancestor.to_path_buf())
        } else {
            ancestor.to_path_buf()
        };
        return Some(root.to_string_lossy().into_owned());
    }
    None
}

/// The repository a linked worktree belongs to, from its `.git` file, which
/// reads `gitdir: <repo>/.git/worktrees/<name>`. A submodule's `.git` file
/// points at `.git/modules/<name>` instead, so it returns None and the
/// submodule stays its own project.
fn linked_worktree_repo(worktree: &Path, dot_git: &Path) -> Option<PathBuf> {
    let contents = std::fs::read_to_string(dot_git).ok()?;
    let gitdir = Path::new(contents.trim().strip_prefix("gitdir:")?.trim());
    let gitdir = if gitdir.is_absolute() {
        gitdir.to_path_buf()
    } else {
        std::fs::canonicalize(worktree.join(gitdir)).ok()?
    };
    let worktrees = gitdir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    let common = worktrees.parent()?;
    // A bare repository has no main checkout. `/repo/.git` and `/repo/.bare`
    // group under `/repo`, and `/repo.git` is used as it is.
    if common.file_name()?.to_string_lossy().starts_with('.') {
        common.parent().map(Path::to_path_buf)
    } else {
        Some(common.to_path_buf())
    }
}

/// A deleted worktree can no longer be traced to its repository through git,
/// which also forgets the worktree once it is removed. Tools usually keep
/// worktrees in a folder named for the repository
/// (`<anywhere>/session-player/feature-x`), so the sessions move to the project
/// that is still a git repository on disk and whose folder name matches the
/// nearest ancestor name. A name shared by several repositories matches none.
fn regroup_deleted_worktrees(conn: &Connection) -> anyhow::Result<()> {
    let projects: Vec<String> = conn
        .prepare("SELECT DISTINCT project FROM sessions")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let repos: Vec<&String> = projects
        .iter()
        .filter(|p| Path::new(p.as_str()).join(".git").exists())
        .collect();
    for project in &projects {
        let path = Path::new(project);
        if !path.is_absolute() || path.exists() {
            continue;
        }
        let target = path.ancestors().filter_map(|a| a.file_name()).find_map(|name| {
            let mut named = repos.iter().filter(|r| Path::new(r.as_str()).file_name() == Some(name));
            match (named.next(), named.next()) {
                (Some(only), None) => Some(Some(only)),
                (Some(_), Some(_)) => Some(None),
                _ => None,
            }
        });
        if let Some(Some(target)) = target {
            conn.execute("UPDATE sessions SET project=?1 WHERE project=?2", params![target, project])?;
        }
    }
    Ok(())
}

/// Moves a project's sessions under another project, and keeps the move as a
/// rule so the sessions stay there and new ones follow: every index pass
/// derives each session's project from its folder again. A project already
/// moved into `source` ends up in `target` too, so each rule points at a
/// project that still exists.
pub fn move_project(conn: &mut Connection, source: &str, target: &str) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    tx.execute("UPDATE project_moves SET target=?1 WHERE target=?2", params![target, source])?;
    tx.execute("INSERT OR REPLACE INTO project_moves(source, target) VALUES(?1, ?2)", params![source, target])?;
    tx.execute("UPDATE sessions SET project_name=(SELECT project_name FROM sessions WHERE project=?1 ORDER BY updated_at DESC LIMIT 1), project=?1 WHERE project=?2", params![target, source])?;
    tx.commit()?;
    Ok(())
}

/// Lists sessions moved into another project under that project, after the
/// pass has derived their projects from their folders again.
fn apply_project_moves(conn: &Connection) -> anyhow::Result<()> {
    let moves: Vec<(String, String)> = conn
        .prepare("SELECT source, target FROM project_moves")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (source, target) in moves {
        conn.execute("UPDATE sessions SET project_name=(SELECT project_name FROM sessions WHERE project=?1 ORDER BY updated_at DESC LIMIT 1), project=?1 WHERE project=?2", params![target, source])?;
    }
    Ok(())
}

type SidecarCache = std::sync::Mutex<HashMap<PathBuf, std::sync::Arc<HashMap<String, String>>>>;

/// Files Codex keeps next to its sessions folder, read once per index pass.
#[derive(Default)]
struct CodexSidecars {
    titles: SidecarCache,
    imports: SidecarCache,
    projectless: SidecarCache,
}

impl CodexSidecars {
    fn title(&self, rollout: &Path, id: &str) -> Option<String> {
        lookup_sidecar(&self.titles, rollout, "session_index.jsonl", read_codex_index, id)
    }

    fn imported_from(&self, rollout: &Path, id: &str) -> Option<String> {
        lookup_sidecar(&self.imports, rollout, "external_agent_session_imports.json", read_codex_imports, id)
    }

    /// The Codex app's folder for chats outside any project, when this thread
    /// is one of them: Codex lists it as projectless, or it works inside that
    /// folder. Each such chat gets its own folder below
    /// (~/Documents/Codex/2026-10-28/refresh-the-shared-simulator), so using
    /// the root as the project groups them the way the app does ("no project").
    fn projectless_root(&self, rollout: &Path, id: &str, cwd: Option<&str>) -> Option<String> {
        let file = ".codex-global-state.json";
        let root = lookup_sidecar(&self.projectless, rollout, file, read_codex_projectless, ROOT_KEY)?;
        let listed = lookup_sidecar(&self.projectless, rollout, file, read_codex_projectless, id).is_some();
        let inside = cwd.is_some_and(|c| Path::new(c).starts_with(&root));
        (listed || inside).then_some(root)
    }
}

/// Key under which `read_codex_projectless` stores the folder itself.
const ROOT_KEY: &str = "";

/// Reads the Codex app's projectless chat folder and thread ids from its
/// global state. The folder is the `projectless-workspace-root` setting, or
/// the app's default, ~/Documents/Codex (the home folder is the one holding
/// ~/.codex). Every id maps to the folder.
fn read_codex_projectless(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let state = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_default();
    let find = |key: &str| state.get(key).or_else(|| state.get("electron-persisted-atom-state").and_then(|s| s.get(key)));
    let configured = find("projectless-workspace-root").and_then(|v| v.as_str()).filter(|s| s.starts_with('/'));
    let default = path.parent().and_then(Path::parent).map(|home| home.join("Documents/Codex"));
    let Some(root) = configured.map(str::to_string).or_else(|| default.map(|d| d.to_string_lossy().into_owned())) else {
        return map;
    };
    for id in find("projectless-thread-ids").and_then(|v| v.as_array()).into_iter().flatten() {
        if let Some(id) = id.as_str() {
            map.insert(id.to_string(), root.clone());
        }
    }
    map.insert(ROOT_KEY.to_string(), root);
    map
}

fn lookup_sidecar(
    cache: &SidecarCache,
    rollout: &Path,
    file_name: &str,
    read: fn(&Path) -> HashMap<String, String>,
    id: &str,
) -> Option<String> {
    let file = rollout
        .ancestors()
        .skip(1)
        .take(6)
        .map(|a| a.join(file_name))
        .find(|p| p.is_file())?;
    let map = {
        let mut cache = cache.lock().unwrap();
        cache.entry(file.clone()).or_insert_with(|| std::sync::Arc::new(read(&file))).clone()
    };
    map.get(id).cloned()
}

/// Maps imported Codex thread ids to the agent the conversation came from. The
/// original files are often deleted after import, so the source path is the
/// only record of where a thread started.
fn read_codex_imports(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return map };
    for r in v.get("records").and_then(|r| r.as_array()).into_iter().flatten() {
        let (Some(id), Some(src)) = (
            r.get("imported_thread_id").and_then(|x| x.as_str()),
            r.get("source_path").and_then(|x| x.as_str()),
        ) else {
            continue;
        };
        let agent = if src.contains("/.claude/") {
            "Claude Code"
        } else if src.contains("/.pi/") {
            "pi"
        } else {
            "another agent"
        };
        map.insert(id.to_string(), agent.to_string());
    }
    map
}

fn read_codex_index(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let _ = parse::for_each_line(path, |line| {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line)
            && let (Some(id), Some(name)) = (
                v.get("id").and_then(|x| x.as_str()),
                v.get("thread_name").and_then(|x| x.as_str()),
            )
            && !name.trim().is_empty()
        {
            map.insert(id.to_string(), name.to_string());
        }
    });
    map
}

fn apply_codex_titles(conn: &Connection) -> anyhow::Result<()> {
    let rows: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT path, native_id FROM sessions WHERE source='codex'")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
    };
    let sidecars = CodexSidecars::default();
    for (path, id) in rows {
        if let Some(t) = sidecars.title(Path::new(&path), &id).and_then(|t| clean_title(&t))
        {
            conn.execute(
                "UPDATE sessions SET title=?1, title_source='thread' WHERE path=?2 AND title<>?1",
                params![t, path],
            )?;
        }
    }
    Ok(())
}

pub fn list(conn: &Connection) -> anyhow::Result<Vec<SessionRow>> {
    let mut stmt = conn.prepare(
        "SELECT path, source, native_id, cwd, project, title, title_source, first_prompt,
                started_at, updated_at, user_turns, assistant_msgs, tool_calls, input_tokens,
                output_tokens, cache_read_tokens, models, git_branch, is_subagent, parent_id, size,
                imported_from, branches, fork_entry, fork_turn, error_count, exit_count, from_bundle, entrypoint, project_name, is_automation
         FROM sessions ORDER BY updated_at DESC",
    )?;
    let mut rows: Vec<SessionRow> = stmt
        .query_map([], |r| {
            let models: String = r.get(16)?;
            Ok(SessionRow {
                path: r.get(0)?,
                source: r.get(1)?,
                native_id: r.get(2)?,
                cwd: r.get(3)?,
                project: r.get(4)?,
                title: r.get(5)?,
                title_source: r.get(6)?,
                first_prompt: r.get(7)?,
                started_at: r.get(8)?,
                updated_at: r.get(9)?,
                user_turns: r.get(10)?,
                assistant_msgs: r.get(11)?,
                tool_calls: r.get(12)?,
                input_tokens: r.get(13)?,
                output_tokens: r.get(14)?,
                cache_read_tokens: r.get(15)?,
                models: serde_json::from_str(&models).unwrap_or_default(),
                git_branch: r.get(17)?,
                is_subagent: r.get(18)?,
                parent_id: r.get(19)?,
                size: r.get(20)?,
                imported_from: r.get(21)?,
                branches: serde_json::from_str(&r.get::<_, String>(22)?).unwrap_or_default(),
                fork_entry: r.get(23)?,
                fork_turn: r.get(24)?,
                error_count: r.get(25)?,
                exit_count: r.get(26)?,
                from_bundle: r.get(27)?,
                entrypoint: r.get(28)?,
                project_name: r.get(29)?,
                is_automation: r.get(30)?,
            })
        })?
        .collect::<Result<_, _>>()?;

    // Codex worktrees live under ~/.codex/worktrees/<hash>/<repo-name>. Fold them
    // into the project with the same folder name when exactly one exists.
    let mut by_name: HashMap<String, HashSet<String>> = HashMap::new();
    for r in rows.iter().filter(|r| !r.project.contains("/.codex/worktrees/")) {
        if let Some(name) = Path::new(&r.project).file_name().and_then(|n| n.to_str()) {
            by_name.entry(name.to_string()).or_default().insert(r.project.clone());
        }
    }
    for r in rows.iter_mut() {
        if let Some(i) = r.project.find("/.codex/worktrees/") {
            let rest = &r.project[i + "/.codex/worktrees/".len()..];
            let name = rest.split('/').nth(1).unwrap_or("");
            if let Some(set) = by_name.get(name)
                && set.len() == 1
            {
                r.project = set.iter().next().unwrap().clone();
            }
        }
    }
    let mut project_names = HashMap::new();
    for row in &rows {
        if let Some(name) = &row.project_name {
            project_names.entry(row.project.clone()).or_insert_with(|| name.clone());
        }
    }
    for row in &mut rows {
        if let Some(name) = project_names.get(&row.project) {
            row.project_name = Some(name.clone());
        } else if row.is_automation && row.project.starts_with("codex-automation:") {
            row.project_name = Some(row.title.clone());
        }
    }
    Ok(rows)
}

#[derive(Debug, Serialize)]
pub struct LibraryError {
    pub path: String,
    pub error: String,
}

/// Library bundles the last index pass couldn't read. They don't appear in
/// the session list, so Settings lists them for removal.
pub fn library_errors(conn: &Connection, library: &Path) -> anyhow::Result<Vec<LibraryError>> {
    let mut stmt = conn.prepare("SELECT path, error FROM files WHERE root=?1 AND error IS NOT NULL ORDER BY path")?;
    let rows = stmt
        .query_map([library.to_string_lossy()], |r| Ok(LibraryError { path: r.get(0)?, error: r.get(1)? }))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub snippet: String,
    pub rank: f64,
}

pub fn search(conn: &Connection, query: &str) -> anyhow::Result<Vec<SearchHit>> {
    let fts_query = to_fts_query(query);
    if fts_query.is_empty() {
        return Ok(vec![]);
    }
    let mut stmt = conn.prepare(
        "SELECT path, snippet(session_fts, 2, '\u{1}', '\u{2}', ' … ', 14), bm25(session_fts, 0.0, 4.0, 1.0)
         FROM session_fts WHERE session_fts MATCH ?1 ORDER BY 3 LIMIT 500",
    )?;
    let mut hits: Vec<SearchHit> = stmt
        .query_map([&fts_query], |r| Ok(SearchHit { path: r.get(0)?, snippet: r.get(1)?, rank: r.get(2)? }))?
        .collect::<Result<_, _>>()?;

    // Metadata and annotations are stored by session key; find the path the
    // list knows each session by.
    let notes = crate::annotations::search(conn, &fts_query)?;
    if !notes.is_empty() {
        let mut paths: HashMap<String, String> = HashMap::new();
        for row in list(conn)? {
            paths.insert(crate::annotations::session_key(&row), row.path);
        }
        let mut seen: HashSet<String> = hits.iter().map(|h| h.path.clone()).collect();
        for (key, snippet, rank) in notes {
            if let Some(path) = paths.get(&key)
                && seen.insert(path.clone())
            {
                hits.push(SearchHit { path: path.clone(), snippet, rank });
            }
        }
        hits.sort_by(|a, b| a.rank.total_cmp(&b.rank));
    }
    Ok(hits)
}

/// Converts free text into an FTS5 query: each word becomes a quoted prefix
/// term so punctuation in user input cannot produce a syntax error.
fn to_fts_query(q: &str) -> String {
    q.split_whitespace()
        .map(|w| w.replace('"', ""))
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn root_counts(conn: &Connection) -> anyhow::Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT root, COUNT(*) FROM sessions GROUP BY root")?;
    let map = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(map)
}

#[cfg(test)]
#[path = "../../testutil/tempdir.rs"]
mod tempdir;

#[cfg(test)]
mod tests {
    use super::*;
    use super::tempdir::TempDir;

    fn temp_tree(name: &str) -> TempDir {
        let dir = TempDir::new(&format!("project-{name}"));
        std::fs::create_dir_all(dir.join("repo/.git/worktrees/feat")).unwrap();
        std::fs::create_dir_all(dir.join("repo/src/deep")).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere/feat/src")).unwrap();
        dir
    }

    fn project(path: &Path) -> String {
        project_of(path.to_str())
    }

    #[test]
    fn subdirectory_groups_under_repository() {
        let t = temp_tree("subdir");
        assert_eq!(project(&t.join("repo/src/deep")), project(&t.join("repo")));
        assert_eq!(project(&t.join("repo/src/deleted/dir")), t.join("repo").to_str().unwrap());
    }

    #[test]
    fn worktree_at_any_path_groups_under_repository() {
        let t = temp_tree("worktree");
        let gitdir = t.join("repo/.git/worktrees/feat");
        std::fs::write(t.join("elsewhere/feat/.git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert_eq!(project(&t.join("elsewhere/feat")), t.join("repo").to_str().unwrap());
        assert_eq!(project(&t.join("elsewhere/feat/src")), t.join("repo").to_str().unwrap());
    }

    #[test]
    fn relative_gitdir_resolves() {
        let t = temp_tree("relative");
        std::fs::write(t.join("elsewhere/feat/.git"), "gitdir: ../../repo/.git/worktrees/feat\n").unwrap();
        let expected = std::fs::canonicalize(t.join("repo")).unwrap();
        assert_eq!(project(&t.join("elsewhere/feat")), expected.to_str().unwrap());
    }

    #[test]
    fn submodule_stays_its_own_project() {
        let t = temp_tree("submodule");
        std::fs::create_dir_all(t.join("repo/vendor/lib")).unwrap();
        std::fs::write(t.join("repo/vendor/lib/.git"), "gitdir: ../../.git/modules/vendor/lib\n").unwrap();
        assert_eq!(project(&t.join("repo/vendor/lib")), t.join("repo/vendor/lib").to_str().unwrap());
    }

    #[test]
    fn directory_outside_git_is_its_own_project() {
        let t = temp_tree("plain");
        assert_eq!(project(&t.join("elsewhere/feat/src")), t.join("elsewhere/feat/src").to_str().unwrap());
        assert_eq!(project_of(Some("/no/such/repo/.claude/worktrees/feat")), "/no/such/repo");
    }

    fn session_in(conn: &Connection, id: &str, project: &str) {
        conn.execute(
            "INSERT INTO sessions(path, root, source, native_id, cwd, project, title, title_source, first_prompt,
                started_at, updated_at, user_turns, assistant_msgs, tool_calls, input_tokens, output_tokens,
                cache_read_tokens, models, git_branch, is_subagent, size, branches, error_count, exit_count)
             VALUES(?1,'r','claude',?1,?2,?2,'t','x','',0,0,0,0,0,0,0,0,'[]',NULL,0,0,'[]',0,0)",
            params![id, project],
        )
        .unwrap();
    }

    fn project_of_session(conn: &Connection, id: &str) -> String {
        conn.query_row("SELECT project FROM sessions WHERE path=?1", [id], |r| r.get(0)).unwrap()
    }

    #[test]
    fn deleted_worktree_moves_to_the_repository_named_by_its_path() {
        let t = temp_tree("deleted");
        std::fs::create_dir_all(t.join("code/app/.git")).unwrap();
        let repo = t.join("code/app").to_str().unwrap().to_string();
        let gone = t.join("tool/workspaces/app/feature").to_str().unwrap().to_string();
        let conn = open(&t.join("index.sqlite")).unwrap();
        session_in(&conn, "a", &repo);
        session_in(&conn, "b", &gone);
        regroup_deleted_worktrees(&conn).unwrap();
        assert_eq!(project_of_session(&conn, "b"), repo);
    }

    #[test]
    fn deleted_worktree_matching_two_repositories_stays_put() {
        let t = temp_tree("ambiguous");
        std::fs::create_dir_all(t.join("one/app/.git")).unwrap();
        std::fs::create_dir_all(t.join("two/app/.git")).unwrap();
        let gone = t.join("tool/app/feature").to_str().unwrap().to_string();
        let conn = open(&t.join("index.sqlite")).unwrap();
        session_in(&conn, "a", t.join("one/app").to_str().unwrap());
        session_in(&conn, "b", t.join("two/app").to_str().unwrap());
        session_in(&conn, "c", &gone);
        regroup_deleted_worktrees(&conn).unwrap();
        assert_eq!(project_of_session(&conn, "c"), gone);
    }

    /// Indexes the real agent directories on this machine into a throwaway
    /// database. Run with: SP_TEST_DB=/tmp/x.sqlite cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn index_local_sessions() {
        let db = std::env::var("SP_TEST_DB").unwrap_or_else(|_| "/tmp/session-player-test.sqlite".into());
        let _ = std::fs::remove_file(&db);
        let mut conn = open(Path::new(&db)).unwrap();
        seed_roots(&conn).unwrap();
        let stats = run(&mut conn, false, None, &|_, _| {}).unwrap();
        println!("{stats:?}");
        let again = run(&mut conn, false, None, &|_, _| {}).unwrap();
        println!("second pass: {again:?}");
        for r in list(&conn).unwrap() {
            println!(
                "{:<6} {:<8} {:<45} | {:<70} | u{} a{} t{}{}",
                r.source,
                r.title_source,
                r.project.replace("/Users/danmactough/", "~/"),
                r.title,
                r.user_turns,
                r.assistant_msgs,
                r.tool_calls,
                if r.is_subagent { " [sub]" } else { "" }
            );
        }
        let failed: Vec<(String, String)> = conn
            .prepare("SELECT path, error FROM files WHERE error IS NOT NULL")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        println!("failed: {failed:?}");
        let undetected: i64 = conn
            .query_row("SELECT COUNT(*) FROM files WHERE source IS NULL", [], |r| r.get(0))
            .unwrap();
        println!("undetected: {undetected}");
        println!("search 'feedparser': {:?}", search(&conn, "async iterator").unwrap().into_iter().take(3).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod perf {
    use super::*;

    /// Times a full parse of the largest local session files and reports the
    /// size of the payload that would be sent to the UI.
    #[test]
    #[ignore]
    fn parse_largest_sessions() {
        let mut files: Vec<(u64, PathBuf)> = default_roots()
            .iter()
            .flat_map(|r| WalkDir::new(r).into_iter().filter_map(Result::ok))
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"))
            .map(|e| (e.metadata().map(|m| m.len()).unwrap_or(0), e.path().to_path_buf()))
            .collect();
        files.sort_by(|a, b| b.0.cmp(&a.0));
        for (size, path) in files.into_iter().take(8) {
            let t = std::time::Instant::now();
            let source = parse::detect(&path).unwrap();
            let events = parse::parse_file(&path, source).unwrap().events;
            let json = serde_json::to_string(&events).unwrap();
            println!(
                "{:?} file={}KB events={} payload={}KB images={} took={}ms",
                source,
                size / 1024,
                events.len(),
                json.len() / 1024,
                events.iter().map(|e| e.images.len()).sum::<usize>(),
                t.elapsed().as_millis()
            );
        }
    }
}
