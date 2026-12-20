//! Optional Windows SCM host. The console entry remains available.
use std::{ffi::c_void, ptr, sync::{Mutex, MutexGuard, atomic::{AtomicPtr, AtomicBool, Ordering}}};
pub(crate) static STOP: tokio::sync::Notify = tokio::sync::Notify::const_new();
static HANDLE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static STARTING: AtomicBool = AtomicBool::new(true);
static STOPPING: AtomicBool = AtomicBool::new(false);
// Serialises every SetServiceStatus call together with the STARTING
// check/update that decides it, so the checkpoint thread can never
// report START_PENDING after ready()/failed() reported a later state.
static REPORT_LOCK: Mutex<()> = Mutex::new(());
#[repr(C)]
struct Entry {
    name: *mut u16,
    main: Option<extern "system" fn(u32, *mut *mut u16)>,
}
#[repr(C)]
struct Status {
    kind: u32, state: u32, accepts: u32, code: u32, specific: u32, checkpoint: u32, wait: u32,
}
#[link(name = "advapi32")]
extern "system" {
    fn StartServiceCtrlDispatcherW(entries: *const Entry) -> i32;
    fn RegisterServiceCtrlHandlerW(name: *const u16, handler: extern "system" fn(u32)) -> *mut c_void;
    fn SetServiceStatus(handle: *mut c_void, status: *const Status) -> i32;
}

fn name() -> Vec<u16> { "QimuServer\0".encode_utf16().collect() }
pub(crate) fn active() -> bool { !HANDLE.load(Ordering::Acquire).is_null() }

fn report_guard() -> MutexGuard<'static, ()> {
    REPORT_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Caller must hold REPORT_LOCK (see report_guard).
fn report_locked(state: u32, code: u32, checkpoint: u32) {
    let status = Status {
        // START_PENDING (2) also accepts STOP|SHUTDOWN so a long
        // pre-upgrade backup / migration can still be stopped by SCM.
        kind: 0x10, state, accepts: if matches!(state, 2 | 4) { 1 | 4 } else { 0 },
        code, specific: 0, checkpoint, wait: if checkpoint == 0 { 0 } else { 120_000 },
    };
    unsafe { SetServiceStatus(HANDLE.load(Ordering::Acquire), &status); }
}

fn report(state: u32, code: u32, checkpoint: u32) {
    let _guard = report_guard();
    report_locked(state, code, checkpoint);
}

extern "system" fn control(control: u32) {
    if matches!(control, 1 | 5) && !STOPPING.swap(true, Ordering::AcqRel) {
        {
            let _guard = report_guard();
            STARTING.store(false, Ordering::Release);
            report_locked(3, 0, 1);
        }
        STOP.notify_one();
    }
}
pub(crate) fn ready() {
    let _guard = report_guard();
    STARTING.store(false, Ordering::Release);
    report_locked(4, 0, 0);
}
fn stopped(code: u32) {
    let _guard = report_guard();
    STARTING.store(false, Ordering::Release);
    report_locked(1, code, 0);
}
pub(crate) fn failed() { stopped(1066); }

extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    let handle = unsafe { RegisterServiceCtrlHandlerW(name().as_ptr(), control) };
    if handle.is_null() { return; }
    HANDLE.store(handle, Ordering::Release);
    report(2, 0, 1);
    // A large pre-upgrade backup may outlast the initial SCM wait hint.
    std::thread::spawn(|| {
        let mut checkpoint = 1;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(10));
            // Check-and-report under the same lock ready() takes:
            // no START_PENDING can land after RUNNING.
            let _guard = report_guard();
            if !STARTING.load(Ordering::Acquire) { break; }
            checkpoint += 1;
            report_locked(2, 0, checkpoint);
        }
    });
    if std::panic::catch_unwind(crate::run_server).is_ok() { stopped(0); }
    else { failed(); }
}

pub(crate) fn dispatch() {
    let mut name = name();
    let entries = [
        Entry { name: name.as_mut_ptr(), main: Some(service_main) },
        Entry { name: ptr::null_mut(), main: None },
    ];
    if unsafe { StartServiceCtrlDispatcherW(entries.as_ptr()) } == 0 {
        eprintln!("Windows 服务启动失败：{}", std::io::Error::last_os_error());
        std::process::exit(1);
    }
}
