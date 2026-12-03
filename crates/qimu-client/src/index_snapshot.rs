//! 历史版本快照墙 + 两节点对比（snapshot design，
//! ~/workspace/qimu-snapshot/DESIGN.md）：索引详情内的一张
//! 整面替换脸——打开任一旧提交，按该提交的条目快照只读
//! 呈现（原型 showOldPage 的等价物），并可导出当时整稿；
//! 对比面把两份快照按条目键对齐出现算差异。
//!
//! 数据只经一条通路来：`GET /v1/indexes/{id}/snapshot`
//! ——本地索引由 local_dispatch 在进程内以本地库现算
//! （离线可用），组织索引才落到服务器的同一 core 计算。
//! 本文件只负责呈现与现算差异，不持有第二份数据。

use super::*;

/// One open snapshot face: the commit it shows, the label
/// the banner wears (a tag name or a branch/time form), and
/// the fetched payload (`{commit, resolved_entries}` with
/// as-of resolution) or the load error.
pub(super) struct SnapshotView {
    pub(super) commit_id: String,
    pub(super) label: String,
    pub(super) data: Result<Value, String>,
    /// The language presentation of this snapshot (user
    /// ruling 2026-12-04 01:01): the same payload fetched
    /// with a view language named — each entry's anchor
    /// version presented by its block counterpart in that
    /// language — tagged with the language it serves.
    /// Kept beside the raw payload, never instead of it:
    /// the wall renders it only while the detail stands
    /// switched to that language, and clearing the switch
    /// retires it (`ensure_snapshot_lang`).
    pub(super) lang_data: Option<(String, Result<Value, String>)>,
}

/// One open compare face: two commit ids and their snapshot
/// payloads, fetched when the face was opened.
pub(super) struct CompareView {
    pub(super) a: String,
    pub(super) b: String,
    pub(super) a_data: Result<Value, String>,
    pub(super) b_data: Result<Value, String>,
}

/// The display label of a commit inside one index's detail:
/// the tag name when a tag pins it (「V{x.y.z}」), else
/// 「{branch} · {time}」, else the short id. Used by the
/// snapshot banner, the compare header and the pick buttons
/// so every face names a commit the same way.
pub(super) fn commit_label(detail: &Value, commits: &Value, commit_id: &str) -> String {
    if let Some(tags) = detail.get("tags").and_then(|t| t.as_array()) {
        for tag in tags {
            if s(tag, "commit_id") == commit_id {
                return format!("V{}", s(tag, "name"));
            }
        }
    }
    if let Some(list) = commits.get("commits").and_then(|c| c.as_array()) {
        for commit in list {
            if s(commit, "id") == commit_id {
                return format!(
                    "{} · {}",
                    s(commit, "branch"),
                    fmt_time(i(commit, "created_ms"))
                );
            }
        }
    }
    commit_id.chars().take(8).collect()
}

/// The page positions an entry effectively shows inside one
/// resolved version: its excerpt selection when it carries
/// one (tokens are page entity ids, or legacy decimal slot
/// indices — the client twin of core `excerpt_positions`),
/// else every page. An excerpt that resolves to nothing
/// against this version (its tokens pin pages of another
/// version — snapshot design §1.5-D) falls back to the full
/// version rather than showing an empty entry.
fn snap_page_positions(entry: &Value, ver: &Value) -> Vec<usize> {
    let pages = ver
        .get("pages")
        .and_then(|p| p.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let all: Vec<usize> = (0..pages.len()).collect();
    let Some(tokens) = entry.get("excerpt_slots").and_then(|x| x.as_array()) else {
        return all;
    };
    if tokens.is_empty() {
        return all;
    }
    let mut chosen: Vec<usize> = Vec::new();
    for tok in tokens {
        let Some(tok) = tok.as_str() else { continue };
        if tok.starts_with("pg_") {
            for (pos, page) in pages.iter().enumerate() {
                if s(page, "id") == tok && !chosen.contains(&pos) {
                    chosen.push(pos);
                }
            }
        } else if let Ok(n) = tok.parse::<usize>() {
            if n < pages.len() && !chosen.contains(&n) {
                chosen.push(n);
            }
        }
    }
    if chosen.is_empty() {
        all
    } else {
        chosen
    }
}

/// One entry of a snapshot payload, flattened for the
/// compare computation.
#[derive(Clone)]
struct SnapEntry {
    /// Merge-style key: "{unit}:{rendition}#{occurrence}".
    key: String,
    unit_name: String,
    form: String,
    lang: String,
    /// The locked version id for a locked entry.
    locked_id: Option<String>,
    locked_semver: Option<String>,
    excerpt: Option<Vec<String>>,
    resolved_id: String,
    resolved_semver: String,
    substituted: bool,
    /// Page fingerprints over the entry's effective pages.
    page_fps: Vec<String>,
    page_count: usize,
}

fn snap_entries(data: &Value) -> Vec<SnapEntry> {
    let rows = data
        .get("resolved_entries")
        .and_then(|r| r.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    rows.iter()
        .map(|re| {
            let entry = re.get("entry").cloned().unwrap_or(json!({}));
            let ver = re.get("resolved").cloned().unwrap_or(Value::Null);
            let base = format!("{}:{}", s(&entry, "unit_id"), s(&entry, "rendition_id"));
            let n = counts.entry(base.clone()).or_default();
            let key = format!("{base}#{n}");
            *n += 1;
            let locked_id = entry
                .get("policy")
                .and_then(|p| p.get("locked"))
                .map(|l| s(l, "version_id"));
            let positions = if ver.is_object() {
                snap_page_positions(&entry, &ver)
            } else {
                Vec::new()
            };
            let pages = ver
                .get("pages")
                .and_then(|p| p.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let page_fps: Vec<String> = positions
                .iter()
                .filter_map(|pos| pages.get(*pos))
                .map(|p| s(p, "fp"))
                .collect();
            SnapEntry {
                key,
                unit_name: re
                    .get("unit_name")
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
                form: re
                    .get("form")
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
                lang: re
                    .get("lang")
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
                locked_id,
                locked_semver: entry
                    .get("locked_semver")
                    .and_then(|x| x.as_str())
                    .filter(|v| !v.is_empty())
                    .map(|v| v.to_string()),
                excerpt: entry
                    .get("excerpt_slots")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| t.as_str().map(|t| t.to_string()))
                            .collect()
                    }),
                resolved_id: s(&ver, "id"),
                resolved_semver: s(&ver, "semver"),
                substituted: re
                    .get("substituted")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false),
                page_fps,
                page_count: positions.len(),
            }
        })
        .collect()
}

enum DiffRow {
    Added(SnapEntry),
    Removed(SnapEntry),
    Changed {
        a: SnapEntry,
        b: SnapEntry,
        reasons: Vec<String>,
    },
}

/// Entry-level diff of two snapshots (design §2.2): keys
/// only on one side are additions / removals; a shared key
/// whose resolved content moved is a change with named
/// reasons （换版 / 策略 / 摘录 / 页集）. Pure position moves
/// are counted, not rowed.
fn diff_snapshots(a: &[SnapEntry], b: &[SnapEntry]) -> (Vec<DiffRow>, usize, usize) {
    use std::collections::HashMap;
    let amap: HashMap<&str, (usize, &SnapEntry)> = a
        .iter()
        .enumerate()
        .map(|(pos, e)| (e.key.as_str(), (pos, e)))
        .collect();
    let bmap: HashMap<&str, (usize, &SnapEntry)> = b
        .iter()
        .enumerate()
        .map(|(pos, e)| (e.key.as_str(), (pos, e)))
        .collect();
    let mut rows: Vec<DiffRow> = Vec::new();
    let mut unchanged = 0usize;
    let mut moved = 0usize;
    // Additions and changes, in B's order.
    for (bpos, be) in b.iter().enumerate() {
        match amap.get(be.key.as_str()) {
            None => rows.push(DiffRow::Added(be.clone())),
            Some((apos, ae)) => {
                if *apos != bpos {
                    moved += 1;
                }
                let mut reasons: Vec<String> = Vec::new();
                if ae.resolved_id != be.resolved_id {
                    let from = if ae.resolved_semver.is_empty() {
                        "无版本".to_string()
                    } else {
                        format!("v{}", ae.resolved_semver)
                    };
                    let to = if be.resolved_semver.is_empty() {
                        "无版本".to_string()
                    } else {
                        format!("v{}", be.resolved_semver)
                    };
                    reasons.push(format!("换版 {from} → {to}"));
                }
                match (&ae.locked_id, &be.locked_id) {
                    (None, Some(_)) => reasons.push(format!(
                        "策略：跟随最新 → 版本锁定 {}",
                        be.locked_semver
                            .as_deref()
                            .map(|v| format!("v{v}"))
                            .unwrap_or_default()
                    )),
                    (Some(_), None) => {
                        reasons.push("策略：版本锁定 → 跟随最新".to_string())
                    }
                    (Some(x), Some(y)) if x != y => {
                        reasons.push("策略：锁定版本变更".to_string())
                    }
                    _ => {}
                }
                if ae.excerpt != be.excerpt {
                    reasons.push("摘录变化".to_string());
                }
                if reasons.is_empty() && ae.page_fps != be.page_fps {
                    reasons.push("页集变化".to_string());
                }
                if reasons.is_empty() {
                    unchanged += 1;
                } else {
                    rows.push(DiffRow::Changed {
                        a: (*ae).clone(),
                        b: be.clone(),
                        reasons,
                    });
                }
            }
        }
    }
    // Removals, in A's order.
    for ae in a {
        if !bmap.contains_key(ae.key.as_str()) {
            rows.push(DiffRow::Removed(ae.clone()));
        }
    }
    (rows, unchanged, moved)
}

/// Summary of a fetched historical snapshot for #20.1.3 version cards:
/// `(first_resolved_version_id, entry_count, total_page_count)`.
pub(super) fn snapshot_summary(data: &Value) -> (String, usize, usize) {
    let entries = snap_entries(data);
    let cover = entries
        .iter()
        .find(|e| !e.resolved_id.is_empty())
        .map(|e| e.resolved_id.clone())
        .unwrap_or_default();
    let total_pages = entries.iter().map(|e| e.page_count).sum();
    (cover, entries.len(), total_pages)
}

impl App {
    /// Fetch one commit's snapshot payload through the
    /// working-data channel (local first, the data's own
    /// side only when the local library does not hold the
    /// index).
    pub(super) fn fetch_snapshot(&self, index_id: &str, commit_id: &str) -> Result<Value, String> {
        self.call_work(
            "GET",
            &format!(
                "/v1/indexes/{index_id}/snapshot?commit={}",
                query_component(commit_id)
            ),
            None,
        )
    }

    /// The snapshot's language presentation (user ruling
    /// 2026-12-04 01:01): the same snapshot door with the
    /// view language (and the first-priority language, the
    /// fallback pick) named — the answering side presents
    /// each entry's anchor by its block counterpart in
    /// that language. An answering side that predates the
    /// parameters ignores them and returns the raw rows,
    /// which the wall then renders as-is.
    pub(super) fn fetch_snapshot_lang(
        &self,
        index_id: &str,
        commit_id: &str,
        lang: &str,
        top: &str,
    ) -> Result<Value, String> {
        self.call_work(
            "GET",
            &format!(
                "/v1/indexes/{index_id}/snapshot?commit={}&lang={}&top={}",
                query_component(commit_id),
                query_component(lang),
                query_component(top)
            ),
            None,
        )
    }

    /// Keep the open snapshot's language presentation in
    /// step with the detail's switch state: fetch the
    /// presentation for the standing view language when
    /// it is not already held, retire it when the switch
    /// clears. Called when a snapshot opens, when a
    /// switch lands and when a switch clears. A failed
    /// fetch keeps the raw rows and says so once.
    pub(super) fn ensure_snapshot_lang(&mut self) {
        let (index_id, commit_id, target) = match self.index.stack.top() {
            IndexFrame::Detail(d) => match &d.snapshot {
                Some(sv) => (
                    d.index_id.clone(),
                    sv.commit_id.clone(),
                    d.view_lang.clone(),
                ),
                None => return,
            },
            _ => return,
        };
        let Some(target) = target else {
            if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                if let Some(sv) = &mut d.snapshot {
                    sv.lang_data = None;
                }
            }
            return;
        };
        let have = match self.index.stack.top() {
            IndexFrame::Detail(d) => d
                .snapshot
                .as_ref()
                .and_then(|sv| sv.lang_data.as_ref())
                .map(|(l, _)| l == &target)
                .unwrap_or(false),
            _ => false,
        };
        if have {
            return;
        }
        let top = self
            .lang_priority_codes()
            .into_iter()
            .next()
            .unwrap_or_default();
        let data = self.fetch_snapshot_lang(&index_id, &commit_id, &target, &top);
        if let Err(e) = &data {
            self.msg = format!("快照语言呈现读取失败，已按原文显示：{e}");
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            if d.index_id == index_id {
                if let Some(sv) = &mut d.snapshot {
                    if sv.commit_id == commit_id {
                        sv.lang_data = Some((target, data));
                    }
                }
            }
        }
    }

    /// The snapshot / compare faces: while either is open it
    /// replaces the detail's tabbed faces wholesale (the
    /// prototype's showOldPage hides every other section).
    pub(super) fn index_snapshot_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        if st.compare.is_some() {
            self.index_compare_ui(ui, st, action);
        } else if st.snapshot.is_some() {
            self.index_snapshot_wall(ui, st, action);
        }
    }

    fn index_snapshot_wall(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let Some(snap) = &st.snapshot else { return };
        let label = snap.label.clone();
        let commit_id = snap.commit_id.clone();
        // The language presentation (user ruling
        // 2026-12-04 01:01): while the detail stands
        // switched, the wall renders the snapshot's
        // language payload — each entry's anchor version
        // presented by its block counterpart in the view
        // language — never the raw rows under a
        // switched-looking face. The raw payload stands
        // whenever no switch stands, when the
        // presentation for it has not landed, and when
        // its fetch failed (the failure was announced at
        // fetch time).
        let eff_data = match (&st.view_lang, &snap.lang_data) {
            (Some(l), Some((tag, Ok(v)))) if tag == l => Ok(v.clone()),
            _ => snap.data.clone(),
        };
        // ── old-banner（原型 .old-banner）：琥珀条 + 计数 +
        // 导出当时整稿 / 与当前版对比 / 返回当前版 ──
        let (total_entries, total_pages) = match &eff_data {
            Ok(data) => {
                let entries = snap_entries(data);
                (
                    entries.len(),
                    entries.iter().map(|e| e.page_count).sum::<usize>(),
                )
            }
            Err(_) => (0, 0),
        };
        // The banner is non-scroll content riding the
        // page's right line (its buttons are laid out
        // right-to-left): hand the detail mount's 10pt
        // scroll reserve back — the content wall pick
        // bar's compensation form (user ruling
        // 2026-11-30) — so its right edge stays on the
        // 22px line under the narrowed mount.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                egui::Frame::NONE
                    .fill(palette_color(CHIP_ORANGE_BG))
                    .stroke(egui::Stroke::new(1.0, palette_color(CHIP_ORANGE_FG)))
                    .corner_radius(6)
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 14,
                        top: 11,
                        bottom: 11,
                    })
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(format!("历史版本 {label} · 只读"))
                                    .strong()
                                    .size(13.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "按 {label} 的条目快照呈现 · 共 {total_entries} 条目 / {total_pages} 页"
                                ))
                                .size(12.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(egui::RichText::new("返回当前版").size(12.5))
                                            .fill(palette_color(BTN_BG))
                                            .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                            .corner_radius(6)
                                            .min_size(egui::vec2(0.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    *action = Some(IndexDetailAction::CloseSnapshot);
                                }
                                let head_id = s(&st.detail["head"], "id");
                                if !head_id.is_empty() && head_id != commit_id {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("与当前版对比").size(12.5),
                                            )
                                            .fill(palette_color(BTN_BG))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                palette_color(FIELD_BORDER),
                                            ))
                                            .corner_radius(6)
                                            .min_size(egui::vec2(0.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        *action = Some(IndexDetailAction::OpenCompare {
                                            a: commit_id.clone(),
                                            b: head_id,
                                        });
                                    }
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("导出当时整稿")
                                                .size(12.5)
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT)
                                        .corner_radius(6)
                                        .min_size(egui::vec2(0.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    *action = Some(IndexDetailAction::ExportSnapshot);
                                }
                            });
                        });
                    });
            });
        ui.add_space(14.0);
        let data = match &eff_data {
            Ok(data) => data.clone(),
            Err(e) => {
                ui.label(
                    egui::RichText::new(format!("快照读取失败：{e}"))
                        .color(palette_color(ROSE)),
                );
                return;
            }
        };
        let rows = data
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        // body_w is read against the reserve-compensated
        // width (the banner above hands the mount's 10pt
        // reserve back), so the card numbers are unchanged
        // and the painted card still lands on the 22px
        // right line — now this area's interior edge.
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt(("snapshot", st.index_id.as_str(), commit_id.as_str()))
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to the detail
            // faces 2026-12-02): parks the floating scroll
            // bar in the detail mount's gap (12 + 10 = the
            // page's 22px right line).
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
                let column_gap = 16.0;
                let cover_width = ((card_inner_width - column_gap) / 2.0).clamp(240.0, 480.0);
                let thumb_gap = ui.spacing().item_spacing.x;
                for (pos, re) in rows.iter().enumerate() {
                    self.snapshot_entry_card(
                        ui,
                        pos,
                        re,
                        card_inner_width,
                        cover_width,
                        column_gap,
                        thumb_gap,
                    );
                    ui.add_space(12.0);
                }
                if rows.is_empty() {
                    ui.label(
                        egui::RichText::new("这个提交没有条目。")
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
            });
    }

    /// One read-only snapshot entry card: the SAME card
    /// as the #20.1.1 entry wall's (user supplement
    /// 2026-12-04 01:23 — no separate presentation):
    /// `card_frame_square` with the wall's margins, the
    /// wall's min height, the left cover column in the
    /// wall's tile geometry, and the right column's
    /// title row in the wall's exact composition —
    /// number chip, the missing-translation chip
    /// directly behind it (e00fc842 form), the
    /// truncated title box, the lock / follow chip and
    /// the page-count chip in the wall's seats. What the
    /// snapshot card does NOT carry is the wall's
    /// editing affordances (the right-side action
    /// buttons, the version quick strip): a historical
    /// record is never edited in place (user ruling
    /// 2026-12-04 01:24), so those seats stay empty
    /// rather than rendering disabled. Snapshot-only
    /// disclosures (the as-of meta line, the
    /// substitution explanation) ride below the shared
    /// rows, unchanged.
    #[allow(clippy::too_many_arguments)]
    fn snapshot_entry_card(
        &mut self,
        ui: &mut egui::Ui,
        pos: usize,
        re: &Value,
        card_inner_width: f32,
        cover_width: f32,
        column_gap: f32,
        thumb_gap: f32,
    ) {
        let entry = re.get("entry").cloned().unwrap_or(json!({}));
        let ver = re.get("resolved").cloned().unwrap_or(Value::Null);
        let locked = entry
            .get("policy")
            .map(|p| p.get("locked").is_some())
            .unwrap_or(false);
        let substituted = re
            .get("substituted")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        // A language-presented row (user ruling
        // 2026-12-04 01:01): the version on screen is the
        // anchor's block counterpart in the view
        // language, so the card's version labels name the
        // PRESENTED version, not the anchor's number —
        // the anchor's own labels return with the
        // unswitched rows.
        let lang_presented = re
            .get("lang_presented")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        // A fallback-presented row: the block holds no
        // version in the view language, so the
        // first-priority language's content stands in —
        // and the card marks it with the standing
        // missing-translation chip, the entry wall's own
        // mark in the entry wall's own seat (directly
        // behind the number chip, user correction
        // 2026-12-04 01:09).
        let lang_missing = re
            .get("lang_missing")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let unit_name = re
            .get("unit_name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        card_frame_square()
            .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 9,
                bottom: 9,
            })
            .show(ui, |ui| {
                ui.set_min_width(card_inner_width);
                ui.set_min_height(220.0);
                ui.vertical(|ui| {
                    ui.set_width(card_inner_width);
                    ui.horizontal(|ui| {
                        // LEFT — the as-of version's page
                        // tiles (excerpt entries show their
                        // excerpted pages), the wall's tile
                        // geometry, read-only.
                        ui.vertical(|ui| {
                            ui.set_width(cover_width);
                            if ver.is_object() {
                                let vid = s(&ver, "id");
                                let positions = snap_page_positions(&entry, &ver);
                                let n = positions.len().clamp(1, 8);
                                let shown = &positions[..positions.len().min(8)];
                                let columns = if n == 1 {
                                    1
                                } else {
                                    ((cover_width + thumb_gap) / 190.0)
                                        .floor()
                                        .max(1.0) as usize
                                };
                                let tile_w = if columns == 1 {
                                    cover_width
                                } else {
                                    (cover_width - thumb_gap * (columns - 1) as f32)
                                        / columns as f32
                                };
                                for (row_start, chunk) in
                                    shown.chunks(columns.max(1)).enumerate()
                                {
                                    if row_start > 0 {
                                        ui.add_space(thumb_gap);
                                    }
                                    ui.horizontal(|ui| {
                                        for page in chunk {
                                            let _ = self.thumb_response(
                                                ui, &vid, *page, tile_w, false,
                                            );
                                        }
                                    });
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new("原模块已删除")
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                        });
                        ui.add_space(column_gap);
                        ui.vertical(|ui| {
                            ui.set_width(
                                (card_inner_width - cover_width - column_gap).max(0.0),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                chip(
                                    ui,
                                    &format!("{}", pos + 1),
                                    palette_color(ACCENT_DEEP),
                                    CHIP_BLUE_BG,
                                );
                                if lang_missing {
                                    chip(
                                        ui,
                                        tr("缺译"),
                                        egui::Color32::WHITE,
                                        CHIP_RED_BG,
                                    );
                                }
                                // The wall's title seat: a
                                // fixed-width left-aligned
                                // box, truncated — not a bare
                                // label (01:23 alignment).
                                let title_w =
                                    (ui.available_width() - 150.0).clamp(72.0, 220.0);
                                let title_text: &str = if unit_name.is_empty() {
                                    "（已删除的模块）"
                                } else {
                                    &unit_name
                                };
                                ui.allocate_ui_with_layout(
                                    egui::vec2(title_w, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(title_text)
                                                    .strong()
                                                    .size(13.5)
                                                    .color(palette_color(TEXT_MAIN)),
                                            )
                                            .truncate()
                                            .halign(egui::Align::LEFT),
                                        );
                                    },
                                );
                                if locked {
                                    let lock_semver = if lang_presented && ver.is_object() {
                                        s(&ver, "semver")
                                    } else {
                                        entry
                                            .get("locked_semver")
                                            .and_then(|x| x.as_str())
                                            .filter(|v| !v.is_empty())
                                            .map(|v| v.to_string())
                                            .unwrap_or_else(|| s(&ver, "semver"))
                                    };
                                    let lock_label = if lock_semver.is_empty() {
                                        "版本锁定".to_string()
                                    } else {
                                        format!("版本锁定 v{lock_semver}")
                                    };
                                    chip(
                                        ui,
                                        &lock_label,
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                } else {
                                    chip(
                                        ui,
                                        "跟随最新（当时）",
                                        palette_color(CHIP_GREEN_FG),
                                        CHIP_GREEN_BG,
                                    );
                                }
                                // The page-count chip rides
                                // the TITLE row, directly
                                // behind the lock / follow
                                // chip — the wall's seat
                                // (01:23 alignment).
                                let eff = if ver.is_object() {
                                    snap_page_positions(&entry, &ver).len()
                                } else {
                                    0
                                };
                                if eff > 0 {
                                    chip(
                                        ui,
                                        &format!("{eff} 页"),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                }
                            });
                            // The status chips get their
                            // own wrapped row below the
                            // title row — the wall's
                            // structure (its second row
                            // carries the substitution
                            // chip the same way).
                            ui.horizontal_wrapped(|ui| {
                                if substituted {
                                    chip(
                                        ui,
                                        tr("原版已删 · 已替代"),
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                                if ver.is_object() && s(&ver, "status") == "recalled" {
                                    chip(
                                        ui,
                                        "已撤回",
                                        palette_color(ROSE),
                                        ROSE_SOFT_BG,
                                    );
                                }
                            });
                            let form = re
                                .get("form")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default();
                            let lang = re
                                .get("lang")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default();
                            let mut meta: Vec<String> = Vec::new();
                            if !form.is_empty() {
                                meta.push(form.to_string());
                            }
                            if !lang.is_empty() {
                                meta.push(lang.to_string());
                            }
                            if !locked && ver.is_object() {
                                if lang_presented {
                                    meta.push(format!("呈现版本 v{}", s(&ver, "semver")));
                                } else {
                                    meta.push(format!("当时最新 v{}", s(&ver, "semver")));
                                }
                            }
                            if !meta.is_empty() {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(meta.join(" · "))
                                        .size(12.0)
                                        .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            if substituted {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "原引用版本 {} 已删除 · 以同一模块同一形态的存续版本 v{} 替代展示，不留空位。",
                                        entry
                                            .get("locked_semver")
                                            .and_then(|x| x.as_str())
                                            .filter(|v| !v.is_empty())
                                            .map(|v| format!("v{v}"))
                                            .unwrap_or_else(|| "（锁定版）".to_string()),
                                        s(&ver, "semver"),
                                    ))
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }
                            if !ver.is_object() {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "原模块已删除，或当时的版本已不存续，此条目以占位呈现。",
                                    )
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                                );
                            }
                        });
                    });
                });
            });
    }

    fn index_compare_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let Some(cmp) = &st.compare else { return };
        let a_id = cmp.a.clone();
        let b_id = cmp.b.clone();
        let commits = st.commits.clone().unwrap_or(Value::Null);
        let a_label = commit_label(&st.detail, &commits, &a_id);
        let b_label = commit_label(&st.detail, &commits, &b_id);
        // Non-scroll header riding the page's right line
        // (its buttons are laid out right-to-left): hand
        // the detail mount's 10pt scroll reserve back —
        // the content wall pick bar's compensation form
        // (user ruling 2026-11-30) — so its right edge
        // stays on the 22px line under the narrowed mount.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("版本对比")
                            .strong()
                            .size(14.5)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.label(
                        egui::RichText::new(format!("{a_label} ↔ {b_label}"))
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("关闭").size(12.5))
                                    .fill(palette_color(BTN_BG))
                                    .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            *action = Some(IndexDetailAction::CloseCompare);
                        }
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("交换").size(12.5))
                                    .fill(palette_color(BTN_BG))
                                    .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            *action = Some(IndexDetailAction::OpenCompare {
                                a: b_id.clone(),
                                b: a_id.clone(),
                            });
                        }
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("看 B 快照").size(12.5))
                                    .fill(palette_color(BTN_BG))
                                    .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            *action = Some(IndexDetailAction::OpenSnapshot {
                                commit_id: b_id.clone(),
                                label: b_label.clone(),
                            });
                        }
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("看 A 快照").size(12.5))
                                    .fill(palette_color(BTN_BG))
                                    .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            *action = Some(IndexDetailAction::OpenSnapshot {
                                commit_id: a_id.clone(),
                                label: a_label.clone(),
                            });
                        }
                    });
                });
            });
        ui.add_space(10.0);
        let (a_data, b_data) = match (&cmp.a_data, &cmp.b_data) {
            (Ok(a), Ok(b)) => (a.clone(), b.clone()),
            _ => {
                for (which, r) in [("A", &cmp.a_data), ("B", &cmp.b_data)] {
                    if let Err(e) = r {
                        ui.label(
                            egui::RichText::new(format!("{which} 侧快照读取失败：{e}"))
                                .color(palette_color(ROSE)),
                        );
                    }
                }
                return;
            }
        };
        let a_entries = snap_entries(&a_data);
        let b_entries = snap_entries(&b_data);
        let (rows, unchanged, moved) = diff_snapshots(&a_entries, &b_entries);
        let added = rows.iter().filter(|r| matches!(r, DiffRow::Added(_))).count();
        let removed = rows
            .iter()
            .filter(|r| matches!(r, DiffRow::Removed(_)))
            .count();
        let changed = rows
            .iter()
            .filter(|r| matches!(r, DiffRow::Changed { .. }))
            .count();
        // The count chips are non-scroll content too:
        // same compensation, so the row wraps at exactly
        // its pre-change width.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    chip(
                        ui,
                        &format!("新增 {added}"),
                        palette_color(CHIP_GREEN_FG),
                        CHIP_GREEN_BG,
                    );
                    chip(ui, &format!("删除 {removed}"), palette_color(ROSE), ROSE_SOFT_BG);
                    chip(
                        ui,
                        &format!("变更 {changed}"),
                        palette_color(CHIP_ORANGE_FG),
                        CHIP_ORANGE_BG,
                    );
                    chip(
                        ui,
                        &format!("未变 {unchanged}"),
                        palette_color(CHIP_GRAY_FG),
                        CHIP_GRAY_BG,
                    );
                    if moved > 0 {
                        chip(
                            ui,
                            &format!("位置调整 {moved}"),
                            palette_color(CHIP_GRAY_FG),
                            CHIP_GRAY_BG,
                        );
                    }
                });
            });
        ui.add_space(10.0);
        egui::ScrollArea::vertical()
            .id_salt(("compare", st.index_id.as_str(), a_id.as_str(), b_id.as_str()))
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to the detail
            // faces 2026-12-02): parks the floating scroll
            // bar in the detail mount's gap (12 + 10 = the
            // page's 22px right line); the rows lay out
            // against this area's interior, whose width the
            // reserve holds at its pre-change value.
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.label(
                        egui::RichText::new("两个版本的条目完全一致。")
                            .color(palette_color(TEXT_WEAK)),
                    );
                }
                for row in &rows {
                    let (title, detail, fg, bg) = match row {
                        DiffRow::Added(e) => (
                            format!("＋ {}", e.unit_name),
                            format!(
                                "{} · {} · {} 页 · 当时解析 v{}",
                                e.form, e.lang, e.page_count, e.resolved_semver
                            ),
                            palette_color(CHIP_GREEN_FG),
                            CHIP_GREEN_BG,
                        ),
                        DiffRow::Removed(e) => (
                            format!("－ {}", e.unit_name),
                            format!(
                                "{} · {} · {} 页 · 当时解析 v{}",
                                e.form, e.lang, e.page_count, e.resolved_semver
                            ),
                            palette_color(ROSE),
                            ROSE_SOFT_BG,
                        ),
                        DiffRow::Changed { b, reasons, .. } => (
                            format!("～ {}", b.unit_name),
                            reasons.join("；"),
                            palette_color(CHIP_ORANGE_FG),
                            CHIP_ORANGE_BG,
                        ),
                    };
                    card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            chip(ui, &title, fg, bg);
                            ui.label(
                                egui::RichText::new(detail)
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        });
                    });
                    ui.add_space(8.0);
                }
            });
    }

    /// Export the open snapshot's deck （导出当时整稿）: the
    /// existing export funnel addressed at the snapshot's
    /// commit with as-of resolution, saved to a user-chosen
    /// file. The export registry records it under that
    /// commit, like any other export.
    pub(super) fn export_snapshot_file(&mut self) {
        let (commit_id, label) = match self.index.stack.top() {
            IndexFrame::Detail(d) => match &d.snapshot {
                Some(sv) => (sv.commit_id.clone(), sv.label.clone()),
                None => return,
            },
            _ => return,
        };
        self.export_commit_snapshot_file(&commit_id, &label);
    }

    pub(super) fn export_commit_snapshot_file(&mut self, commit_id: &str, label: &str) {
        let (id, include_notes, index_name) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (
                d.index_id.clone(),
                d.include_notes,
                s(&d.detail["index"], "name"),
            ),
            _ => return,
        };
        let safe_label: String = label
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            .collect();
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{index_name}-{safe_label}.pptx"))
            .save_file()
        else {
            return;
        };
        let r = self.call_work(
            "POST",
            &format!("/v1/indexes/{id}/export"),
            Some(json!({
                "commit_id": commit_id,
                "as_of": true,
                "kind": "personal",
                "include_notes": include_notes,
            })),
        );
        match r {
            Ok(v) => {
                if let Some(data) = v.get("data_base64").and_then(|x| x.as_str()) {
                    if let Ok(bytes) = b64d(data) {
                        self.msg = match std::fs::write(&path, bytes) {
                            Ok(()) => format!(
                                "已按 {label} 快照导出整稿（{} 页）",
                                v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0)
                            ),
                            Err(e) => format!("导出失败：{e}"),
                        };
                        self.load_index_related(&id);
                    }
                }
            }
            Err(e) => self.msg = format!("导出失败：{e}"),
        }
    }
}
