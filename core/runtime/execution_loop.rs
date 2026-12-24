use serde::{Deserialize, Serialize};

use crate::path_guard::PathGuard;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum LifecycleState {
    OFF,
    RUNNING,
    PAUSED,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedCursor {
    pub step_index: usize,
    pub token_offset: usize,
    pub tracked_files: Vec<String>,
}

/// Cooperative execution loop handling manual-only On, Pause, Resume, and Shutdown.
pub struct ExecutionLoop {
    pub state: LifecycleState,
    pub cursor: Option<SavedCursor>,
}

impl Default for ExecutionLoop {
    fn default() -> Self {
        Self::new()
    }
}

impl ExecutionLoop {
    pub fn new() -> Self {
        Self {
            state: LifecycleState::OFF,
            cursor: None,
        }
    }

    pub fn manual_on(&mut self) {
        self.state = LifecycleState::RUNNING;
    }

    pub fn pause(&mut self, step_index: usize, token_offset: usize, tracked_files: Vec<String>) -> Result<(), String> {
        if self.state != LifecycleState::RUNNING {
            return Err("Can only pause from RUNNING state.".into());
        }
        self.state = LifecycleState::PAUSED;
        self.cursor = Some(SavedCursor {
            step_index,
            token_offset,
            tracked_files,
        });
        Ok(())
    }

    pub fn resume(&mut self, guard: &PathGuard) -> Result<SavedCursor, String> {
        if self.state != LifecycleState::PAUSED {
            return Err("Can only resume from PAUSED state.".into());
        }
        let cursor = self.cursor.clone().ok_or("No saved cursor to restore.")?;
        for f in &cursor.tracked_files {
            if !guard.check_path(f).allowed {
                return Err("Resume blocked: tracked file entered Restricted Area.".into());
            }
        }
        self.state = LifecycleState::RUNNING;
        Ok(cursor)
    }

    pub fn shutdown(&mut self) {
        self.state = LifecycleState::OFF;
        self.cursor = None;
    }
}
