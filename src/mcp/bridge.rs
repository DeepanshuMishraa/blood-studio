//! The seam between the MCP server (tokio threads) and the GPUI app (main thread).
//!
//! `AsyncApp` is not `Send`, so tokio handlers cannot touch it. They post a [`Command`] to a
//! channel the app pumps on its foreground executor and await the reply. Every command is
//! handled synchronously on the main thread; anything slow is moved to a worker thread by the
//! caller and only the cheap main-thread part happens here.

use crate::media::{self, Recording};
use crate::project::Project;
use crate::render::Renderer;
use crate::screens;
use crate::store;
use crate::ui::editor::Editor;
use futures_channel::{mpsc, oneshot};
use futures_core::Stream;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

type Reply<T> = oneshot::Sender<Result<T, String>>;

/// A project plus where it came from and whether a live editor owns it.
#[derive(Clone, Debug, Serialize)]
pub struct ProjectView {
    pub dir: PathBuf,
    /// True when the change went through an open editor (undo entry, live preview).
    pub live: bool,
    pub project: Project,
}

/// A capture target as the MCP client describes it. Resolved to a [`media::Target`] on the
/// main thread, because displays and the pointer are AppKit queries.
#[derive(Clone, Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TargetRequest {
    /// The display under the pointer when `id` is omitted.
    Display { id: Option<u32> },
    Window { id: u32 },
    /// Display-local points. The display under the pointer is used when `display` is omitted.
    Area {
        display: Option<u32>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// An iPhone or iPad on a cable, by its id from `phones_list`. The first connected one when
    /// `id` is omitted.
    Phone { id: Option<String> },
}

#[derive(Clone, Debug, Serialize)]
pub struct DisplayRow {
    pub id: u32,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub top_inset: f32,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct WindowRow {
    pub id: u32,
    pub pid: i32,
    pub app: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct AppStatus {
    pub pid: u32,
    pub library_root: PathBuf,
    pub editor_count: usize,
    pub active_editor: Option<PathBuf>,
    pub recording: bool,
    pub port: u16,
    pub version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct JobProgress {
    pub done: u64,
    pub total: u64,
    pub percent: f32,
    pub remaining_secs: f64,
}

pub struct Job {
    pub status: JobStatus,
    pub progress: Option<JobProgress>,
    pub output: Option<PathBuf>,
    pub error: Option<String>,
    pub cancel: Arc<AtomicBool>,
}

/// One live recording, held across MCP calls so stop/pause/status can reach it.
pub struct ActiveRecording {
    pub id: String,
    pub dir: PathBuf,
    pub target: String,
    pub started: Instant,
    pub paused: bool,
    pub recording: Recording,
    /// Whether system audio was requested, so import can build the right project.
    pub system_audio: bool,
    /// Whether a microphone was requested.
    pub mic: bool,
    /// Bare for a whole display, Framed for a window or area.
    pub framing: crate::project::Framing,
}

pub enum Command {
    Read {
        dir: Option<PathBuf>,
        reply: Reply<ProjectView>,
    },
    Mutate {
        dir: Option<PathBuf>,
        f: Box<dyn FnOnce(&mut Project) -> Result<(), String> + Send>,
        reply: Reply<ProjectView>,
    },
    OpenEditor {
        dir: PathBuf,
        reply: Reply<()>,
    },
    Undo {
        dir: Option<PathBuf>,
        reply: Reply<ProjectView>,
    },
    Redo {
        dir: Option<PathBuf>,
        reply: Reply<ProjectView>,
    },
    Seek {
        dir: Option<PathBuf>,
        t: f64,
        reply: Reply<()>,
    },
    Status {
        reply: Reply<AppStatus>,
    },
    Displays {
        reply: Reply<Vec<DisplayRow>>,
    },
    Windows {
        reply: Reply<Vec<WindowRow>>,
    },
    ResolveTarget {
        request: TargetRequest,
        reply: Reply<media::Target>,
    },
}

#[derive(Clone)]
pub struct Bridge {
    tx: mpsc::UnboundedSender<Command>,
    pub renderer: Arc<Renderer>,
    pub port: Arc<AtomicU16>,
    pub recording: Arc<Mutex<Option<ActiveRecording>>>,
    pub jobs: Arc<Mutex<HashMap<String, Job>>>,
}

impl Bridge {
    pub fn new(tx: mpsc::UnboundedSender<Command>, renderer: Arc<Renderer>) -> Bridge {
        Bridge {
            tx,
            renderer,
            port: Arc::new(AtomicU16::new(0)),
            recording: Arc::new(Mutex::new(None)),
            jobs: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn send<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> Result<T, String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .unbounded_send(make(reply))
            .map_err(|_| "The Rec app is shutting down.".to_string())?;
        rx.await
            .map_err(|_| "The Rec app did not answer the request.".to_string())?
    }

    pub async fn read(&self, dir: Option<PathBuf>) -> Result<ProjectView, String> {
        self.send(|reply| Command::Read { dir, reply }).await
    }

    pub async fn mutate(
        &self,
        dir: Option<PathBuf>,
        f: Box<dyn FnOnce(&mut Project) -> Result<(), String> + Send>,
    ) -> Result<ProjectView, String> {
        self.send(|reply| Command::Mutate { dir, f, reply }).await
    }

    pub async fn open_editor(&self, dir: PathBuf) -> Result<(), String> {
        self.send(|reply| Command::OpenEditor { dir, reply }).await
    }

    pub async fn undo(&self, dir: Option<PathBuf>) -> Result<ProjectView, String> {
        self.send(|reply| Command::Undo { dir, reply }).await
    }

    pub async fn redo(&self, dir: Option<PathBuf>) -> Result<ProjectView, String> {
        self.send(|reply| Command::Redo { dir, reply }).await
    }

    pub async fn seek(&self, dir: Option<PathBuf>, t: f64) -> Result<(), String> {
        self.send(|reply| Command::Seek { dir, t, reply }).await
    }

    pub async fn status(&self) -> Result<AppStatus, String> {
        self.send(|reply| Command::Status { reply }).await
    }

    pub async fn displays(&self) -> Result<Vec<DisplayRow>, String> {
        self.send(|reply| Command::Displays { reply }).await
    }

    pub async fn windows(&self) -> Result<Vec<WindowRow>, String> {
        self.send(|reply| Command::Windows { reply }).await
    }

    pub async fn resolve_target(&self, request: TargetRequest) -> Result<media::Target, String> {
        match request {
            // Listing phones runs the helper for up to seconds; keep it off the main thread.
            TargetRequest::Phone { id } => resolve_phone(id).await,
            request => {
                self.send(|reply| Command::ResolveTarget { request, reply })
                    .await
            }
        }
    }

    /// Register a job that a worker thread will drive, and return its id.
    pub fn add_job(&self) -> (String, Arc<AtomicBool>) {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        self.jobs.lock().unwrap().insert(
            id.clone(),
            Job {
                status: JobStatus::Running,
                progress: None,
                output: None,
                error: None,
                cancel: cancel.clone(),
            },
        );
        (id, cancel)
    }

    pub fn job_progress(&self, id: &str, done: u64, total: u64, remaining_secs: f64) {
        if let Some(job) = self.jobs.lock().unwrap().get_mut(id) {
            job.progress = Some(JobProgress {
                done,
                total,
                percent: if total == 0 {
                    0.0
                } else {
                    done as f32 / total as f32 * 100.0
                },
                remaining_secs,
            });
        }
    }

    pub fn finish_job(&self, id: &str, result: Result<PathBuf, String>) {
        if let Some(job) = self.jobs.lock().unwrap().get_mut(id) {
            match result {
                Ok(path) => {
                    job.status = JobStatus::Done;
                    job.output = Some(path);
                }
                Err(e) => {
                    job.status = if job.cancel.load(Ordering::Relaxed) {
                        JobStatus::Cancelled
                    } else {
                        JobStatus::Failed
                    };
                    job.error = Some(e);
                }
            }
        }
    }

    pub fn cancel_job(&self, id: &str) -> bool {
        match self.jobs.lock().unwrap().get(id) {
            Some(job) => {
                job.cancel.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }
}

/// Start pumping commands on the GPUI foreground executor.
pub fn pump(cx: &mut App, bridge: Bridge, mut rx: mpsc::UnboundedReceiver<Command>) {
    cx.spawn(async move |cx| {
        loop {
            let next = std::future::poll_fn(|w| std::pin::Pin::new(&mut rx).poll_next(w)).await;
            let Some(command) = next else { break };
            let _ = cx.update(|cx| handle(cx, &bridge, command));
        }
    })
    .detach();
}

fn handle(cx: &mut App, bridge: &Bridge, command: Command) {
    match command {
        Command::Read { dir, reply } => {
            let _ = reply.send(read(cx, dir));
        }
        Command::Mutate { dir, f, reply } => {
            let _ = reply.send(mutate(cx, dir, f));
        }
        Command::OpenEditor { dir, reply } => {
            let result = match store::load(&dir) {
                Ok(_) => {
                    crate::open_editor(dir, cx);
                    Ok(())
                }
                Err(e) => Err(e),
            };
            let _ = reply.send(result);
        }
        Command::Undo { dir, reply } => {
            let result = with_editor(cx, dir.as_deref(), |ed, _window, cx| ed.undo(cx));
            let _ = reply.send(result.and_then(|dir| view(cx, dir, true)));
        }
        Command::Redo { dir, reply } => {
            let result = with_editor(cx, dir.as_deref(), |ed, _window, cx| ed.redo(cx));
            let _ = reply.send(result.and_then(|dir| view(cx, dir, true)));
        }
        Command::Seek { dir, t, reply } => {
            let result = with_editor(cx, dir.as_deref(), |ed, _window, cx| {
                ed.seek(t, cx);
            });
            let _ = reply.send(result.map(|_| ()));
        }
        Command::Status { reply } => {
            let active = cx
                .active_window()
                .and_then(|w| w.downcast::<Editor>())
                .and_then(|h| h.read(cx).ok().map(|ed| ed.dir.clone()));
            let count = cx
                .windows()
                .into_iter()
                .filter(|w| w.downcast::<Editor>().is_some())
                .count();
            let _ = reply.send(Ok(AppStatus {
                pid: std::process::id(),
                library_root: store::root(),
                editor_count: count,
                active_editor: active,
                recording: bridge.recording.lock().unwrap().is_some(),
                port: bridge.port.load(Ordering::Relaxed),
                version: env!("CARGO_PKG_VERSION").to_string(),
            }));
        }
        Command::Displays { reply } => {
            let rows = screens::Screen::all()
                .into_iter()
                .map(|s| {
                    let (pw, ph) = s.pixels();
                    DisplayRow {
                        id: s.id,
                        name: s.name,
                        x: s.frame.x,
                        y: s.frame.y,
                        w: s.frame.w,
                        h: s.frame.h,
                        scale: s.scale,
                        top_inset: s.top_inset,
                        pixel_width: pw,
                        pixel_height: ph,
                    }
                })
                .collect();
            let _ = reply.send(Ok(rows));
        }
        Command::Windows { reply } => {
            let rows = screens::windows()
                .into_iter()
                .map(|w| WindowRow {
                    id: w.id,
                    pid: w.pid,
                    app: w.app,
                    x: w.frame.x,
                    y: w.frame.y,
                    w: w.frame.w,
                    h: w.frame.h,
                })
                .collect();
            let _ = reply.send(Ok(rows));
        }
        Command::ResolveTarget { request, reply } => {
            let _ = reply.send(resolve_target(request));
        }
    }
}

fn read(cx: &App, dir: Option<PathBuf>) -> Result<ProjectView, String> {
    if let Some(handle) = find_editor(cx, dir.as_deref()) {
        let ed = handle.read(cx).map_err(|e| e.to_string())?;
        return Ok(ProjectView {
            dir: ed.dir.clone(),
            live: true,
            project: ed.project.clone(),
        });
    }
    let dir = dir.ok_or_else(|| {
        "No editor is open and no `dir` was given. Pass the capture folder from `captures_list`."
            .to_string()
    })?;
    let project = store::load(&dir)?;
    Ok(ProjectView {
        dir,
        live: false,
        project,
    })
}

fn mutate(
    cx: &mut App,
    dir: Option<PathBuf>,
    f: Box<dyn FnOnce(&mut Project) -> Result<(), String>>,
) -> Result<ProjectView, String> {
    if let Some(handle) = find_editor(cx, dir.as_deref()) {
        let (dir, mut next) = {
            let ed = handle.read(cx).map_err(|e| e.to_string())?;
            (ed.dir.clone(), ed.project.clone())
        };
        f(&mut next)?;
        next.sanitize();
        handle
            .update(cx, |ed, _window, cx| ed.edit(cx, |p| *p = next))
            .map_err(|e| e.to_string())?;
        return view(cx, dir, true);
    }
    let dir = dir.ok_or_else(|| {
        "No editor is open and no `dir` was given. Pass the capture folder from `captures_list`."
            .to_string()
    })?;
    let mut project = store::load(&dir)?;
    f(&mut project)?;
    project.sanitize();
    store::save(&dir, &project).map_err(|e| format!("Could not save the project: {e}"))?;
    Ok(ProjectView {
        dir,
        live: false,
        project,
    })
}

fn view(cx: &App, dir: PathBuf, live: bool) -> Result<ProjectView, String> {
    let project = if live {
        match find_editor(cx, Some(&dir)) {
            Some(handle) => handle
                .read(cx)
                .map_err(|e| e.to_string())?
                .project
                .clone(),
            None => store::load(&dir)?,
        }
    } else {
        store::load(&dir)?
    };
    Ok(ProjectView {
        dir,
        live,
        project,
    })
}

fn with_editor<R>(
    cx: &mut App,
    dir: Option<&std::path::Path>,
    f: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>) -> R,
) -> Result<PathBuf, String> {
    let handle = find_editor(cx, dir).ok_or_else(|| {
        if dir.is_some() {
            "No editor is open for this capture. undo, redo and preview_seek only work on a live editor. Call `capture_open` first."
        } else {
            "No editor is open. undo, redo and preview_seek only work on a live editor. Call `capture_open` first."
        }
        .to_string()
    })?;
    let dir = handle
        .read(cx)
        .map_err(|e| e.to_string())?
        .dir
        .clone();
    handle
        .update(cx, |ed, window, cx| f(ed, window, cx))
        .map_err(|e| e.to_string())?;
    Ok(dir)
}

/// The editor for `dir`, or the frontmost editor when no directory is given.
/// An omitted `dir` never falls through to some other open editor. Pass `dir` for that.
fn find_editor(cx: &App, dir: Option<&std::path::Path>) -> Option<WindowHandle<Editor>> {
    if let Some(dir) = dir {
        for window in cx.windows() {
            let Some(handle) = window.downcast::<Editor>() else {
                continue;
            };
            let Ok(ed) = handle.read(cx) else {
                continue;
            };
            if ed.dir == dir {
                return Some(handle);
            }
        }
        return None;
    }
    let active = cx.active_window().and_then(|w| w.downcast::<Editor>())?;
    active.read(cx).ok().map(|_| active)
}

async fn resolve_phone(id: Option<String>) -> Result<media::Target, String> {
    let phones = tokio::task::spawn_blocking(crate::phone::connected)
        .await
        .map_err(|e| format!("The iPhone lookup stopped unexpectedly: {e}"))?
        .map_err(|e| e.to_string())?;
    let found = match &id {
        Some(id) => phones.iter().find(|d| &d.id == id),
        None => phones.first(),
    };
    match (found, id) {
        (Some(d), _) => Ok(media::Target::Phone(d.id.clone())),
        (None, Some(id)) => Err(format!(
            "No connected iPhone or iPad has id `{id}`. Call phones_list for the current ids."
        )),
        (None, None) => Err(
            "No iPhone or iPad is connected. Connect one with a cable, unlock it and tap Trust on its screen."
                .to_string(),
        ),
    }
}

fn resolve_target(request: TargetRequest) -> Result<media::Target, String> {
    let screens = screens::Screen::all();
    let under_pointer = || {
        screens
            .iter()
            .find(|s| s.frame.contains(screens::pointer()))
            .or_else(|| screens.first())
            .cloned()
    };
    let by_id = |id: u32| screens.iter().find(|s| s.id == id).cloned();
    match request {
        TargetRequest::Display { id } => {
            let screen = match id {
                Some(id) => by_id(id).ok_or_else(|| format!("No display with id {id}."))?,
                None => under_pointer().ok_or_else(|| "No displays are connected.".to_string())?,
            };
            Ok(media::Target::Display(screen.id))
        }
        TargetRequest::Window { id } => Ok(media::Target::Window(id)),
        TargetRequest::Area {
            display,
            x,
            y,
            w,
            h,
        } => {
            let screen = match display {
                Some(id) => by_id(id).ok_or_else(|| format!("No display with id {id}."))?,
                None => under_pointer().ok_or_else(|| "No displays are connected.".to_string())?,
            };
            if w < 1.0 || h < 1.0 {
                return Err("Area width and height must be at least 1 point.".to_string());
            }
            let x = x.clamp(0.0, screen.frame.w - 1.0);
            let y = y.clamp(0.0, screen.frame.h - 1.0);
            let w = w.min(screen.frame.w - x).max(1.0);
            let h = h.min(screen.frame.h - y).max(1.0);
            Ok(media::Target::Area {
                display: screen.id,
                x,
                y,
                w,
                h,
            })
        }
        TargetRequest::Phone { .. } => Err(
            "Internal: a phone target reached the main-thread resolver. Bridge::resolve_target resolves phones; please report this.".to_string(),
        ),
    }
}
