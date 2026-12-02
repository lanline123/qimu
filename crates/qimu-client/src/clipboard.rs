//! 剪贴板域：片段存储与缓存加密（cache_key/encrypt_bytes）、复制/粘贴/合并编排。

use super::*;


/// The in-app PPT clipboard (PPT 剪贴板): one fragment .pptx — the
/// same currency as a version fragment — plus a small JSON sidecar
/// (page count, source label, when it was taken). It lives in the
/// cache dir, so it survives restarts exactly like the offline
/// cache; PowerPoint / WPS interop is layered on top of it through the
/// bridge (see `App::clip_store`).
pub(super) fn clip_fragment_path() -> std::path::PathBuf {
    cache_dir().join("ppt-clipboard.pptx")
}

pub(super) fn clip_meta_path() -> std::path::PathBuf {
    cache_dir().join("ppt-clipboard.json")
}

/// Name for a block born from one clipboard page: the page's first
/// non-empty text run, trimmed — 未命名内容块 when the page carries
/// no text at all.
pub(super) fn clip_page_name(single: &qimu_core::pptx::Package, idx: usize) -> String {
    if let Ok(runs) = qimu_core::pptx::slide_text_runs(single, 0) {
        for run in runs {
            let t = run.trim();
            if !t.is_empty() {
                return t.chars().take(24).collect();
            }
        }
    }
    let _ = idx;
    "未命名内容块".to_string()
}

pub(super) fn load_clip_meta() -> Option<Value> {
    if !clip_fragment_path().exists() {
        return None;
    }
    let meta: Value = std::fs::read_to_string(clip_meta_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())?;
    if i(&meta, "pages") > 0 {
        Some(meta)
    } else {
        None
    }
}

/// At-rest encryption for the offline cache (§3.17: 静态加密必需）:
/// AES-256-GCM with a per-machine key kept inside the cache directory
/// (cache.key), so the key travels with the cache when the user moves it.
pub(super) fn read_key_file(path: &std::path::Path) -> Option<[u8; 32]> {
    let hex = std::fs::read_to_string(path).ok()?;
    let hex = hex.trim();
    if hex.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for i in 0..32 {
        key[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(key)
}

pub(super) fn key_hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn cache_key() -> Option<[u8; 32]> {
    use aes_gcm::aead::rand_core::RngCore;
    use aes_gcm::aead::OsRng;
    let dir = cache_dir();
    let path = dir.join("cache.key");
    if let Some(key) = read_key_file(&path) {
        return Some(key);
    }
    // Audit2 E-M3: a key file that EXISTS but does not parse is not
    // the same as no key file. Everything already cached was
    // encrypted under it; silently minting a fresh key (the old
    // behavior) orphaned the whole cache behind a misleading
    // "decryption failed". Preserve the corrupt file under a
    // timestamped name and log it, so the loss is diagnosable and
    // the file itself survives for any recovery attempt.
    if path.exists() {
        let stamp = qimu_core::auth::now_ms();
        let preserved = dir.join(format!("cache.key.corrupt-{stamp}"));
        if std::fs::rename(&path, &preserved).is_ok() {
            startup_log(&format!(
                "cache.key was unreadable; preserved as {} — previously cached content cannot be decrypted",
                preserved.display()
            ));
        }
    }
    // Pre-move key location (~/.qimu/cache.key): reuse it so snapshots
    // encrypted before the move still open; copy it into the cache dir.
    let legacy = qimu_home().join("cache.key");
    if legacy != path {
        if let Some(key) = read_key_file(&legacy) {
            let _ = std::fs::create_dir_all(&dir);
            let _ = craft_atomic::atomic_write(&path, key_hex(&key).as_bytes());
            return Some(key);
        }
    }
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    let _ = std::fs::create_dir_all(&dir);
    if craft_atomic::atomic_write(&path, key_hex(&key).as_bytes()).is_ok() {
        Some(key)
    } else {
        None
    }
}

pub(super) fn encrypt_bytes(key: &[u8; 32], plain: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::rand_core::RngCore;
    use aes_gcm::aead::{Aead, OsRng};
    use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher.encrypt(Nonce::from_slice(&nonce), plain).ok()?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    Some(out)
}

pub(super) fn decrypt_bytes(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
    if data.len() < 12 {
        return None;
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
        .ok()
}
/// The three outcomes of taking paste content from the
/// fragment sources, kept distinct for the Ctrl+V dispatch
/// (paste plan §2.4): `Empty` is the one outcome that may
/// fall through to the CF_HDROP file channel; `Failed` has
/// already reported itself and must not fall through — a
/// whole-deck import starting right after a clipboard read
/// error would bury the real failure under a second flow.
/// `Empty` carries WHY the bridge capture missed (paste
/// diagnosis 2026-12-02): once the file channel has also come
/// up empty, the final message names that reason instead of
/// a blanket "剪贴板是空的" — a line that was false whenever
/// the host was simply closed or the copy never landed.
pub(super) enum ClipTake {
    Bytes(Vec<u8>),
    Empty(ClipMiss),
    Failed,
    /// A bridge capture is running on its worker thread
    /// (paste hardening 2026-12-02): the gesture that asked
    /// stops here, and the frame poll replays it when the
    /// capture lands. Nothing has been said yet — a capture
    /// that lands speaks through the replayed take, a second
    /// press during the wait speaks the in-progress line,
    /// and a capture that never lands speaks the timeout.
    Pending,
}

/// The client's half of the paste diagnostics log
/// (`qimu_home()/paste-debug.log`; the bridge appends its
/// COM steps to the same file — see `qimu_bridge::paste_log`,
/// whose path this hands over on first use). One line per
/// key dispatch in the paste chain: step name, verdict, the
/// error's own text, never page content. Rotation matches
/// the bridge's: past ~1 MB the file becomes
/// `paste-debug.log.1`, success and failure alike.
pub(super) fn paste_log(step: &str, msg: &str) {
    static BRIDGE_PATH_SET: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    let path = qimu_home().join("paste-debug.log");
    let _ = BRIDGE_PATH_SET.get_or_init(|| {
        qimu_bridge::set_paste_log_path(path.clone());
    });
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    if std::fs::metadata(&path)
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, dir.join("paste-debug.log.1"));
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("[{millis}] client {step}: {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
}

/// A paste gesture a landed bridge capture resumes (paste
/// hardening 2026-12-02): the capture runs on a worker
/// thread, so the gesture that needed it returns at once
/// and the frame poll re-runs the entry named here once the
/// outcome is stashed for its take chain to consume. Since
/// the dual-channel separation (2026-12-02) a capture can
/// only be started by the EXPLICIT external entries, so
/// only their gestures exist here — the internal entries
/// (Ctrl+V, the deck-bar buttons, the index pastes) never
/// capture and never arm a resume.
pub(super) enum ClipResume {
    /// The 文件 menu's 从 PowerPoint / WPS 粘贴
    /// (clipboard.rs::paste_dispatch_external).
    DispatchExternal,
    /// 「粘贴 PPT 页新建」 (content.rs::create_unit_from_paste).
    PasteNew,
}

/// What the capture gate hands a paste gesture (paste
/// hardening 2026-12-02): either a finished worker's outcome
/// to interpret now, or word that a capture is in flight and
/// the gesture must stop (the poll resumes the recorded
/// gesture when it lands).
pub(super) enum CaptureGate {
    Outcome(Result<qimu_bridge::CaptureOutcome, String>),
    Pending,
}

/// How long a capture may run before the poll calls it: the
/// host is wedged (a modal dialog, a busy STA) and the paste
/// is cancelled with the timeout line. The worker thread is
/// left to its fate — a later paste starts a fresh one.
pub(super) const CLIP_CAPTURE_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(8);

/// Why the bridge capture missed, mirrored from the two miss
/// arms of `qimu_bridge::CaptureOutcome`.
pub(super) enum ClipMiss {
    /// No host (PowerPoint or WPS) is running.
    NoHost,
    /// A host is running, but it yielded no slides. Carries
    /// the running host's id, so the message can name the
    /// host the user actually copied in (batch10 merge of
    /// the WPS and paste-fix lines).
    NoSlides(String),
    /// The internal channel found nothing: no fragment
    /// stands in the in-app clipboard (dual-channel
    /// separation 2026-12-02). Not a host miss — the line
    /// names the two doors (copy inside the app, or the
    /// explicit external entry) instead of borrowing a
    /// host-shaped message for an in-app emptiness.
    InAppEmpty,
}

/// Where a paste gesture lands, resolved from the current
/// page (paste plan §2.4). Shared by the internal dispatch
/// (Ctrl+V) and the external one (从 PowerPoint / WPS
/// 粘贴), so both channels land in exactly the same seats.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum PasteLanding {
    Wall,
    Unit,
    IndexDetail,
    IndexOverview,
    DeckWall,
    LocalWall { from_all: bool },
}

/// The unified arbitration's verdict for one paste
/// gesture (user ruling 2026-12-02 14:42): Ctrl+V and the
/// deck-bar paste buttons share this one dispatch, and
/// the channels it routes between are the dual-channel
/// pair as built — only the entry decision is new.
pub(super) enum PasteRoute {
    /// The internal channel serves the gesture: the
    /// standing fragment (a standing PendingCut rides it
    /// through the entries' own handling), or — with
    /// nothing standing — the internal entries' own empty
    /// handling (their Empty arms own the file fall-through
    /// and the honest empty line).
    Internal,
    /// The latest copy is a host's slides: the external
    /// channel serves the gesture (paste_dispatch_external
    /// — the capture, the seqfix guard and the honest
    /// failure arms all live there).
    External,
    /// The latest copy is deck file(s) copied in Explorer:
    /// the file channel serves the gesture, through the
    /// shared landing table (paste_files_landing) the
    /// internal entries' Empty arms have always used.
    Files(Vec<std::path::PathBuf>),
}

/// The host-slides verdict over a bridge ClipboardProbe
/// (clipboard arbitration 2026-12-02). Two signal layers,
/// either sufficient, both deliberately conservative —
/// every miss lands on the safe side (the internal route
/// or the honest empty line), never on a wrong external
/// paste:
///
/// - STRONG (a format name): "PowerPoint 12.0 Internal
///   Slides", the slide-container format PowerPoint
///   registers when slides are copied. Documented
///   clipboard-format vocabulary, not re-verifiable from
///   inside this repo — which is why it is not the only
///   layer: a miss here falls through to the corroborated
///   layer, and a miss on both merely loses the gesture
///   to the internal route (the explicit menu entry
///   still reaches the host).
/// - CORROBORATED (owner + payload): the clipboard's
///   owning process is a presentation host
///   (powerpnt.exe / wpp.exe / wps.exe) AND the payload
///   carries an OLE embed format ("Embed Source" /
///   "Object Descriptor") — the shape of a slide copy,
///   as opposed to text copied out of a running host
///   (the owner matches, the payload does not). This
///   layer is also the WPS leg: WPS's own slide format
///   names cannot be verified from here, so WPS copies
///   are recognised by owner + payload shape — a
///   hypothesis, graded as such in the line's REPORT,
///   with the same safe side as every other miss.
fn probe_has_host_slides(probe: &qimu_bridge::ClipboardProbe) -> bool {
    if probe
        .format_names
        .iter()
        .any(|n| n == "PowerPoint 12.0 Internal Slides")
    {
        return true;
    }
    let host_owner = matches!(
        probe.owner_exe.as_deref(),
        Some("powerpnt.exe") | Some("wpp.exe") | Some("wps.exe")
    );
    host_owner
        && probe
            .format_names
            .iter()
            .any(|n| n == "Embed Source" || n == "Object Descriptor")
}

/// The ordered per-page fingerprints of a fragment: split
/// into single-page packages first, then fingerprint each
/// one. The fingerprint deliberately ignores part names
/// (assembly renames them), so a page's fingerprint is the
/// same read from the fragment or from a stored version.
/// None when the fragment cannot be read at all — callers
/// treat that as "no opinion", never as a match.
pub(super) fn fragment_page_fps(bytes: &[u8]) -> Option<Vec<String>> {
    let pkg = qimu_core::pptx::Package::load(bytes).ok()?;
    let singles = qimu_core::pptx::split(&pkg).ok()?;
    let mut fps = Vec::with_capacity(singles.len());
    for one in &singles {
        let slides = qimu_core::pptx::slides(one).ok()?;
        let first = slides.first()?;
        fps.push(qimu_core::pptx::page_fingerprint(one, &first.part));
    }
    Some(fps)
}

/// The fragment's page-entity id sequence (the store's
/// page_id_for_fp derivation) — the currency the sequence
/// duplicate guard compares in.
pub(super) fn fragment_page_ids(bytes: &[u8]) -> Option<Vec<String>> {
    fragment_page_fps(bytes).map(|fps| {
        fps.iter()
            .map(|fp| qimu_core::store::page_id_for_fp(fp))
            .collect()
    })
}

/// One page of a fragment whose entity already lives in
/// the library (the paste duplicate guard's hit record):
/// where the preferred existing copy sits, in the terms
/// the duplicate message and the spoken summary speak.
/// `using` = the preferred container's version is its
/// line's using version (jump class A); `working` = it is
/// an unpublished working draft; otherwise the version is
/// a published but unselected one and `semver` names it.
#[derive(Clone)]
pub(super) struct DupHit {
    pub page_id: String,
    pub title: String,
    pub unit_name: String,
    pub using: bool,
    pub working: bool,
    pub semver: String,
}

/// Where a pending cut was registered (deferred cut,
/// phase 2): the surface the page selection stood on.
/// `Wall30` names the #30 content wall; at this baseline
/// the client has no page-level selection there (the
/// wall selects whole blocks, whose cut stays the
/// immediate trash path), so the only live registration
/// site is `Unit31` — the variant exists so phase 3 can
/// key its move semantics off the recorded source
/// without re-deriving it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CutSource {
    Wall30,
    Unit31,
}

/// A standing deferred cut (phase 2): Ctrl+X / the cut
/// button on a page selection REGISTER the cut here and
/// store the pages' fragment exactly as the old
/// immediate cut did, but the source pages do NOT move —
/// the move itself is phase 3's, performed through the
/// core's atomic move interface when a paste consumes
/// this record. The record and the fragment are a
/// consistent pair by construction: every later
/// clip_store retires the record (see clip_store), so a
/// standing record always describes the current
/// clipboard's provenance.
#[derive(Clone)]
pub(super) struct PendingCut {
    pub source: CutSource,
    pub unit_id: String,
    /// The source version the pages were cut from, as
    /// shown at registration. The type contract does
    /// NOT restrict this to draft / working versions:
    /// it may name a published version, and validation
    /// reads it as-is either way. The phase-1 move
    /// primitive only rewrites draft / working versions
    /// in place, so when phase 3 consumes a record
    /// naming a published version it first maps the
    /// endpoint to its working draft (seeding one if
    /// needed) and moves out of the draft.
    pub version_id: String,
    /// The cut pages' entity ids, in source order.
    pub page_ids: Vec<String>,
    /// The pages' slots in the source version at
    /// registration, ascending — `page_ids[i]` stood at
    /// `source_order[i]`.
    pub source_order: Vec<usize>,
    /// Registration generation (App::pending_cut_seq at
    /// registration time): a re-cut replaces the record
    /// wholesale and bumps the token, so phase 3 can tell
    /// a record it already consumed from a fresh one.
    pub token: u64,
    /// Fingerprint of the bindings touching the cut
    /// pages at registration: the sorted id set of the
    /// source unit's binding rows naming any cut page
    /// (either side, by version + slot). Validation
    /// re-reads the same list and compares sets — any
    /// bind / unbind / re-slot touching these pages
    /// since registration changes the set and retires
    /// the cut.
    pub binding_snapshot: Vec<String>,
}

/// Where the standing in-app fragment's pages were
/// copied from (copy provenance, user ruling 2026-12-02
/// 23:28): per fragment page, in fragment order, the
/// (page entity id, source unit, source version) it was
/// copied out of. Registered by the copy entries whose
/// provenance is exact by construction (clip_copy_pages —
/// one version's picked pages; clip_copy_units — whole
/// blocks, each contributing its resolved version), and
/// by nothing else: deck copies, index-entry copies and
/// the host channel's captures register none, so their
/// pastes carry no provenance and never split. Session
/// state only, the pending cut's discipline verbatim:
/// every clip_store retires the record (a registering
/// copy assigns its own only after its store landed),
/// and a paste consults it only when the fragment's page
/// sequence still equals the record's.
#[derive(Clone)]
pub(super) struct ClipCopySource {
    pub pages: Vec<(String, String, String)>,
}

/// The sorted id set of binding rows that name any of
/// `slots` of `version_id` on either side (the
/// deferred-cut binding fingerprint, phase 2). A
/// missing mark (to_slot = -1) names no page and never
/// matches; bindings whose other end lives in another
/// unit's list are that unit's rows and stay outside
/// this fingerprint (validation re-reads the same list,
/// so the comparison is consistent).
fn pending_cut_binding_ids(bindings: &[Value], version_id: &str, slots: &[usize]) -> Vec<String> {
    let mut ids: Vec<String> = bindings
        .iter()
        .filter(|b| {
            let from_slot = i(b, "from_slot");
            let from_hit = s(b, "from_version_id") == version_id
                && from_slot >= 0
                && slots.contains(&(from_slot as usize));
            let to_slot = i(b, "to_slot");
            let to_hit = s(b, "to_version_id") == version_id
                && to_slot >= 0
                && slots.contains(&(to_slot as usize));
            from_hit || to_hit
        })
        .map(|b| s(b, "id"))
        .filter(|id| !id.is_empty())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The fingerprint of a single-page package (the inner
/// step of fragment_page_fps, shared with the per-page
/// paste loops that already hold the split singles).
pub(super) fn single_page_fp(pkg: &qimu_core::pptx::Package) -> Option<String> {
    let slides = qimu_core::pptx::slides(pkg).ok()?;
    let first = slides.first()?;
    Some(qimu_core::pptx::page_fingerprint(pkg, &first.part))
}

/// The spoken summary of a per-page paste under the
/// duplicate guard (DESIGN §6), or None when nothing was
/// a duplicate and the caller's legacy summary stands.
/// `made` counts created blocks (one per page in this
/// form), `hits` the skipped duplicate pages, `failed`
/// the pages that failed to publish.
pub(super) fn paste_page_dup_say(
    made: usize,
    hits: usize,
    failed: usize,
    total: usize,
) -> Option<String> {
    if hits == 0 {
        return None;
    }
    Some(if made > 0 && failed == 0 {
        format!("已逐页成块：新建 {made} 个内容块，{hits} 页已存在未重复新建")
    } else if made > 0 {
        format!(
            "逐页成块未全部完成：新建 {made} 个内容块，{hits} 页已存在未重复新建，{failed} 页失败"
        )
    } else if failed > 0 {
        format!("未新建：{hits} 页已存在，{failed} 页失败")
    } else if total <= 1 {
        "这一页已存在，未重复新建".to_string()
    } else {
        format!("这 {total} 页都已存在，未新建")
    })
}

/// The spoken summary of a whole-form (group) paste under
/// the duplicate guard (user ruling 2026-12-02 10:39: the
/// group lands and its duplicate pages are removed — the
/// pre-publish filter in group_paste_plan reaches that
/// same end state without an intermediate version). A
/// group whose every page is a duplicate reads as not
/// pasted at all.
pub(super) fn paste_group_dup_say(total: usize, dup: usize) -> String {
    if dup >= total {
        format!("整组未粘入：共 {total} 页均已存在，未重复新建")
    } else {
        format!("整组已粘入（共 {total} 页），其中 {dup} 页已存在、已自动移除")
    }
}

/// What a whole-form paste should publish under the
/// duplicate guard (DESIGN §6, ruling 2026-12-02 10:39).
pub(super) enum GroupPastePlan {
    /// No page is a known duplicate — or the fragment gave
    /// no opinion: publish the fragment exactly as before.
    AsIs,
    /// Some pages are duplicates: publish `bytes`, the
    /// fragment re-assembled from the surviving pages only
    /// (the same end state as pasting whole and then
    /// removing the duplicate pages' references from the
    /// new version, with no intermediate version row and
    /// the library's existing pages untouched).
    Filtered {
        bytes: Vec<u8>,
        hits: Vec<DupHit>,
        total: usize,
    },
    /// Every page already lives in the library: publish
    /// nothing (no empty block, no empty version).
    AllDuplicate { hits: Vec<DupHit>, total: usize },
}

/// Whether `frag` already occurs in `target` as one
/// contiguous run, in order (paste phase 2's duplicate
/// guard): a whole pasted segment that is already there
/// must not be inserted a second time in silence.
/// Fragments of fewer than two pages never match — a
/// single page is a reference, and one page legitimately
/// occurs at several places of a sequence; that is the
/// entity model's normal shape, not a duplicate segment.
pub(super) fn seq_has_run(target: &[String], frag: &[String]) -> bool {
    if frag.len() < 2 || target.len() < frag.len() {
        return false;
    }
    target.windows(frag.len()).any(|w| w == frag)
}

/// One version JSON's page-entity ids in slot order (""
/// where a page predates entity-ization and carries
/// none — such a page can never be part of a verified
/// duplicate run).
pub(super) fn version_page_ids(version: &Value) -> Vec<String> {
    version
        .get("pages")
        .and_then(|p| p.as_array())
        .map(|arr| arr.iter().map(|p| s(p, "id")).collect())
        .unwrap_or_default()
}


impl App {
    /// The bottom bar's PPT clipboard chip text; None = chip hidden.
    pub(super) fn clip_badge(&self) -> Option<String> {
        self.ppt_clip
            .as_ref()
            .map(|m| format!("PPT 剪贴板 · {} 页", i(m, "pages")))
    }

    /// Store fragment bytes as the clipboard content. When
    /// `offer_to_powerpoint` is set, also publish them to the system
    /// clipboard through the bridge and report the outcome honestly.
    /// Since the internalclip fix (2026-12-02) NO user copy / cut
    /// entry passes true any more: an in-app copy is an in-app
    /// act — it must not drive the host over COM, overwrite the
    /// user's system clipboard, or stall on a busy host. The
    /// offer branch stays as the machinery an explicit
    /// publish-to-host entry would use; the capture re-store in
    /// clip_take_external passes false like every other caller.
    /// `source_type` is the sidecar's provenance vocabulary
    /// ("in_app" for the app's own copy / cut entries, "host"
    /// for the external channel's capture re-store).
    /// Store the in-app clipboard fragment + its sidecar.
    /// Returns true only when BOTH files actually landed —
    /// audit2 E-H1: cut operations used to proceed (trashing /
    /// re-versioning the source) without checking this, judging
    /// success by the stale `ppt_clip` of a previous copy; a failed
    /// store then destroyed the source while the clipboard held
    /// old content. Both writes are atomic (E-L1: the fragment
    /// used to be overwritten in place, the sidecar's result
    /// swallowed).
    pub(super) fn clip_store(
        &mut self,
        bytes: &[u8],
        source: &str,
        offer_to_powerpoint: bool,
        source_type: &str,
    ) -> bool {
        let pkg = match qimu_core::pptx::Package::load(bytes) {
            Ok(p) => p,
            Err(e) => {
                paste_log("clip_store", &format!("fail: not a valid fragment ({e})"));
                self.say(format!("复制失败：不是有效的 PPTX 片段（{e}）"));
                return false;
            }
        };
        let pages = qimu_core::pptx::slides(&pkg).map(|v| v.len()).unwrap_or(0);
        if pages == 0 {
            paste_log("clip_store", "fail: fragment has no pages");
            self.say("复制失败：片段里没有页面");
            return false;
        }
        if craft_atomic::atomic_write(&clip_fragment_path(), bytes).is_err() {
            paste_log("clip_store", "fail: fragment write failed");
            self.say("复制失败：本地剪贴板写入失败");
            return false;
        }
        let meta = json!({
            "pages": pages,
            "source": source,
            "source_type": source_type,
            "created_ms": qimu_core::auth::now_ms(),
        });
        if craft_atomic::atomic_write(
            &clip_meta_path(),
            serde_json::to_string(&meta).unwrap_or_default().as_bytes(),
        )
        .is_err()
        {
            // Fragment and meta must stay a pair (audit L1):
            // drop the fragment just written and clear the badge
            // state rather than leave a clipboard whose badge
            // (meta) and content (fragment) disagree.
            let _ = std::fs::remove_file(clip_fragment_path());
            self.ppt_clip = None;
            paste_log("clip_store", "fail: meta write failed");
            self.say("复制失败：本地剪贴板元信息写入失败");
            return false;
        }
        self.ppt_clip = Some(meta);
        // Clipboard arbitration (user ruling 2026-12-02
        // 14:42): pair the standing fragment with the
        // system clipboard generation of THIS moment, so a
        // later paste gesture can tell "nothing has been
        // copied anywhere since this store" from "a newer
        // copy exists". A user32 counter read — no COM, no
        // host contact — and a dispatch tripwire only:
        // clip_take never reads this field, so an external
        // copy can shadow the fragment for one gesture but
        // can never void it. Every store records (the
        // in-app copy / cut entries AND the external
        // channel's capture re-store: once captured pages
        // stand in the store, an unchanged generation
        // serves them internally, exactly the
        // capture-once-paste-many shape).
        self.clip_arb_seq =
            qimu_bridge::platform_bridge().clipboard_sequence_number();
        // Deferred cut (phase 2): a fresh store retires
        // any standing pending cut — the record described
        // the PREVIOUS clipboard's provenance, and this
        // store just replaced it. Registration stores
        // first and assigns its record afterwards, so a
        // cut never retires itself.
        self.pending_cut = None;
        // Copy provenance (user ruling 2026-12-02 23:28):
        // the same retirement — this store replaced the
        // fragment the standing record described. A
        // registering copy assigns its own record only
        // after this store landed, so a copy never retires
        // itself.
        self.clip_copy_source = None;
        // Paste log P7: the store's verdict, success side.
        paste_log("clip_store", &format!("ok: {pages} pages stored"));
        if !offer_to_powerpoint {
            self.say(format!("已复制 {pages} 页到 PPT 剪贴板"));
            return true;
        }
        match qimu_bridge::platform_bridge().publish_slides_to_clipboard(&clip_fragment_path()) {
            Ok(Some(host)) => self.say(craft_i18n::fmt(
                tr("已复制 {pages} 页到 PPT 剪贴板（可直接粘贴到 {host}）"),
                &[
                    ("pages", &pages.to_string()),
                    ("host", qimu_bridge::host_display_name(&host)),
                ],
            )),
            Ok(None) => self.say(craft_i18n::fmt(
                tr("已复制 {pages} 页到 PPT 剪贴板（PowerPoint 与 WPS 均未运行，未同步到系统剪贴板）"),
                &[("pages", &pages.to_string())],
            )),
            Err(e) => self.say(craft_i18n::fmt(
                tr("已复制 {pages} 页到 PPT 剪贴板（同步到 PowerPoint / WPS 失败：{e}）"),
                &[("pages", &pages.to_string()), ("e", &e)],
            )),
        }
        true
    }

    /// The internal channel's take (dual-channel separation,
    /// technical review adopted 2026-12-02): the in-app
    /// fragment is the ONLY source this take knows — no
    /// system-clipboard sequence probe, no format probe, no
    /// bridge capture, no host attach. Zero bridge calls on
    /// this path: an in-app paste lands, or honestly reports
    /// the empty in-app clipboard, no matter what PowerPoint
    /// / WPS — or any other application — has done to the
    /// system clipboard since the copy. WHICH channel serves
    /// a gesture is decided one layer up, by the unified
    /// arbitration (paste_route below — user ruling
    /// 2026-12-02 14:42): this take is what the internal
    /// route runs, and it stays exactly this pure; the
    /// sequence counter and the format probe live in the
    /// arbitration, never in here.
    pub(super) fn clip_take(&mut self) -> ClipTake {
        paste_log(
            "clip_take",
            &format!("entry (internal) ppt_clip={}", self.ppt_clip.is_some()),
        );
        if self.ppt_clip.is_some() {
            return self
                .clip_take_in_app()
                .unwrap_or(ClipTake::Empty(ClipMiss::InAppEmpty));
        }
        ClipTake::Empty(ClipMiss::InAppEmpty)
    }

    /// The external channel's take: run the bridge capture
    /// and serve what IT yields. Entered only from the
    /// explicit external entry (paste_dispatch_external);
    /// the seqfix mid-capture generation guard and the
    /// batch21-23 honest failure arms below are the pasterule
    /// (2026-12-02 12:12) in its original home — inside this
    /// channel a changed clipboard still voids the in-app
    /// fragment for THIS gesture: the user asked for the
    /// host's pages, so a capture miss fails honestly rather
    /// than silently serving the fragment. The sequence
    /// counter appears only here (the capture worker's end
    /// sample and this guard), never in the internal channel.
    pub(super) fn clip_take_external(&mut self) -> ClipTake {
        let armed = self.clip_cap_armed.take();
        paste_log(
            "clip_take",
            &format!(
                "entry (external) ppt_clip={} armed_resume={}",
                self.ppt_clip.is_some(),
                armed.is_some()
            ),
        );

        let outcome = match self.capture_gate(armed) {
            CaptureGate::Outcome(o) => o,
            CaptureGate::Pending => return ClipTake::Pending,
        };

        // A clipboard may change while the COM worker is running. Never
        // accept a capture whose generation has moved on by the time it
        // is consumed; leave the baseline untouched so the next paste can
        // retry against the new generation.
        //
        // The reference generation is the one the worker sampled the
        // moment the bridge returned (seqfix 2026-12-02), NOT the one
        // that triggered the capture: driving the host through the COM
        // Paste makes the host re-publish / re-render its clipboard
        // formats, so the counter advances during EVERY healthy capture
        // (real-machine paste-debug.log: exactly +29 per capture,
        // twenty-plus captures in a row, every one discarded) and
        // comparing against the start generation threw away every
        // capture and fell back to the stale in-app fragment. When the
        // worker's probe found no counter, fall back to the start
        // generation (the pre-seqfix behavior).
        let capture_sequence = self.clip_cap_sequence.take();
        let end_sequence = self.clip_cap_end_sequence.take();
        let after_sequence = qimu_bridge::platform_bridge().clipboard_sequence_number();
        let reference_sequence = end_sequence.or(capture_sequence);
        if reference_sequence.is_some() && after_sequence.is_some()
            && reference_sequence != after_sequence
        {
            if let Ok(qimu_bridge::CaptureOutcome::Captured(path, _)) = &outcome {
                let _ = std::fs::remove_file(path);
            }
            paste_log(
                "clip_take",
                &format!("clipboard changed during capture: started={capture_sequence:?} end={end_sequence:?} now={after_sequence:?}; discard capture"),
            );
            // The clipboard moved on mid-capture, so the user
            // demonstrably has newer content than the in-app
            // fragment: handing the fragment back would silently
            // paste stale pages (freshfix 2026-12-02). Fail
            // honestly with the same line the no-fragment case
            // already used; the baseline stays untouched, so a
            // plain retry re-captures the new generation.
            self.say(tr("系统剪贴板在读取期间发生变化，请重试粘贴"));
            return ClipTake::Failed;
        }

        paste_log(
            "clip_take",
            &format!("capture generation check ok: started={capture_sequence:?} end={end_sequence:?} now={after_sequence:?}"),
        );

        match outcome {
            Ok(qimu_bridge::CaptureOutcome::Captured(path, host)) => {
                paste_log(
                    "clip_take",
                    &format!("capture outcome Captured host={host} path={}", path.display()),
                );
                let read = std::fs::read(&path);
                let _ = std::fs::remove_file(&path);
                match read {
                    Ok(bytes) => {
                        paste_log("clip_take", &format!("captured fragment read, {} bytes", bytes.len()));
                        self.clip_store(&bytes, qimu_bridge::host_display_name(&host), false, "host");
                        ClipTake::Bytes(bytes)
                    }
                    Err(e) => {
                        paste_log("clip_take", &format!("captured fragment read err: {e}; NOT serving in-app fragment"));
                        self.say(craft_i18n::fmt(
                            tr("读取 PowerPoint / WPS 剪贴板失败：{e}"),
                            &[("e", &e.to_string())],
                        ));
                        // The capture landed but its bytes are
                        // unreadable, so no host pages were
                        // obtained for a clipboard that
                        // demonstrably changed: serving the
                        // in-app fragment here would paste stale
                        // pages under the user's ruling (pasterule
                        // 2026-12-02). Fail with the read error
                        // said above instead.
                        ClipTake::Failed
                    }
                }
            }
            Ok(qimu_bridge::CaptureOutcome::NoHost) => {
                paste_log("clip_take", "capture outcome NoHost; NOT serving in-app fragment, sequence not adopted (next paste re-probes)");
                // The clipboard demonstrably changed since the
                // in-app fragment was stored, and no presentation
                // host is running to read the new content from.
                // Under the user's ruling (pasterule 2026-12-02)
                // a paste after a verdict of "changed" may only
                // ever serve pages captured from PowerPoint/WPS —
                // never the stale fragment — so with a readable
                // fragment on hand this fails honestly with the
                // same host-not-running line the Empty miss
                // produces at the caller; an unreadable fragment
                // keeps its own failure line; with no fragment at
                // all the Empty miss is preserved verbatim. The
                // sequence is NOT adopted either (freshfix
                // 2026-12-02): adopting would flatten the baseline
                // onto content that was never captured, and if a
                // host later comes up holding those very slides,
                // every subsequent paste would keep serving the
                // fragment without ever probing again. With the
                // baseline left stale, the next paste re-probes
                // and retries the capture.
                match self.clip_take_in_app() {
                    Some(ClipTake::Failed) => ClipTake::Failed,
                    Some(ClipTake::Bytes(_))
                    | Some(ClipTake::Empty(_))
                    | Some(ClipTake::Pending) => {
                        self.say_clip_miss(&ClipMiss::NoHost);
                        ClipTake::Failed
                    }
                    None => ClipTake::Empty(ClipMiss::NoHost),
                }
            }
            Ok(qimu_bridge::CaptureOutcome::NoSlides(host)) => {
                paste_log("clip_take", &format!("capture outcome NoSlides host={host}; NOT serving in-app fragment, sequence not adopted"));
                // A host ran but yielded no slides for content
                // the user demonstrably copied (the sequence
                // moved). Serving the in-app fragment here would
                // silently paste stale pages (freshfix
                // 2026-12-02), so with a readable fragment on
                // hand this fails honestly with the same
                // no-slides line the Empty miss produces at the
                // caller; an unreadable fragment keeps its own
                // failure line; with no fragment at all the
                // Empty miss is preserved verbatim. The sequence
                // is not adopted, so the next paste retries the
                // capture.
                match self.clip_take_in_app() {
                    Some(ClipTake::Failed) => ClipTake::Failed,
                    Some(ClipTake::Bytes(_))
                    | Some(ClipTake::Empty(_))
                    | Some(ClipTake::Pending) => {
                        self.say(craft_i18n::fmt(
                            tr("没有从 {host} 取到页面（请确认已在 {host} 中复制页面）"),
                            &[("host", qimu_bridge::host_display_name(&host))],
                        ));
                        ClipTake::Failed
                    }
                    None => ClipTake::Empty(ClipMiss::NoSlides(host)),
                }
            }
            Err(e) => {
                paste_log("clip_take", &format!("capture outcome Err: {e}; keeping sequence baseline, NOT serving in-app fragment"));
                // Do not adopt the changed sequence on a COM error: the next
                // paste retries host capture instead of masking a copied page.
                // And do not serve the in-app fragment either (freshfix
                // 2026-12-02): the user copied new pages and the capture
                // failed — silently pasting the old fragment made that
                // failure invisible. Fail with the capture error itself;
                // an unreadable fragment keeps its own failure line.
                match self.clip_take_in_app() {
                    Some(ClipTake::Failed) => ClipTake::Failed,
                    _ => {
                        self.say(craft_i18n::fmt(
                            tr("读取 PowerPoint / WPS 剪贴板失败：{e}"),
                            &[("e", &e)],
                        ));
                        ClipTake::Failed
                    }
                }
            }
        }
    }

    /// Read the persisted in-app clipboard as a fallback only.
    /// None means there is no in-app clipboard; Some(Failed)
    /// means its badge exists but its fragment file is unreadable.
    fn clip_take_in_app(&mut self) -> Option<ClipTake> {
        if self.ppt_clip.is_none() {
            return None;
        }
        match std::fs::read(clip_fragment_path()) {
            Ok(bytes) => {
                paste_log(
                    "clip_take",
                    &format!("in-app fallback hit, {} bytes", bytes.len()),
                );
                Some(ClipTake::Bytes(bytes))
            }
            Err(e) => {
                paste_log("clip_take", &format!("in-app fallback read err: {e}"));
                self.say(format!("PPT 剪贴板内容读取失败（{e}），请重新复制"));
                Some(ClipTake::Failed)
            }
        }
    }

    /// The capture gate (paste hardening 2026-12-02): the
    /// one door between a paste gesture and the bridge
    /// capture. A landed outcome is handed over at once;
    /// with no capture in flight a worker thread is started
    /// (the bridge is constructed inside it — COM initializes
    /// on that thread, and a wedged host wedges only it) and
    /// the gesture stops at Pending; with one already in
    /// flight the gesture is dropped with the in-progress
    /// line — the FIRST gesture owns the capture and resumes
    /// when it lands (the re-entry rule; later presses never
    /// queue a second paste behind the user's back).
    pub(super) fn capture_gate(&mut self, resume: Option<ClipResume>) -> CaptureGate {
        if let Some(outcome) = self.clip_cap_outcome.take() {
            return CaptureGate::Outcome(outcome);
        }
        if self.clip_cap_rx.is_some() {
            paste_log("capture_gate", "press dropped: capture already in flight");
            self.say(craft_i18n::fmt(
                tr("正在从 {host} 取页，请稍候"),
                &[("host", "PowerPoint / WPS")],
            ));
            return CaptureGate::Pending;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome =
                qimu_bridge::platform_bridge().capture_copied_slides_detailed();
            // Sample the clipboard generation the moment the
            // bridge returns, before the outcome is stored
            // (seqfix 2026-12-02): the capture itself makes the
            // host re-publish its clipboard formats, so the
            // generation that legitimately pairs with this
            // outcome is the one AFTER the capture, never the
            // one that triggered it. clip_take's mid-capture
            // guard compares against this sample.
            let end_sequence =
                qimu_bridge::platform_bridge().clipboard_sequence_number();
            // A timed-out capture's receiver is gone by the
            // time a wedged worker returns; the send simply
            // fails and the thread ends.
            let _ = tx.send((outcome, end_sequence));
        });
        self.clip_cap_rx = Some(rx);
        self.clip_cap_started = Some(std::time::Instant::now());
        self.clip_cap_sequence = qimu_bridge::platform_bridge().clipboard_sequence_number();
        self.clip_cap_end_sequence = None;
        self.clip_cap_resume = resume;
        paste_log("capture_gate", "capture worker started");
        CaptureGate::Pending
    }

    /// The frame poll for the capture worker (called from
    /// the app update, next to paste_key): a landed outcome
    /// is stashed and its gesture replayed in the same call;
    /// a worker past the timeout is abandoned with the
    /// timeout line; a worker that died without sending is
    /// replayed with a synthetic error, so its gesture still
    /// ends in the honest failure line. While a capture is
    /// in flight the poll keeps frames coming, so the landing
    /// is prompt even with no user input.
    pub(super) fn poll_clip_capture(&mut self, ctx: &egui::Context) {
        if self.clip_cap_rx.is_none() {
            return;
        }
        // Extract the (owned) receive result first, then
        // mutate the state fields — the disc_rx pattern.
        let recv = self.clip_cap_rx.as_ref().map(|rx| rx.try_recv());
        match recv {
            Some(Ok((outcome, end_sequence))) => {
                self.clip_cap_rx = None;
                self.clip_cap_started = None;
                self.clip_cap_end_sequence = end_sequence;
                let resume = self.clip_cap_resume.take();
                paste_log("poll", "capture landed; replaying gesture");
                self.clip_cap_outcome = Some(outcome);
                self.replay_clip_resume(resume);
            }
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                let overdue = self
                    .clip_cap_started
                    .map(|t| t.elapsed() > CLIP_CAPTURE_TIMEOUT)
                    .unwrap_or(false);
                if overdue {
                    self.clip_cap_rx = None;
                    self.clip_cap_started = None;
                    self.clip_cap_resume = None;
                    self.clip_cap_sequence = None;
                    self.clip_cap_end_sequence = None;
                    paste_log("poll", "capture TIMEOUT after 8s; worker abandoned");
                    self.say(craft_i18n::fmt(
                        tr("从 {host} 取页超时，粘贴已取消（请确认 {host} 没有弹窗待处理后重试）"),
                        &[("host", "PowerPoint / WPS")],
                    ));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.clip_cap_rx = None;
                self.clip_cap_started = None;
                let resume = self.clip_cap_resume.take();
                paste_log("poll", "capture worker disconnected; replaying with error");
                self.clip_cap_outcome = Some(Err("捕获线程意外结束".to_string()));
                self.replay_clip_resume(resume);
            }
            None => {}
        }
    }

    /// Re-run the external entry a landed capture belongs
    /// to: its take chain consumes the stashed outcome at
    /// the gate and proceeds exactly as a synchronous take
    /// would have. A missing resume (no entry armed one)
    /// drops the outcome unconsumed — the next external
    /// gesture's gate hands it over then.
    fn replay_clip_resume(&mut self, resume: Option<ClipResume>) {
        match resume {
            Some(ClipResume::DispatchExternal) => self.paste_dispatch_external(),
            Some(ClipResume::PasteNew) => self.create_unit_from_paste(),
            None => {}
        }
    }

    /// The Failed arm's own voice (paste hardening
    /// 2026-12-02): clip_take's Failed sources report
    /// themselves, which bumps the toast nonce; a Failed
    /// that arrives with the nonce untouched said nothing,
    /// and the arm must not stay silent on its behalf (the
    /// old arms relied on that delegation, and any future
    /// silent Failed would have become a fully silent
    /// paste). `nonce_before` is the nonce the caller read
    /// immediately before its take.
    pub(super) fn say_take_failed_if_silent(&mut self, nonce_before: u64) {
        if self.toast_nonce == nonce_before {
            paste_log("take_failed", "Failed arm fallback say (take had said nothing)");
            self.say(tr("粘贴失败：未能读取剪贴板内容"));
        }
    }

    /// Say why a paste found nothing, by capture-miss kind —
    /// called at the point every source has come up empty.
    /// Always through `say()` (paste diagnosis 2026-12-02):
    /// these lines used to be bare `msg` assignments, which
    /// show exactly once and then swallow every later Ctrl+V
    /// in silence. The blanket "PPT 剪贴板是空的" is no longer
    /// said on this path at all: with a miss kind in hand the
    /// honest line is the specific one, and a clipboard with
    /// truly nothing on it (nothing in-app, no host, no files)
    /// is exactly the NoHost case below.
    pub(super) fn say_clip_miss(&mut self, miss: &ClipMiss) {
        match miss {
            // No host at all is running: the line names both
            // hosts (the WPS line's neutral style), never just
            // PowerPoint (batch10 merge, paste-fix REPORT §4).
            ClipMiss::NoHost => {
                let line = craft_i18n::fmt(
                    tr("{host} 未运行，取不回复制的页（请保持 {host} 打开后重试）"),
                    &[("host", "PowerPoint / WPS")],
                );
                // Paste log P8: said lines are mirrored
                // centrally inside say() (pastefix2b), so no
                // per-call mirror is kept here.
                self.say(line);
            }
            // A host ran but yielded nothing: name THAT host —
            // in a WPS-only session the line says WPS.
            ClipMiss::NoSlides(host) => {
                let line = craft_i18n::fmt(
                    tr("没有从 {host} 取到页面（请确认已在 {host} 中复制页面）"),
                    &[("host", qimu_bridge::host_display_name(host))],
                );
                self.say(line);
            }
            // The internal channel's own emptiness: name the
            // doors, not a host.
            ClipMiss::InAppEmpty => {
                self.say(tr("没有可粘贴的内容：先在启幕内复制页面，或通过「文件」菜单的「从 PowerPoint / WPS 粘贴」取回宿主中复制的页"));
            }
        }
    }

    /// The clipboard bytes (the button paths' spelling of
    /// clip_take): reports its own failures; None means
    /// "nothing usable".
    pub(super) fn clip_source_bytes(&mut self) -> Option<Vec<u8>> {
        let nonce_before = self.toast_nonce;
        match self.clip_take() {
            ClipTake::Bytes(b) => Some(b),
            ClipTake::Empty(miss) => {
                self.say_clip_miss(&miss);
                None
            }
            // The Failed arm speaks for itself now (paste
            // hardening 2026-12-02): if the take already
            // reported, the nonce moved and this stays quiet;
            // if not, the fallback line goes out here instead
            // of silence.
            ClipTake::Failed => {
                self.say_take_failed_if_silent(nonce_before);
                None
            }
            // A capture is in flight: the gesture resumes
            // through the poll; nothing to return yet.
            ClipTake::Pending => None,
        }
    }

    /// The standing cut record's OWN fragment bytes, read
    /// straight off disk — the degraded-landing twin of
    /// move_pending_cut (internalclip fix 2026-12-02):
    /// landings that cannot perform the record move (the
    /// index faces, the #31 version seam) consume the
    /// RECORDED fragment itself instead of re-running the
    /// take arbitration, so a deferred cut's landing can
    /// never be hijacked by whatever the system clipboard
    /// did after the cut was registered. The invariant that
    /// makes this sound: while a PendingCut record stands,
    /// the fragment file IS the record's pages — every
    /// clip_store retires the record, so the fragment can
    /// only have been replaced together with the record.
    /// The record is NOT consumed here (the index faces'
    /// degrade-to-copy rule and the seam's copy treatment
    /// both leave it standing); an unreadable fragment
    /// fails honestly with the take's own line and the
    /// record stands for a retry.
    pub(super) fn clip_cut_fragment_bytes(&mut self) -> Option<Vec<u8>> {
        match std::fs::read(clip_fragment_path()) {
            Ok(bytes) => {
                paste_log(
                    "clip_take",
                    &format!("cut fragment direct read {} bytes", bytes.len()),
                );
                Some(bytes)
            }
            Err(e) => {
                paste_log("clip_take", &format!("cut fragment read FAILED: {e}"));
                self.say(tr("粘贴失败：未能读取剪贴板内容"));
                None
            }
        }
    }

    /// The duplicate guard's fact for one page entity:
    /// the preferred existing container (core's
    /// page_containers ordering — DESIGN §4), or None when
    /// the page is not in this library (a page whose only
    /// containers sit in the recycle bin does not count:
    /// core filters them out). No local library = no
    /// opinion. Every read of the core PageContainer shape
    /// is confined to this one seat, so the line-1 contract
    /// has exactly one alignment point in the client.
    pub(super) fn dup_hit_for_page(
        &self,
        page_id: &str,
        title: &str,
    ) -> Option<DupHit> {
        let local = self.local.clone()?;
        let first = local.page_containers(page_id).into_iter().next()?;
        Some(DupHit {
            page_id: page_id.to_string(),
            title: title.to_string(),
            unit_name: first.unit_name,
            using: first.is_use_version,
            working: first.is_working,
            semver: first.version_semver,
        })
    }

    /// dup_hit_for_page for a split single-page package.
    pub(super) fn dup_hit_for_single(
        &self,
        one: &qimu_core::pptx::Package,
        title: &str,
    ) -> Option<DupHit> {
        let fp = single_page_fp(one)?;
        let page_id = qimu_core::store::page_id_for_fp(&fp);
        self.dup_hit_for_page(&page_id, title)
    }

    /// Persist one jumpable duplicate notice per hit page
    /// (DESIGN §6: records are per page — each carries its
    /// own page ref and so its own jump target), at most
    /// one per page per gesture; persist_duplicate_message
    /// keeps one live record per page across gestures.
    pub(super) fn persist_dup_hits(&mut self, hits: &[DupHit]) {
        let mut seen: Vec<&str> = Vec::new();
        for hit in hits {
            if seen.contains(&hit.page_id.as_str()) {
                continue;
            }
            seen.push(hit.page_id.as_str());
            let tail = if hit.using {
                "当前在用版本".to_string()
            } else if hit.working {
                "未发布草稿".to_string()
            } else {
                format!("版本 {}（未在用）", hit.semver)
            };
            let body = format!("已存在于《{}》 · {tail}", hit.unit_name);
            self.persist_duplicate_message(&hit.page_id, &hit.title, &body);
        }
    }

    /// Decide what a whole-form paste publishes under the
    /// duplicate guard: judge every page against the
    /// library as it stands BEFORE this gesture, persist
    /// the hit pages' notices, and — for a partial hit —
    /// reassemble the fragment from the surviving pages
    /// (the copy channels' own assemble), which lands the
    /// group with the duplicate pages' references never
    /// written: the 2026-12-02 10:39 caliber (group lands,
    /// duplicates auto-removed) at its final state, with
    /// no intermediate version row. A fragment that cannot
    /// be read gives no opinion and lands whole, as before;
    /// a reassembly failure also falls back to the whole
    /// fragment (paste_log names it), never to a silent
    /// partial loss.
    pub(super) fn group_paste_plan(&mut self, bytes: &[u8]) -> GroupPastePlan {
        let Ok(pkg) = qimu_core::pptx::Package::load(bytes) else {
            return GroupPastePlan::AsIs;
        };
        let Ok(singles) = qimu_core::pptx::split(&pkg) else {
            return GroupPastePlan::AsIs;
        };
        let total = singles.len();
        if total == 0 {
            return GroupPastePlan::AsIs;
        }
        let mut hits: Vec<DupHit> = Vec::new();
        let mut kept: Vec<qimu_core::pptx::Package> = Vec::new();
        for (idx, one) in singles.iter().enumerate() {
            let name = clip_page_name(one, idx);
            match self.dup_hit_for_single(one, &name) {
                Some(hit) => hits.push(hit),
                None => kept.push(one.clone()),
            }
        }
        if hits.is_empty() {
            return GroupPastePlan::AsIs;
        }
        self.persist_dup_hits(&hits);
        if kept.is_empty() {
            return GroupPastePlan::AllDuplicate { hits, total };
        }
        match qimu_core::assemble::assemble(&kept).and_then(|pkg| pkg.to_bytes()) {
            Ok(filtered) => GroupPastePlan::Filtered {
                bytes: filtered,
                hits,
                total,
            },
            Err(e) => {
                paste_log(
                    "group_paste_plan",
                    &format!("reassemble failed, landing whole: {e}"),
                );
                GroupPastePlan::AsIs
            }
        }
    }

    /// Split a fragment and publish every page as its own
    /// single-page block homed in `folder` (None = the library
    /// root), in page order — the shared engine of the #6 and
    /// #7 paste landings. Returns (created unit ids in page
    /// order, pages in the fragment, pages that failed, the
    /// duplicate guard's hits): a failed page is counted for
    /// the caller's summary, never silently skipped
    /// (clip_paste's accounting discipline); the publish call
    /// itself leaves the failure detail in self.msg.
    ///
    /// Duplicate guard (paste dedup, DESIGN §6): every page
    /// is judged against the library as it stands BEFORE
    /// this gesture — a page repeated inside the fragment
    /// itself is judged by the same pre-gesture state at
    /// both occurrences. A hit page is skipped (never
    /// published) and its jumpable notice persisted; the
    /// hits ride back so the landing composes the spoken
    /// summary.
    pub(super) fn paste_pages_as_blocks(
        &mut self,
        bytes: &[u8],
        folder: Option<String>,
    ) -> (Vec<String>, usize, usize, Vec<DupHit>) {
        let pkg = match qimu_core::pptx::Package::load(bytes) {
            Ok(p) => p,
            Err(e) => {
                // Paste log + voice (pastefix2b): this was a
                // bare msg write — an identical text already
                // on the toast seat would never re-display.
                // It goes through say() now, like every other
                // paste failure.
                paste_log("paste_pages_as_blocks", &format!("load failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1, Vec::new());
            }
        };
        let singles = match qimu_core::pptx::split(&pkg) {
            Ok(v) => v,
            Err(e) => {
                paste_log("paste_pages_as_blocks", &format!("split failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1, Vec::new());
            }
        };
        let total = singles.len();
        let pre_hits: Vec<Option<DupHit>> = singles
            .iter()
            .enumerate()
            .map(|(idx, one)| self.dup_hit_for_single(one, &clip_page_name(one, idx)))
            .collect();
        let hits: Vec<DupHit> = pre_hits.iter().flatten().cloned().collect();
        let mut created = Vec::new();
        let mut failed = 0usize;
        for (idx, one) in singles.iter().enumerate() {
            if pre_hits[idx].is_some() {
                continue;
            }
            let name = clip_page_name(one, idx);
            let Ok(b) = one.to_bytes() else {
                failed += 1;
                continue;
            };
            match self.publish_bytes_as_unit_to(
                &b,
                &name,
                "剪贴板逐页成块",
                folder.clone(),
            ) {
                Some(nid) => created.push(nid),
                None => failed += 1,
            }
        }
        if !hits.is_empty() {
            self.persist_dup_hits(&hits);
        }
        // Paste log (pastefix2b): the shared engine's exit
        // accounting, so a landing's silence can be told from
        // the engine's own accounting.
        paste_log(
            "paste_pages_as_blocks",
            &format!(
                "exit created={} total={total} failed={failed} duplicates={}",
                created.len(),
                hits.len()
            ),
        );
        (created, total, failed, hits)
    }

    /// Split a fragment and publish every page as its own
    /// single-page block homed in 未分类 (the showroom has
    /// no folder context — plan §5.3), resolving each
    /// block's current version into the (version id, slot)
    /// page ref the showroom channels speak: the shared
    /// engine of the two phase-2 showroom landings (the
    /// deck working-order insert and paste-creates-a-local
    /// -deck). Returns (page refs in page order, pages in
    /// the fragment, pages that failed): a page fails when
    /// its block cannot be published OR its version cannot
    /// be resolved — counted, never silently skipped
    /// (paste_pages_as_blocks' accounting discipline).
    pub(super) fn paste_pages_as_refs(
        &mut self,
        bytes: &[u8],
    ) -> (Vec<(String, usize)>, usize, usize) {
        let pkg = match qimu_core::pptx::Package::load(bytes) {
            Ok(p) => p,
            Err(e) => {
                // Paste log + voice (pastefix2b): same
                // bare-msg conversion as paste_pages_as_blocks.
                paste_log("paste_pages_as_refs", &format!("load failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1);
            }
        };
        let singles = match qimu_core::pptx::split(&pkg) {
            Ok(v) => v,
            Err(e) => {
                paste_log("paste_pages_as_refs", &format!("split failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1);
            }
        };
        let total = singles.len();
        let mut refs = Vec::new();
        let mut failed = 0usize;
        for (idx, one) in singles.iter().enumerate() {
            let name = clip_page_name(one, idx);
            let Ok(b) = one.to_bytes() else {
                failed += 1;
                continue;
            };
            let Some(uid) =
                self.publish_bytes_as_unit_to(&b, &name, "剪贴板逐页成块", None)
            else {
                failed += 1;
                continue;
            };
            match self.resolve_published_version(&uid) {
                Some(vid) => refs.push((vid, 0)),
                None => failed += 1,
            }
        }
        (refs, total, failed)
    }

    /// The version a freshly published block currently
    /// resolves to: the unit detail's first rendition row,
    /// working draft first, then the latest published
    /// version (unit_wall_shown_version's discipline),
    /// then the row's last listed version.
    fn resolve_published_version(&mut self, unit_id: &str) -> Option<String> {
        let detail = self
            .call_work("GET", &format!("/v1/units/{unit_id}"), None)
            .ok()?;
        let row = detail.get("renditions")?.as_array()?.first()?;
        for key in ["working", "latest"] {
            let id = row.get(key).map(|v| s(v, "id")).unwrap_or_default();
            if !id.is_empty() {
                return Some(id);
            }
        }
        row.get("versions")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.last())
            .map(|v| s(v, "id"))
            .filter(|id| !id.is_empty())
    }

    /// The name of an existing index whose page sequence
    /// is EXACTLY the fragment's (same pages, same order —
    /// seq_fp over the fragment's page fingerprints, the
    /// import channel's whole-deck duplicate test), or
    /// None. The lookup reads the local store: in the
    /// standalone library that is the whole index set; a
    /// connected client's local store holds only its local
    /// indexes, so there the guard is best-effort by data
    /// availability — it can miss, it cannot falsely hit.
    pub(super) fn seq_fp_duplicate_name(&mut self, bytes: &[u8]) -> Option<String> {
        let fps = fragment_page_fps(bytes)?;
        let seq_fp = qimu_core::store::seq_fp_of_fps(&fps);
        if seq_fp.is_empty() {
            return None;
        }
        let local = self.local.clone()?;
        local.find_index_by_seq_fp(&seq_fp).map(|m| m.index_name)
    }

    /// The landing the current page offers a paste gesture,
    /// if any (paste plan §2.4) — resolved once here for
    /// both paste dispatches, so the internal channel
    /// (Ctrl+V) and the external one (从 PowerPoint / WPS
    /// 粘贴) land in exactly the same seats. None = the
    /// page has no landing: the gesture is a silent no-op
    /// and never touches any clipboard at all.
    fn paste_landing(&self) -> Option<PasteLanding> {
        // A view slot covering the current page owns the
        // surface (the plan's matrix: the hosted #211 / #212
        // never take a paste) — the wall behind it is not a
        // landing either.
        if self.seq_thumbs_here() || self.notes_here() {
            return None;
        }
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    // The block's own in-page deck views (its
                    // #211 / #212 faces) take no paste — only
                    // the detail's page wall does.
                    if st.deck_view != crate::content_detail::UnitDeckView::Detail {
                        return None;
                    }
                    Some(PasteLanding::Unit)
                }
                ContentFrame::Wall(_) => Some(PasteLanding::Wall),
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Detail(_) => Some(PasteLanding::IndexDetail),
                IndexFrame::Overview(_) => Some(PasteLanding::IndexOverview),
            },
            Page::Showroom => {
                // The 104 slot over a deck owns the surface
                // (its rail folds back into the deck frame
                // on close); pasting behind it would fight
                // that fold-back.
                if self.normal_here() {
                    return None;
                }
                match self.showroom.stack.top() {
                    // The deck's page wall (phase 2): the
                    // fragment joins the working order.
                    SrFrame::Deck(_) => Some(PasteLanding::DeckWall),
                    SrFrame::Wall => match self.showroom.zone.as_str() {
                        // The 我的 wall: the fragment
                        // becomes a new local deck.
                        "library" => Some(PasteLanding::LocalWall { from_all: false }),
                        // The 全部 wall follows 我的 (plan
                        // §3): same creation, the product
                        // homed in 我的 and the completion
                        // line names the destination.
                        "all" => Some(PasteLanding::LocalWall { from_all: true }),
                        // The other zones are read walls of
                        // other people's decks: no landing.
                        _ => None,
                    },
                }
            }
            _ => None,
        }
    }

    /// The file channel's landing table (clipboard
    /// arbitration 2026-12-02): whole-deck files from the
    /// clipboard land exactly as the internal entries'
    /// Empty arms have always landed them — this helper IS
    /// that code, lifted so the arbitrated Files route and
    /// the Empty arms share one body. No arm here consults
    /// or consumes a standing PendingCut: files are never
    /// the record's payload.
    fn paste_files_landing(
        &mut self,
        landing: PasteLanding,
        files: Vec<std::path::PathBuf>,
    ) {
        match landing {
            PasteLanding::Wall => {
                // The page wall's file paste runs the
                // per-page plan (user ruling 2026-12-02):
                // pasted decks land page by page, never
                // folded or adopted into earlier blocks.
                let folder = self.content.folder_filter.clone();
                self.paste_import_files(files, folder, true);
            }
            PasteLanding::IndexOverview => {
                self.paste_import_files(files, None, false);
            }
            PasteLanding::IndexDetail => {
                // Whole-PPT files into the OPEN index
                // (B line, user ruling 2026-12-02): the
                // files' pages become entries of this
                // index at the seam landing — the detail
                // is a file landing in its own right,
                // not the redirect below.
                self.clip_insert_pptx_files_into_index(files);
            }
            PasteLanding::Unit
            | PasteLanding::DeckWall
            | PasteLanding::LocalWall { .. } => {
                self.say("整份 PPT 请到页面或索引页粘贴");
            }
        }
    }

    /// The unified paste arbitration (user ruling
    /// 2026-12-02 14:42): whose copy is LATEST decides
    /// which channel serves the gesture. The evidence is
    /// read at the gesture moment and costs no host
    /// contact — the App-side generation clip_store paired
    /// with the standing fragment, the current generation,
    /// and the bridge's user32 format/owner probe:
    ///
    /// 1. A fragment stands, its store-time generation is
    ///    on record, and the counter has not moved since:
    ///    nothing has been copied anywhere after the
    ///    in-app copy — the latest copy IS the in-app one
    ///    (even if the clipboard still holds an older host
    ///    copy's formats: they predate the in-app copy,
    ///    which never writes the system clipboard). A
    ///    platform with no counter keeps the legacy
    ///    in-app-first shape.
    /// 2. The counter moved (or no store-time record
    ///    exists — a fragment persisted across a restart):
    ///    the format list decides. Host slide evidence →
    ///    External; deck files (CF_HDROP naming a .pptx)
    ///    → Files; only unrelated formats (text and the
    ///    like) → the in-app record, if any, is still the
    ///    latest PAGE copy and the gesture falls back to
    ///    Internal — copying a sentence in a browser can
    ///    no longer hijack or void an in-app paste.
    ///
    /// The generation is a tripwire for THIS decision
    /// only: it is never read by clip_take, never adopted
    /// on a miss, and an external copy can shadow the
    /// fragment for one gesture but can never void it —
    /// the structural difference from the retired
    /// sequence-validity regime (and from its 12:12
    /// caliber, which survives inside the external
    /// channel's own guard, where the user HAS named the
    /// host as the source).
    pub(super) fn paste_route(&self) -> PasteRoute {
        let bridge = qimu_bridge::platform_bridge();
        let now_seq = bridge.clipboard_sequence_number();
        if self.ppt_clip.is_some() {
            match (self.clip_arb_seq, now_seq) {
                (Some(recorded), Some(now)) if recorded == now => {
                    paste_log(
                        "paste_route",
                        "internal: generation unchanged since store",
                    );
                    return PasteRoute::Internal;
                }
                (_, None) => {
                    paste_log(
                        "paste_route",
                        "internal: platform exposes no counter",
                    );
                    return PasteRoute::Internal;
                }
                _ => {}
            }
        }
        let probe = bridge.clipboard_probe();
        if probe_has_host_slides(&probe) {
            paste_log(
                "paste_route",
                &format!(
                    "external: host slide evidence formats={:?} owner={:?}",
                    probe.format_names, probe.owner_exe
                ),
            );
            return PasteRoute::External;
        }
        if probe.has_files {
            let files = bridge.read_clipboard_files();
            if files.iter().any(|f| {
                f.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
            }) {
                paste_log(
                    "paste_route",
                    &format!("files: {} clipboard paths", files.len()),
                );
                return PasteRoute::Files(files);
            }
        }
        paste_log("paste_route", "internal: no host/file evidence");
        PasteRoute::Internal
    }

    /// The throttled external half of the paste buttons'
    /// light (deck_bar.rs; clipboard arbitration
    /// 2026-12-02): the bridge's user32 format/owner probe,
    /// cached for one second so the render path leans on
    /// the clipboard lock at most once per second, and
    /// consulted only while no in-app fragment stands (the
    /// bar checks that side itself). No COM probe feeds
    /// this — the retired bridge_host_running stays
    /// retired; the probe is the same evidence the
    /// arbitration routes on, so the light and the gesture
    /// can disagree only within the cache's second.
    pub(super) fn clip_probe_external(&mut self) -> bool {
        if let Some((at, hit)) = self.clip_probe_cache {
            if at.elapsed() < std::time::Duration::from_secs(1) {
                return hit;
            }
        }
        let probe = qimu_bridge::platform_bridge().clipboard_probe();
        let hit = probe_has_host_slides(&probe);
        self.clip_probe_cache = Some((std::time::Instant::now(), hit));
        hit
    }

    /// Ctrl+V landing dispatch (paste plan §2.4), behind
    /// the unified arbitration (user ruling 2026-12-02
    /// 14:42): paste_route reads whose copy is latest and
    /// routes the gesture — host slides delegate to the
    /// external dispatch, Explorer deck files run the file
    /// landing table — and the INTERNAL body below is the
    /// pre-arbitration dispatch verbatim: it serves the
    /// in-app fragment only (clip_take makes no bridge
    /// calls), then CF_HDROP files into the whole-deck
    /// import channel — the file channel opens only where
    /// the plan gives it a landing (#6 / #7, and the open
    /// index detail since the B line, user ruling
    /// 2026-12-02: there the files' pages become entries
    /// of the open index instead); on #101 and on the
    /// phase-2 showroom landings (the deck wall, the
    /// 我的 / 全部 walls) a file-only clipboard earns the
    /// plan's redirect line. Ctrl+V is always the per-page
    /// form (the whole-form stays on the deck-bar button,
    /// the plan's pending-item ruling).
    pub(super) fn paste_dispatch(&mut self) {
        let Some(landing) = self.paste_landing() else {
            return;
        };
        if !self.need_identity_local("粘贴") {
            return;
        }
        // Paste log P5: the dispatch entry — landing and
        // in-app clipboard presence, the two facts every
        // later line in this chain is read against.
        paste_log(
            "paste_dispatch",
            &format!(
                "landing={} ppt_clip={}",
                match landing {
                    PasteLanding::Wall => "Wall",
                    PasteLanding::Unit => "Unit",
                    PasteLanding::IndexDetail => "IndexDetail",
                    PasteLanding::IndexOverview => "IndexOverview",
                    PasteLanding::DeckWall => "DeckWall",
                    PasteLanding::LocalWall { .. } => "LocalWall",
                },
                self.ppt_clip.is_some()
            ),
        );
        // Unified arbitration (user ruling 2026-12-02
        // 14:42): whose copy is latest is decided BEFORE
        // any channel runs. The External and Files routes
        // both bypass the PendingCut block below — the
        // record is an internal payload, and neither an
        // external copy nor an Explorer file copy may
        // consume it (the arbitration invariant); the
        // Internal route falls through to the standing
        // body untouched.
        match self.paste_route() {
            PasteRoute::External => {
                self.paste_dispatch_external();
                return;
            }
            PasteRoute::Files(files) => {
                self.paste_files_landing(landing, files);
                return;
            }
            PasteRoute::Internal => {}
        }
        // Deferred cut (stage 3): a standing PendingCut is
        // this gesture's real payload — the clipboard
        // fragment it pairs with would only COPY the pages.
        // The content landings perform the move through the
        // core's atomic channel and consume the record only
        // on success; the index landings degrade to the copy
        // flow below (record stands, source pages stay),
        // announced by the degrade helpers. The showroom
        // landings never consult the record: the stage-3
        // table gives them no move. With no record standing,
        // validate() is a silent None and this block is
        // inert — the ordinary flow below is untouched.
        match landing {
            PasteLanding::Wall => {
                if let Some(cut) = self.pending_cut_validate() {
                    self.move_cut_into_wall(cut, true);
                    return;
                }
            }
            PasteLanding::Unit => {
                if let Some(cut) = self.pending_cut_validate() {
                    // Ctrl+V carries the per-page form
                    // (the standing Ctrl+V rule; on the
                    // version face it births one version
                    // per page at a pinned seam).
                    self.move_cut_into_unit_detail(cut, true);
                    return;
                }
            }
            PasteLanding::IndexDetail => {
                if let Some(cut) = self.pending_cut_validate() {
                    self.copy_cut_into_index_detail(&cut, true);
                    return;
                }
            }
            PasteLanding::IndexOverview => {
                if let Some(cut) = self.pending_cut_validate() {
                    self.copy_cut_into_index_overview(&cut, true);
                    return;
                }
            }
            _ => {}
        }
        // The internal take never captures (dual-channel
        // separation): no resume is armed and the take can
        // never answer Pending.
        let nonce_before = self.toast_nonce;
        match self.clip_take() {
            ClipTake::Bytes(bytes) => match landing {
                PasteLanding::Wall => {
                    // The keyboard dispatch ignores the created
                    // ids (the button route's focus step lives in
                    // clip_paste); the landing itself selects the
                    // seat and scrolls via scroll_to_unit.
                    self.paste_into_content_wall(&bytes);
                }
                PasteLanding::Unit => self.paste_into_unit_detail_form(&bytes, true),
                PasteLanding::IndexDetail => self.clip_paste_into_index(true),
                PasteLanding::IndexOverview => self.paste_into_index_overview(&bytes, true),
                PasteLanding::DeckWall => self.paste_into_deck_wall(&bytes),
                PasteLanding::LocalWall { from_all } => {
                    self.paste_create_local_deck(&bytes, from_all)
                }
            },
            // The Failed arm speaks for itself now (paste
            // hardening 2026-12-02): the nonce guard keeps
            // it from repeating a line the take already said.
            ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
            // A capture is in flight: the poll replays this
            // dispatch when it lands.
            ClipTake::Pending => {}
            ClipTake::Empty(miss) => {
                let files =
                    qimu_bridge::platform_bridge().read_clipboard_files();
                if files.is_empty() {
                    self.say_clip_miss(&miss);
                    return;
                }
                // The shared file landing table (the
                // arbitrated Files route runs the same
                // body through paste_files_landing).
                self.paste_files_landing(landing, files);
            }
        }
    }

    /// 从 PowerPoint / WPS 粘贴 (the 文件 menu entry): the
    /// EXPLICIT external channel (dual-channel separation
    /// 2026-12-02) — and, since the unified arbitration
    /// (user ruling 2026-12-02 14:42), the channel an
    /// arbitrated Ctrl+V / paste-button gesture delegates
    /// to when the latest copy is the host's. In the menu
    /// entry the user named the host as the source
    /// outright; in the delegated entries the arbitration's
    /// format evidence named it. Either way this gesture —
    /// together with the toolbar's 粘贴新建, the
    /// pre-existing external entry — is the one that runs
    /// the bridge capture: it resolves
    /// the same landing Ctrl+V would, takes through
    /// clip_take_external (the capture, the seqfix guard
    /// and the honest failure arms all live there), and
    /// lands the captured pages exactly where an internal
    /// paste would. Two deliberate differences from
    /// paste_dispatch: a standing PendingCut is NOT
    /// consulted (the record is an internal payload — an
    /// explicit host paste must not consume it), and there
    /// is no CF_HDROP fall-through (files are not host
    /// pages; a capture miss is said as it stands).
    pub(super) fn paste_dispatch_external(&mut self) {
        let Some(landing) = self.paste_landing() else {
            return;
        };
        if !self.need_identity_local("粘贴") {
            return;
        }
        paste_log(
            "paste_dispatch",
            &format!(
                "external landing={} ppt_clip={}",
                match landing {
                    PasteLanding::Wall => "Wall",
                    PasteLanding::Unit => "Unit",
                    PasteLanding::IndexDetail => "IndexDetail",
                    PasteLanding::IndexOverview => "IndexOverview",
                    PasteLanding::DeckWall => "DeckWall",
                    PasteLanding::LocalWall { .. } => "LocalWall",
                },
                self.ppt_clip.is_some()
            ),
        );
        // Arm this gesture's resume, then take: if the take
        // starts a bridge capture, the poll replays this
        // entry when it lands and this pass ends at the
        // Pending arm.
        self.clip_cap_armed = Some(ClipResume::DispatchExternal);
        let nonce_before = self.toast_nonce;
        match self.clip_take_external() {
            ClipTake::Bytes(bytes) => match landing {
                PasteLanding::Wall => {
                    self.paste_into_content_wall(&bytes);
                }
                PasteLanding::Unit => self.paste_into_unit_detail_form(&bytes, true),
                PasteLanding::IndexDetail => self.clip_paste_into_index(true),
                PasteLanding::IndexOverview => self.paste_into_index_overview(&bytes, true),
                PasteLanding::DeckWall => self.paste_into_deck_wall(&bytes),
                PasteLanding::LocalWall { from_all } => {
                    self.paste_create_local_deck(&bytes, from_all)
                }
            },
            ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
            // A capture is in flight: the poll replays this
            // entry when it lands.
            ClipTake::Pending => {}
            ClipTake::Empty(miss) => self.say_clip_miss(&miss),
        }
    }

    pub(super) fn clip_clear(&mut self) {
        let _ = std::fs::remove_file(clip_fragment_path());
        let _ = std::fs::remove_file(clip_meta_path());
        self.ppt_clip = None;
        // The arbitration's store-time record dies with
        // the fragment it was paired with.
        self.clip_arb_seq = None;
        self.msg = "已清空 PPT 剪贴板".into();
    }

    /// 粘贴：逐页成块 (each clipboard page becomes its own block) or
    /// 整组成块 (all pages become one multi-page block).
    /// Behind the unified arbitration (user ruling
    /// 2026-12-02 14:42) the buttons share Ctrl+V's
    /// dispatch decision; the branches below are the
    /// INTERNAL route's body.
    pub(super) fn clip_paste(&mut self, split_into_blocks: bool) {
        // Paste log P5: the arbitration verdict is logged
        // by paste_route itself; every branch below takes
        // through clip_take / clip_source_bytes, which
        // never capture, so no resume is armed here.
        paste_log(
            "clip_paste",
            &format!(
                "entry split={split_into_blocks} ppt_clip={}",
                self.ppt_clip.is_some()
            ),
        );
        if !self.need_identity_local("粘贴") {
            return;
        }
        // Unified arbitration (user ruling 2026-12-02
        // 14:42): an External verdict delegates the whole
        // gesture to the external dispatch — host pages
        // land in its per-page form there; the buttons'
        // split/group distinction is a property of the
        // in-app fragment's landings below and does not
        // transfer. A Files verdict runs the shared file
        // landing table where this surface has a Ctrl+V
        // landing at all; without one, the standing body
        // below keeps its own answer. Neither route
        // consults or consumes a standing PendingCut. An
        // Internal verdict falls through untouched.
        match self.paste_route() {
            PasteRoute::External => {
                self.paste_dispatch_external();
                return;
            }
            PasteRoute::Files(files) => {
                if let Some(landing) = self.paste_landing() {
                    self.paste_files_landing(landing, files);
                    return;
                }
            }
            PasteRoute::Internal => {}
        }
        // In an open index detail the paste lands as ENTRIES of
        // the current index (user ruling 2026-11-27): the
        // fragment is published as content blocks through this
        // function's own machinery, then inserted through the
        // entry channel confirm_insert_pick lands through.
        if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Detail(_))
        {
            if let Some(cut) = self.pending_cut_validate() {
                self.copy_cut_into_index_detail(&cut, split_into_blocks);
                return;
            }
            self.clip_paste_into_index(split_into_blocks);
            return;
        }
        // On the index overview (#20) the buttons take the
        // same landing as Ctrl+V (user caliber 2026-12-02:
        // pasting copied pages or a copied file on the index
        // wall creates a NEW index): fragment bytes go to the
        // overview creation with the button's own split form,
        // and a file-only clipboard falls through to the
        // whole-deck import channel, exactly paste_dispatch's
        // split. Without this divert the buttons fell into
        // the generic path below and pasted content blocks
        // into the content wall's folder instead.
        if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_))
        {
            if let Some(cut) = self.pending_cut_validate() {
                self.copy_cut_into_index_overview(&cut, split_into_blocks);
                return;
            }
            let nonce_before = self.toast_nonce;
            match self.clip_take() {
                ClipTake::Bytes(bytes) => {
                    self.paste_into_index_overview(&bytes, split_into_blocks)
                }
                // Aligned with paste_dispatch's arm (paste
                // hardening 2026-12-02): batch11 copied the
                // silent `Failed => {}` here; it speaks now,
                // nonce-guarded like the others.
                ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
                ClipTake::Pending => {}
                ClipTake::Empty(miss) => {
                    let files =
                        qimu_bridge::platform_bridge().read_clipboard_files();
                    if files.is_empty() {
                        self.say_clip_miss(&miss);
                    } else {
                        self.paste_import_files(files, None, false);
                    }
                }
            }
            return;
        }
        // Deferred cut (stage 3): on the block detail the
        // buttons take the same move landing Ctrl+V takes
        // (move_cut_into_unit_detail resolves the version
        // seam itself, exactly like paste_into_unit_detail's
        // head hook does for the copy flow).
        if self.page == Page::Content {
            let unit_landing = match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    st.deck_view == crate::content_detail::UnitDeckView::Detail
                }
                _ => false,
            };
            if unit_landing {
                if let Some(cut) = self.pending_cut_validate() {
                    // The buttons' own form rides along
                    // (split = per-page, group = whole):
                    // at a pinned version seam it decides
                    // whether the move births one version
                    // per page or a single version.
                    self.move_cut_into_unit_detail(cut, split_into_blocks);
                    return;
                }
            }
        }
        // On the block detail (#31) with a pinned VERSION
        // seam, the buttons take the seam landing (user
        // ruling 2026-12-02): the captured pages birth a new
        // version at the seam — the same landing Ctrl+V
        // takes through paste_into_unit_detail's head hook,
        // which resolves and consumes the pin. A file-only
        // clipboard cannot birth a version (a whole deck is
        // not a page set): it is refused with the direction
        // the index seams give for the same case.
        if self.page == Page::Content {
            let seam_armed = match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    st.deck_view
                        == crate::content_detail::UnitDeckView::Detail
                        && st.vh_pinned_seam.is_some()
                }
                _ => false,
            };
            if seam_armed {
                match self.clip_take() {
                    ClipTake::Bytes(bytes) => {
                        self.paste_into_unit_detail_form(&bytes, split_into_blocks)
                    }
                    ClipTake::Failed => {}
                    ClipTake::Pending => {}
                    ClipTake::Empty(miss) => {
                        let files = qimu_bridge::platform_bridge()
                            .read_clipboard_files();
                        if files.is_empty() {
                            self.say_clip_miss(&miss);
                        } else {
                            self.say("整份 PPT 请到页面或索引页粘贴");
                        }
                    }
                }
                return;
            }
        }
        // On the content wall (#30) the buttons take the
        // keyboard route's landing (user ruling 2026-12-02):
        // wall_paste_seat decides the home folder and the
        // seat-before card for both shapes — the per-page
        // form through paste_into_content_wall itself, the
        // whole form through its group twin — instead of the
        // generic path below, which homes every block in the
        // wall's folder FILTER and appends it at the wall's
        // very end (in the 全部 view: the 未分类 tail group,
        // invisible from where the user stands). After the
        // landing the fresh blocks take the selection and
        // scroll into view (focus_pasted_units), the button
        // route's own visibility step.
        if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            if let Some(cut) = self.pending_cut_validate() {
                self.move_cut_into_wall(cut, split_into_blocks);
                return;
            }
            let Some(bytes) = self.clip_source_bytes() else {
                return;
            };
            let created = if split_into_blocks {
                self.paste_into_content_wall(&bytes)
            } else {
                let source = self
                    .ppt_clip
                    .as_ref()
                    .map(|m| s(m, "source"))
                    .unwrap_or_default();
                let name = if source.is_empty() {
                    "剪贴板内容块".to_string()
                } else {
                    source
                };
                self.paste_group_into_content_wall(&bytes, &name)
                    .map(|uid| vec![uid])
                    .unwrap_or_default()
            };
            if !created.is_empty() {
                self.focus_pasted_units(&created);
            }
            return;
        }
        let Some(bytes) = self.clip_source_bytes() else {
            return;
        };
        let source = self
            .ppt_clip
            .as_ref()
            .map(|m| s(m, "source"))
            .unwrap_or_default();
        // Undo (Ctrl+Z): the blocks this paste creates, in
        // either shape, recorded as one entry at the end.
        let mut created: Vec<String> = Vec::new();
        if split_into_blocks {
            let pkg = match qimu_core::pptx::Package::load(&bytes) {
                Ok(p) => p,
                Err(e) => {
                    // Paste log + voice (pastefix2b): bare
                    // msg write, same conversion as the
                    // engines above — a repeat of the same
                    // parse failure would never re-display.
                    paste_log("clip_paste", &format!("fragment load failed: {e}"));
                    self.say(format!("粘贴失败：{e}"));
                    return;
                }
            };
            let singles = match qimu_core::pptx::split(&pkg) {
                Ok(v) => v,
                Err(e) => {
                    paste_log("clip_paste", &format!("fragment split failed: {e}"));
                    self.say(format!("粘贴失败：{e}"));
                    return;
                }
            };
            // Report the same {made}/{total} accounting as
            // clip_ungroup_unit (audit M4): a page that fails to
            // serialize or publish is counted and named in the
            // summary, never silently skipped. The duplicate
            // guard (paste dedup, DESIGN §6) judges every page
            // against the pre-gesture library first: a hit page
            // is skipped, its notice persisted, and the summary
            // names the split.
            let total = singles.len();
            let pre_hits: Vec<Option<DupHit>> = singles
                .iter()
                .enumerate()
                .map(|(idx, one)| {
                    self.dup_hit_for_single(one, &clip_page_name(one, idx))
                })
                .collect();
            let hits: Vec<DupHit> =
                pre_hits.iter().flatten().cloned().collect();
            let mut made = 0usize;
            let mut failed = 0usize;
            for (idx, one) in singles.iter().enumerate() {
                if pre_hits[idx].is_some() {
                    continue;
                }
                let name = clip_page_name(one, idx);
                let Ok(b) = one.to_bytes() else {
                    failed += 1;
                    continue;
                };
                if let Some(nid) =
                    self.publish_bytes_as_unit(&b, &name, "剪贴板逐页成块")
                {
                    made += 1;
                    created.push(nid);
                } else {
                    failed += 1;
                }
            }
            if !hits.is_empty() {
                self.persist_dup_hits(&hits);
            }
            if let Some(line) =
                paste_page_dup_say(made, hits.len(), failed, total)
            {
                self.say(line);
            } else if failed == 0 {
                self.say(format!("已逐页成块：新建 {made} 个内容块"));
            } else {
                self.say(format!(
                    "逐页成块未全部完成：新建 {made}/{total} 个内容块，{failed} 页失败"
                ));
            }
        } else {
            let name = if source.is_empty() {
                "剪贴板内容块".to_string()
            } else {
                source.clone()
            };
            // The duplicate guard (paste dedup, DESIGN §6 +
            // ruling 2026-12-02 10:39): the group lands
            // filtered of its duplicate pages — the plan has
            // already persisted the hit pages' notices — and
            // an all-duplicate group creates nothing.
            match self.group_paste_plan(&bytes) {
                GroupPastePlan::AsIs => {
                    if let Some(nid) = self.publish_bytes_as_unit(
                        &bytes,
                        &name,
                        "剪贴板整组成块",
                    ) {
                        created.push(nid);
                        // Through say() (pastefix2b): this success
                        // line was the button route's last bare msg
                        // write — a second identical group paste
                        // would have shown nothing at all.
                        self.say("已整组成块：新建 1 个内容块");
                    }
                }
                GroupPastePlan::Filtered {
                    bytes: kept,
                    hits,
                    total,
                } => {
                    if let Some(nid) = self.publish_bytes_as_unit(
                        &kept,
                        &name,
                        "剪贴板整组成块",
                    ) {
                        created.push(nid);
                        self.say(paste_group_dup_say(total, hits.len()));
                    }
                }
                GroupPastePlan::AllDuplicate { hits, total } => {
                    self.say(paste_group_dup_say(total, hits.len()));
                }
            }
        }
        // Paste log (pastefix2b): the button route's exit —
        // what it made, and what the message seat holds as
        // it leaves (a publish failure's detail rides in
        // msg; this line keeps it attributable to this
        // gesture).
        paste_log(
            "clip_paste",
            &format!("exit created={} msg={:?}", created.len(), self.msg),
        );
        if !created.is_empty() {
            let label = if created.len() == 1 {
                "粘贴成块".to_string()
            } else {
                format!("粘贴成块（{} 个）", created.len())
            };
            self.push_undo(label, UndoAction::CreatedUnits { ids: created });
        }
        // Phase-1 (design §3.1 point 9): both paste shapes only
        // ever add units.
        self.changed(Change::Units);
    }

    // ---------------- 延迟剪切落点 (deferred cut, stage 3) ----------------

    /// The editable endpoint for one side of a page move
    /// (stage-1 contract): the version itself when it
    /// already is a draft / working version; for a sealed
    /// version (published / recalled / rejected), its
    /// rendition's working draft — fetched or seeded
    /// through the governed seed-working route, the landing
    /// reorder / insert take. Sealed rows are never
    /// rewritten in place (user ruling 2026-11-25) and the
    /// core's move primitive refuses them, so the
    /// resolution happens here, before the call. The
    /// returned id is the version the move — and every
    /// undo snapshot — must name.
    pub(super) fn move_editable_endpoint(&mut self, version_id: &str) -> Result<String, String> {
        let snap = self
            .local
            .as_ref()
            .and_then(|l| l.undo_snapshot_version(version_id))
            .ok_or_else(|| "版本不在本地库中，无法移动页面".to_string())?;
        if snap.status == "draft" || snap.status == "working" {
            return Ok(version_id.to_string());
        }
        let resp = self.call_work(
            "POST",
            &format!("/v1/renditions/{}/seed-working", snap.rendition_id),
            Some(json!({})),
        )?;
        resp.get("version")
            .map(|v| s(v, "id"))
            .filter(|x| !x.is_empty())
            .ok_or_else(|| "建立未定号草稿失败".to_string())
    }

    /// One call of the core's atomic page move (stage 1):
    /// POST /v1/versions/move-pages. Both endpoints must
    /// already be editable (see move_editable_endpoint);
    /// the core validates membership, language equality
    /// and the never-empty-source rule in one transaction
    /// and answers {moved, src_version, dst_version}.
    /// `dst_pos` addresses the target's current sequence
    /// (the post-removal sequence when src == dst); None
    /// appends at the end.
    pub(super) fn call_move_pages(
        &mut self,
        src_version_id: &str,
        dst_version_id: &str,
        page_ids: &[String],
        dst_pos: Option<usize>,
    ) -> Result<Value, String> {
        self.call_work(
            "POST",
            "/v1/versions/move-pages",
            Some(json!({
                "src_version_id": src_version_id,
                "dst_version_id": dst_version_id,
                "page_ids": page_ids,
                "dst_pos": dst_pos,
            })),
        )
    }

    /// The batched form of the move primitive for the wall
    /// landing's per-page shape (core
    /// `move_version_pages_split`): one page each out of
    /// the source into several freshly-ensured EMPTY
    /// receiving drafts, the source split and rewritten
    /// once for the whole gesture instead of once per
    /// page. `legs` pairs each destination version with
    /// the one page it receives.
    pub(super) fn call_move_pages_split(
        &mut self,
        src_version_id: &str,
        legs: &[(String, String)],
    ) -> Result<Value, String> {
        let legs_json: Vec<Value> = legs
            .iter()
            .map(|(dst, page)| json!({ "dst_version_id": dst, "page_id": page }))
            .collect();
        self.call_work(
            "POST",
            "/v1/versions/move-pages-split",
            Some(json!({
                "src_version_id": src_version_id,
                "legs": legs_json,
            })),
        )
    }

    /// Birth conversion for a block a page move just
    /// created (user ruling 2026-12-02, option A): once
    /// the pages have landed, the receiving working draft
    /// takes the block's first formal number IN PLACE —
    /// the publish-working machinery converts the very
    /// row the move landed in, so the undo payload's
    /// dst_version_id keeps naming it. The number mirrors
    /// the standing birth paths verbatim: a first version
    /// is 1.0.0 (the unit publish route's
    /// `None => SemVer::new(1, 0, 0)`, import's "version
    /// 1.0.0"); publish-working bases a versionless
    /// rendition on 0.0.0, so the Major bump is what
    /// lands on 1.0.0 (Minor would mint 0.1.0). A block
    /// born any other way — imported, paste-published —
    /// is a normal 1.0.0 with a cover the wall can read;
    /// a move-born block must not stay a draft-only
    /// second-class citizen (the wall's cover and
    /// follow-latest resolution both read `latest`, which
    /// never names a working draft). Err leaves the pages
    /// exactly where they landed — the caller keeps the
    /// block in its draft state and says so.
    pub(super) fn publish_born_receiving_version(
        &mut self,
        version_id: &str,
        note: &str,
    ) -> Result<(), String> {
        self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/publish-working"),
            Some(json!({ "note": note, "bump": "major" })),
        )
        .map(|_| ())
    }

    /// The undo snapshot of a move's source side, taken
    /// against the EFFECTIVE source version (after
    /// endpoint resolution): its full page-id sequence
    /// plus one RemovedPageSnap per moved page (its
    /// current slot + its own single-page fragment), the
    /// RemoveVersionPages idiom. Err when a page does not
    /// sit in the effective source — the move could not
    /// name it there, so the gesture refuses before
    /// anything is written. (A page entity standing twice
    /// in one version resolves to its first slot, the
    /// same first-occurrence read validate() makes.)
    pub(super) fn cut_move_snapshot(
        &mut self,
        eff_src_version_id: &str,
        page_ids: &[String],
    ) -> Result<(Vec<String>, Vec<RemovedPageSnap>), String> {
        let frag = self.version_fragment_bytes(eff_src_version_id)?;
        let total = qimu_core::pptx::Package::load(&frag)
            .map_err(|e| e.to_string())
            .and_then(|pkg| qimu_core::pptx::slides(&pkg).map_err(|e| e.to_string()))
            .map(|v| v.len())?;
        let before_ids = match fragment_page_ids(&frag) {
            Some(ids) if ids.len() == total => ids,
            _ => return Err("源版本页面标识缺失".into()),
        };
        let mut removed = Vec::with_capacity(page_ids.len());
        for page_id in page_ids {
            let Some(slot) = before_ids.iter().position(|id| id == page_id) else {
                return Err("剪切的页面已不在源版本中".into());
            };
            let one = self.clip_pick_pages(&frag, &[slot])?;
            match fragment_page_ids(&one) {
                Some(ids) if ids.len() == 1 && &ids[0] == page_id => {}
                _ => return Err("源版本页面标识缺失".into()),
            }
            removed.push(RemovedPageSnap {
                slot,
                page_id: page_id.clone(),
                frag_b64: b64e(&one),
            });
        }
        Ok((before_ids, removed))
    }

    /// Remove already-snapshotted pages from an editable
    /// (draft / working) version through the governed
    /// remove-pages channel and register the removal on
    /// the undo stack — clip_delete_working_pages' tail,
    /// shared with the cut-move completions (a cut whose
    /// pages have landed at their destination removes
    /// them from the source endpoint through this same
    /// channel, so a Ctrl+Z puts every page back at its
    /// recorded slot through the governed insert channel).
    /// The caller owns the message line and any detail
    /// reload; the snapshot pair must come from
    /// cut_move_snapshot over THIS version.
    pub(super) fn remove_pages_with_undo(
        &mut self,
        unit_id: &str,
        version_id: &str,
        before_ids: Vec<String>,
        removed: Vec<RemovedPageSnap>,
    ) -> Result<(), String> {
        let page_ids: Vec<String> = removed.iter().map(|r| r.page_id.clone()).collect();
        let count = removed.len();
        self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/remove-pages"),
            Some(json!({ "page_ids": page_ids })),
        )?;
        self.push_undo(
            format!("移除 {count} 页"),
            UndoAction::RemoveVersionPages {
                version_id: version_id.to_string(),
                unit_id: unit_id.to_string(),
                before_ids,
                removed,
            },
        );
        self.changed(Change::Units);
        Ok(())
    }

    /// create_blank_unit without the navigation: the wall
    /// move's receiving blocks are born quietly at the
    /// seat (the gesture stays on the wall). Same payload
    /// and folder normalization as create_blank_unit.
    fn create_blank_unit_quiet(&mut self, folder: &Option<String>, name: &str) -> Option<String> {
        let r = self.call_work(
            "POST",
            "/v1/units",
            Some(json!({
                "name": name,
                "group_id": self.content.import_group,
                "folder_id": folder.clone().filter(|f| !f.is_empty()),
            })),
        );
        match r {
            Ok(v) => {
                let id = if !s(&v, "id").is_empty() {
                    s(&v, "id")
                } else {
                    s(&v.get("unit").cloned().unwrap_or(json!({})), "id")
                };
                if id.is_empty() {
                    None
                } else {
                    Some(id)
                }
            }
            Err(e) => {
                self.say(format!("新建内容块失败：{e}"));
                None
            }
        }
    }

    /// #31 page-wall landing of a page dragged onto a
    /// sidebar folder row (user ruling 2026-12-02): the page
    /// MOVES out of its block into a new single-page block
    /// created in the target folder — one leg of the wall
    /// landing's shape below (blank block first, then the
    /// core's atomic move into its working version), so the
    /// page leaves the source inside the move's own
    /// transaction or not at all. Once landed, the
    /// receiving draft is converted in place into the
    /// block's first formal version (1.0.0, the standing
    /// birth number) — see
    /// publish_born_receiving_version. The source
    /// endpoint goes through move_editable_endpoint: when
    /// the wall shows a
    /// sealed (in-use published) version, the move is taken
    /// out of its seeded working draft — the published row
    /// is never rewritten in place. One undo entry
    /// (MovedVersionPages, the single leg marked
    /// dst_created_unit) takes the page back to its recorded
    /// slot and retires the created block. Only the dragged
    /// page moves: a standing multi-selection on the wall is
    /// not a drag set (the wall's drag has always carried
    /// one page), and the commit renumbers the source, so
    /// the selection retires / shifts with it — the reorder
    /// drop's discipline.
    pub(super) fn page_folder_drop_move(&mut self, drag: PageFolderDrag, folder_id: String) {
        let fail = |this: &mut Self, e: String| {
            this.say(craft_i18n::fmt(
                tr("移动失败：{e}（源页未动）"),
                &[("e", e.as_str())],
            ));
        };
        let eff_src = match self.move_editable_endpoint(&drag.version_id) {
            Ok(v) => v,
            Err(e) => {
                fail(self, e);
                return;
            }
        };
        let (src_before_ids, moved_snaps) =
            match self.cut_move_snapshot(&eff_src, std::slice::from_ref(&drag.page_id)) {
                Ok(pair) => pair,
                Err(e) => {
                    fail(self, e);
                    return;
                }
            };
        // The never-empty-source rule, checked before the
        // block is created (the core would refuse the move
        // otherwise): the source keeps at least one page.
        if src_before_ids.len() == 1 {
            self.say(tr("移动失败：不能把源版本的页面全部移走（至少保留一页）"));
            return;
        }
        let folder_name = self.folder_name(&folder_id);
        let src_name = self.unit_name(&drag.unit_id);
        let Some(new_unit) =
            self.create_blank_unit_quiet(&Some(folder_id.clone()), &src_name)
        else {
            fail(self, tr("新建内容块失败").to_string());
            return;
        };
        let dst_version = self
            .local
            .as_ref()
            .and_then(|l| l.ensure_snapshot_working_version(&new_unit))
            .map(|snap| snap.id);
        let Some(dst_version) = dst_version else {
            // No receiving version: the shell must not stay
            // behind as an orphan block.
            self.trash_add("unit", &new_unit);
            fail(self, tr("新内容块没有可用的工作版本").to_string());
            return;
        };
        let dst_before_ids = self
            .local
            .as_ref()
            .and_then(|l| l.redo_snapshot_version_page_ids(&dst_version))
            .unwrap_or_default();
        if let Err(e) = self.call_move_pages(
            &eff_src,
            &dst_version,
            std::slice::from_ref(&drag.page_id),
            Some(0),
        ) {
            self.trash_add("unit", &new_unit);
            fail(self, e);
            return;
        }
        // Birth conversion (user ruling 2026-12-02,
        // option A): the new block's receiving draft takes
        // its first formal number in place, so the block
        // is born a normal 1.0.0 like an imported or
        // paste-published one. A conversion failure loses
        // nothing — the page has landed; the block simply
        // stays a draft and the summary says so.
        let born_formal = self
            .publish_born_receiving_version(&dst_version, "拖拽移动新建")
            .is_ok();
        let dst_after_ids = {
            let mut ids = dst_before_ids.clone();
            ids.insert(0, drag.page_id.clone());
            ids
        };
        self.push_undo(
            craft_i18n::fmt(
                tr("把页面移入文件夹「{folder}」"),
                &[("folder", folder_name.as_str())],
            ),
            UndoAction::MovedVersionPages {
                src_version_id: eff_src,
                src_unit_id: drag.unit_id.clone(),
                src_before_ids,
                moved: moved_snaps,
                legs: vec![MovedPageLeg {
                    dst_version_id: dst_version,
                    dst_unit_id: new_unit,
                    dst_after_ids,
                    dst_before_ids,
                    dst_pos: 0,
                    page_ids: vec![drag.page_id.clone()],
                    dst_created_unit: true,
                }],
            },
        );
        // The commit renumbered the source version: the
        // wall's slot-addressed selections retire or shift
        // down past the removed slot (the reorder drop's
        // discipline).
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == drag.unit_id {
                st.page_anchor = None;
                st.page_sel.clear();
                if let Some(sel) = st.selected_page {
                    st.selected_page = match sel.cmp(&drag.slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(sel - 1),
                        std::cmp::Ordering::Less => Some(sel),
                    };
                }
                if let Some(UnitVisualSel::Page(s)) = st.visual_sel {
                    st.visual_sel = match s.cmp(&drag.slot) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => {
                            Some(UnitVisualSel::Page(s - 1))
                        }
                        std::cmp::Ordering::Less => Some(UnitVisualSel::Page(s)),
                    };
                }
            }
        }
        self.reload_unit_detail(&drag.unit_id);
        self.changed(Change::Units);
        if born_formal {
            self.say(craft_i18n::fmt(
                tr("已把这一页移入文件夹「{folder}」，在其中新建为一个内容块"),
                &[("folder", folder_name.as_str())],
            ));
        } else {
            self.say(craft_i18n::fmt(
                tr("已把这一页移入文件夹「{folder}」，在其中新建为一个内容块（暂为草稿，未能生成正式版本）"),
                &[("folder", folder_name.as_str())],
            ));
        }
    }

    /// #30 wall landing of a deferred cut (stage 3): the
    /// cut pages MOVE onto the wall as new blocks — one
    /// blank block per page in the per-page form, one
    /// block for the whole set in the group form — each
    /// block created empty and filled through the core's
    /// atomic move, so a page leaves the source inside
    /// the move's own transaction or not at all (never a
    /// copy-then-delete by hand, and the batch-15
    /// duplicate guard is never engaged: no fragment is
    /// published here). Every receiving block is then
    /// born formal in place (its draft takes 1.0.0, the
    /// standing birth number — publish_born_receiving_
    /// version). The per-page form lands through ONE
    /// batched core call (move_version_pages_split): the
    /// source is split and rewritten once for the whole
    /// gesture, however many pages it carries; the group
    /// form keeps the single-leg move it always had. The
    /// whole gesture records ONE undo entry
    /// (MovedVersionPages, one leg per created block) and
    /// consumes the record only when every leg has
    /// landed; a preparation failure stops the gesture
    /// before any page moves — legs already prepared
    /// still land, the record stands for the pages still
    /// in the source, and the summary says exactly that.
    pub(super) fn move_cut_into_wall(&mut self, cut: PendingCut, split_into_blocks: bool) {
        // Effective source + its snapshot first: an early
        // refusal must leave even the wall's seam pin
        // standing (the seat is only resolved once the
        // move is known to be attemptable).
        let eff_src = match self.move_editable_endpoint(&cut.version_id) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        let (src_before_ids, moved_snaps) = match self.cut_move_snapshot(&eff_src, &cut.page_ids) {
            Ok(pair) => pair,
            Err(e) => {
                self.say(format!("移动失败：{e}（源页未动）"));
                return;
            }
        };
        // The never-empty-source rule, checked before any
        // block is created (the core would refuse the last
        // leg mid-gesture otherwise).
        if src_before_ids.len() == cut.page_ids.len() {
            self.say("移动失败：不能把源版本的页面全部移走（至少保留一页）");
            return;
        }
        let (folder, before) = self.wall_paste_seat();
        let src_name = self.unit_name(&cut.unit_id);
        let leg_pages: Vec<Vec<String>> = if split_into_blocks {
            cut.page_ids.iter().map(|id| vec![id.clone()]).collect()
        } else {
            vec![cut.page_ids.clone()]
        };
        // Phase 1 — prepare every receiving block (blank
        // block + ensured receiving draft) BEFORE any page
        // moves. A preparation failure stops the
        // preparation; the blocks already prepared still
        // land in phase 2, the rest of the pages stay in
        // the source — the standing partial-landing
        // discipline, with the move itself now atomic.
        let mut prepared: Vec<(String, String, Vec<String>)> = Vec::new();
        let mut fail_note: Option<String> = None;
        for leg in &leg_pages {
            let Some(unit_id) = self.create_blank_unit_quiet(&folder, &src_name) else {
                fail_note = Some("新建内容块失败".into());
                break;
            };
            let dst_version = self
                .local
                .as_ref()
                .and_then(|l| l.ensure_snapshot_working_version(&unit_id))
                .map(|snap| snap.id);
            let Some(dst_version) = dst_version else {
                // No receiving version: the shell must not
                // stay behind as an orphan block. Quiet
                // trash (undo_trash_created's direct POST):
                // the user never saw this shell, so it gets
                // no delete toast, no trash undo entry and
                // no refresh of its own — trash_add would
                // give it all three.
                let _ = self.undo_trash_created("unit", std::slice::from_ref(&unit_id));
                fail_note = Some("新内容块没有可用的工作版本".into());
                break;
            };
            prepared.push((unit_id, dst_version, leg.clone()));
        }
        // Phase 2 — land the pages, then convert each
        // receiving draft into its block's first formal
        // version in place. A conversion failure never
        // loses a page: the block stays a draft and the
        // summary counts it (`unformal`).
        let mut legs: Vec<MovedPageLeg> = Vec::new();
        let mut created: Vec<String> = Vec::new();
        let mut landed_pages = 0usize;
        let mut unformal = 0usize;
        if split_into_blocks {
            if !prepared.is_empty() {
                let batch: Vec<(String, String)> = prepared
                    .iter()
                    .map(|(_, dst, pages)| (dst.clone(), pages[0].clone()))
                    .collect();
                match self.call_move_pages_split(&eff_src, &batch) {
                    Ok(_) => {
                        for (unit_id, dst_version, pages) in &prepared {
                            landed_pages += pages.len();
                            created.push(unit_id.clone());
                            if self
                                .publish_born_receiving_version(
                                    dst_version,
                                    "剪切移动新建",
                                )
                                .is_err()
                            {
                                unformal += 1;
                            }
                            legs.push(MovedPageLeg {
                                dst_version_id: dst_version.clone(),
                                dst_unit_id: unit_id.clone(),
                                dst_after_ids: pages.clone(),
                                dst_before_ids: Vec::new(),
                                dst_pos: 0,
                                page_ids: pages.clone(),
                                dst_created_unit: true,
                            });
                        }
                    }
                    Err(e) => {
                        // The batch is atomic: nothing
                        // landed, so no prepared shell may
                        // stay behind — all of them go to the
                        // recycle bin quietly, in one call
                        // (see phase 1's note).
                        let shells: Vec<String> = prepared
                            .iter()
                            .map(|(unit_id, _, _)| unit_id.clone())
                            .collect();
                        let _ = self.undo_trash_created("unit", &shells);
                        fail_note = Some(e);
                    }
                }
            }
        } else if let Some((unit_id, dst_version, pages)) = prepared.into_iter().next() {
            let dst_before_ids = self
                .local
                .as_ref()
                .and_then(|l| l.redo_snapshot_version_page_ids(&dst_version))
                .unwrap_or_default();
            match self.call_move_pages(&eff_src, &dst_version, &pages, Some(0)) {
                Ok(_) => {
                    landed_pages += pages.len();
                    created.push(unit_id.clone());
                    if self
                        .publish_born_receiving_version(&dst_version, "剪切移动新建")
                        .is_err()
                    {
                        unformal += 1;
                    }
                    legs.push(MovedPageLeg {
                        dst_version_id: dst_version.clone(),
                        dst_unit_id: unit_id.clone(),
                        dst_after_ids: {
                            let mut ids = dst_before_ids.clone();
                            for (i, pid) in pages.iter().enumerate() {
                                ids.insert(i, pid.clone());
                            }
                            ids
                        },
                        dst_before_ids,
                        dst_pos: 0,
                        page_ids: pages.clone(),
                        dst_created_unit: true,
                    });
                }
                Err(e) => {
                    let _ = self.undo_trash_created("unit", std::slice::from_ref(&unit_id));
                    fail_note = Some(e);
                }
            }
        }
        if legs.is_empty() {
            // Nothing landed (any created shell was
            // trashed above): the record stands and the
            // source is untouched.
            self.changed(Change::Units);
            let note = fail_note.unwrap_or_else(|| "未知错误".into());
            self.say(format!("移动失败：{note}（源页未动）"));
            return;
        }
        // The undo payload names only the pages that
        // actually landed (their snaps ride along).
        let landed_ids: Vec<String> = legs
            .iter()
            .flat_map(|l| l.page_ids.iter().cloned())
            .collect();
        let moved_kept: Vec<RemovedPageSnap> = moved_snaps
            .iter()
            .filter(|r| landed_ids.contains(&r.page_id))
            .cloned()
            .collect();
        self.push_undo(
            format!("移动 {landed_pages} 页到页面墙"),
            UndoAction::MovedVersionPages {
                src_version_id: eff_src,
                src_unit_id: cut.unit_id.clone(),
                src_before_ids,
                moved: moved_kept,
                legs,
            },
        );
        let seat_failed = self.seat_created_units(&created, &folder, &before);
        self.focus_pasted_units(&created);
        self.changed(Change::Units);
        let blocks = created.len();
        // Birth-conversion degrade, stated plainly: a
        // block counted here holds its pages as an
        // unnumbered draft because its conversion to a
        // first formal version failed.
        let formal_note = if unformal > 0 {
            format!("（其中 {unformal} 个内容块暂为草稿，未能生成正式版本）")
        } else {
            String::new()
        };
        if landed_pages == cut.page_ids.len() {
            self.clear_pending_cut();
            if seat_failed {
                self.say(format!(
                    "已移动 {landed_pages} 页：新建 {blocks} 个内容块（落座失败，已留在文件夹末尾）{formal_note}"
                ));
            } else {
                self.say(format!(
                    "已移动 {landed_pages} 页：新建 {blocks} 个内容块{formal_note}"
                ));
            }
        } else {
            let note = fail_note.unwrap_or_else(|| "未知错误".into());
            self.say(format!(
                "移动未全部完成（{note}）：已移动 {landed_pages}/{} 页，其余仍在源版本，待剪切保留{formal_note}",
                cut.page_ids.len()
            ));
        }
    }

    /// 解除组合：split one multi-page block back into one
    /// single-page block per page — the inverse of 组合为内容块.
    /// The split/publish machinery is clip_paste's （逐页成块）:
    /// pptx::split into single-page packages, each published as
    /// its own block, named like a per-page paste, but homed in
    /// the ORIGINAL block's folder. The original goes to the
    /// recycle bin (trash_add, the same path cut uses) only
    /// after every page landed as a new block — a partial
    /// failure keeps the original untouched.
    /// Returns true only when the split fully landed AND the
    /// original reached the recycle bin (audit N3): the deck-bar
    /// handler clears the selection on success only.
    pub(super) fn clip_ungroup_unit(&mut self, uid: &str) -> bool {
        if !self.need_identity_local("解除组合") {
            return false;
        }
        let name = self.unit_name(uid);
        let Some(vid) = self.unit_latest_version_id(uid) else {
            self.say(format!("解除组合失败：「{name}」没有可用的版本"));
            return false;
        };
        let frag = match self.version_fragment_bytes(&vid) {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("解除组合失败：{e}"));
                return false;
            }
        };
        let pkg = match qimu_core::pptx::Package::load(&frag) {
            Ok(p) => p,
            Err(e) => {
                self.say(format!("解除组合失败：{e}"));
                return false;
            }
        };
        let singles = match qimu_core::pptx::split(&pkg) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("解除组合失败：{e}"));
                return false;
            }
        };
        if singles.len() < 2 {
            self.say(format!("「{name}」只有一页，无需解除组合"));
            return false;
        }
        // The original block's home folder (empty = root).
        let folder: Option<String> = self
            .units
            .iter()
            .find_map(|item| {
                let unit = item.get("unit")?;
                if s(unit, "id") == uid {
                    Some(s(unit, "folder_id"))
                } else {
                    None
                }
            })
            .filter(|f| !f.is_empty());
        let total = singles.len();
        let mut made = 0usize;
        let mut created: Vec<String> = Vec::new();
        for (idx, one) in singles.iter().enumerate() {
            let pname = clip_page_name(one, idx);
            let Ok(b) = one.to_bytes() else { continue };
            if let Some(nid) =
                self.publish_bytes_as_unit_to(&b, &pname, "解除组合", folder.clone())
            {
                made += 1;
                created.push(nid);
            }
        }
        // The recycle-bin outcome is part of the report (audit
        // N2): a failed trash_add used to be overwritten by the
        // success wording, telling the user the original was in
        // the bin while it still sat on the wall.
        let mut fully_done = false;
        if made == total {
            // Undo recording is suspended across this trash_add:
            // the ungroup records ONE composite entry below (the
            // funnel would otherwise record the original's trash
            // row as a standalone delete).
            self.undo_suspend += 1;
            let trashed = self.trash_add("unit", uid);
            self.undo_suspend -= 1;
            if trashed {
                fully_done = true;
                self.say(format!(
                    "已解除组合「{name}」：拆为 {made} 个单页内容块，原内容块已移入回收站"
                ));
            } else {
                self.say(format!(
                    "已解除组合「{name}」：拆为 {made} 个单页内容块，但原内容块移入回收站失败，仍保留在页面墙上"
                ));
            }
        } else if made > 0 {
            self.say(format!(
                "解除组合未完成：已新建 {made}/{total} 个单页内容块，原内容块「{name}」保留未动"
            ));
        } else {
            self.say(format!(
                "解除组合失败：未能新建任何单页内容块，原内容块「{name}」保留未动"
            ));
        }
        // Undo (Ctrl+Z): a full ungroup records one composite
        // entry — trash the split blocks AND bring the original
        // back. A partial ungroup (some pages landed, original
        // untouched) records just the created blocks.
        if fully_done {
            if let Some(local) = self.local.clone() {
                match local.undo_trash_find("unit", uid) {
                    Some(row) => {
                        self.push_undo(
                            format!("解除组合「{name}」"),
                            UndoAction::Ungroup {
                                created,
                                original: row,
                            },
                        );
                    }
                    None => {
                        if !created.is_empty() {
                            self.push_undo(
                                format!("解除组合「{name}」"),
                                UndoAction::CreatedUnits { ids: created },
                            );
                        }
                    }
                }
            }
        } else if !created.is_empty() {
            self.push_undo(
                format!("解除组合「{name}」（部分）"),
                UndoAction::CreatedUnits { ids: created },
            );
        }
        // Phase-1 (design §3.1 point 10): the split blocks are
        // new units; the original's move to the bin already
        // emitted its own events through trash_add.
        self.changed(Change::Units);
        fully_done
    }

    // ---------------- copy / cut sources ----------------

    /// The selected pages of a fragment as one merged fragment:
    /// split to single-page fragments, then cross-source assemble.
    pub(super) fn clip_pick_pages(&self, frag: &[u8], pages: &[usize]) -> Result<Vec<u8>, String> {
        let pkg = qimu_core::pptx::Package::load(frag)?;
        let singles = qimu_core::pptx::split(&pkg)?;
        let mut picked = Vec::new();
        for &p in pages {
            match singles.get(p) {
                Some(one) => picked.push(one.clone()),
                None => return Err(format!("第 {} 页不存在", p + 1)),
            }
        }
        if picked.is_empty() {
            return Err("没有选中页面".into());
        }
        qimu_core::assemble::assemble(&picked)?.to_bytes()
    }

    /// All pages of the given blocks, in the given order, as one
    /// fragment. Each block contributes the version the refs
    /// path resolves — working draft first, then the latest
    /// published version, then the last listed version
    /// (resolve_published_version's order, deviation-4
    /// caliber, user ruling 2026-12-02): a block edited in
    /// #31 copies its draft pages, not the previous numbered
    /// version's. (The wall list's latest-only resolution
    /// this replaces silently dropped unpublished edits.)
    pub(super) fn clip_bytes_from_units(&mut self, unit_ids: &[String]) -> Result<Vec<u8>, String> {
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for uid in unit_ids {
            let vid = self
                .resolve_published_version(uid)
                .ok_or_else(|| format!("「{}」没有可用的版本", self.unit_name(uid)))?;
            let frag = self.version_fragment_bytes(&vid)?;
            let pkg = qimu_core::pptx::Package::load(&frag)?;
            singles.extend(qimu_core::pptx::split(&pkg)?);
        }
        if singles.is_empty() {
            return Err("没有可复制的页面".into());
        }
        qimu_core::assemble::assemble(&singles)?.to_bytes()
    }

    /// 复制到 PPT 剪贴板 / 剪切：whole blocks from the content wall.
    /// Cut sends each source block to the recycle bin (回收站) —
    /// only after the clipboard holds its pages.
    /// Returns whether the operation fully succeeded (audit
    /// N3): for a copy, the clipboard holds the new fragment; for
    /// a cut, additionally every original reached the recycle
    /// bin. The deck-bar handler clears the selection on success
    /// only.
    pub(super) fn clip_copy_units(&mut self, unit_ids: &[String], cut: bool) -> bool {
        let what = if cut {
            "剪切内容块"
        } else {
            "复制内容块"
        };
        if !self.need_identity_local(what) {
            return false;
        }
        if unit_ids.is_empty() {
            self.say("先选中内容块");
            return false;
        }
        let label = if unit_ids.len() == 1 {
            self.unit_name(&unit_ids[0])
        } else {
            format!("{} 个内容块", unit_ids.len())
        };
        match self.clip_bytes_from_units(unit_ids) {
            Ok(bytes) => {
                if !self.clip_store(&bytes, &label, false, "in_app") {
                    return false;
                }
                if !cut {
                    // Copy provenance (user ruling
                    // 2026-12-02 23:28): each block
                    // contributes its resolved version's
                    // pages, in the fragment's order (the
                    // same resolution clip_bytes_from_units
                    // assembled from). The record stands
                    // only when the rebuilt sequence equals
                    // the stored fragment's own — any
                    // mismatch registers nothing and the
                    // fragment pastes unsplit, as before.
                    let mut pages: Vec<(String, String, String)> = Vec::new();
                    let mut exact = true;
                    for uid in unit_ids {
                        let Some(vid) = self.resolve_published_version(uid) else {
                            exact = false;
                            break;
                        };
                        let ids = self
                            .version_fragment_bytes(&vid)
                            .ok()
                            .and_then(|b| fragment_page_ids(&b));
                        match ids {
                            Some(ids) => {
                                pages.extend(ids.into_iter().map(|id| {
                                    (id, uid.clone(), vid.clone())
                                }));
                            }
                            None => {
                                exact = false;
                                break;
                            }
                        }
                    }
                    if exact {
                        let want: Vec<String> =
                            pages.iter().map(|(id, _, _)| id.clone()).collect();
                        if fragment_page_ids(&bytes).as_deref() == Some(&want[..]) {
                            self.clip_copy_source = Some(ClipCopySource { pages });
                        }
                    }
                    return true;
                }
                // Per-unit trash outcomes are counted, not
                // overwritten by the success wording (audit N2).
                // Undo recording is suspended across the loop:
                // the cut records ONE batch entry below, not one
                // delete entry per source block.
                self.undo_suspend += 1;
                let mut trashed = 0usize;
                let mut trashed_ids: Vec<String> = Vec::new();
                for uid in unit_ids {
                    if self.trash_add("unit", uid) {
                        trashed += 1;
                        trashed_ids.push(uid.clone());
                    }
                }
                self.undo_suspend -= 1;
                if !trashed_ids.is_empty() {
                    let pairs: Vec<(&str, &str)> = trashed_ids
                        .iter()
                        .map(|id| ("unit", id.as_str()))
                        .collect();
                    self.record_trash_undo(format!("剪切 {label}"), &pairs);
                }
                let all = trashed == unit_ids.len();
                if all {
                    self.say(format!("已剪切 {label}（原内容块已移入回收站）"));
                } else {
                    self.say(format!(
                        "已剪切 {label}，但 {} 个原内容块移入回收站失败，仍保留在页面墙上",
                        unit_ids.len() - trashed
                    ));
                }
                // Phase-1 (design §3.1 point 11, as re-checked
                // against this baseline): the pure-copy path
                // returns above and never refreshed — this point
                // sits in the CUT branch, whose library writes
                // ride through trash_add (which emits Units +
                // Trash itself). Per the design's fallback rule
                // for points that do write the library, Units is
                // marked here as a backstop.
                self.changed(Change::Units);
                all
            }
            Err(e) => {
                self.say(format!("{}失败：{e}", if cut { "剪切" } else { "复制" }));
                false
            }
        }
    }

    /// Copy a showroom deck (演示厅成品) into the clipboard via its
    /// personal export — the deck-bar 复制到PPT剪贴板 wiring point.
    pub(super) fn clip_copy_deck(&mut self, item: &Value) {
        let resp = self.call(
            "POST",
            &format!("/v1/showroom/{}/export", s(item, "id")),
            Some(json!({ "kind": "personal", "include_notes": true })),
        );
        match resp {
            Ok(v) => match v.get("data_base64").and_then(|x| x.as_str()) {
                Some(data) => match b64d(data) {
                    Ok(bytes) => {
                        self.clip_store(&bytes, &s(item, "title"), false, "in_app");
                    }
                    Err(_) => self.msg = "复制失败：演示稿数据损坏".into(),
                },
                None => self.msg = "复制失败：服务器未返回演示稿".into(),
            },
            Err(e) => self.msg = format!("复制失败：{e}"),
        }
    }

    /// Copy selected pages of one version (unit-detail page picking).
    pub(super) fn clip_copy_pages(
        &mut self,
        unit_id: &str,
        version_id: &str,
        pages: &[usize],
        source: &str,
    ) {
        match self.version_fragment_bytes(version_id) {
            Ok(frag) => match self.clip_pick_pages(&frag, pages) {
                Ok(picked) => {
                    if self.clip_store(&picked, source, false, "in_app") {
                        // Copy provenance (user ruling
                        // 2026-12-02 23:28): assigned only
                        // after the store landed (the store
                        // retired any previous record), the
                        // pending cut's registration
                        // discipline verbatim. A fragment
                        // whose page ids cannot be read
                        // registers nothing — its pastes
                        // fall through unsplit, as before.
                        if let Some(ids) = fragment_page_ids(&picked) {
                            if ids.len() == pages.len() {
                                self.clip_copy_source = Some(ClipCopySource {
                                    pages: ids
                                        .into_iter()
                                        .map(|id| {
                                            (
                                                id,
                                                unit_id.to_string(),
                                                version_id.to_string(),
                                            )
                                        })
                                        .collect(),
                                });
                            }
                        }
                    }
                }
                Err(e) => self.msg = format!("复制失败：{e}"),
            },
            Err(e) => self.msg = format!("复制失败：{e}"),
        }
    }

    /// The standing copy provenance for the CURRENT
    /// fragment, if it still describes it: the record and
    /// the fragment are a consistent pair by construction
    /// (every clip_store retires the record; a registering
    /// copy assigns its own only after its store landed),
    /// and this check is the pair's seal — the fragment's
    /// page sequence must equal the record's, in order.
    /// Nothing is consumed: a copy pastes again and again,
    /// and the record serves every paste until the next
    /// store retires it.
    pub(super) fn clip_copy_source_validate(
        &self,
        bytes: &[u8],
    ) -> Option<ClipCopySource> {
        let record = self.clip_copy_source.as_ref()?;
        let ids = fragment_page_ids(bytes)?;
        if ids.len() != record.pages.len() {
            return None;
        }
        if ids
            .iter()
            .zip(record.pages.iter())
            .any(|(a, (b, _, _))| a != b)
        {
            return None;
        }
        Some(record.clone())
    }

    /// Register a deferred cut over the selected pages
    /// of any shown version (phase 2; the source widened
    /// to published versions by the internalclip fix
    /// 2026-12-02): the pages' fragment lands on the
    /// clipboard exactly as the old immediate cut stored
    /// it — every paste path keeps working off the
    /// fragment — but the source pages stay where they
    /// are; the PendingCut record is the move's authority,
    /// and phase 3 performs the move when a paste consumes
    /// it. A published source is never rewritten: every
    /// landing resolves the record's endpoint to the
    /// working draft first (move_editable_endpoint seeds
    /// it), so the pages leave through the draft and the
    /// sealed snapshot keeps its own copy until the draft
    /// is published over it.
    /// Registration replaces any standing record (its
    /// own clip_store retires the old one first).
    /// Returns whether the record stands.
    pub(super) fn clip_register_pending_cut(
        &mut self,
        unit_id: &str,
        version_id: &str,
        slots: &[usize],
    ) -> bool {
        let mut slots: Vec<usize> = slots.to_vec();
        slots.sort_unstable();
        slots.dedup();
        if slots.is_empty() {
            return false;
        }
        if !self.need_identity_local("剪切页面") {
            return false;
        }
        let frag = match self.version_fragment_bytes(version_id) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return false;
            }
        };
        let total = qimu_core::pptx::Package::load(&frag)
            .ok()
            .and_then(|p| qimu_core::pptx::slides(&p).ok())
            .map(|v| v.len())
            .unwrap_or(0);
        if slots.len() >= total {
            // The immediate cut's standing rule, kept: a
            // version never empties — phase 3's move
            // would face the same wall, so the refusal
            // stays at registration.
            self.msg = "不能剪切全部页面（至少保留一页）".into();
            return false;
        }
        let picked = match self.clip_pick_pages(&frag, &slots) {
            Ok(p) => p,
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return false;
            }
        };
        let page_ids = match fragment_page_ids(&picked) {
            Some(ids) if ids.len() == slots.len() => ids,
            _ => {
                self.msg = "剪切失败：页面标识缺失".into();
                return false;
            }
        };
        // The binding fingerprint is read BEFORE the
        // store, so a failed read leaves the standing
        // clipboard (and any standing cut) untouched.
        let bindings = match self.fetch_page_bindings(unit_id) {
            Ok(rows) => rows,
            Err(e) => {
                self.msg = format!("剪切失败：绑定读取失败：{e}");
                return false;
            }
        };
        let binding_snapshot = pending_cut_binding_ids(&bindings, version_id, &slots);
        let source = self.unit_name(unit_id);
        if !self.clip_store(&picked, &source, false, "in_app") {
            return false;
        }
        self.pending_cut_seq += 1;
        let token = self.pending_cut_seq;
        let n = page_ids.len();
        self.pending_cut = Some(PendingCut {
            source: CutSource::Unit31,
            unit_id: unit_id.to_string(),
            version_id: version_id.to_string(),
            page_ids,
            source_order: slots,
            token,
            binding_snapshot,
        });
        paste_log(
            "pending_cut",
            &format!("registered unit={unit_id} version={version_id} pages={n} token={token}"),
        );
        self.say(format!("已剪切 {n} 页（粘贴完成时才真正移动）"));
        true
    }

    /// Re-verify the standing pending cut against the
    /// live library (phase 2): every cut page must
    /// still sit in the source version, and the binding
    /// fingerprint must be unchanged. Any mismatch — or
    /// any read the check depends on failing — retires
    /// the record with an honest line and returns None;
    /// phase 3 calls this before it may move anything.
    /// A passing record is returned as a copy and NOT
    /// consumed: the caller clears it (clear_pending_cut)
    /// once its move has actually landed, so a failed
    /// move never loses the record.
    pub(super) fn pending_cut_validate(&mut self) -> Option<PendingCut> {
        let pc = self.pending_cut.clone()?;
        let mut stale: Option<String> = None;
        let current_ids = self
            .version_fragment_bytes(&pc.version_id)
            .ok()
            .and_then(|b| fragment_page_ids(&b));
        match &current_ids {
            None => stale = Some("源版本已无法读取".into()),
            Some(ids) => {
                if pc.page_ids.iter().any(|id| !ids.contains(id)) {
                    stale = Some("源页面已变化".into());
                }
            }
        }
        if stale.is_none() {
            let ids = current_ids.as_ref().unwrap();
            let cur_slots: Vec<usize> = pc
                .page_ids
                .iter()
                .map(|id| ids.iter().position(|x| x == id).unwrap_or(usize::MAX))
                .collect();
            match self.fetch_page_bindings(&pc.unit_id) {
                Ok(rows) => {
                    let now = pending_cut_binding_ids(&rows, &pc.version_id, &cur_slots);
                    if now != pc.binding_snapshot {
                        stale = Some("页面绑定已变化".into());
                    }
                }
                Err(_) => stale = Some("绑定读取失败".into()),
            }
        }
        if let Some(why) = stale {
            self.pending_cut = None;
            paste_log(
                "pending_cut",
                &format!("validate: stale ({why}); record retired"),
            );
            self.say(format!("待剪切已失效：{why}，请重新剪切"));
            return None;
        }
        paste_log("pending_cut", "validate: ok");
        Some(pc)
    }

    /// Whether the page entity (version, page_id) stands
    /// in the standing pending cut — the page faces'
    /// ghost-wash query. Entity-keyed on purpose (watchfix
    /// 2026-12-02): the registration slots in `source_order`
    /// are a snapshot, and validation allows in-version
    /// reordering to pass, so a slot-keyed query would wash
    /// the wrong page after a reorder.
    pub(super) fn pending_cut_covers(&self, version_id: &str, page_id: &str) -> bool {
        self.pending_cut.as_ref().is_some_and(|pc| {
            pc.version_id == version_id && pc.page_ids.iter().any(|id| id == page_id)
        })
    }

    /// Retire the standing pending cut, if any (phase 3
    /// calls this once its move has landed; a fresh copy
    /// retires it implicitly through clip_store, a fresh
    /// cut by re-registration).
    pub(super) fn clear_pending_cut(&mut self) {
        self.pending_cut = None;
    }

    /// Cut selected pages of a block: the pages land in the
    /// clipboard first; the remainder is published back to the same
    /// block as a new version — or, when nothing remains, the block
    /// goes to the recycle bin instead.
    pub(super) fn clip_cut_pages(
        &mut self,
        unit_id: &str,
        version_id: &str,
        pages: &[usize],
        form: &str,
        lang: &str,
    ) {
        if !self.need_identity_local("剪切页面") {
            return;
        }
        let frag = match self.version_fragment_bytes(version_id) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return;
            }
        };
        let total = qimu_core::pptx::Package::load(&frag)
            .ok()
            .and_then(|p| qimu_core::pptx::slides(&p).ok())
            .map(|v| v.len())
            .unwrap_or(0);
        let stored = match self.clip_pick_pages(&frag, pages) {
            Ok(picked) => self.clip_store(&picked, &self.unit_name(unit_id), false, "in_app"),
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return;
            }
        };
        if !stored {
            // Audit2 E-H1: the clipboard does not hold the cut
            // pages — the source block must stay exactly as it is.
            return;
        }
        if total == 0 || pages.len() >= total {
            if self.trash_add("unit", unit_id) {
                self.say("已剪切全部页面（原内容块已移入回收站）");
            } else {
                self.say("已剪切全部页面，但原内容块移入回收站失败，仍保留在页面墙上");
            }
            // Phase-1 (design §3.1 point 12).
            self.changed(Change::Units);
            return;
        }
        let rest: Vec<usize> = (0..total).filter(|p| !pages.contains(p)).collect();
        match self.clip_pick_pages(&frag, &rest) {
            Ok(rest_bytes) => match self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/publish"),
                Some(json!({
                    "data_base64": b64e(&rest_bytes),
                    "form": form,
                    "lang": lang,
                    "bump": "minor",
                    "note": "剪切页面",
                })),
            ) {
                Ok(_) => {
                    self.msg = format!("已剪切 {} 页（原内容块已发布新版本）", pages.len());
                    // Phase-1 (design §3.1 point 13).
                    self.changed(Change::Units);
                }
                Err(e) => self.msg = format!("页面已复制到剪贴板，但源块发布新版本失败：{e}"),
            },
            Err(e) => self.msg = format!("剪切失败：{e}"),
        }
    }

    /// Delete pages out of a DRAFT / WORKING version in place
    /// (the #31 bottom-bar delete with a page selection, user
    /// ruling 2026-12-01): the governed remove-pages call
    /// takes the pages out of the draft —
    /// no clipboard, no publish, no trash; the draft keeps its
    /// identity with the surviving pages. The recovery path is
    /// the session undo stack instead of the clipboard: before
    /// the removal lands, the version's full page-id list and
    /// each removed page's own fragment + slot are snapshotted
    /// into an UndoAction::RemoveVersionPages entry, and
    /// Ctrl+Z puts every page back at its recorded slot
    /// through the governed insert channel (the content is
    /// unchanged, so the insert re-registers each page to its
    /// own entity). A version never empties: deleting every
    /// page refuses up front, before anything is snapshotted
    /// (the remove channel's own rule).
    pub(super) fn clip_delete_working_pages(
        &mut self,
        unit_id: &str,
        version_id: &str,
        slots: &[usize],
    ) -> bool {
        if slots.is_empty() {
            return false;
        }
        if !self.need_identity_local("删除页面") {
            return false;
        }
        let (frag, total) = match self.version_fragment_bytes(version_id) {
            Ok(bytes) => match qimu_core::pptx::Package::load(&bytes) {
                Ok(pkg) => match qimu_core::pptx::slides(&pkg) {
                    Ok(s) => (bytes, s.len()),
                    Err(e) => {
                        self.msg = format!("删除失败：{e}");
                        return false;
                    }
                },
                Err(e) => {
                    self.msg = format!("删除失败：{e}");
                    return false;
                }
            },
            Err(e) => {
                self.msg = format!("删除失败：{e}");
                return false;
            }
        };
        if slots.len() >= total {
            self.msg = "不能删除全部页面（至少保留一页）".into();
            return false;
        }
        // The pre-delete page-id list is the undo entry's
        // guard image; it must name every slide in the
        // fragment or the snapshot could not be trusted.
        let before_ids = match fragment_page_ids(&frag) {
            Some(ids) if ids.len() == total => ids,
            _ => {
                self.msg = "删除失败：页面标识缺失".into();
                return false;
            }
        };
        // Each removed page's own fragment, in slot order:
        // the undo inserts them back one by one at their
        // recorded slots.
        let mut removed: Vec<RemovedPageSnap> = Vec::with_capacity(slots.len());
        for &slot in slots {
            let one = match self.clip_pick_pages(&frag, &[slot]) {
                Ok(p) => p,
                Err(e) => {
                    self.msg = format!("删除失败：{e}");
                    return false;
                }
            };
            let page_id = match fragment_page_ids(&one) {
                Some(ids) if ids.len() == 1 && ids[0] == before_ids[slot] => {
                    ids.into_iter().next().unwrap_or_default()
                }
                _ => {
                    self.msg = "删除失败：页面标识缺失".into();
                    return false;
                }
            };
            removed.push(RemovedPageSnap {
                slot,
                page_id,
                frag_b64: b64e(&one),
            });
        }
        let count = removed.len();
        let page_ids: Vec<String> = removed.iter().map(|r| r.page_id.clone()).collect();
        match self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/remove-pages"),
            Some(json!({ "page_ids": page_ids })),
        ) {
            Ok(_) => {
                self.push_undo(
                    format!("删除 {count} 页"),
                    UndoAction::RemoveVersionPages {
                        version_id: version_id.to_string(),
                        unit_id: unit_id.to_string(),
                        before_ids,
                        removed,
                    },
                );
                self.msg = format!("已删除 {count} 页");
                self.changed(Change::Units);
                true
            }
            Err(e) => {
                self.msg = format!("删除页面失败：{e}");
                false
            }
        }
    }

    pub(super) fn clip_combine_units(&mut self, unit_ids: &[String]) -> bool {
        if !self.need_identity_local("组合") {
            return false;
        }
        if unit_ids.len() < 2 {
            self.say("组合需要至少选中 2 个内容块");
            return false;
        }
        match self.clip_bytes_from_units(unit_ids) {
            Ok(bytes) => {
                let name = format!(
                    "{} 等 {} 个内容块组合",
                    self.unit_name(&unit_ids[0]),
                    unit_ids.len()
                );
                if let Some(new_id) =
                    self.publish_bytes_as_unit(&bytes, &name, "组合新建")
                {
                    self.say(format!("已组合为新内容块「{name}」"));
                    // Undo (Ctrl+Z): the created block files
                    // into the trash (see UndoAction::CreatedUnits).
                    self.push_undo(
                        format!("组合为内容块「{name}」"),
                        UndoAction::CreatedUnits { ids: vec![new_id] },
                    );
                    // Phase-1 (design §3.1 point 14).
                    self.changed(Change::Units);
                    true
                } else {
                    false
                }
            }
            Err(e) => {
                self.say(format!("组合失败：{e}"));
                false
            }
        }
    }

    /// 组合为新索引：one index whose entries are the selected
    /// blocks' lead renditions, in selection order. Each entry
    /// pins the lead rendition's latest published version —
    /// the version the wall card displays (deviation-2
    /// caliber, user ruling 2026-12-02: every entry-building
    /// path pins its source version). A lead rendition with
    /// no published version yet keeps the bare entry shape
    /// this path has always written; it resolves when the
    /// block first publishes.
    pub(super) fn clip_combine_index(&mut self, unit_ids: &[String]) -> bool {
        if !self.need_identity_local("组合为新索引") {
            return false;
        }
        if unit_ids.len() < 2 {
            self.say("组合为新索引需要至少选中 2 个内容块");
            return false;
        }
        let mut entries = Vec::new();
        for uid in unit_ids {
            match self.unit_lead_rendition(uid) {
                Some(rid) => match self.unit_latest_version(uid) {
                    Some(latest) => entries.push(json!({
                        "unit_id": uid,
                        "rendition_id": rid,
                        "policy": { "locked": { "version_id": s(&latest, "id") } },
                        "locked_semver": s(&latest, "semver"),
                        "excerpt_slots": Value::Null,
                    })),
                    None => entries.push(json!({ "unit_id": uid, "rendition_id": rid })),
                },
                None => {
                    self.say(format!("「{}」没有可用的版本形态", self.unit_name(uid)));
                    return false;
                }
            }
        }
        let group_id = self.groups.first().map(|g| s(g, "id")).unwrap_or_default();
        let name = format!(
            "{} 等 {} 个内容块索引",
            self.unit_name(&unit_ids[0]),
            unit_ids.len()
        );
        match self.call_work(
            "POST",
            "/v1/indexes",
            Some(json!({
                "name": name,
                "group_id": group_id,
                "scope": "company",
                "entries": entries,
            })),
        ) {
            Ok(v) => {
                self.say(format!("已组合为新索引「{name}」"));
                // Undo (Ctrl+Z): the created index files into
                // the trash (see UndoAction::CreatedUnits).
                let created_id = s(&v, "id");
                if !created_id.is_empty() {
                    self.push_undo(
                        format!("组合为索引「{name}」"),
                        UndoAction::CreatedIndex { id: created_id },
                    );
                }
                // Phase-1 (design §3.1 point 15): a new index
                // (meta for the new id) over a units-backed
                // entry set; consumed at once — the caller acts
                // on the refreshed lists.
                let new_id = s(&v, "id");
                self.mark(Change::Units);
                self.mark(Change::Indexes);
                if new_id.is_empty() {
                    self.mark(Change::IndexMeta);
                } else {
                    self.mark_index_meta(&new_id);
                }
                self.flush_dirty_now();
                true
            }
            Err(e) => {
                self.say(format!("组合为新索引失败：{e}"));
                false
            }
        }
    }

    // The content wall's own clipboard/combine strip
    // (content_clip_bar) was removed by the 2026-11-25 deck-bar
    // consolidation ruling: the selection count, copy / cut,
    // combine, clear-selection and the two pastes now live only
    // in the bottom bar's action group (shell.rs
    // deckbar_actions), which calls the same clip_* methods.
    // clip_clear keeps its implementation — its only entry went
    // away with the strip, an accepted consequence of that
    // ruling (a fresh copy/cut overwrites the clipboard anyway).
}
