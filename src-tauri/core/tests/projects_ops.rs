// Projects merge into one another: the sessions move, stay there through index passes, and new
// sessions in the moved project follow.
#[path = "../../testutil/tempdir.rs"]
mod tempdir;
#[path = "common/ops.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use session_player_core::ops::{self, Ctx, MOVE_PROJECT, MoveProjectRequest, OpError, REINDEX, ReindexRequest};
use tempdir::TempDir;

fn projects_of(ctx: &Arc<Ctx>) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = common::rows(ctx).into_iter().map(|r| (r.native_id, r.project)).collect();
    rows.sort();
    rows
}

/// A one-turn session held in `checkout`, whose project is the checkout.
fn session_in(home: &Path, checkout: &str, id: &str) {
    common::session_file(common::SessionFile { home, cwd: &PathBuf::from(checkout).join("src"), id, prompt: "Sort the receipts by date", images: &[], linked_images: &[] });
}

fn move_project(ctx: &Arc<Ctx>, source: &str, target: &str) -> Result<(), OpError> {
    ops::call(ctx, &MOVE_PROJECT, &MoveProjectRequest { source: source.to_string(), target: target.to_string() })
}

fn reindex_all(ctx: &Arc<Ctx>) {
    let id = ops::call(ctx, &REINDEX, &ReindexRequest { full: true }).expect("reindex");
    common::wait_done(ctx, &id);
}

#[test]
fn moved_sessions_stay_with_their_new_project_through_index_passes_and_new_sessions_follow() {
    let dir = TempDir::new("projects-ops");
    let ctx = common::open(common::Open { dir: &dir, claude: None, upload_cap: None, register_claude_root: true });
    let home = common::home(&dir);
    let alpha = common::checkout(&home, "alpha").to_string_lossy().into_owned();
    let beta = common::checkout(&home, "beta").to_string_lossy().into_owned();
    let gamma = common::checkout(&home, "gamma").to_string_lossy().into_owned();
    session_in(&home, &alpha, "a1");
    session_in(&home, &beta, "b1");
    common::reindex(&ctx);
    common::wait_until("a1 and b1 are listed under their checkouts", || {
        projects_of(&ctx) == [("a1".to_string(), alpha.clone()), ("b1".to_string(), beta.clone())]
    });

    move_project(&ctx, &alpha, &beta).expect("move alpha into beta");
    assert_eq!(projects_of(&ctx), [("a1".to_string(), beta.clone()), ("b1".to_string(), beta.clone())]);

    // The pass derives each session's project from its folder again; the move keeps them together,
    // and a session indexed later from alpha's folder is listed under beta too.
    session_in(&home, &alpha, "a2");
    reindex_all(&ctx);
    common::wait_until("a2 is listed under beta", || {
        projects_of(&ctx) == [("a1".to_string(), beta.clone()), ("a2".to_string(), beta.clone()), ("b1".to_string(), beta.clone())]
    });

    // Moving beta on carries what was moved into it.
    session_in(&home, &gamma, "g1");
    common::reindex(&ctx);
    move_project(&ctx, &beta, &gamma).expect("move beta into gamma");
    assert_eq!(
        projects_of(&ctx),
        [("a1".to_string(), gamma.clone()), ("a2".to_string(), gamma.clone()), ("b1".to_string(), gamma.clone()), ("g1".to_string(), gamma.clone())]
    );
    session_in(&home, &alpha, "a3");
    common::reindex(&ctx);
    common::wait_until("a3 is listed under gamma", || projects_of(&ctx).len() == 5 && projects_of(&ctx).iter().all(|(_, project)| *project == gamma));
}

#[test]
fn a_project_cannot_be_moved_into_itself() {
    let dir = TempDir::new("projects-ops-self");
    let ctx = common::open(common::Open { dir: &dir, claude: None, upload_cap: None, register_claude_root: true });
    let before = common::events(&ctx).len();
    assert!(matches!(move_project(&ctx, "/code/app", "/code/app"), Err(OpError::BadRequest(_))));
    // Nothing changed, so listeners weren't told to read the list again.
    assert_eq!(common::events(&ctx).len(), before);
}
