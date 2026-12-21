//! Port of `Magic/MCPDraft.swift`: an isolated copy of the active `Project` addressed by
//! `/mcp?draft=<token>`. Magic AI runs execute all edits against the draft without touching
//! the visible timeline until finished, then commit the result in a single undo step and
//! replay cursor actions onto the UI.

use std::collections::HashMap;
use std::sync::Arc;

use editroom_core::{MediaAsset, Project};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftStep {
    pub tool: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
}

pub struct McpDraft {
    pub token: String,
    pub base: Project,
    pub project: Project,
    pub playhead: f64,
    pub calls: usize,
    pub last_tool: Option<String>,
    pub steps: Vec<DraftStep>,
    history: Vec<Project>,
    redo_stack: Vec<Project>,
}

impl McpDraft {
    pub fn new(project: Project, playhead: f64) -> Self {
        let token = Uuid::new_v4().simple().to_string();
        Self {
            token,
            base: project.clone(),
            project,
            playhead,
            calls: 0,
            last_tool: None,
            steps: Vec::new(),
            history: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn called(&mut self, tool: &str) {
        self.calls += 1;
        self.last_tool = Some(tool.to_string());
    }

    pub fn add_asset(&mut self, asset: MediaAsset) {
        if !self.base.assets.iter().any(|a| a.id == asset.id) {
            self.base.assets.push(asset.clone());
        }
        if !self.project.assets.iter().any(|a| a.id == asset.id) {
            self.project.assets.push(asset);
        }
    }

    pub fn mutate<F, R>(
        &mut self,
        tool: &str,
        label: impl Into<String>,
        clip_id: Option<Uuid>,
        time_sec: Option<f64>,
        track: Option<String>,
        f: F,
    ) -> R
    where
        F: FnOnce(&mut Project) -> R,
    {
        self.history.push(self.project.clone());
        self.redo_stack.clear();
        let res = f(&mut self.project);
        self.steps.push(DraftStep {
            tool: tool.to_string(),
            label: label.into(),
            clip_id,
            time_sec,
            track,
        });
        res
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.history.pop() else {
            return false;
        };
        let cur = std::mem::replace(&mut self.project, prev);
        self.redo_stack.push(cur);
        self.steps.pop();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let cur = std::mem::replace(&mut self.project, next);
        self.history.push(cur);
        true
    }

    pub fn has_changes(&self) -> bool {
        self.project != self.base || !self.steps.is_empty()
    }
}

#[derive(Default)]
pub struct DraftRegistry {
    drafts: Mutex<HashMap<String, Arc<Mutex<McpDraft>>>>,
}

impl DraftRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&self, project: Project, playhead: f64) -> Arc<Mutex<McpDraft>> {
        let draft = Arc::new(Mutex::new(McpDraft::new(project, playhead)));
        let token = draft.lock().token.clone();
        self.drafts.lock().insert(token, Arc::clone(&draft));
        draft
    }

    pub fn find(&self, token: &str) -> Option<Arc<Mutex<McpDraft>>> {
        self.drafts.lock().get(token).cloned()
    }

    pub fn close(&self, token: &str) -> Option<Arc<Mutex<McpDraft>>> {
        self.drafts.lock().remove(token)
    }
}
