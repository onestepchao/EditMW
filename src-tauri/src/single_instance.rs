//! Windows single-instance guard & `.room` / `.cutplay` argument forwarding.
//!
//! Uses a per-user Win32 Named Mutex (`Local\EditMW_SingleInstance_v1`) plus a
//! Win32 Named Pipe (`\\.\pipe\EditMW_SingleInstance_v1`) so double-clicking a
//! `.room` project file while EditMW is already running forwards the path to the
//! running window and focuses it instead of spawning a duplicate process.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

const DEFAULT_MUTEX_NAME: &str = "Local\\EditMW_SingleInstance_v1";
const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\EditMW_SingleInstance_v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForwardedLaunch {
    pub paths: Vec<String>,
    pub focus: bool,
}

/// Extract project files (`.room` / `.cutplay`) passed via command-line arguments
/// (either bare positional arguments from Windows shell file association or `--open <path>`).
pub fn extract_project_paths<S: AsRef<str>>(args: &[S]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut i = 1; // skip executable path
    while i < args.len() {
        let a = args[i].as_ref();
        if a == "--open" {
            if let Some(next) = args.get(i + 1) {
                let p = PathBuf::from(next.as_ref());
                if is_project_extension(&p) {
                    out.push(p);
                }
                i += 2;
                continue;
            }
        }
        if !a.starts_with("--") {
            let p = PathBuf::from(a);
            if is_project_extension(&p) {
                out.push(p);
            }
        }
        i += 1;
    }
    out
}

pub fn is_project_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            lower == "room" || lower == "cutplay"
        })
        .unwrap_or(false)
}

/// Returns true if CLI flags indicate a helper / automated verification run that
/// must NOT participate in the interactive GUI single-instance lock.
pub fn should_bypass_single_instance<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().skip(1).any(|a| {
        matches!(
            a.as_ref(),
            "--mcp"
                | "--smoke-test"
                | "--p1-bench"
                | "--p4-verify"
                | "--p5-verify"
                | "--p6-verify"
                | "--p7-verify"
                | "--no-single-instance"
        )
    })
}

/// Owns the primary instance Win32 Named Mutex handle until process exit.
pub struct PrimaryInstanceGuard {
    #[cfg(windows)]
    mutex: *mut c_void,
    pipe_name: String,
    stop: Arc<AtomicBool>,
}

#[cfg(windows)]
unsafe impl Send for PrimaryInstanceGuard {}
#[cfg(windows)]
unsafe impl Sync for PrimaryInstanceGuard {}

impl PrimaryInstanceGuard {
    /// Attempt to become the primary EditMW instance.
    ///
    /// Returns `Ok(Some(guard))` if this process is the primary instance.
    /// Returns `Ok(None)` if another EditMW instance is already running and we
    /// successfully forwarded the launch payload to it (caller should exit cleanly).
    pub fn acquire_or_forward(launch_paths: &[PathBuf]) -> Result<Option<Self>, String> {
        Self::acquire_or_forward_named(DEFAULT_MUTEX_NAME, DEFAULT_PIPE_NAME, launch_paths)
    }

    pub fn acquire_or_forward_named(
        mutex_name: &str,
        pipe_name: &str,
        launch_paths: &[PathBuf],
    ) -> Result<Option<Self>, String> {
        #[cfg(windows)]
        {
            let wide = to_wide(mutex_name);
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
            if handle.is_null() {
                // Restricted environment: fall back to running without single-instance lock.
                return Ok(Some(Self {
                    mutex: std::ptr::null_mut(),
                    pipe_name: pipe_name.to_string(),
                    stop: Arc::new(AtomicBool::new(false)),
                }));
            }
            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                let payload = ForwardedLaunch {
                    paths: launch_paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                    focus: true,
                };
                let forwarded = send_to_pipe(pipe_name, &payload);
                unsafe {
                    CloseHandle(handle);
                }
                if forwarded.is_ok() {
                    return Ok(None);
                }
                // Primary exists but pipe wasn't ready yet — still avoid duplicate window.
                return Ok(None);
            }
            Ok(Some(Self {
                mutex: handle,
                pipe_name: pipe_name.to_string(),
                stop: Arc::new(AtomicBool::new(false)),
            }))
        }
        #[cfg(not(windows))]
        {
            let _ = (mutex_name, launch_paths);
            Ok(Some(Self {
                pipe_name: pipe_name.to_string(),
                stop: Arc::new(AtomicBool::new(false)),
            }))
        }
    }

    /// Spawn a background thread listening for secondary instances forwarding
    /// `.room` / `.cutplay` paths or focus requests.
    pub fn start_listener<F>(&self, on_launch: F)
    where
        F: Fn(ForwardedLaunch) + Send + Sync + 'static,
    {
        #[cfg(windows)]
        {
            let pipe_name = self.pipe_name.clone();
            let stop = Arc::clone(&self.stop);
            let _ = std::thread::Builder::new()
                .name("editmw-single-instance".into())
                .spawn(move || {
                    let wide_pipe = to_wide(&pipe_name);
                    while !stop.load(Ordering::Relaxed) {
                        let pipe = unsafe {
                            CreateNamedPipeW(
                                wide_pipe.as_ptr(),
                                PIPE_ACCESS_INBOUND,
                                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                                PIPE_UNLIMITED_INSTANCES,
                                0,
                                16 * 1024,
                                0,
                                std::ptr::null(),
                            )
                        };
                        if pipe == INVALID_HANDLE_VALUE || pipe.is_null() {
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            continue;
                        }
                        let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
                        let ok = connected != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                        if ok && !stop.load(Ordering::Relaxed) {
                            let mut buf = Vec::new();
                            let mut chunk = [0u8; 4096];
                            loop {
                                let mut read_bytes: u32 = 0;
                                let r = unsafe {
                                    ReadFile(
                                        pipe,
                                        chunk.as_mut_ptr() as *mut c_void,
                                        chunk.len() as u32,
                                        &mut read_bytes,
                                        std::ptr::null_mut(),
                                    )
                                };
                                if r == 0 || read_bytes == 0 {
                                    break;
                                }
                                buf.extend_from_slice(&chunk[..read_bytes as usize]);
                                if buf.len() > 256 * 1024 {
                                    break;
                                }
                            }
                            if let Ok(msg) = serde_json::from_slice::<ForwardedLaunch>(&buf) {
                                on_launch(msg);
                            }
                        }
                        unsafe {
                            DisconnectNamedPipe(pipe);
                            CloseHandle(pipe);
                        }
                    }
                });
        }
        #[cfg(not(windows))]
        {
            let _ = on_launch;
        }
    }
}

impl Drop for PrimaryInstanceGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        {
            // Wake any blocking ConnectNamedPipe cleanly.
            let _ = send_to_pipe(
                &self.pipe_name,
                &ForwardedLaunch {
                    paths: Vec::new(),
                    focus: false,
                },
            );
            if !self.mutex.is_null() {
                unsafe {
                    CloseHandle(self.mutex);
                }
                self.mutex = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(windows)]
pub fn send_to_pipe(pipe_name: &str, payload: &ForwardedLaunch) -> Result<(), String> {
    let wide = to_wide(pipe_name);
    let data = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    for attempt in 0..8 {
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE && !h.is_null() {
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    h,
                    data.as_ptr() as *const c_void,
                    data.len() as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            unsafe {
                FlushFileBuffers(h);
                CloseHandle(h);
            }
            if ok != 0 && written as usize == data.len() {
                return Ok(());
            }
            return Err("short write to single-instance pipe".into());
        }
        if attempt < 7 {
            unsafe {
                WaitNamedPipeW(wide.as_ptr(), 150);
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    }
    Err("could not connect to running EditMW instance pipe".into())
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
#[cfg(windows)]
const ERROR_ALREADY_EXISTS: u32 = 183;
#[cfg(windows)]
const ERROR_PIPE_CONNECTED: u32 = 535;
#[cfg(windows)]
const PIPE_ACCESS_INBOUND: u32 = 0x0000_0001;
#[cfg(windows)]
const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
#[cfg(windows)]
const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
#[cfg(windows)]
const PIPE_WAIT: u32 = 0x0000_0000;
#[cfg(windows)]
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
#[cfg(windows)]
const GENERIC_WRITE: u32 = 0x4000_0000;
#[cfg(windows)]
const OPEN_EXISTING: u32 = 3;
#[cfg(windows)]
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

#[cfg(windows)]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn CreateNamedPipeW(
        lp_name: *const u16,
        dw_open_mode: u32,
        dw_pipe_mode: u32,
        n_max_instances: u32,
        n_out_buffer_size: u32,
        n_in_buffer_size: u32,
        n_default_time_out: u32,
        lp_security_attributes: *const c_void,
    ) -> *mut c_void;
    fn ConnectNamedPipe(h_named_pipe: *mut c_void, lp_overlapped: *mut c_void) -> i32;
    fn DisconnectNamedPipe(h_named_pipe: *mut c_void) -> i32;
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *const c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;
    fn ReadFile(
        h_file: *mut c_void,
        lp_buffer: *mut c_void,
        n_number_of_bytes_to_read: u32,
        lp_number_of_bytes_read: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        h_file: *mut c_void,
        lp_buffer: *const c_void,
        n_number_of_bytes_to_write: u32,
        lp_number_of_bytes_written: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn FlushFileBuffers(h_file: *mut c_void) -> i32;
    fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: u32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn extracts_room_and_cutplay_arguments() {
        let args = vec![
            "editmw.exe",
            "--no-single-instance",
            r"D:\Projects\Demo.room",
            "--open",
            r"D:\Projects\Legacy.cutplay",
            r"D:\Projects\notes.txt",
        ];
        assert!(should_bypass_single_instance(&args));
        let paths = extract_project_paths(&args);
        assert_eq!(
            paths,
            vec![
                PathBuf::from(r"D:\Projects\Demo.room"),
                PathBuf::from(r"D:\Projects\Legacy.cutplay"),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn named_mutex_and_pipe_forwards_room_path() {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let mutex = format!("Local\\EditMW_TestMutex_{suffix}");
        let pipe = format!(r"\\.\pipe\EditMW_TestPipe_{suffix}");

        let primary = PrimaryInstanceGuard::acquire_or_forward_named(&mutex, &pipe, &[])
            .expect("primary acquire")
            .expect("must be primary");

        let (tx, rx) = mpsc::channel();
        primary.start_listener(move |msg| {
            let _ = tx.send(msg);
        });
        std::thread::sleep(std::time::Duration::from_millis(80));

        // Second invocation detects existing mutex and forwards `.room` path over pipe.
        let second = PrimaryInstanceGuard::acquire_or_forward_named(
            &mutex,
            &pipe,
            &[PathBuf::from(r"C:\Videos\holiday.room")],
        )
        .expect("secondary forward");
        assert!(second.is_none(), "second instance should forward and yield None");

        let received = rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("primary should receive forwarded .room launch");
        assert_eq!(received.paths, vec![r"C:\Videos\holiday.room".to_string()]);
        assert!(received.focus);

        drop(primary);
    }
}
