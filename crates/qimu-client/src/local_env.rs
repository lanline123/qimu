//! 本地环境域：主目录、客户端设置读写、缓存目录与索引、平台默认值与本地加载器。

use super::*;



/// Local per-machine state lives under ~/.qimu: the saved server
/// connections (servers.json), small client settings (client-settings.json)
/// and — unless the user moves it — the offline cache.
pub(super) fn qimu_home() -> std::path::PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join(".qimu")
}

pub(super) fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

pub(super) fn client_settings() -> Value {
    // Audit2 X10 (light): a corrupt settings file used to degrade
    // to {} silently — every preference "forgotten" with no trace.
    // Behavior is unchanged ({} fallback), but the loss is logged.
    let path = qimu_home().join("client-settings.json");
    match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t).unwrap_or_else(|e| {
            startup_log(&format!(
                "client-settings.json unreadable ({e}); defaults in use"
            ));
            json!({})
        }),
        Err(_) => json!({}),
    }
}

/// Merge `patch` keys into client-settings.json and write it back.
pub(super) fn save_client_settings(patch: Value) {
    let mut cur = client_settings();
    if let (Some(obj), Some(p)) = (cur.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if v.is_null() {
                obj.remove(k);
            } else {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    let dir = qimu_home();
    let _ = std::fs::create_dir_all(&dir);
    let _ = craft_atomic::atomic_write(
        &dir.join("client-settings.json"),
        serde_json::to_string_pretty(&cur)
            .unwrap_or_default()
            .as_bytes(),
    );
}

/// Probe that `dir` can serve as a cache root: create it, then write
/// and remove a scratch file (named per process, so two clients
/// probing the same fresh directory do not trip over each other).
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn dir_writable_probe(dir: &std::path::Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".qimu-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"qimu") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Platform-preferred default cache root (user ruling 2026-11-24):
/// keep cache bulk off the system disk — Windows prefers the D:
/// drive, macOS a writable non-system volume. `None` keeps the
/// historic beside-the-executable default. Probed once per process
/// (see `platform_cache_resolved`): a volume (un)mounted mid-run does
/// not move a running client's cache, same as the exe-side default.
#[cfg(target_os = "windows")]
pub(super) fn platform_cache_default() -> Option<std::path::PathBuf> {
    let cand = std::path::PathBuf::from("D:\\Qimu\\cache");
    if std::path::Path::new("D:\\").is_dir() && dir_writable_probe(&cand) {
        Some(cand)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
pub(super) fn platform_cache_default() -> Option<std::path::PathBuf> {
    let vols = std::fs::read_dir("/Volumes").ok()?;
    let mut best: Option<(u64, std::path::PathBuf)> = None;
    for entry in vols.flatten() {
        let vol = entry.path();
        if !vol.is_dir() {
            continue;
        }
        // The boot volume appears in /Volumes as a link to `/` (or a
        // folder canonicalizing to it) — never a candidate.
        if std::fs::canonicalize(&vol)
            .map(|c| c == std::path::Path::new("/"))
            .unwrap_or(false)
        {
            continue;
        }
        let cand = vol.join("Qimu").join("cache");
        if !dir_writable_probe(&cand) {
            continue;
        }
        // Among writable candidates the roomiest volume wins.
        let free = df_available_kb(&vol).unwrap_or(0);
        if best.as_ref().map(|(f, _)| free > *f).unwrap_or(true) {
            best = Some((free, cand));
        }
    }
    best.map(|(_, p)| p)
}

/// Available KiB on the volume holding `path`, via `df -k` (its
/// fourth column). `None` when df is missing or its output does not
/// parse — callers treat that as zero, never as an error.
#[cfg(target_os = "macos")]
pub(super) fn df_available_kb(path: &std::path::Path) -> Option<u64> {
    let out = std::process::Command::new("df")
        .arg("-k")
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    line.split_whitespace().nth(3)?.parse().ok()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(super) fn platform_cache_default() -> Option<std::path::PathBuf> {
    None
}

/// The platform default, resolved at most once per process.
pub(super) fn platform_cache_resolved() -> Option<std::path::PathBuf> {
    static PLATFORM_DEFAULT: std::sync::OnceLock<Option<std::path::PathBuf>> =
        std::sync::OnceLock::new();
    PLATFORM_DEFAULT.get_or_init(platform_cache_default).clone()
}

/// Offline cache (§3.17): adopted snapshots live in the cache directory
/// with a small JSON index — usable with no server at all. The directory
/// is a local setting: a user-configured path always wins; the default
/// prefers a platform location off the system disk (Windows: `D:\Qimu`,
/// macOS: a writable non-system volume) and otherwise falls back to a
/// `cache` folder beside the client executable (the install dir); the
/// user can move it in 设置.
pub(super) fn default_cache_dir() -> std::path::PathBuf {
    platform_cache_resolved().unwrap_or_else(|| exe_dir().join("cache"))
}

pub(super) fn legacy_cache_dir() -> std::path::PathBuf {
    qimu_home().join("cache")
}

pub(super) fn cache_dir() -> std::path::PathBuf {
    client_settings()
        .get("cache_dir")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(default_cache_dir)
}


pub(super) fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// Relative (path, size) listing used to verify a directory copy.
pub(super) fn dir_manifest(root: &std::path::Path) -> Vec<(String, u64)> {
    fn walk(base: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, u64)>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else if let Ok(m) = e.metadata() {
                    let rel = p
                        .strip_prefix(base)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .into_owned();
                    out.push((rel, m.len()));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// One-time move of the pre-config era cache (~/.qimu/cache) to the new
/// default location (beside the executable). Only when the user has not
/// configured a path themselves. If the copy cannot be verified, the old
/// directory is kept and pinned as the configured path — nothing is lost.
pub(super) fn migrate_cache_dir_once() {
    if client_settings()
        .get("cache_dir")
        .and_then(|v| v.as_str())
        .is_some()
    {
        return;
    }
    let legacy = legacy_cache_dir();
    let target = default_cache_dir();
    if legacy == target || !legacy.is_dir() {
        return;
    }
    let has_content = std::fs::read_dir(&legacy)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    if !has_content || target.join("index.json").exists() {
        return;
    }
    let copied = copy_dir_recursive(&legacy, &target)
        .map(|_| dir_manifest(&legacy) == dir_manifest(&target))
        .unwrap_or(false);
    if copied {
        let _ = std::fs::remove_dir_all(&legacy);
    } else {
        save_client_settings(json!({ "cache_dir": legacy.to_string_lossy() }));
    }
}

pub(super) fn load_cache_index() -> Vec<Value> {
    // Audit2 X10 (light): same treatment as client_settings — a
    // corrupt cache index still falls back to empty, but not
    // silently (the encrypted files it orphaned are the symptom
    // the user would otherwise report as "cache vanished").
    let path = cache_dir().join("index.json");
    match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str::<Value>(&t)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_else(|| {
                startup_log("cache index.json unreadable; starting with an empty cache index");
                Vec::new()
            }),
        Err(_) => Vec::new(),
    }
}

/// Fingerprint of a showroom item's pinned formal version: its
/// pinned commit plus the ordered version ids its entries
/// resolve to. A cached bundle records the fingerprint of the
/// formal version it captured; when a fresh live list shows a
/// different one, the bundle no longer matches the formal
/// version (pin audit N3). FNV-1a 64 — a change detector, not a
/// security digest: it only has to notice a re-pin, never to
/// resist forgery.
pub(super) fn pin_fingerprint(commit_id: &str, version_ids: &[String]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(commit_id.as_bytes());
    mix(&[0xff]);
    for id in version_ids {
        mix(id.as_bytes());
        mix(&[0xfe]);
    }
    format!("{h:016x}")
}

/// The pin fingerprint of a showroom item payload, from the
/// fields the list payload carries (the item's pinned commit and
/// its pinned resolution rows). Empty when the payload carries
/// neither — nothing verifiable to compare against.
pub(super) fn item_pin_fingerprint(item: &Value) -> String {
    let commit = s(item, "commit_id");
    let ids: Vec<String> = item
        .get("resolved_entries")
        .and_then(|r| r.as_array())
        .map(|rows| rows.iter().map(|row| s(&row["resolved"], "id")).collect())
        .unwrap_or_default();
    if commit.is_empty() && ids.iter().all(|i| i.is_empty()) {
        return String::new();
    }
    pin_fingerprint(&commit, &ids)
}


/// Session undo depth (Ctrl+Z, user ruling 2026-11-25): how
/// many operations the client's undo stack keeps, newest on
/// top; older entries fall off the bottom as new ones land.
/// Device-local like the other preferences in
/// client-settings.json; absent or unparseable means the
/// default 30, and 0 turns undo off (the stack stays empty and
/// Ctrl+Z is inert — deliberately NOT "unlimited": an unbounded
/// stack of full-row snapshots is a memory liability, and a
/// user who wants more history raises the number instead).
pub(super) fn load_undo_limit() -> i64 {
    client_settings()["undo_limit"]
        .as_i64()
        .unwrap_or(30)
        .clamp(0, 1000)
}

/// Plaza folder assignments (user ruling 2026-11-25, option (a)):
/// a showroom item carries its OWN folder home in the plaza
/// sidebar's "showroom"-scope folder tree — the wall filters by
/// the item's assignment, never by its source index's folder
/// (the two id spaces are disjoint since sidebar isolation, so
/// the old filter could only ever produce an empty wall).
///
/// The assignment is a client-side mapping, persisted in
/// client-settings.json under `plaza_item_folders` as
/// { item_id: folder_id }: the server's showroom record has no
/// folder field (see the report's server-gap note), and the
/// plaza folders themselves are this client's organizational
/// view, so the mapping lives and dies with the client. Keying
/// by item id keeps the assignment across live-list replacement
/// and lets offline cache-backfilled items carry one too.
pub(super) fn load_plaza_item_folders() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["plaza_item_folders"].as_object() {
        for (item_id, folder_id) in obj {
            if let Some(fid) = folder_id.as_str() {
                if !item_id.is_empty() && !fid.is_empty() {
                    out.insert(item_id.clone(), fid.to_string());
                }
            }
        }
    }
    out
}

/// The local decks' library-folder assignments, persisted in
/// client-settings.json under `library_item_folders` as
/// { deck_id: folder_id } — the plaza map's shape, one scope
/// over (move-to-folder, user ruling 2026-12-02). A local deck
/// homes in no folder column: its showroom row's folder_id
/// names a "showroom"-scope folder (core validates it so, and
/// the publish dialog spends it), never one of the library
/// tree's folders — scope trees are isolated — so the library
/// filing is a client-side mapping, like the plaza local
/// assignment the plaza wall falls back to.
pub(super) fn load_library_item_folders() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["library_item_folders"].as_object() {
        for (item_id, folder_id) in obj {
            if let Some(fid) = folder_id.as_str() {
                if !item_id.is_empty() && !fid.is_empty() {
                    out.insert(item_id.clone(), fid.to_string());
                }
            }
        }
    }
    out
}

/// The server showroom items this client has deleted through
/// the local-copy path (org-copy line, user ruling 2026-12-02):
/// the delete landed on a materialized local copy, and this
/// shadow set — persisted in client-settings.json under
/// `org_shadowed_items` as an array of item ids — keeps the
/// server original from resurfacing on the wall when a later
/// refresh re-fetches it. The original itself is never touched
/// on the server; restoring the copy from the trash does not
/// lift the shadow (the restored copy is an independent local
/// deck from then on).
pub(super) fn load_org_shadowed() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Some(arr) = client_settings()["org_shadowed_items"].as_array() {
        for v in arr {
            if let Some(id) = v.as_str() {
                if !id.is_empty() {
                    out.insert(id.to_string());
                }
            }
        }
    }
    out
}

/// The sidebar folder trees' collapsed folders (folder
/// collapse, our own addition — the prototype tree renders
/// fully expanded at all times; user ruling 2026-12-02):
/// persisted in client-settings.json under
/// `folder_collapsed_items` as an array of folder ids,
/// loaded as a set. An id in the set hides that folder's
/// whole subtree in every scope tree; folder ids are
/// globally unique across scopes, so one flat set serves
/// all five trees without per-scope keys.
pub(super) fn load_folder_collapsed() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Some(arr) = client_settings()["folder_collapsed_items"].as_array() {
        for v in arr {
            if let Some(id) = v.as_str() {
                if !id.is_empty() {
                    out.insert(id.to_string());
                }
            }
        }
    }
    out
}

pub(super) fn save_folder_collapsed(set: &std::collections::HashSet<String>) {
    let arr: Vec<Value> = set
        .iter()
        .map(|id| Value::String(id.clone()))
        .collect();
    save_client_settings(json!({ "folder_collapsed_items": arr }));
}

/// The materialized local copies of server decks (org-copy
/// line, user ruling 2026-12-02), persisted in
/// client-settings.json under `org_copies` as
/// { server_item_id: { "copy_id": local_item_id, "versions":
/// { server_version_id: local_version_id } } }. The version
/// map is what lets a later modification of the server deck —
/// a speaker-script save above all — land on the copy's
/// versions instead of the server's.
pub(super) fn load_org_copies() -> std::collections::HashMap<String, Value> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["org_copies"].as_object() {
        for (item_id, rec) in obj {
            if !item_id.is_empty() {
                out.insert(item_id.clone(), rec.clone());
            }
        }
    }
    out
}

pub(super) fn load_cache_auto() -> bool {
    client_settings()["auto_cache"].as_bool().unwrap_or(false)
}

pub(super) fn load_my_contacts() -> Vec<String> {
    client_settings()["my_contacts"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The inbox shares' folder assignments, persisted in
/// client-settings.json under `inbox_item_folders` as
/// { item_id: folder_id } — the library decks' assignment
/// map's shape, one scope over (move-to-folder, user ruling
/// 2026-12-02). A share record homes in no folder model at
/// all — no column, no core backfill carries inbox-scope
/// folders — so the filing is a client-side mapping, like
/// the plaza local assignment and the library decks' map.
/// Keying by item_id matches the inbox wall's own identity
/// space (the id its selection lives in), so the assignment
/// survives inbox-list replacement.
pub(super) fn load_inbox_item_folders() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Some(obj) = client_settings()["inbox_item_folders"].as_object() {
        for (item_id, folder_id) in obj {
            if let Some(fid) = folder_id.as_str() {
                if !item_id.is_empty() && !fid.is_empty() {
                    out.insert(item_id.clone(), fid.to_string());
                }
            }
        }
    }
    out
}

/// The merged 全部 showroom wall's manual seat order,
/// persisted in client-settings.json under `all_wall_seats`
/// as an array of selection ids (the merged wall's own id
/// space: `sr_entry_sel_id`) — the load_my_contacts array
/// shape, carrying an order instead of a set (the #10
/// in-wall drag reorder, user ruling 2026-12-02). The order
/// is this client's view state only: it is never written
/// into any deck record, so a server deck's seat needs no
/// materialized copy and no server round-trip — the same
/// reason the inbox filing above can live in a client map.
pub(super) fn load_all_wall_seats() -> Vec<String> {
    client_settings()["all_wall_seats"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Persist the cache index. Returns false when the write failed
/// (audit2 E-M4: callers used to report "已缓存" unconditionally —
/// the entry then vanished on restart and its encrypted file
/// became an orphan).
pub(super) fn save_cache_index(entries: &[Value]) -> bool {
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    craft_atomic::atomic_write(
        &dir.join("index.json"),
        serde_json::to_string_pretty(&json!(entries))
            .unwrap_or_default()
            .as_bytes(),
    )
    .is_ok()
}
