// `sp doctor` starts a coding agent on a report's recommended actions: the one named with
// --agent, else the model backend picked in the app's Settings, else the first installed.

#[path = "../../testutil/tempdir.rs"]
mod tempdir;

mod common;

use common::{Machine, stderr};
use tempdir::TempDir;

fn calls(machine: &Machine, name: &str) -> String {
    std::fs::read_to_string(machine.bin.join(format!("{name}.calls"))).unwrap_or_default()
}

#[test]
fn sp_doctor_starts_the_agent_asked_for_or_the_one_picked_in_settings() {
    let dir = TempDir::new("cli-doctor");
    let machine = Machine::new(&dir, "alpha");
    let checkout = machine.checkout("widgets");
    machine.session(&checkout, "aaaa1111-widgets", "2026-03-10");
    common::ok(&machine.sp(&["index"]), "sp index");
    machine.save_report("r1", "Widgets", 2);
    for agent in ["claude", "codex", "pi"] {
        machine.stub(agent, "", 0);
    }

    let output = machine.sp(&["doctor", "r1", "--agent", "pi"]);
    common::ok(&output, "sp doctor --agent pi");
    assert!(stderr(&output).contains("Starting pi on “Widgets”"), "{}", stderr(&output));
    assert!(calls(&machine, "pi").contains("Session Player wrote a report"), "pi gets the prompt: {}", calls(&machine, "pi"));

    // No --agent: the backend saved in the app's prefs.
    let conn = session_player_core::index::open(&machine.data.join("index.sqlite")).unwrap();
    conn.execute("INSERT OR REPLACE INTO settings(key, value) VALUES('ui.prefs', ?1)", [r#"{"modelBackend":"codex"}"#]).unwrap();
    common::ok(&machine.sp(&["doctor", "r1"]), "sp doctor");
    assert!(calls(&machine, "codex").contains("Session Player wrote a report"), "{}", calls(&machine, "codex"));
    assert!(calls(&machine, "claude").is_empty(), "claude isn't started: {}", calls(&machine, "claude"));

    // Nothing saved and no claude: the first installed of the others.
    conn.execute("DELETE FROM settings WHERE key='ui.prefs'", []).unwrap();
    std::fs::remove_file(machine.bin.join("claude")).unwrap();
    std::fs::remove_file(machine.bin.join("codex.calls")).unwrap();
    common::ok(&machine.sp(&["doctor", "r1"]), "sp doctor");
    assert!(calls(&machine, "codex").contains("Session Player wrote a report"), "{}", calls(&machine, "codex"));

    let missing = machine.sp(&["doctor", "r1", "--agent", "gemini"]);
    assert_eq!(missing.status.code(), Some(2), "an unknown agent is a usage error: {}", stderr(&missing));
}
