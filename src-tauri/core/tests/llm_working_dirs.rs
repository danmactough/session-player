use session_player_core::llm::process::EmptyDir;

#[test]
fn concurrent_calls_have_independent_working_directories() {
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(16));
    let threads: Vec<_> = (0..16).map(|_| {
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            let dir = EmptyDir::new("concurrent-test").unwrap();
            std::fs::write(dir.0.join("marker"), "present").unwrap();
            barrier.wait();
            assert_eq!(std::fs::read_to_string(dir.0.join("marker")).unwrap(), "present");
            barrier.wait();
            dir.0.clone()
        })
    }).collect();
    let paths: std::collections::HashSet<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(paths.len(), 16);
}
