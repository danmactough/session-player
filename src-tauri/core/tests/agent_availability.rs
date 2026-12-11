use session_player_core::llm::process::check_version;
use std::os::unix::fs::PermissionsExt;

#[path = "../../testutil/tempdir.rs"]
mod tempdir;

#[test]
fn availability_requires_the_command_to_start_successfully() {
    let dir = tempdir::TempDir::new("agent-check");
    let command = dir.join("agent");
    std::fs::write(&command, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(check_version(&command, &[]).is_ok());
    std::fs::write(&command, "#!/bin/sh\nexit 1\n").unwrap();
    assert!(check_version(&command, &[]).is_err());
    assert!(check_version(std::path::Path::new("/no/such/command"), &[]).is_err());
}
