//! 逐页讲稿与「我的备注」（中性安家，六阶段 R0）：原住
//! content_detail/notes.rs，被 content_light、present、showroom
//! 等多面借用，现整文件迁此；本体逐字不变（find_version 的
//! 可见性由 pub(super) 放宽为 pub(crate)，与本文件其余条目
//! 一致）。（formalize_bump 已随 #31 旧机身退役删除，线 R3：
//! 其唯一调用方 formalize.rs 一并退役。）

use super::*;

// 逐页讲稿（notes/scripts）与「我的备注」本地存储。

/// Seed the notes view's buffers from the bar version's
/// full scripts array (page_note per slot). Buffers already
/// seeded for this version at this page count are kept: a
/// failed commit leaves them in place, and re-entering the
/// The client-settings key of one page's personal note
/// (#406 dual-track, user ruling 2026-11-30): personal
/// notes live ONLY in the local client-settings KV — never
/// on the server — keyed by (version, slot).
pub(crate) fn my_note_key(version_id: &str, slot: usize) -> String {
    format!("my_note:{version_id}:{slot}")
}

pub(crate) fn load_my_note(version_id: &str, slot: usize) -> Option<String> {
    client_settings()
        .get(&my_note_key(version_id, slot))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Store a personal note; an empty text removes the key
/// (the save_client_settings patch semantics: null deletes),
/// which is the ruling's "saving empty deletes the note".
pub(crate) fn store_my_note(version_id: &str, slot: usize, text: &str) {
    let mut patch = serde_json::Map::new();
    patch.insert(
        my_note_key(version_id, slot),
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text.to_string())
        },
    );
    save_client_settings(Value::Object(patch));
}
