//! What the Settings picker offers for the model backend: whether its CLI is
//! installed, its default models, and the models it lists with their context
//! windows.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Ctx, DeviceId, OpError};
use crate::llm::{self, Task};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ListModelsRequest {
    /// One of `llm::BACKENDS`. None is the one Analyze uses now: the one picked in Settings,
    /// else the first installed.
    #[serde(default)]
    pub backend: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelList {
    /// The backend listed; with no backend asked for, the one Analyze uses now.
    pub backend: String,
    /// Why the backend can't run on this machine, such as its CLI not being installed.
    pub unavailable: Option<String>,
    pub analyze_default: DefaultModel,
    pub report_default: DefaultModel,
    pub models: Vec<llm::ModelInfo>,
    /// Why the models couldn't be listed; the backend may still run.
    pub models_error: Option<String>,
}

/// The model a task uses when none is picked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DefaultModel {
    /// Empty when the CLI picks its own default.
    pub id: String,
    /// The CLI's own default model, when `id` is empty and it can be read.
    pub resolved: Option<String>,
    /// In tokens, when the backend knows it.
    pub context_window: Option<u64>,
}

pub(super) fn list_models(ctx: &Arc<Ctx>, _device: &DeviceId, req: &ListModelsRequest) -> Result<ModelList, OpError> {
    let name = match &req.backend {
        Some(name) if llm::BACKENDS.contains(&name.as_str()) => name.clone(),
        Some(name) => return Err(OpError::BadRequest(format!("Unknown model backend {name:?}"))),
        // None installed: report the first, which says what to install.
        None => ctx.backend_name().unwrap_or_else(|_| llm::BACKENDS[0].to_string()),
    };
    let backend = match ctx.backend_named(&name).and_then(|backend| { backend.check()?; Ok(backend) }) {
        Ok(backend) => backend,
        Err(e) => {
            return Ok(ModelList {
                backend: name.clone(),
                unavailable: Some(e.to_string()),
                analyze_default: DefaultModel::default(),
                report_default: DefaultModel::default(),
                models: vec![],
                models_error: None,
            });
        }
    };
    let (models, models_error) = match backend.models() {
        Ok(models) => (models, None),
        Err(e) => (vec![], Some(super::first_line(&e))),
    };
    let default = |task: Task| {
        let id = backend.default_model(task).to_string();
        let resolved = if id.is_empty() { backend.cli_default() } else { None };
        // From the list already fetched: listing pi's models takes seconds.
        let context_window = llm::window_in(&models, resolved.as_deref().unwrap_or(&id));
        DefaultModel { id, resolved, context_window }
    };
    Ok(ModelList {
        backend: name,
        unavailable: None,
        analyze_default: default(Task::Analyze),
        report_default: default(Task::Report),
        models,
        models_error,
    })
}
