//! Windows COM automation implementation (spec §4.3).
//!
//! Drives the running presentation host through late-bound IDispatch
//! calls. Two hosts are recognised, in fallback order: PowerPoint
//! (`PowerPoint.Application`), then WPS 演示 (`KWPP.Application`) —
//! the object model this bridge uses is generic late binding, and
//! the WPS model is isomorphic over the small surface touched here
//! (paste phase-2 evaluation, 2026-12-01). Only the running instance
//! is used (`GetActiveObject`); the bridge never starts a hidden
//! host of its own for editing, because the whole point is to modify
//! the presentation the user already has open.
//!
//! Replacement sequence per §5.3, applied in descending position order so
//! earlier indices stay valid:
//!   1. delete `remove_count` slides at `start` (Slides.Item(start).Delete)
//!   2. `Slides.InsertFromFile(fragment, start - 1, 1, -1)` inserts the
//!      fragment's slides so the first one lands at position `start`
//! The presentation is NOT saved by the bridge — the file on disk changes
//! only when the user saves in PowerPoint, exactly like a manual edit.

use windows::core::{Interface, BSTR, GUID, PCWSTR, VARIANT};

// CF_HDROP clipboard reads go through raw user32 / shell32
// FFI rather than the windows crate's DataExchange surface:
// the three calls are stable ABI, and this keeps the bridge's
// feature set (and its generated-binding spellings) untouched.
// The clipboard is a global lock: OpenClipboard can fail
// transiently while another process holds it, so the open
// retries once before giving up (paste plan §7).
const CF_HDROP: u32 = 15;

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd: *mut std::ffi::c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut std::ffi::c_void;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardSequenceNumber() -> u32;
    // Clipboard arbitration probe (2026-12-02): format
    // enumeration and owner resolution — the same raw-FFI
    // treatment as the CF_HDROP reads above, and for the
    // same reason (stable ABI, no generated-binding churn).
    fn EnumClipboardFormats(format: u32) -> u32;
    fn GetClipboardFormatNameW(
        format: u32,
        buf: *mut u16,
        cch: i32,
    ) -> i32;
    fn GetClipboardOwner() -> *mut std::ffi::c_void;
    fn GetWindowThreadProcessId(
        hwnd: *mut std::ffi::c_void,
        pid: *mut u32,
    ) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn QueryFullProcessImageNameW(
        handle: *mut std::ffi::c_void,
        flags: u32,
        buf: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn DragQueryFileW(
        hdrop: *mut std::ffi::c_void,
        file: u32,
        buf: *mut u16,
        cch: u32,
    ) -> u32;
}

/// The paths a CF_HDROP clipboard payload names, in clipboard
/// order. Empty when the clipboard holds no files or cannot be
/// opened — the paste channel reads that as "no file source",
/// never as an error.
fn clipboard_files() -> Vec<std::path::PathBuf> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 {
            return Vec::new();
        }
        let mut opened = OpenClipboard(std::ptr::null_mut()) != 0;
        if !opened {
            std::thread::sleep(std::time::Duration::from_millis(30));
            opened = OpenClipboard(std::ptr::null_mut()) != 0;
        }
        if !opened {
            return Vec::new();
        }
        let mut out = Vec::new();
        let hdrop = GetClipboardData(CF_HDROP);
        if !hdrop.is_null() {
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let got = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), (len + 1) as u32);
                if got > 0 {
                    buf.truncate(got as usize);
                    out.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf)));
                }
            }
        }
        CloseClipboard();
        out
    }
}

/// The display name of one clipboard format: registered
/// formats (>= 0xC000) answer to their registered name;
/// standard formats are reported by their CF_* name, so
/// the client's signal matching reads one vocabulary.
fn clipboard_format_name(format: u32) -> String {
    if format >= 0xC000 {
        let mut buf = vec![0u16; 256];
        let got = unsafe {
            GetClipboardFormatNameW(format, buf.as_mut_ptr(), buf.len() as i32)
        };
        if got > 0 {
            buf.truncate(got as usize);
            return String::from_utf16_lossy(&buf);
        }
        return format!("CF_REGISTERED_{format}");
    }
    match format {
        1 => "CF_TEXT",
        2 => "CF_BITMAP",
        3 => "CF_METAFILEPICT",
        4 => "CF_SYLK",
        5 => "CF_DIF",
        6 => "CF_TIFF",
        7 => "CF_OEMTEXT",
        8 => "CF_DIB",
        9 => "CF_PALETTE",
        10 => "CF_PENDATA",
        11 => "CF_RIFF",
        12 => "CF_WAVE",
        13 => "CF_UNICODETEXT",
        14 => "CF_ENHMETAFILE",
        15 => "CF_HDROP",
        16 => "CF_LOCALE",
        17 => "CF_DIBV5",
        _ => return format!("CF_{format}"),
    }
    .to_string()
}

/// Every format name on the clipboard right now, in
/// enumeration order. Empty when the clipboard is empty
/// or cannot be opened (another process holds it past
/// the one retry — the arbitration reads that as "no
/// external evidence", the safe side).
fn clipboard_format_names() -> Vec<String> {
    unsafe {
        let mut opened = OpenClipboard(std::ptr::null_mut()) != 0;
        if !opened {
            std::thread::sleep(std::time::Duration::from_millis(30));
            opened = OpenClipboard(std::ptr::null_mut()) != 0;
        }
        if !opened {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut format = EnumClipboardFormats(0);
        while format != 0 {
            names.push(clipboard_format_name(format));
            format = EnumClipboardFormats(format);
        }
        CloseClipboard();
        names
    }
}

/// The lower-cased executable base name of the process
/// that set the current clipboard content, resolved
/// user32/kernel32 only (owner window → process id →
/// image path). None when the clipboard has no owner
/// window or any step fails — again the safe side: an
/// unresolved owner simply cannot corroborate a host
/// copy, it never invents one.
fn clipboard_owner_exe() -> Option<String> {
    unsafe {
        let hwnd = GetClipboardOwner();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        // PROCESS_QUERY_LIMITED_INFORMATION: enough for
        // the image name, nothing more.
        let handle = OpenProcess(0x1000, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            0,
            buf.as_mut_ptr(),
            &mut size,
        );
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        buf.truncate(size as usize);
        let path = String::from_utf16_lossy(&buf);
        path.rsplit(['\\', '/']).next().map(|n| n.to_lowercase())
    }
}
use windows::Win32::System::Com::{
    CLSIDFromProgID, CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch,
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
    DISPATCH_PROPERTYPUT, DISPPARAMS,
};
use windows::Win32::System::Ole::GetActiveObject;

use crate::{
    BridgeStatus, CaptureOutcome, ClipboardProbe, PowerPointBridge, PresentMode, ReplaceReport,
    SlideReplacement,
};

pub struct WindowsBridge;

struct ComGuard;
impl ComGuard {
    fn new() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| format!("COM 初始化失败: {e}"))?;
        Ok(Self)
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn dispid(obj: &IDispatch, name: &str) -> Result<i32, String> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let names = [PCWSTR(wide.as_ptr())];
    let mut id = 0i32;
    unsafe {
        obj.GetIDsOfNames(
            &GUID::zeroed(),
            names.as_ptr(),
            1,
            0x0400, // LOCALE_USER_DEFAULT-ish; PowerPoint accepts 0 (LOCALE_SYSTEM_DEFAULT works too)
            &mut id,
        )
    }
    .map_err(|e| format!("GetIDsOfNames({name}) 失败: {e}"))?;
    Ok(id)
}

fn invoke(
    obj: &IDispatch,
    name: &str,
    flags: windows::Win32::System::Com::DISPATCH_FLAGS,
    args: &mut [VARIANT],
) -> Result<VARIANT, String> {
    let id = dispid(obj, name)?;
    // IDispatch method arguments are passed in reverse order.
    args.reverse();
    let params = DISPPARAMS {
        rgvarg: if args.is_empty() {
            std::ptr::null_mut()
        } else {
            args.as_mut_ptr()
        },
        rgdispidNamedArgs: std::ptr::null_mut(),
        cArgs: args.len() as u32,
        cNamedArgs: 0,
    };
    let mut result = VARIANT::default();
    unsafe {
        obj.Invoke(
            id,
            &GUID::zeroed(),
            0x0400,
            flags,
            &params,
            Some(&mut result),
            None,
            None,
        )
    }
    .map_err(|e| format!("Invoke({name}) 失败: {e}"))?;
    Ok(result)
}

fn get_prop(obj: &IDispatch, name: &str) -> Result<VARIANT, String> {
    invoke(obj, name, DISPATCH_PROPERTYGET, &mut [])
}

fn get_obj(obj: &IDispatch, name: &str) -> Result<IDispatch, String> {
    let v = get_prop(obj, name)?;
    IDispatch::try_from(&v).map_err(|e| format!("属性 {name} 不是对象: {e}"))
}

fn get_string(obj: &IDispatch, name: &str) -> Result<String, String> {
    let v = get_prop(obj, name)?;
    let b = BSTR::try_from(&v).map_err(|e| format!("属性 {name} 不是字符串: {e}"))?;
    Ok(b.to_string())
}

fn get_i32(obj: &IDispatch, name: &str) -> Result<i32, String> {
    let v = get_prop(obj, name)?;
    i32::try_from(&v).map_err(|e| format!("属性 {name} 不是整数: {e}"))
}

fn call(obj: &IDispatch, name: &str, args: &mut [VARIANT]) -> Result<VARIANT, String> {
    invoke(obj, name, DISPATCH_METHOD, args)
}

/// DISPID_PROPERTYPUT — the named-argument id a property put must
/// carry in DISPPARAMS for IDispatch to treat the call as a write.
const DISPID_PROPERTYPUT: i32 = -3;

fn put_prop(obj: &IDispatch, name: &str, value: VARIANT) -> Result<(), String> {
    let id = dispid(obj, name)?;
    let mut named = DISPID_PROPERTYPUT;
    let mut args = [value];
    let params = DISPPARAMS {
        rgvarg: args.as_mut_ptr(),
        rgdispidNamedArgs: &mut named,
        cArgs: 1,
        cNamedArgs: 1,
    };
    let mut result = VARIANT::default();
    unsafe {
        obj.Invoke(
            id,
            &GUID::zeroed(),
            0x0400,
            DISPATCH_PROPERTYPUT,
            &params,
            Some(&mut result),
            None,
            None,
        )
    }
    .map_err(|e| format!("Invoke({name}=) 失败: {e}"))?;
    Ok(())
}

/// A presentation host this bridge can drive. Resolution tries
/// the hosts in `HostKind::ORDER` (PowerPoint first, then WPS):
/// when both are running, the earlier host wins every generic
/// route — capture still falls through to the second host when
/// the first holds none of its own copied slides (see
/// `capture_copied_slides`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum HostKind {
    PowerPoint,
    Wps,
}

impl HostKind {
    const ORDER: [HostKind; 2] = [HostKind::PowerPoint, HostKind::Wps];

    fn progid(self) -> &'static str {
        match self {
            HostKind::PowerPoint => "PowerPoint.Application",
            // WPS 演示's registered COM name (its sibling apps use
            // the same KW** scheme: KWPS for 文字, KET for 表格).
            // Real-machine verification item: confirm this ProgID
            // in the registry of a machine with WPS installed.
            HostKind::Wps => "KWPP.Application",
        }
    }

    /// The `BridgeStatus.host` vocabulary for this host.
    fn host_id(self) -> &'static str {
        match self {
            HostKind::PowerPoint => "powerpoint",
            HostKind::Wps => "wps",
        }
    }

    /// The name user-facing bridge messages print for this host.
    fn display_name(self) -> &'static str {
        match self {
            HostKind::PowerPoint => "PowerPoint",
            HostKind::Wps => "WPS 演示",
        }
    }
}

/// The running instance of one host, or an error saying why not.
fn active_app(kind: HostKind) -> Result<IDispatch, String> {
    let progid = BSTR::from(kind.progid());
    let clsid = unsafe { CLSIDFromProgID(PCWSTR(progid.as_ptr())) }
        .map_err(|e| format!("{} 未安装或 ProgID 解析失败: {e}", kind.display_name()))?;
    let mut unknown: Option<windows::core::IUnknown> = None;
    if unsafe { GetActiveObject(&clsid, None, &mut unknown) }.is_ok() {
        if let Some(unk) = unknown {
            return unk
                .cast::<IDispatch>()
                .map_err(|e| format!("获取 {} 自动化接口失败: {e}", kind.display_name()));
        }
    }
    // Audit2 E-M8: there is deliberately NO CoCreateInstance
    // fallback here. For a local-server class like these hosts,
    // CoCreateInstance does not merely "bind to the running
    // instance" — it starts the process when none is running,
    // which contradicts this file's contract (only the running
    // instance is used) and made even a status() probe launch a
    // hidden PowerPoint. GetActiveObject failing means: not
    // running, full stop. The rule binds the WPS leg exactly like
    // the PowerPoint leg: if WPS does not register its running
    // instance in the ROT, this route honestly reports it as not
    // running and the client's system-clipboard fallback applies.
    Err(format!("{} 未在运行", kind.display_name()))
}

/// The running host for the generic routes (status / replace /
/// capture / publish): the first host in fallback order with a
/// running instance. The error joins every host's reason, so a
/// status detail can say exactly what was found.
fn active_host() -> Result<(IDispatch, HostKind), String> {
    let mut reasons = Vec::new();
    for kind in HostKind::ORDER {
        match active_app(kind) {
            Ok(app) => return Ok((app, kind)),
            Err(e) => reasons.push(e),
        }
    }
    Err(reasons.join("；"))
}

/// The PowerPoint.Application for an open-and-present request:
/// the running instance when there is one; otherwise a freshly
/// started one, made visible. Starting it here is deliberate and
/// is NOT the audit2 E-M8 case: that rule keeps *probes and edits*
/// from launching a hidden PowerPoint, while this entry exists
/// because the user explicitly asked to open a deck in PowerPoint.
/// This route stays PowerPoint-only on purpose: it backs the
/// 「使用 PowerPoint 打开」 feature, whose WPS counterpart is its
/// own button (client ext_open), not a bridge fallback.
/// A ProgID that does not resolve means PowerPoint is not
/// installed at all, and says so.
fn powerpoint_for_present() -> Result<IDispatch, String> {
    if let Ok(app) = active_app(HostKind::PowerPoint) {
        return Ok(app);
    }
    let progid = BSTR::from("PowerPoint.Application");
    let clsid = unsafe { CLSIDFromProgID(PCWSTR(progid.as_ptr())) }
        .map_err(|_| "PowerPoint 未安装：请先安装 Microsoft PowerPoint 后再试".to_string())?;
    let app: IDispatch = unsafe { CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER) }
        .map_err(|e| format!("启动 PowerPoint 失败: {e}"))?;
    // A COM-started PowerPoint begins hidden; the user asked to
    // watch the deck in it, so show the application window
    // (Application.Visible is an MsoTriState — msoTrue = -1, the
    // same i32-boolean convention as the rest of this bridge).
    let _ = put_prop(&app, "Visible", VARIANT::from(-1i32));
    Ok(app)
}

fn active_presentation(app: &IDispatch, kind: HostKind) -> Result<IDispatch, String> {
    get_obj(app, "ActivePresentation")
        .map_err(|_| format!("{} 中没有打开的演示文稿", kind.display_name()))
}

/// The last (host, running) pair `status` reported, so the
/// paste log records status CHANGES only (diagnosis point
/// P3): the button's lit state can then be lined up against
/// a capture attempt without a line per probe.
static STATUS_MEMO: std::sync::Mutex<Option<(String, bool)>> = std::sync::Mutex::new(None);

fn log_status_change(st: &BridgeStatus) {
    if let Ok(mut memo) = STATUS_MEMO.lock() {
        let cur = (st.host.clone(), st.running);
        if memo.as_ref() != Some(&cur) {
            crate::paste_log(
                "status",
                &format!(
                    "host={} running={} version={:?} active_path={:?}",
                    st.host, st.running, st.version, st.active_path
                ),
            );
            *memo = Some(cur);
        }
    }
}

impl PowerPointBridge for WindowsBridge {
    fn clipboard_sequence_number(&self) -> Option<u32> {
        // This is a user32 counter read: no clipboard lock, COM call, or host probe.
        Some(unsafe { GetClipboardSequenceNumber() })
    }

    fn status(&self) -> BridgeStatus {
        let _com = ComGuard::new();
        let st = match active_host() {
            Ok((app, kind)) => {
                let version = get_string(&app, "Version").ok();
                let active_path = active_presentation(&app, kind)
                    .and_then(|p| get_string(&p, "FullName"))
                    .ok();
                BridgeStatus {
                    host: kind.host_id().into(),
                    running: true,
                    version,
                    active_path,
                    detail: format!("已连接到正在运行的 {}", kind.display_name()),
                }
            }
            // No host running: host reports "none" (the documented
            // vocabulary, and what StubBridge already emits) rather
            // than naming a host that is not there.
            Err(e) => BridgeStatus {
                host: "none".into(),
                running: false,
                version: None,
                active_path: None,
                detail: e,
            },
        };
        log_status_change(&st);
        st
    }

    /// Open-and-present route (settings 「放映打开方式」=
    /// PowerPoint, user ruling 2026-11-25): the deck file — a
    /// disposable copy in the client's cache directory — is opened
    /// with a window, and for the two show modes the slide show is
    /// started immediately (the user ruled: not "open the file and
    /// let them press play again").
    ///   Play      → SlideShowSettings.Run()
    ///   Presenter → ShowPresenterView = msoTrue first, then Run()
    ///   Reading   → open only, no Run()
    /// `from` (0-based) becomes SlideShowSettings.StartingSlide
    /// (1-based). ShowPresenterView and StartingSlide are applied
    /// best-effort: a PowerPoint build that rejects either still
    /// gets its show, from the first slide / without the presenter
    /// window, rather than no presentation at all. Run() itself is
    /// NOT best-effort — its failure is the caller's error.
    /// NOTE: written against the documented object model; like the
    /// rest of this bridge it has NOT yet run on a real Windows +
    /// PowerPoint machine (first live check pending).
    fn open_and_present(
        &self,
        path: &std::path::Path,
        mode: PresentMode,
        from: usize,
    ) -> Result<(), String> {
        let _com = ComGuard::new()?;
        let app = powerpoint_for_present()?;
        let presentations = get_obj(&app, "Presentations")?;
        // Open(FileName, ReadOnly = msoFalse, Untitled = msoFalse,
        // WithWindow = msoTrue): a normal windowed open of the
        // cache copy — the copy is disposable, so the user's saves
        // or close-prompts behave exactly like any open file.
        let opened = call(
            &presentations,
            "Open",
            &mut [
                VARIANT::from(BSTR::from(path.to_string_lossy().as_ref())),
                VARIANT::from(0i32),
                VARIANT::from(0i32),
                VARIANT::from(-1i32),
            ],
        )?;
        let pres =
            IDispatch::try_from(&opened).map_err(|e| format!("打开演示文稿失败: {e}"))?;
        if mode == PresentMode::Reading {
            return Ok(());
        }
        let settings = get_obj(&pres, "SlideShowSettings")?;
        if mode == PresentMode::Presenter {
            // MsoTriState msoTrue = -1 (this bridge's i32-boolean
            // convention).
            let _ = put_prop(&settings, "ShowPresenterView", VARIANT::from(-1i32));
        }
        if from > 0 {
            let _ = put_prop(
                &settings,
                "StartingSlide",
                VARIANT::from(from as i32 + 1),
            );
        }
        call(&settings, "Run", &mut [])?;
        Ok(())
    }

    fn replace_slides_in_place(
        &self,
        expected_path: &str,
        replacements: &[SlideReplacement],
    ) -> Result<ReplaceReport, String> {
        let _com = ComGuard::new()?;
        let (app, kind) = active_host()?;
        let pres = active_presentation(&app, kind)?;
        let open_path = get_string(&pres, "FullName")?;
        if !open_path.eq_ignore_ascii_case(expected_path) {
            return Err(format!(
                "当前打开的文稿是「{open_path}」，与要更新的「{expected_path}」不是同一份，已停止"
            ));
        }
        let slides = get_obj(&pres, "Slides")?;
        let before = get_i32(&slides, "Count")? as usize;

        for rep in replacements {
            if rep.start == 0 || rep.start > before + 1 {
                return Err(format!(
                    "替换起始页码 {} 超出当前文稿范围（共 {before} 页）",
                    rep.start
                ));
            }
        }

        // Descending order: replacements below never shift the positions of
        // the ones still to be applied above them.
        let mut ordered: Vec<&SlideReplacement> = replacements.iter().collect();
        ordered.sort_by_key(|r| std::cmp::Reverse(r.start));
        for rep in &ordered {
            for _ in 0..rep.remove_count {
                let item = call(&slides, "Item", &mut [VARIANT::from(rep.start as i32)])?;
                let slide =
                    IDispatch::try_from(&item).map_err(|e| format!("Slides.Item 不是对象: {e}"))?;
                call(&slide, "Delete", &mut [])?;
            }
            if let Some(fragment) = &rep.fragment_path {
                // InsertFromFile(FileName, Index, SlideStart, SlideEnd):
                // Index = number of slides before the insertion point, so
                // start-1 puts the first fragment slide at position `start`.
                // SlideEnd -1 = through the fragment's last slide.
                call(
                    &slides,
                    "InsertFromFile",
                    &mut [
                        VARIANT::from(BSTR::from(fragment.as_str())),
                        VARIANT::from((rep.start - 1) as i32),
                        VARIANT::from(1i32),
                        VARIANT::from(-1i32),
                    ],
                )?;
            }
        }
        let after = get_i32(&slides, "Count")? as usize;
        Ok(ReplaceReport {
            path: open_path,
            applied: replacements.len(),
            slides_before: before,
            slides_after: after,
        })
    }

    /// The plain capture keeps its pair contract — a miss is
    /// `Ok(None)` whatever the reason — for its existing callers
    /// (the client's paste-new path); it is the detailed body
    /// below with the two miss arms folded back together.
    fn capture_copied_slides(&self) -> Result<Option<(std::path::PathBuf, String)>, String> {
        match self.capture_copied_slides_detailed()? {
            CaptureOutcome::Captured(path, host) => Ok(Some((path, host))),
            CaptureOutcome::NoHost | CaptureOutcome::NoSlides(_) => Ok(None),
        }
    }

    /// Clipboard capture with the miss reason split out (paste
    /// diagnosis 2026-12-02; batch10 merge of the WPS and
    /// paste-fix lines): each running host is asked, in fallback
    /// order, to capture through itself (see `capture_via`). A
    /// host captures only its own copies — the clipboard's slide
    /// format is the copying host's private serialization — so a
    /// running host that yields no slides does NOT end the
    /// search: the other host may be the one the user copied in.
    /// The exits map onto `CaptureOutcome` as follows: a capture
    /// is `Captured` with the capturing host's id; when no host
    /// is running at all the outcome is `NoHost`; when at least
    /// one host ran but none yielded slides it is `NoSlides`,
    /// naming the first running host in fallback order. A hard
    /// error from a running host is remembered and reported only
    /// when no host produced a capture, so one broken host
    /// cannot mask the other's success — and when every avenue
    /// is exhausted the error, not a miss, is what the caller
    /// sees (the paste-fix line's third, honest failure line).
    fn capture_copied_slides_detailed(&self) -> Result<CaptureOutcome, String> {
        // Paste log P1: the entry line and each host's
        // active_app verdict; capture_via logs its own steps
        // (P2) between this function's per-host lines, so the
        // file reads as one timeline per attempt.
        crate::paste_log("capture", "detailed begin");
        let t0 = std::time::Instant::now();
        let _com = ComGuard::new()?;
        let mut first_err: Option<String> = None;
        let mut first_running: Option<HostKind> = None;
        for kind in HostKind::ORDER {
            let app = match active_app(kind) {
                Ok(a) => {
                    crate::paste_log(
                        "capture",
                        &format!("host {}: active_app ok", kind.host_id()),
                    );
                    a
                }
                Err(e) => {
                    crate::paste_log(
                        "capture",
                        &format!("host {}: active_app err: {e}", kind.host_id()),
                    );
                    continue;
                }
            };
            if first_running.is_none() {
                first_running = Some(kind);
            }
            match capture_via(&app) {
                Ok(Some(path)) => {
                    crate::paste_log(
                        "capture",
                        &format!(
                            "host {}: captured {} in {}ms",
                            kind.host_id(),
                            path.display(),
                            t0.elapsed().as_millis()
                        ),
                    );
                    return Ok(CaptureOutcome::Captured(path, kind.host_id().to_string()));
                }
                Ok(None) => {
                    crate::paste_log(
                        "capture",
                        &format!("host {}: no slides", kind.host_id()),
                    );
                }
                Err(e) => {
                    crate::paste_log(
                        "capture",
                        &format!("host {}: capture err: {e}", kind.host_id()),
                    );
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        if let Some(e) = first_err {
            crate::paste_log(
                "capture",
                &format!("detailed exit Err after {}ms: {e}", t0.elapsed().as_millis()),
            );
            return Err(e);
        }
        let out = match first_running {
            Some(kind) => Ok(CaptureOutcome::NoSlides(kind.host_id().to_string())),
            None => Ok(CaptureOutcome::NoHost),
        };
        crate::paste_log(
            "capture",
            &format!(
                "detailed exit {} after {}ms",
                match &out {
                    Ok(CaptureOutcome::NoSlides(h)) => format!("NoSlides({h})"),
                    Ok(CaptureOutcome::NoHost) => "NoHost".to_string(),
                    _ => "Captured".to_string(),
                },
                t0.elapsed().as_millis()
            ),
        );
        out
    }
    /// Clipboard publish route — the mirror of capture; the
    /// per-host mechanics live in `publish_via` below. (This note
    /// historically sat above `publish_slides_to_clipboard`; it
    /// stays with the impl block rather than moving mid-refactor.)
    /// CF_HDROP read (paste plan §4.1): the files the user
    /// copied in Explorer, handed to the client's whole-deck
    /// import channel unchanged — the bridge only reads paths,
    /// it never opens the files themselves.
    fn read_clipboard_files(&self) -> Vec<std::path::PathBuf> {
        clipboard_files()
    }

    fn clipboard_probe(&self) -> ClipboardProbe {
        // user32 reads only (clipboard arbitration
        // 2026-12-02): no COM guard, no host contact —
        // this probe also feeds the paste buttons'
        // throttled light, where a COM attach was the
        // exact stall the internalclip fix removed.
        ClipboardProbe {
            format_names: clipboard_format_names(),
            has_files: unsafe { IsClipboardFormatAvailable(CF_HDROP) } != 0,
            owner_exe: clipboard_owner_exe(),
        }
    }

    /// Clipboard publish: each running host is asked, in fallback
    /// order, to render the fragment onto the system clipboard
    /// through itself (see `publish_via`). The first host that
    /// succeeds names the result; a hard error is remembered and
    /// reported only when no running host could publish, mirroring
    /// the capture route's discipline.
    fn publish_slides_to_clipboard(
        &self,
        fragment_path: &std::path::Path,
    ) -> Result<Option<String>, String> {
        let _com = ComGuard::new()?;
        let mut first_err: Option<String> = None;
        for kind in HostKind::ORDER {
            let app = match active_app(kind) {
                Ok(a) => a,
                Err(_) => continue,
            };
            match publish_via(&app, fragment_path) {
                Ok(()) => return Ok(Some(kind.host_id().to_string())),
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }
}

/// One host's capture attempt (chosen for robustness over driving
/// the user's own selection, which would mutate their open deck):
///   1. `Presentations.Add(msoFalse)` creates a hidden throwaway
///      presentation — the user's open files are never touched.
///   2. `Slides.Paste()` pastes whatever slides are on the clipboard.
///      A Paste that returns cleanly but leaves zero slides maps
///      to `Ok(None)` — "nothing copied". A Paste that RAISES is
///      a hard `Err` carrying the COM error's own text (paste
///      hardening 2026-12-02): folding it into `Ok(None)` told
///      the user "you copied nothing" when the host had in fact
///      refused the paste — a misreport on the most failure-
///      prone step of the whole capture.
///   3. `Presentation.SaveAs(path, ppSaveAsOpenXMLPresentation = 24)`
///      writes the fragment; `Close()` discards the throwaway deck.
/// The copied slides keep their original design because Paste into a
/// new presentation carries the source theme with the slides.
/// Every failure lands as `Err` / `Ok(None)`, never a panic: a host
/// whose object model rejects a step (the WPS leg's SaveAs format
/// 24 and Slides.Paste support are real-machine verification items)
/// simply produces no capture, and the caller falls back to the
/// system clipboard.
/// NOTE: written against the documented object model; like the rest
/// of this bridge it has NOT yet run on a real Windows machine
/// (first live check pending, for both hosts).
fn capture_via(app: &IDispatch) -> Result<Option<std::path::PathBuf>, String> {
    // Paste log P2: one line per COM step, written BEFORE the
    // steps that can hang (Add, Paste) as well as after — if
    // the log ends at a "begin" line, that call is the hang.
    crate::paste_log("capture_via", "Presentations get begin");
    let presentations = match get_obj(app, "Presentations") {
        Ok(p) => p,
        Err(e) => {
            crate::paste_log("capture_via", &format!("Presentations get err: {e}"));
            return Err(e);
        }
    };
    // Add(WithWindow = msoFalse = 0): no window for the temp deck.
    crate::paste_log("capture_via", "Add begin");
    let added = match call(&presentations, "Add", &mut [VARIANT::from(0i32)]) {
        Ok(v) => {
            crate::paste_log("capture_via", "Add ok");
            v
        }
        Err(e) => {
            crate::paste_log("capture_via", &format!("Add err: {e}"));
            return Err(e);
        }
    };
    let pres = match IDispatch::try_from(&added) {
        Ok(p) => p,
        Err(e) => {
            let err = format!("新建临时演示失败: {e}");
            crate::paste_log("capture_via", &format!("Add result not an object: {err}"));
            return Err(err);
        }
    };
    // Audit2 E-L3: a failure here must still close the
    // throwaway presentation — the Paste/SaveAs paths below
    // already do, this early return used to leak it.
    let slides = match get_obj(&pres, "Slides") {
        Ok(s) => {
            crate::paste_log("capture_via", "Slides get ok");
            s
        }
        Err(e) => {
            crate::paste_log("capture_via", &format!("Slides get err: {e}"));
            let _ = call(&pres, "Close", &mut []);
            return Err(e);
        }
    };
    // Paste hardening (2026-12-02): a raised Paste is a hard
    // error with its text kept — NOT the old fold into
    // Ok(None), which reported "nothing copied" when the host
    // had refused a real copy. Only a clean Paste that leaves
    // zero slides is a true no-slides outcome; a Count read
    // that fails is likewise an error, not a silent zero.
    crate::paste_log("capture_via", "Paste begin");
    if let Err(e) = call(&slides, "Paste", &mut []) {
        crate::paste_log("capture_via", &format!("Paste err: {e}"));
        let _ = call(&pres, "Close", &mut []);
        return Err(e);
    }
    let count = match get_i32(&slides, "Count") {
        Ok(c) => c,
        Err(e) => {
            crate::paste_log("capture_via", &format!("Count err after Paste: {e}"));
            let _ = call(&pres, "Close", &mut []);
            return Err(e);
        }
    };
    crate::paste_log("capture_via", &format!("Paste ok, Count={count}"));
    if count == 0 {
        let _ = call(&pres, "Close", &mut []);
        crate::paste_log("capture_via", "Close done (no slides)");
        return Ok(None);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // The pid rides along so two captures in the same
    // millisecond (or two clients on one machine) never share
    // a name (audit2 E-L2); callers delete the file after
    // reading it.
    let path = std::env::temp_dir().join(format!(
        "qimu-paste-{stamp}-{}.pptx",
        std::process::id()
    ));
    crate::paste_log(
        "capture_via",
        &format!("SaveAs begin path={}", path.display()),
    );
    let saved = call(
        &pres,
        "SaveAs",
        &mut [
            VARIANT::from(BSTR::from(path.to_string_lossy().as_ref())),
            VARIANT::from(24i32), // ppSaveAsOpenXMLPresentation
        ],
    );
    match &saved {
        Ok(_) => crate::paste_log("capture_via", "SaveAs ok"),
        Err(e) => crate::paste_log("capture_via", &format!("SaveAs err: {e}")),
    }
    let _ = call(&pres, "Close", &mut []);
    crate::paste_log("capture_via", "Close done");
    saved?;
    Ok(Some(path))
}

/// One host's publish attempt — the mirror of `capture_via`. The
/// host's slide clipboard format is its own private serialization,
/// which no third party can construct reliably, so the host itself
/// renders it: the fragment is opened in a hidden throwaway
/// presentation, all of its slides are copied by the host, and the
/// throwaway is closed without saving. The user's open files are
/// never touched. Only a running instance is used (the rule for
/// this whole bridge): with no host running the caller keeps the
/// fragment in the in-app clipboard only.
/// NOTE: written against the documented object model; like the
/// rest of this bridge it has NOT yet run on a real Windows machine
/// (first live check pending, for both hosts). Whether the copied
/// slides stay pasteable after the throwaway presentation closes
/// is the host's own clipboard behaviour and is part of that
/// first check.
fn publish_via(app: &IDispatch, fragment_path: &std::path::Path) -> Result<(), String> {
    let presentations = get_obj(&app, "Presentations")?;
    // Open(FileName, ReadOnly = msoTrue, Untitled = msoFalse,
    // WithWindow = msoFalse): hidden and read-only, so closing
    // it can never prompt to save. (msoTrue is -1; this bridge
    // passes booleans as i32, as in the Add call in capture.)
    let opened = call(
        &presentations,
        "Open",
        &mut [
            VARIANT::from(BSTR::from(fragment_path.to_string_lossy().as_ref())),
            VARIANT::from(-1i32),
            VARIANT::from(0i32),
            VARIANT::from(0i32),
        ],
    )?;
    let pres = IDispatch::try_from(&opened)
        .map_err(|e| format!("打开剪贴板片段失败: {e}"))?;
    let copied = (|| -> Result<(), String> {
        let slides = get_obj(&pres, "Slides")?;
        if get_i32(&slides, "Count").unwrap_or(0) == 0 {
            return Err("剪贴板片段里没有页面".into());
        }
        // Slides.Range() with no argument selects every slide.
        let range_v = call(&slides, "Range", &mut [])?;
        let range = IDispatch::try_from(&range_v)
            .map_err(|e| format!("Slides.Range 不是对象: {e}"))?;
        call(&range, "Copy", &mut [])?;
        Ok(())
    })();
    let _ = call(&pres, "Close", &mut []);
    copied?;
    Ok(())
}
