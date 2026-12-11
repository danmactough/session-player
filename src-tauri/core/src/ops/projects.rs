//! Projects as the sidebar lists them, which a user can merge into one another.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Ctx, DeviceId, OpError, PushedEvent, internal};
use crate::index;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveProjectRequest {
    /// The project whose sessions move. It no longer appears once they have.
    pub source: String,
    /// An existing project the sessions are listed under from then on.
    pub target: String,
}

pub(super) fn move_project(ctx: &Arc<Ctx>, _device: &DeviceId, req: &MoveProjectRequest) -> Result<(), OpError> {
    if req.source.is_empty() || req.target.is_empty() {
        return Err(OpError::BadRequest("Pick both the project to move and the one to move it to.".to_string()));
    }
    if req.source == req.target {
        return Err(OpError::BadRequest("A project can't be moved into itself.".to_string()));
    }
    let mut conn = index::open(&ctx.paths.db).map_err(internal)?;
    index::move_project(&mut conn, &req.source, &req.target).map_err(internal)?;
    // The list changed without an index pass, so listeners are told to read it again.
    ctx.publish(PushedEvent::IndexDone(index::IndexStats::default()));
    Ok(())
}
