use super::*;

/// Sniff an image format from magic bytes (None = unrecognized).
/// Mirrors the server's helper of the same name (edit-pages).
fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else {
        None
    }
}

/// Convert the wire ops of one edit-pages request (the JSON shape
/// `PageEditState::page_ops` emits) into core `SlideOp`s grouped by
/// page — a line-for-line mirror of the conversion the server
/// performs in its edit-pages handler, so the in-process preview
/// applies exactly the operations the server would.
pub(super) fn slide_ops_from_json(
    ops: &[Value],
) -> Result<std::collections::BTreeMap<usize, Vec<qimu_core::pptx::SlideOp>>, String> {
    use qimu_core::pptx::SlideOp;
    if ops.len() > 20_000 {
        return Err("编辑操作过多".into());
    }
    let str_of = |op: &Value, key: &str| -> Option<String> {
        op.get(key).and_then(|v| v.as_str()).map(str::to_string)
    };
    let usize_of = |op: &Value, key: &str| -> Option<usize> {
        op.get(key).and_then(|v| v.as_u64()).map(|n| n as usize)
    };
    let i64_of = |op: &Value, key: &str| -> Option<i64> { op.get(key).and_then(|v| v.as_i64()) };
    // Picture payloads are decoded and sniffed up front, exactly
    // like the server: op index -> (bytes, ext).
    let mut pic_bytes: std::collections::HashMap<usize, (Vec<u8>, String)> =
        std::collections::HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = str_of(op, "kind").unwrap_or_default();
        let needs_picture = kind == "replace_pic"
            || (kind == "add_element" && str_of(op, "element_kind").as_deref() == Some("picture"));
        if !needs_picture {
            continue;
        }
        let b64 = str_of(op, "data_base64").ok_or("替换图片缺少图片数据")?;
        let bytes = crate::b64d(&b64)?;
        let sniffed = sniff_image_ext(&bytes).ok_or("只支持 PNG / JPEG / GIF / BMP 图片")?;
        let ext = match str_of(op, "ext").map(|e| e.to_ascii_lowercase()) {
            Some(e) if e == sniffed || (e == "jpeg" && sniffed == "jpg") => {
                sniffed.to_string()
            }
            Some(_) => return Err("图片扩展名与实际格式不一致".into()),
            None => sniffed.to_string(),
        };
        pic_bytes.insert(i, (bytes, ext));
    }
    let mut ops_by_page: std::collections::BTreeMap<usize, Vec<SlideOp>> =
        std::collections::BTreeMap::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = str_of(op, "kind").unwrap_or_default();
        let el = usize_of(op, "el").unwrap_or(0);
        let para = usize_of(op, "para");
        let sop = match kind.as_str() {
            "set_text" => SlideOp::SetText {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
                text: str_of(op, "text").unwrap_or_default(),
            },
            "set_style" => SlideOp::SetStyle {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
                sz: op.get("sz").and_then(|v| v.as_f64()).map(|f| f as f32),
                b: op.get("b").and_then(|v| v.as_bool()),
                color: str_of(op, "color"),
            },
            "add_para" => SlideOp::AddPara {
                el,
                after: para,
                text: str_of(op, "text").unwrap_or_default(),
            },
            "del_para" => SlideOp::DeletePara {
                el,
                para: para.unwrap_or(0),
            },
            "add_run" => SlideOp::AddRun {
                el,
                para: para.unwrap_or(0),
                text: str_of(op, "text").unwrap_or_default(),
            },
            "del_run" => SlideOp::DeleteRun {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
            },
            "move" => SlideOp::Move {
                el,
                x: i64_of(op, "x").unwrap_or(0),
                y: i64_of(op, "y").unwrap_or(0),
            },
            "resize" => SlideOp::Resize {
                el,
                cx: i64_of(op, "cx").unwrap_or(0),
                cy: i64_of(op, "cy").unwrap_or(0),
            },
            "reset_style" => SlideOp::ResetStyle {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
            },
            "line_color" => SlideOp::LineColor {
                el,
                color: str_of(op, "color").ok_or("缺少线条颜色")?,
            },
            "preset" => {
                let preset = str_of(op, "preset")
                    .filter(|p| qimu_core::pptx::editor_preset_allowed(p))
                    .ok_or("未知的形状预设")?;
                SlideOp::Preset { el, preset }
            }
            "add_element" => SlideOp::AddElement(qimu_core::pptx::NewSlideElement {
                kind: str_of(op, "element_kind").ok_or("缺少元素类型")?,
                preset: str_of(op, "preset"),
                text: str_of(op, "text").unwrap_or_default(),
                x: i64_of(op, "x").unwrap_or(0),
                y: i64_of(op, "y").unwrap_or(0),
                cx: i64_of(op, "cx").unwrap_or(0),
                cy: i64_of(op, "cy").unwrap_or(0),
                picture: pic_bytes.remove(&i),
            }),
            "replace_pic" => {
                let (bytes, ext) = pic_bytes
                    .get(&i)
                    .ok_or("替换图片数据丢失")?
                    .clone();
                SlideOp::ReplacePic { el, bytes, ext }
            }
            other => return Err(format!("未知编辑操作 {other}")),
        };
        let parents: Vec<usize> = op
            .get("parents")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64().map(|n| n as usize))
                    .collect()
            })
            .unwrap_or_default();
        if parents.len() > 32 {
            return Err("组合层级过深".into());
        }
        let sop = if parents.is_empty() {
            sop
        } else {
            SlideOp::InGroup {
                parents,
                op: Box::new(sop),
            }
        };
        ops_by_page
            .entry(usize_of(op, "page").unwrap_or(0))
            .or_default()
            .push(sop);
    }
    Ok(ops_by_page)
}


/// The server's 404 message, verbatim — the local face surfaces
/// the same string the REST path puts in the `error` field.
pub(super) const NOT_FOUND: &str = "不存在";

/// A string field of a request body (`None` when absent or not a
/// string).
pub(super) fn str_field(body: &Value, key: &str) -> Option<String> {
    body.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

/// A nullable string field: JSON null and absence both read as
/// `None`, a string as `Some`.
pub(super) fn opt_str_field<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key).and_then(|v| v.as_str())
}

/// A boolean field of a request body (`false` when absent or
/// not a boolean) — the import arms' `per_page` plan flag
/// reads through this, so a body that never names it keeps
/// the standing import behavior.
pub(super) fn bool_field(body: &Value, key: &str) -> bool {
    body.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// One entry of an index-creation body, read with the same
/// fidelity the commits arm's serde read gives: a `policy`
/// the caller pinned (`{"locked": {"version_id": …}}`) or
/// set to follow-latest is honored verbatim, together with
/// `locked_semver`, `excerpt_slots` and a carried `lang`
/// stamp. An entry that names
/// no policy (the combine path's bare shape for a block with
/// no published version yet) keeps the historical default —
/// follow-latest — and a policy value that does not parse
/// falls back the same way rather than failing the create:
/// this arm has always been lenient per entry; only its
/// blanket follow-latest override was wrong (import-pin
/// fix, user ruling 2026-12-02: an index the import channel
/// builds pins the version each page resolved to at import
/// time — the #20 overview paste builds exactly those
/// pinned entries, and this arm was silently rewriting
/// every one of them to follow-latest).
pub(super) fn index_entry_from_json(e: &Value) -> qimu_core::model::IndexEntry {
    let policy = e
        .get("policy")
        .and_then(|p| serde_json::from_value::<qimu_core::model::EntryPolicy>(p.clone()).ok())
        .unwrap_or(qimu_core::model::EntryPolicy::FollowLatest);
    qimu_core::model::IndexEntry {
        unit_id: qimu_core::model::Id(str_field(e, "unit_id").unwrap_or_default()),
        rendition_id: qimu_core::model::Id(str_field(e, "rendition_id").unwrap_or_default()),
        lang: str_field(e, "lang").unwrap_or_default(),
        policy,
        locked_semver: str_field(e, "locked_semver"),
        excerpt_slots: e.get("excerpt_slots").and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        }),
        // The provisional-wait mark rides the entry JSON:
        // an entry a draft-route merge re-anchored keeps its
        // mark through every client-side commit that rebuilds
        // the entry from its payload, so the formalize settle
        // still finds it (user ruling 2026-12-03).
        provisional: e.get("provisional").and_then(|p| {
            serde_json::from_value::<qimu_core::model::ProvisionalWait>(p.clone()).ok()
        }),
    }
}

/// The merge queue's `from` array, in order. Queue order is the
/// semantics of a serial merge (step N merges into step N−1's result),
/// so this must never be sorted, deduplicated or read as a set; absent
/// or malformed entries are skipped rather than shifting positions.
pub(super) fn merge_queue_field(body: &Value) -> Vec<String> {
    body.get("from")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Decode a base64 body field, with the server handler's error
/// wording.
/// The `blocks` array of an import request body, in core's
/// `ImportBlockSpec` shape (shared by the one-shot import arm
/// and the staged open arm's plan hint).
pub(super) fn import_block_specs(body: &Value) -> Option<Vec<qimu_core::import::ImportBlockSpec>> {
    body.get("blocks").and_then(|b| b.as_array()).map(|arr| {
        arr.iter()
            .map(|b| qimu_core::import::ImportBlockSpec {
                name: str_field(b, "name").unwrap_or_default(),
                pages: b
                    .get("pages")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_u64().map(|n| n as usize))
                            .collect()
                    })
                    .unwrap_or_default(),
                form: str_field(b, "form"),
                lang: str_field(b, "lang"),
            })
            .collect()
    })
}

pub(super) fn b64_field(body: &Value, key: &str) -> Result<Vec<u8>, String> {
    let s = str_field(body, key).unwrap_or_default();
    crate::b64d(&s).map_err(|e| format!("base64 解码失败: {e}"))
}
