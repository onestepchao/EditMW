//! Bridges `editroom-mcp` (`McpBackend`) and `editroom-magic` onto the live `AppState`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use editroom_core::{MediaAsset, Project, WorkspaceState};
use editroom_export::{export_project, ExportResult, ExportSettings};
use editroom_magic::{run_local_magic, LocalRecipe};
use editroom_mcp::{AgentCursorEvent, ExportStatusSummary, McpBackend};
use parking_lot::Mutex;
use uuid::Uuid;

use crate::playback::ProjectPlayback;
use crate::ExportJobStatus;

pub struct TauriMcpBackend {
    pub workspace: Arc<Mutex<WorkspaceState>>,
    pub playback: Arc<ProjectPlayback>,
    pub export_status: Arc<Mutex<Option<ExportJobStatus>>>,
    pub export_cancel: Arc<AtomicBool>,
    pub project_rev: Arc<AtomicU64>,
    pub cursor_seq: Arc<AtomicU64>,
    pub cursor_events: Arc<Mutex<Vec<AgentCursorEvent>>>,
}

impl TauriMcpBackend {
    pub fn push_cursor(&self, mut event: AgentCursorEvent) {
        let seq = self.cursor_seq.fetch_add(1, Ordering::SeqCst) + 1;
        event.seq = seq;
        let mut list = self.cursor_events.lock();
        list.push(event);
        if list.len() > 64 {
            let drain = list.len() - 64;
            list.drain(0..drain);
        }
    }
}

impl McpBackend for TauriMcpBackend {
    fn title(&self) -> String {
        let ws = self.workspace.lock();
        ws.active().title()
    }

    fn file_path(&self) -> Option<PathBuf> {
        let ws = self.workspace.lock();
        ws.active().file_path.clone()
    }

    fn project_snapshot(&self) -> (Project, f64) {
        let ws = self.workspace.lock();
        let ed = ws.active();
        (ed.project.clone(), ed.playhead)
    }

    fn mutate_project(&self, f: Box<dyn FnOnce(&mut Project) + Send>) -> Result<Project, String> {
        let snap = {
            let mut ws = self.workspace.lock();
            let ed = ws.active_mut();
            ed.mutate(|p| f(p));
            ed.project.clone()
        };
        self.playback.sync_project(&snap);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok(snap)
    }

    fn undo(&self) -> Result<usize, String> {
        let (ok, snap) = {
            let mut ws = self.workspace.lock();
            let ed = ws.active_mut();
            let ok = ed.undo();
            (ok, ed.project.clone())
        };
        if !ok {
            return Err("Nothing to undo.".into());
        }
        self.playback.sync_project(&snap);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok(snap.clips.len())
    }

    fn redo(&self) -> Result<usize, String> {
        let (ok, snap) = {
            let mut ws = self.workspace.lock();
            let ed = ws.active_mut();
            let ok = ed.redo();
            (ok, ed.project.clone())
        };
        if !ok {
            return Err("Nothing to redo.".into());
        }
        self.playback.sync_project(&snap);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok(snap.clips.len())
    }

    fn import_files(&self, paths: &[PathBuf]) -> Result<Vec<MediaAsset>, String> {
        let existing_by_path: std::collections::HashMap<String, Uuid> = {
            let ws = self.workspace.lock();
            ws.active()
                .project
                .assets
                .iter()
                .map(|a| (a.path.clone(), a.id))
                .collect()
        };
        let mut imported = Vec::with_capacity(paths.len());
        for p in paths {
            let path_str = p.to_string_lossy().into_owned();
            // Re-importing a previously missing/offline file reuses its existing asset ID (`851646a`)
            let existing_id = existing_by_path.get(&path_str).copied();
            let asset = self.playback.import_file(p, existing_id)?;
            imported.push(asset);
        }
        let snap = {
            let mut ws = self.workspace.lock();
            let ed = ws.active_mut();
            ed.mutate(|proj| {
                for a in &imported {
                    if let Some(slot) = proj.assets.iter_mut().find(|x| x.id == a.id || x.path == a.path) {
                        *slot = a.clone();
                    } else {
                        proj.assets.push(a.clone());
                    }
                }
            });
            ed.project.clone()
        };
        self.playback.sync_project(&snap);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok(imported)
    }

    fn tab_identity(&self) -> (String, u64) {
        let ws = self.workspace.lock();
        let ed = ws.active();
        (ed.slot.clone(), ed.projects_loaded)
    }

    fn new_project(
        &self,
        save_path: Option<PathBuf>,
        overwrite: bool,
    ) -> Result<(String, Option<PathBuf>), String> {
        if let Some(ref p) = save_path {
            if p.exists() && !overwrite {
                return Err(format!(
                    "{} already exists. Pass overwrite: true to replace it.",
                    p.display()
                ));
            }
        }
        let (title, saved, proj) = {
            let mut ws = self.workspace.lock();
            let rdir = ws.recovery_dir.clone();
            ws.empty_tab();
            let saved = if let Some(mut dest) = save_path {
                if dest.extension().is_none() {
                    dest.set_extension("room");
                }
                ws.active_mut().save_to(&dest, Some(&rdir))?;
                Some(dest)
            } else {
                None
            };
            let ed = ws.active();
            (ed.title(), saved, ed.project.clone())
        };
        self.playback.sync_project(&proj);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok((title, saved))
    }

    fn open_project(&self, path: PathBuf) -> Result<(String, Vec<String>), String> {
        if !path.is_file() {
            return Err(format!("No project file at {}.", path.display()));
        }
        let (title, proj) = {
            let mut ws = self.workspace.lock();
            ws.open_project(&path)?;
            let ed = ws.active();
            (ed.title(), ed.project.clone())
        };
        let mut missing = Vec::new();
        for a in &proj.assets {
            let ap = std::path::Path::new(a.effective_path());
            if ap.exists() {
                if self.playback.media.get(a.id).is_none() {
                    let _ = self.playback.import_file(ap, Some(a.id));
                }
            } else {
                missing.push(a.name.clone());
            }
        }
        self.playback.sync_project(&proj);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok((title, missing))
    }

    fn save_project(&self) -> Result<(), String> {
        let _ = self.save_project_as(None, true)?;
        Ok(())
    }

    fn save_project_as(&self, path: Option<PathBuf>, overwrite: bool) -> Result<PathBuf, String> {
        let mut ws = self.workspace.lock();
        let rdir = ws.recovery_dir.clone();
        let dest = match path {
            Some(mut p) => {
                if p.extension().is_none() {
                    p.set_extension("room");
                }
                let same_as_current = ws.active().file_path.as_deref() == Some(p.as_path());
                if p.exists() && !overwrite && !same_as_current {
                    return Err(format!(
                        "{} already exists. Pass overwrite: true to replace it.",
                        p.display()
                    ));
                }
                p
            }
            None => ws
                .active()
                .file_path
                .clone()
                .ok_or_else(|| "This project has never been saved; pass a path.".to_string())?,
        };
        ws.active_mut().save_to(&dest, Some(&rdir))?;
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok(dest)
    }

    fn playback_control(&self, action: &str, time_sec: Option<f64>) -> Result<(f64, bool), String> {
        match action {
            "play" => {
                self.playback.set_playing(true);
            }
            "pause" => {
                self.playback.set_playing(false);
            }
            "seek" => {
                let t = time_sec.unwrap_or(0.0).max(0.0);
                self.playback.seek(t);
                self.workspace.lock().active_mut().playhead = t;
                self.project_rev.fetch_add(1, Ordering::SeqCst);
            }
            _ => return Err("action is play, pause or seek.".into()),
        }
        Ok((self.playback.position_sec(), self.playback.is_playing()))
    }

    fn render_frame_png(
        &self,
        project: &Project,
        time_sec: f64,
        max_side: u32,
    ) -> Result<Vec<u8>, String> {
        self.playback.render_snapshot_png(project, time_sec, max_side)
    }

    fn start_export(&self, settings: ExportSettings, output_path: PathBuf) -> Result<String, String> {
        {
            let guard = self.export_status.lock();
            if let Some(st) = guard.as_ref() {
                if st.status == "running" {
                    return Err("An export is already running.".into());
                }
            }
        }
        let project = self.workspace.lock().active().project.clone();
        let media = Arc::clone(&self.playback.media);
        let status_arc = Arc::clone(&self.export_status);
        let cancel_arc = Arc::clone(&self.export_cancel);
        cancel_arc.store(false, Ordering::SeqCst);

        let path_str = output_path.to_string_lossy().into_owned();
        let initial = ExportJobStatus {
            id: Uuid::new_v4().to_string().to_uppercase(),
            status: "running".into(),
            progress: 0.0,
            output_path: path_str.clone(),
            encoder: None,
            loudness: None,
            file_bytes: None,
            error: None,
        };
        *status_arc.lock() = Some(initial);

        std::thread::Builder::new()
            .name("editmw-mcp-export".into())
            .spawn(move || {
                let status_prog = Arc::clone(&status_arc);
                let res: Result<ExportResult, String> = export_project(
                    &project,
                    &media,
                    &settings,
                    &output_path,
                    &[],
                    &cancel_arc,
                    |p| {
                        if let Some(st) = status_prog.lock().as_mut() {
                            st.progress = p.clamp(0.0, 1.0);
                        }
                    },
                );
                let mut guard = status_arc.lock();
                if let Some(st) = guard.as_mut() {
                    match res {
                        Ok(done) => {
                            st.status = "done".into();
                            st.progress = 1.0;
                            st.output_path = done.output_path;
                            st.encoder = Some(done.encoder);
                            st.loudness = done.loudness;
                            st.file_bytes = Some(done.file_bytes);
                        }
                        Err(e) => {
                            st.status = if cancel_arc.load(Ordering::Relaxed) {
                                "cancelled".into()
                            } else {
                                "failed".into()
                            };
                            st.error = Some(e);
                        }
                    }
                }
            })
            .map_err(|e| format!("failed to spawn export thread: {e}"))?;

        Ok(path_str)
    }

    fn export_status(&self) -> Vec<ExportStatusSummary> {
        let guard = self.export_status.lock();
        match guard.as_ref() {
            Some(st) => vec![ExportStatusSummary {
                file: st.output_path.clone(),
                status: st.status.clone(),
                progress: Some(st.progress),
                loudness: st.loudness,
                target_lufs: None,
                error: st.error.clone(),
            }],
            None => Vec::new(),
        }
    }

    fn auto_edit(&self) -> Result<Project, String> {
        let base = self.workspace.lock().active().project.clone();
        let recipe = LocalRecipe {
            whole_library: true,
            ..Default::default()
        };
        let (cut, _, _) = run_local_magic(&base, &self.playback.media, &recipe)?;
        let committed = cut.clone();
        let snap = {
            let mut ws = self.workspace.lock();
            let ed = ws.active_mut();
            ed.mutate(|p| *p = committed);
            ed.project.clone()
        };
        self.playback.sync_project(&snap);
        self.project_rev.fetch_add(1, Ordering::SeqCst);
        Ok(snap)
    }

    fn prepare_reversed_audio(&self, asset_id: Uuid) {
        self.playback.media.prepare_reversed_audio(asset_id);
    }

    fn record_cursor(&self, event: AgentCursorEvent) {
        self.push_cursor(event);
    }
}
