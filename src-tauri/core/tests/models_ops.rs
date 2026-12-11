// `list_models`: what the Settings picker offers for each model backend.
#[path = "../../testutil/tempdir.rs"]
mod tempdir;
#[path = "common/ops.rs"]
mod common;

use common::FakeClaude;
use session_player_core::ops::{self, LIST_MODELS, ListModelsRequest, OpError};
use tempdir::TempDir;

#[test]
fn list_models_gives_the_backends_defaults_and_models_with_their_context_windows() {
    let dir = TempDir::new("models-claude");
    let fake = FakeClaude::new(&dir);
    let ctx = common::open_simple(&dir, Some(fake.claude()));
    let list = ops::call(&ctx, &LIST_MODELS, &ListModelsRequest { backend: Some("claude".into()) }).expect("list_models");
    assert_eq!(list.unavailable, None);
    assert_eq!((list.analyze_default.id.as_str(), list.analyze_default.context_window), ("haiku", Some(200_000)));
    assert_eq!(list.report_default.id, "sonnet");
    assert_eq!(list.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["haiku", "sonnet", "opus"]);

    let err = ops::call(&ctx, &LIST_MODELS, &ListModelsRequest { backend: Some("gemini".into()) }).unwrap_err();
    assert!(matches!(err, OpError::BadRequest(_)), "{err:?}");
}

#[test]
fn with_no_backend_asked_for_list_models_names_the_one_analyze_uses() {
    let dir = TempDir::new("models-auto");
    let fake = FakeClaude::new(&dir);
    let ctx = common::open_simple(&dir, Some(fake.claude()));
    let list = ops::call(&ctx, &LIST_MODELS, &ListModelsRequest { backend: None }).expect("list_models");
    assert_eq!(list.backend, "claude", "the first backend whose CLI is found");

    let save = |prefs: &str| {
        use session_player_core::ops::{SET_SETTING, SetSettingRequest};
        ops::call(&ctx, &SET_SETTING, &SetSettingRequest { key: "prefs".into(), value: prefs.into() }).expect("set_setting");
    };
    save(r#"{"modelBackend":"pi"}"#);
    let list = ops::call(&ctx, &LIST_MODELS, &ListModelsRequest { backend: None }).expect("list_models");
    assert_eq!(list.backend, "pi", "the one picked in Settings");
}
