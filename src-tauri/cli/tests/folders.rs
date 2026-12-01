// `sp folders` lists and changes the folders this machine's sessions are read from, and a paired
// device can only list them.

#[path = "../../testutil/tempdir.rs"]
mod tempdir;

mod common;

use common::{Machine, ok, stderr};
use tempdir::TempDir;

#[test]
fn sp_folders_adds_updates_and_removes_folders_and_removing_the_last_one_sticks() {
    let dir = TempDir::new("cli-folders");
    let machine = Machine::new(&dir, "alpha");
    let widgets = machine.checkout("widgets");
    let elsewhere = dir.join("elsewhere");
    common::claude_session(&elsewhere, &widgets, "aaaa1111-elsewhere", "2026-03-10");
    let default = machine.home.join(".claude/projects").to_string_lossy().into_owned();
    let added = elsewhere.join(".claude/projects").to_string_lossy().into_owned();
    let empty = machine.root.join("empty");
    std::fs::create_dir_all(&empty).unwrap();

    // Relative to sp's current folder, which is the machine's root.
    let output = ok(&machine.sp(&["folders", "add", "../elsewhere/.claude/projects/"]), "sp folders add");
    assert!(output.contains("(1 sessions)"), "{output}");

    let output = ok(&machine.sp(&["folders", "add", &added]), "sp folders add");
    let listed = ok(&machine.sp(&["folders"]), "sp folders");
    assert!(listed.contains(&default) && listed.contains("(1 sessions)"), "{output}\n{listed}");

    ok(&machine.sp(&["folders", "update", &default, "empty"]), "sp folders update");
    let listed = ok(&machine.sp(&["folders", "list"]), "sp folders list");
    assert!(!listed.contains(&default) && listed.contains(&*empty.to_string_lossy()), "{listed}");

    let missing = machine.sp(&["folders", "remove", &default]);
    assert!(!missing.status.success() && stderr(&missing).contains("isn't one of the session folders"), "{}", stderr(&missing));

    for line in listed.lines() {
        let folder = line.split("  (").next().unwrap();
        ok(&machine.sp(&["folders", "remove", folder]), "sp folders remove");
    }
    let listed = ok(&machine.sp(&["folders"]), "sp folders");
    assert!(listed.starts_with("No session folders."), "{listed}");
}

#[test]
fn sp_folders_goes_through_a_running_local_server() {
    let dir = TempDir::new("cli-folders-served");
    let machine = Machine::new(&dir, "alpha");
    let _server = machine.serve_local();
    let extra = machine.root.join("extra");
    std::fs::create_dir_all(&extra).unwrap();

    ok(&machine.sp(&["folders", "add", "extra"]), "sp folders add");
    ok(&machine.sp(&["folders", "remove", "extra"]), "sp folders remove");

    let listed = ok(&machine.sp(&["folders"]), "sp folders");
    assert!(!listed.contains(&*extra.to_string_lossy()), "{listed}");
}

#[test]
fn a_paired_device_can_list_a_servers_folders_but_not_change_them() {
    let dir = TempDir::new("cli-remote-folders");
    let alpha = Machine::new(&dir, "alpha");
    let beta = Machine::new(&dir, "beta");
    let _server = alpha.serve_external();
    common::pair(&alpha, &beta, "lab");
    let root = alpha.home.join(".claude/projects").to_string_lossy().into_owned();

    let refused = beta.sp(&["--server", "lab", "folders", "remove", &root]);

    assert!(!refused.status.success() && stderr(&refused).contains("Only lab can change"), "{}", stderr(&refused));
    let listed = ok(&beta.sp(&["--server", "lab", "folders"]), "sp --server lab folders");
    assert!(listed.contains(&root), "{listed}");
}
