use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use session_player_core::llm::agent_path;

#[test]
fn agent_path_preserves_the_existing_path_and_adds_user_tools() {
    let home = Path::new("/Users/example");
    let path = agent_path(home, Some(OsStr::new("/custom/bin:/usr/bin")));
    let paths: Vec<PathBuf> = std::env::split_paths(&path).collect();
    assert_eq!(&paths[..2], [PathBuf::from("/custom/bin"), PathBuf::from("/usr/bin")]);
    assert!(paths.contains(&home.join(".local/bin")));
    assert!(paths.contains(&home.join(".npm-global/bin")));
    assert!(paths.contains(&PathBuf::from("/opt/homebrew/bin")));
    assert_eq!(paths.iter().filter(|p| *p == Path::new("/usr/bin")).count(), 1);
}
