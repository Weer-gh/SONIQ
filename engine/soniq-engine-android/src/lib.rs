//! SONIQ native control boundary. Handles are opaque IDs, not user pointers;
//! shutdown can race with queries without dereferencing a freed native object.
#[cfg(target_os = "android")]
mod jni_bridge;
#[cfg(target_os = "android")]
mod oboe_output;
mod output;
mod player;
mod render;
#[cfg(any(test, target_os = "android"))]
mod usb;
mod usb_stats;

use engine_api::{AudioSource, EngineCommand, EngineError as E, ErrorCode as ErrCode};
use player::{Action, Source, View};
use std::{
    collections::HashMap,
    ffi::{c_char, CStr, CString},
    fs::File,
    os::fd::{FromRawFd, OwnedFd},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{sync_channel, SyncSender},
        Arc, Mutex, OnceLock, RwLock,
    },
    thread::JoinHandle,
};
fn err(code: ErrCode, msg: impl Into<String>) -> E {
    E::new(code, msg)
}
struct Session {
    tx: SyncSender<Action>,
    shared: Arc<RwLock<View>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}
static HANDLES: OnceLock<Mutex<HashMap<u64, Arc<Session>>>> = OnceLock::new();
fn handles() -> &'static Mutex<HashMap<u64, Arc<Session>>> {
    HANDLES.get_or_init(Mutex::default)
}
fn session(h: u64) -> Result<Arc<Session>, E> {
    handles()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&h)
        .cloned()
        .ok_or_else(|| err(ErrCode::InvalidState, "Closed engine"))
}
fn create() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = sync_channel(128);
    let view = Arc::new(RwLock::new(View::default()));
    let shared = view.clone();
    let Ok(thread) = std::thread::Builder::new()
        .name("SONIQ decoder".into())
        .spawn(move || player::worker(rx, shared))
    else {
        return 0;
    };
    handles().lock().unwrap_or_else(|e| e.into_inner()).insert(
        id,
        Arc::new(Session {
            tx,
            shared: view,
            thread: Mutex::new(Some(thread)),
        }),
    );
    id
}
fn destroy(h: u64) {
    let s = handles()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&h);
    if let Some(s) = s {
        let _ = s.tx.send(Action::Shutdown);
        let t = s.thread.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(t) = t {
            let _ = t.join();
        }
    }
}
fn submit(h: u64, a: Action) -> Result<(), E> {
    session(h)?.tx.try_send(a).map_err(|e| match e {
        std::sync::mpsc::TrySendError::Full(_) => {
            err(ErrCode::InvalidState, "Control queue is busy")
        }
        std::sync::mpsc::TrySendError::Disconnected(_) => {
            err(ErrCode::InvalidState, "Engine stopped")
        }
    })
}
fn owned(fd: i32) -> Result<OwnedFd, E> {
    // fcntl detects closed/invalid input and returns a fresh descriptor owned by us.
    let f = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if f < 0 {
        return Err(err(
            ErrCode::Io,
            std::io::Error::last_os_error().to_string(),
        ));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(f) })
}
fn source(s: AudioSource) -> Result<Source, E> {
    match s {
        AudioSource::Path { path } if path.is_empty() => {
            Err(err(ErrCode::InvalidArgument, "Empty path"))
        }
        AudioSource::Path { path } => Ok(Source::Path(path.into())),
        AudioSource::Fd { fd } => fdsource(fd, 0, None),
    }
}
fn fdsource(fd: i32, offset: u64, length: Option<u64>) -> Result<Source, E> {
    if length.is_some_and(|n| offset.checked_add(n).is_none()) {
        return Err(err(ErrCode::InvalidArgument, "Invalid fd range"));
    }
    let file = File::from(owned(fd)?);
    if !file
        .metadata()
        .map_err(|e| err(ErrCode::Io, e.to_string()))?
        .is_file()
    {
        return Err(err(ErrCode::UnsupportedFormat,"Native playback requires a seekable local file; select Legacy for a pipe-backed provider"));
    }
    Ok(Source::File(Arc::new(file), offset, length))
}
fn command(h: u64, json: &str) -> Result<(), E> {
    if json.len() > 128 * 1024 {
        return Err(err(ErrCode::InvalidArgument, "Command exceeds limit"));
    }
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| err(ErrCode::InvalidArgument, e.to_string()))?;
    match v.get("type").and_then(|v| v.as_str()) {
        Some("ClearNext") => return submit(h, Action::ClearNext),
        Some("ResumeAfterFocus") => return submit(h, Action::ResumeAfterFocus),
        Some("SetResamplerQuality") => {
            let q = serde_json::from_value(v.get("quality").cloned().unwrap_or_default())
                .map_err(|e| err(ErrCode::InvalidArgument, e.to_string()))?;
            return submit(h, Action::Quality(q));
        }
        _ => (),
    }
    let c: EngineCommand =
        serde_json::from_value(v).map_err(|e| err(ErrCode::InvalidArgument, e.to_string()))?;
    let a = match c {
        EngineCommand::LoadTrack {
            source: s,
            start_position_ms,
            autoplay,
        } => Action::Load(source(s)?, start_position_ms, autoplay),
        EngineCommand::QueueNext { source: s } => Action::Queue(source(s)?),
        EngineCommand::AttachUsbDevice { fd, device_id, .. } => {
            Action::Attach(owned(fd)?, device_id)
        }
        EngineCommand::DetachUsbDevice { device_id } => {
            // Android may close UsbDeviceConnection as soon as this returns.
            let (tx, rx) = sync_channel(1);
            submit(h, Action::Detach(device_id, tx))?;
            return rx
                .recv()
                .map_err(|_| err(ErrCode::InvalidState, "Engine closed on detach"));
        }
        EngineCommand::SetDspConfig { ref config } => {
            config.validate()?;
            Action::Control(c)
        }
        EngineCommand::SetVolume { value_linear, .. } if !(0.0..=1.0).contains(&value_linear) => {
            return Err(err(ErrCode::InvalidArgument, "Invalid volume"))
        }
        other => Action::Control(other),
    };
    submit(h, a)
}
fn snapshot(h: u64) -> Result<String, E> {
    let s = session(h)?;
    let view = s.shared.read().unwrap_or_else(|e| e.into_inner());
    serde_json::to_string(&*view).map_err(|e| err(ErrCode::Internal, e.to_string()))
}
fn error_snapshot(e: E) -> String {
    let mut v = View::default();
    v.snapshot.state = engine_api::EngineState::Error;
    v.snapshot.last_error = Some(e);
    serde_json::to_string(&v).unwrap_or_else(|_| "{\"state\":\"Error\"}".to_string())
}
fn cstr(s: String) -> *mut c_char {
    CString::new(s.replace('\0', " "))
        .unwrap_or_default()
        .into_raw()
}
#[no_mangle]
pub extern "C" fn soniq_create() -> u64 {
    create()
}
#[no_mangle]
pub extern "C" fn soniq_destroy(h: u64) {
    destroy(h)
}
/// # Safety
/// `json` must be a live, NUL-terminated C string. Null return means accepted.
/// Release a non-null result with `soniq_free_string`.
#[no_mangle]
pub unsafe extern "C" fn soniq_command(h: u64, json: *const c_char) -> *mut c_char {
    let r = if json.is_null() {
        Err(err(ErrCode::InvalidArgument, "Null command"))
    } else {
        CStr::from_ptr(json)
            .to_str()
            .map_err(|e| err(ErrCode::InvalidArgument, e.to_string()))
            .and_then(|s| command(h, s))
    };
    r.err()
        .map(|e| cstr(e.to_string()))
        .unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "C" fn soniq_snapshot(h: u64) -> *mut c_char {
    cstr(snapshot(h).unwrap_or_else(error_snapshot))
}
/// # Safety
/// `p` must be null or a still-owned result from soniq_command/soniq_snapshot.
#[no_mangle]
pub unsafe extern "C" fn soniq_free_string(p: *mut c_char) {
    if !p.is_null() {
        drop(CString::from_raw(p))
    }
}
#[cfg(test)]
mod runtime_tests;
