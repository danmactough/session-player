// Files and folders the index can't read are reported, keep their sessions, and are read once
// they can be again.
#![cfg(unix)]
#[path = "../../testutil/tempdir.rs"]
mod tempdir;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use session_player_core::index::{self, IndexStats};
use tempdir::TempDir;

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn line(text: &str) -> String {
    format!(r#"{{"type":"user","sessionId":"s1","timestamp":"2026-11-01T10:00:00Z","message":{{"role":"user","content":"{text}"}}}}"#) + "\n"
}

#[test]
fn unreadable_files_and_folders_keep_their_sessions_until_they_can_be_read_again() {
    for (locked_name, full) in [("root/project/a.jsonl", false), ("root/project/a.jsonl", true), ("root/project", false), ("root", true)] {
        let dir = TempDir::new("core-index-unreadable");
        let session = dir.join("root/project/a.jsonl");
        std::fs::create_dir_all(session.parent().unwrap()).unwrap();
        std::fs::write(&session, line("first prompt")).unwrap();
        let mut conn = index::open(&dir.join("index.sqlite")).unwrap();
        index::add_root(&conn, &dir.join("root").to_string_lossy()).unwrap();
        let mut pass = |full: bool| -> (IndexStats, i64) {
            let stats = index::run(&mut conn, full, None, &|_, _| {}).unwrap();
            let turns = conn.query_row("SELECT COALESCE(SUM(user_turns), 0) FROM sessions", [], |r| r.get(0)).unwrap();
            (stats, turns)
        };
        assert_eq!(pass(false).1, 1);

        std::fs::write(&session, line("first prompt") + &line("second prompt")).unwrap();
        let locked = dir.join(locked_name);
        let mode = if locked.is_dir() { 0o755 } else { 0o644 };
        set_mode(&locked, 0o000);
        // Root reads anything, so there is nothing to test.
        if std::fs::File::open(&locked).is_ok() {
            return;
        }
        let (stats, turns) = pass(full);
        set_mode(&locked, mode);

        assert_eq!(stats.unreadable, vec![locked.to_string_lossy().into_owned()], "{locked_name} full={full}");
        assert_eq!((stats.removed, turns), (0, 1), "{locked_name} full={full}");
        let (stats, turns) = pass(false);
        assert_eq!((stats.unreadable.len(), turns), (0, 2), "{locked_name} full={full}");
    }
}

#[test]
fn a_file_first_seen_unreadable_is_indexed_once_only_its_permissions_change() {
    let dir = TempDir::new("core-index-unreadable-new");
    let session = dir.join("root/a.jsonl");
    std::fs::create_dir_all(session.parent().unwrap()).unwrap();
    std::fs::write(&session, line("first prompt")).unwrap();
    set_mode(&session, 0o000);
    if std::fs::File::open(&session).is_ok() {
        return;
    }
    let mut conn = index::open(&dir.join("index.sqlite")).unwrap();
    index::add_root(&conn, &dir.join("root").to_string_lossy()).unwrap();
    assert_eq!(index::run(&mut conn, false, None, &|_, _| {}).unwrap().unreadable.len(), 1);

    set_mode(&session, 0o644);

    assert_eq!(index::run(&mut conn, false, None, &|_, _| {}).unwrap().updated, 1);
}
