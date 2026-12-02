use super::*;

// ----------------------------------------------------------------
// #105 语言模块二期 — 跨来源绑定簇 (105 language modules
// phase 2, plan A + the docked drawer of the drag design):
// the drawer's state and page derivation, the sidebar drawer
// face (search + content-block / page-wall sections, click
// multi-select and long-press drag), and the cross-source
// bound-card section of the light sidebar with its read-side
// target resolution (snapshot check, relocation by page id,
// grey "gone" state with a clear-row action).
//
// Same-unit binding lives in content_bind.rs and is untouched
// by this file: cross rows are a separate, additive surface.
// ----------------------------------------------------------------

/// One bindable page of another unit, as the drawer lists it:
/// everything a cross bind needs (the core verifies
/// `page_id` against (version_id, slot)) plus its display
/// data. `wall` marks the page-wall section (single-page
/// units), the rest group under their unit's name.
#[derive(Clone)]
pub(super) struct DrawerPageRef {
    pub unit_id: String,
    pub unit_name: String,
    pub version_id: String,
    pub slot: usize,
    pub page_id: String,
    pub lang: String,
    pub title: String,
    pub desc: String,
    pub wall: bool,
}

/// One in-progress press on a drawer card — the CardPress
/// shape (drag.rs) applied to drawer pages: the shared
/// long-press gate must arm before the press becomes a drag,
/// so plain clicks (selection toggles) and scroll starts
/// never turn into drags. `rect` is the pressed card's cover
/// rect; a release inside it with the gate unarmed settles as
/// a click.
#[derive(Clone)]
pub(super) struct DrawerPress {
    pub page: DrawerPageRef,
    pub gate: LongPressGate,
    pub grab: egui::Vec2,
    pub size: egui::Vec2,
    pub rect: egui::Rect,
}

/// The docked page picker's state (drag design §2.3: the
/// sidebar switches in place, never a modal). It is anchored
/// to ONE stage page — (unit, from_version, from_slot) is the
/// snapshot every bind from this drawer lands on, even if the
/// light's page moves meanwhile; paging to another page
/// retires the drawer (the light clears a mismatched state),
/// exactly as the language modules recompute per page.
/// Lives on the App (not on LightState) so it survives the
/// light value's by-value round trip through light_ui.
#[derive(Clone)]
pub(super) struct BindDrawerState {
    pub unit_id: String,
    pub from_version_id: String,
    pub from_slot: i64,
    pub query: String,
    /// The shared wall selection model (select.rs), keyed by
    /// page entity id — page ids are content-derived and
    /// globally unique, so they key the drawer directly.
    pub anchor: Option<String>,
    pub selected: Vec<String>,
    pub press: Option<DrawerPress>,
    /// The armed drag set: the pressed card's same-language
    /// selection group, or the pressed card alone (drag
    /// design §4 — a group drag carries only pages of the
    /// pressed card's language; the anchor is one page and
    /// 1-to-many is the binding's own semantics, no zip).
    pub drag: Option<Vec<DrawerPageRef>>,
}

impl BindDrawerState {
    pub(super) fn new(unit_id: String, from_version_id: String, from_slot: i64) -> Self {
        Self {
            unit_id,
            from_version_id,
            from_slot,
            query: String::new(),
            anchor: None,
            selected: Vec::new(),
            press: None,
            drag: None,
        }
    }

    /// Whether this drawer belongs to the light's current
    /// page (its anchor snapshot is the light's anchor).
    /// Deck lights never match: a deck page has no language
    /// face, and the drawer must not surface there even if a
    /// deck page's (unit, version, slot) happened to coincide
    /// with a stale drawer's anchor.
    pub(super) fn matches(&self, light: &LightState) -> bool {
        !matches!(light.ctx, LightCtx::Deck { .. })
            && self.unit_id == light.unit_id
            && self.from_version_id == s(&light.version, "id")
            && self.from_slot == light.slot as i64
    }
}

/// What one frame of the drawer face asks the light to do,
/// settled by light_ui after the frame (the same after-frame
/// pattern as the sidebar's bind / unbind locals).
#[derive(Default)]
pub(super) struct DrawerActions {
    pub close: bool,
    pub bind: Vec<DrawerPageRef>,
}

/// The rendition's shown version for drawer / resolution
/// purposes: the bind cluster's latest (numbered,
/// non-recalled — the version the bind panel offers), with
/// the list row's `latest` payload as the fallback for the
/// REST list shape, which leaves `versions` empty.
pub(super) fn drawer_shown_version(rrow: &Value) -> Option<Value> {
    latest_version(rrow).or_else(|| {
        let latest = rrow.get("latest")?;
        if latest.is_object() {
            Some(latest.clone())
        } else {
            None
        }
    })
}

/// Whether a library unit is a page-wall single-page block:
/// exactly one rendition whose shown version holds exactly
/// one page. Everything else is a content block.
pub(super) fn is_wall_unit(unit_row: &Value) -> bool {
    let renditions = unit_row
        .get("renditions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if renditions.len() != 1 {
        return false;
    }
    drawer_shown_version(&renditions[0])
        .map(|v| i(&v, "page_count") == 1)
        .unwrap_or(false)
}

/// The drawer's page stock, derived from the library list
/// the client already holds — no extra fetch: every unit
/// except the anchor's own, each rendition's shown version's
/// pages, split into content-block groups (by unit) and the
/// flat page-wall list. Pages without an entity id cannot be
/// cross-bound (the core verifies by id) and are skipped.
pub(super) fn collect_drawer_pages(
    units: &[Value],
    anchor_unit_id: &str,
) -> (Vec<(String, Vec<DrawerPageRef>)>, Vec<DrawerPageRef>) {
    let mut blocks: Vec<(String, Vec<DrawerPageRef>)> = Vec::new();
    let mut wall: Vec<DrawerPageRef> = Vec::new();
    for row in units {
        let unit = row.get("unit").cloned().unwrap_or(Value::Null);
        let unit_id = s(&unit, "id");
        if unit_id.is_empty() || unit_id == anchor_unit_id {
            continue;
        }
        let unit_name = s(&unit, "name");
        let unit_wall = is_wall_unit(row);
        let renditions = row
            .get("renditions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut pages: Vec<DrawerPageRef> = Vec::new();
        for rrow in &renditions {
            let lang = s(&rrow["rendition"], "lang");
            let Some(version) = drawer_shown_version(rrow) else {
                continue;
            };
            let version_id = s(&version, "id");
            let page_rows = version
                .get("pages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (slot, page) in page_rows.iter().enumerate() {
                let page_id = s(page, "id");
                if page_id.is_empty() {
                    continue;
                }
                pages.push(DrawerPageRef {
                    unit_id: unit_id.clone(),
                    unit_name: unit_name.clone(),
                    version_id: version_id.clone(),
                    slot,
                    page_id,
                    lang: lang.clone(),
                    title: page_title(&version, slot),
                    desc: page_desc(&version, slot),
                    wall: unit_wall,
                });
            }
        }
        if pages.is_empty() {
            continue;
        }
        if unit_wall {
            wall.extend(pages);
        } else {
            blocks.push((unit_name, pages));
        }
    }
    (blocks, wall)
}

/// The anchor page's own language, resolved through the
/// library list (the version's rendition's lang). Falls back
/// to "zh" — the same default the light's own derivations
/// use when no frame answers.
pub(super) fn anchor_lang(units: &[Value], version_id: &str) -> String {
    if let Some((_, _, lang, _)) = version_owner(units, version_id) {
        if !lang.is_empty() {
            return lang;
        }
    }
    "zh".to_string()
}

/// Whether a page is already bound to the drawer's anchor:
/// a row from the anchor naming this very page entity.
fn bound_to_anchor(bindings: &[Value], drawer: &BindDrawerState, page_id: &str) -> bool {
    bindings.iter().any(|b| {
        s(b, "from_version_id") == drawer.from_version_id
            && i(b, "from_slot") == drawer.from_slot
            && s(b, "to_page_id") == page_id
            && s(b, "kind") != "missing"
    })
}

impl App {
    /// Read-side resolution of one cross-unit binding row
    /// (plan A §3.5), cached on the App under the viewing
    /// page's anchor key (so a page turn re-resolves against
    /// the target rendition's then-current shown version):
    /// the snapshot names the page → Live at the snapshot;
    /// the page moved to the target rendition's newer shown
    /// version → Live at the re-located slot; the page (or
    /// its unit) is gone → Gone, rendered grey with a
    /// clear-row action and never auto-deleted.
    pub(super) fn resolve_cross_target(
        &mut self,
        anchor_key: &str,
        binding: &Value,
    ) -> CrossTarget {
        let key = format!(
            "{}|{}@{}",
            anchor_key,
            s(binding, "id"),
            s(binding, "to_page_id")
        );
        if let Some(target) = self.cross_cache.get(&key) {
            return target.clone();
        }
        let target = self.resolve_cross_target_uncached(binding);
        self.cross_cache.insert(key, target.clone());
        target
    }

    fn resolve_cross_target_uncached(&mut self, binding: &Value) -> CrossTarget {
        let to_version_id = s(binding, "to_version_id");
        let to_slot = i(binding, "to_slot").max(0) as usize;
        let to_page_id = s(binding, "to_page_id");
        let mut unit_id = String::new();
        let mut unit_name = String::new();
        let mut lang = String::new();
        let mut snapshot: Option<Value> = None;
        let mut shown: Option<Value> = None;
        if let Some((uid, uname, lg, rrow)) = version_owner(&self.units, &to_version_id) {
            unit_id = uid;
            unit_name = uname;
            lang = lg;
            let mut candidates: Vec<Value> = Vec::new();
            if let Some(versions) = rrow.get("versions").and_then(Value::as_array) {
                candidates.extend(versions.iter().cloned());
            }
            if let Some(working) = rrow.get("working") {
                if working.is_object() {
                    candidates.push(working.clone());
                }
            }
            if let Some(latest) = rrow.get("latest") {
                if latest.is_object() {
                    candidates.push(latest.clone());
                }
            }
            snapshot = candidates
                .iter()
                .find(|v| s(v, "id") == to_version_id)
                .cloned();
            shown = drawer_shown_version(&rrow);
        }
        if snapshot.is_none() {
            // The list did not carry the version (the REST
            // list's shape): fetch it directly, then find its
            // rendition's owner in the list by rendition id.
            if let Ok(v) = self.call_work(
                "GET",
                &format!("/v1/versions/{to_version_id}"),
                None,
            ) {
                let ver = v
                    .get("version")
                    .cloned()
                    .unwrap_or(Value::Null);
                if ver.is_object() {
                    let rendition_id = s(&ver, "rendition_id");
                    snapshot = Some(ver);
                    for row in &self.units {
                        let renditions = row
                            .get("renditions")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        for rrow in &renditions {
                            if s(&rrow["rendition"], "id") == rendition_id {
                                unit_id = s(&row["unit"], "id");
                                unit_name = s(&row["unit"], "name");
                                lang = s(&rrow["rendition"], "lang");
                                shown = drawer_shown_version(rrow);
                            }
                        }
                    }
                }
            }
        }
        let page_at = |version: &Value, slot: usize| -> String {
            version
                .get("pages")
                .and_then(Value::as_array)
                .and_then(|pages| pages.get(slot))
                .map(|p| s(p, "id"))
                .unwrap_or_default()
        };
        // Snapshot first: versions are immutable, so a match
        // here is exact forever. A legacy row without a page
        // id trusts its snapshot outright.
        if let Some(version) = &snapshot {
            if to_page_id.is_empty() || page_at(version, to_slot) == to_page_id {
                return CrossTarget::Live {
                    version: version.clone(),
                    slot: to_slot,
                    unit_id,
                    unit_name,
                    lang,
                };
            }
        }
        // Relocation: the entity in the rendition's current
        // shown version, wherever it sits now.
        if !to_page_id.is_empty() {
            if let Some(version) = &shown {
                if s(version, "id") != to_version_id {
                    let pages = version
                        .get("pages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(slot) =
                        pages.iter().position(|p| s(p, "id") == to_page_id)
                    {
                        return CrossTarget::Live {
                            version: version.clone(),
                            slot,
                            unit_id,
                            unit_name,
                            lang,
                        };
                    }
                }
            }
        }
        CrossTarget::Gone { unit_name, lang }
    }
}

/// One rendered cross-source bound card's hit geometry,
/// kept for the frame's drag resolve pass (binding
/// maintenance, user ruling 2026-12-02): the card's group
/// (its row's effective attribution) and its rect — the
/// reorder's insertion index is counted over the group's
/// hits in display order. Gone cards ride along as
/// positional anchors (they keep their place in the group's
/// order) but are never themselves draggable.
pub(super) struct CrossCardHit {
    pub binding_id: String,
    pub group: String,
    pub card_rect: egui::Rect,
    pub live: bool,
}

/// The cross section's deferred maintenance actions,
/// consumed by the light epilogue (the unbind channel
/// predates them and keeps its own local): a cut registered
/// on a bound card, its cancellation, and a paste landing
/// on a group header.
#[derive(Default)]
pub(super) struct CrossActs {
    /// The cut row and the group it was cut from (its
    /// effective attribution at render time).
    pub cut: Option<(Value, String)>,
    pub cancel_cut: bool,
    pub paste_to: Option<String>,
}

impl App {
    /// The cross-source bound cards of the light sidebar:
    /// The cross-source bound cards of the light sidebar:
    /// this page's cross-unit rows, grouped by language,
    /// each card resolved read-side (see
    /// resolve_cross_target). Grouping reads the row's
    /// ATTRIBUTION (binding_group_lang over the resolved
    /// page language — user ruling 2026-12-02), never the
    /// bound page's mark alone: a re-bind moves a row
    /// between these groups by rewriting the attribution.
    /// Live cards wear the candidate cards' own form plus a
    /// source chip and the corner × (unbind, through the
    /// caller's `unbind` local — the delete route is the
    /// source unit's, cross rows included). Live cards take
    /// the language-module cards' whole gesture set: a
    /// whole-card click records the light's module
    /// selection (named by the card's displayed target, so
    /// a later relocation retires it); a long press on the
    /// cover drags the row to another group or re-orders
    /// it inside its own (the CrossPress resolve in
    /// light_ui), and the right-click menu cuts it for a
    /// paste onto a group header; a press starting on the
    /// card body outside the cover arms the module cards'
    /// BindPress instead — a bound press whose only drop
    /// is the rail-foot unbind zone, naming the binding
    /// row's own pinned target (not the possibly relocated
    /// display target) so the resolve pass's exact probe
    /// always finds the row. Gone cards render grey, are never
    /// draggable, and offer only the clear-row action.
    /// The frame's group rects and maintenance hits ride
    /// out through `groups` / `hits` / `acts`, its selection
    /// and drag hits through `select_card` / `card_hits`,
    /// all for the resolve pass.
    pub(super) fn cross_bound_section(
        &mut self,
        ui: &mut egui::Ui,
        light: &mut LightState,
        unbind: &mut Option<Value>,
        select_card: &mut Option<(String, i64)>,
        card_hits: &mut Vec<BindCardHit>,
        bind_drag_armed: bool,
        groups: &mut Vec<(String, egui::Rect)>,
        hits: &mut Vec<CrossCardHit>,
        acts: &mut CrossActs,
    ) {
        let from_version_id = s(&light.version, "id");
        let rows: Vec<Value> = light
            .bindings
            .iter()
            .filter(|b| {
                s(b, "from_version_id") == from_version_id
                    && i(b, "from_slot") == light.slot as i64
                    && is_cross_binding(&self.units, &light.unit_id, b)
            })
            .cloned()
            .collect();
        if rows.is_empty() {
            return;
        }
        // Resolve everything before painting (resolution may
        // fetch; the section borrows stay simple this way).
        let anchor_key = format!(
            "{}:{}:{}",
            light.unit_id,
            from_version_id,
            light.slot
        );
        let resolved: Vec<(Value, CrossTarget)> = rows
            .into_iter()
            .map(|b| {
                let target = self.resolve_cross_target(&anchor_key, &b);
                (b, target)
            })
            .collect();
        let side_width = 300.0;
        // The effective group of a row: its attribution over
        // the resolved page language (see the section doc) —
        // the row's `lang` when set, the resolved target
        // language while unset, both sides code-normalized
        // so a rendition still carrying a display name
        // groups with its code.
        let group_of = |b: &Value, target: &CrossTarget| -> String {
            let resolved_lang = match target {
                CrossTarget::Live { lang, .. } => lang.clone(),
                CrossTarget::Gone { lang, .. } => lang.clone(),
            };
            lang_code_of(&binding_group_lang(b, &resolved_lang))
        };
        let mut langs: Vec<String> = Vec::new();
        for (b, target) in &resolved {
            let lang = group_of(b, target);
            if !langs.contains(&lang) {
                langs.push(lang);
            }
        }
        // While any rail drag is armed, the release belongs
        // to its resolve pass — the cards' own click targets
        // (the corner ×) stand down, the module cards'
        // discipline.
        let drag_armed = light
            .cross_press
            .as_ref()
            .is_some_and(|p| p.gate.armed)
            || light.bind_press.as_ref().is_some_and(|p| p.gate.armed);
        // A pending binding cut anchored at THIS page turns
        // every group header into its paste target.
        let cut_anchor_here = light.bind_cut.as_ref().is_some_and(|cut| {
            cut.from_version_id == from_version_id
                && cut.from_slot == light.slot as i64
        });
        for lang in &langs {
            let group_top = ui.cursor().min.y;
            ui.add_space(10.0);
            let head = if lang.is_empty() {
                "跨来源绑定".to_string()
            } else {
                format!("{} · 跨来源", lang_display_name(lang))
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(head).strong().size(13.0));
                if cut_anchor_here {
                    let is_home = light
                        .bind_cut
                        .as_ref()
                        .is_some_and(|cut| cut.group == *lang);
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let label = if is_home { "回原位" } else { "粘贴到此组" };
                            if btn_default(ui, tr(label)).clicked() {
                                acts.paste_to = Some(lang.clone());
                            }
                        },
                    );
                }
            });
            ui.add_space(6.0);
            // Inside a group: the rows' module order (sort),
            // ties and unset rows by creation — the order the
            // drag-sort rewrites and the resolve pass counts
            // insertion over.
            let mut group_rows: Vec<&(Value, CrossTarget)> = resolved
                .iter()
                .filter(|(b, target)| group_of(b, target) == *lang)
                .collect();
            group_rows
                .sort_by_key(|(b, _)| (i(b, "sort"), i(b, "created_ms")));
            let mut first = true;
            for (binding, target) in &group_rows {
                if !first {
                    ui.add_space(6.0);
                }
                first = false;
                match target {
                    CrossTarget::Live {
                        version,
                        slot,
                        unit_id: owner_id,
                        unit_name,
                        ..
                    } => {
                        let version_id = s(version, "id");
                        let pages = i(version, "page_count").max(0) as usize;
                        let source = {
                            let owner_row = self
                                .units
                                .iter()
                                .find(|r| s(&r["unit"], "id") == *owner_id);
                            match owner_row {
                                Some(r) if is_wall_unit(r) => {
                                    craft_i18n::fmt(
                                        tr("页面墙 · {name}"),
                                        &[("name", unit_name.as_str())],
                                    )
                                }
                                _ => unit_name.clone(),
                            }
                        };
                        let mut cover_rect = egui::Rect::NOTHING;
                        let card_resp = standard_card_v(
                            ui,
                            true,
                            None,
                            true,
                            CardVariant::Normal,
                            |ui| {
                                ui.set_width(side_width - 2.0);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let cover_resp = self.thumb_response_art(
                                    ui,
                                    &version_id,
                                    *slot,
                                    side_width - 2.0,
                                    false,
                                    &format!(
                                        "{} · {} / {}",
                                        lang_display_name(lang),
                                        slot + 1,
                                        pages
                                    ),
                                    &page_title(version, *slot),
                                );
                                cover_rect = cover_resp.rect;
                                egui::Frame::NONE
                                    .inner_margin(egui::Margin {
                                        left: 12,
                                        right: 12,
                                        top: 10,
                                        bottom: 10,
                                    })
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width(side_width - 26.0);
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(page_title(
                                                        version, *slot,
                                                    ))
                                                    .strong()
                                                    .size(13.0),
                                                )
                                                .truncate(),
                                            );
                                            ui.add_space(6.0);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing =
                                                    egui::vec2(5.0, 4.0);
                                                chip(
                                                    ui,
                                                    &source,
                                                    palette_color(ACCENT_DEEP),
                                                    CHIP_BLUE_BG,
                                                );
                                            });
                                        });
                                    });
                            },
                        );
                        let card_rect = card_resp.response.rect;
                        let mut unbind_rect = egui::Rect::NOTHING;
                        // The light's module selection, anchor-
                        // checked exactly as on a module card:
                        // a SEL_BG tint over the whole card when
                        // this card — by the target it displays
                        // — is the selected one. The × painted
                        // below lands over the tint.
                        if light.module_sel.as_ref().is_some_and(
                            |(av, aslot, tv, tslot)| {
                                av == &s(&light.version, "id")
                                    && *aslot == light.slot as i64
                                    && tv == &version_id
                                    && *tslot == *slot as i64
                            },
                        ) {
                            ui.painter().rect_filled(card_rect, 6.0, SEL_BG);
                        }
                        let is_cut = light.bind_cut.as_ref().is_some_and(|cut| {
                            cut.binding_id == s(binding, "id")
                        });
                        if cover_rect.is_positive() {
                            let btn_rect = egui::Rect::from_min_size(
                                egui::pos2(
                                    cover_rect.max.x - 6.0 - 26.0,
                                    cover_rect.min.y + 6.0,
                                ),
                                egui::vec2(26.0, 26.0),
                            );
                            unbind_rect = btn_rect;
                            let u_resp = ui.interact(
                                btn_rect,
                                ui.scope_id().with(("lb_x_unbind", s(binding, "id"))),
                                egui::Sense::click(),
                            );
                            let bg = if u_resp.hovered() {
                                egui::Color32::from_rgba_unmultiplied(8, 10, 9, 210)
                            } else {
                                egui::Color32::from_rgba_unmultiplied(8, 10, 9, 150)
                            };
                            ui.painter().rect(
                                btn_rect,
                                6.0,
                                bg,
                                egui::Stroke::new(
                                    1.0,
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 80),
                                ),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().text(
                                btn_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "×",
                                egui::FontId::proportional(14.0),
                                egui::Color32::WHITE,
                            );
                            if u_resp.clicked() && !drag_armed {
                                *unbind = Some(binding.clone());
                            }
                            let _ = u_resp
                                .on_hover_text(tr("解除绑定"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            // Maintenance press (user ruling
                            // 2026-12-02): a primary press on
                            // the cover (not on the ×) becomes
                            // a candidate CrossPress; the
                            // long-press gate arms it into the
                            // re-bind / re-order drag the
                            // light's resolve pass settles. An
                            // unarmed release is no gesture at
                            // all on this card — it never had a
                            // click action.
                            if light.cross_press.is_none()
                                && light.bind_press.is_none()
                                && ui.input(|inp| inp.pointer.primary_pressed())
                            {
                                if let Some(origin) =
                                    ui.input(|inp| inp.pointer.press_origin())
                                {
                                    if cover_rect.contains(origin)
                                        && !btn_rect.contains(origin)
                                    {
                                        let now = ui.input(|inp| inp.time);
                                        light.cross_press = Some(CrossPress {
                                            binding_id: s(binding, "id"),
                                            group: lang.clone(),
                                            to_version_id: version_id.clone(),
                                            to_slot: *slot as i64,
                                            gate: LongPressGate::start(now, origin),
                                            grab: origin - cover_rect.min,
                                            cover_size: cover_rect.size(),
                                        });
                                    }
                                }
                            }
                        }
                        // The cut entry (right-click): the
                        // row stays in place, marked — the
                        // paste onto a group header lands the
                        // re-bind (the deferred-cut discipline
                        // the page cuts use site-wide).
                        card_resp.response.context_menu(|ui| {
                            if is_cut {
                                if ui.button(tr("取消剪切")).clicked() {
                                    acts.cancel_cut = true;
                                    ui.close();
                                }
                            } else if ui.button(tr("剪切")).clicked() {
                                acts.cut = Some((binding.clone(), lang.clone()));
                                ui.close();
                            }
                        });
                        if is_cut {
                            // The pending-cut mark: the card
                            // dims under its group until the
                            // paste lands or the cut is
                            // cancelled — the module drag's
                            // source dim, held steady.
                            ui.painter().rect_filled(
                                card_rect,
                                6.0,
                                egui::Color32::from_rgba_unmultiplied(10, 10, 14, 110),
                            );
                        }
                        // Whole-card click records the light's
                        // module selection, exactly as on a
                        // module card (the card is bound, so no
                        // bind rides along); the × is excluded,
                        // and an armed drag's release belongs to
                        // the resolve pass, not to this click.
                        // The selection names the card's
                        // displayed target, so a later
                        // relocation of that target retires it,
                        // as a module target change does there.
                        if card_rect.is_positive()
                            && !bind_drag_armed
                            && ui.input(|inp| inp.pointer.primary_clicked())
                        {
                            if let Some(pos) =
                                ui.input(|inp| inp.pointer.interact_pos())
                            {
                                if card_rect.contains(pos)
                                    && !unbind_rect.contains(pos)
                                {
                                    *select_card =
                                        Some((version_id.clone(), *slot as i64));
                                }
                            }
                        }
                        // Whole-card long press arms the same
                        // BindPress a module card arms (drag-bind
                        // design §三): the payload is this
                        // binding's page, bound — its only drop
                        // is the rail-foot unbind zone. The press
                        // names the binding row's pinned target,
                        // not the card's displayed one: the row
                        // is what the drag carries, and the
                        // resolve pass finds the row by exact
                        // probe on the pinned values, even when
                        // the card displays the page relocated
                        // into the target's current version.
                        if light.bind_press.is_none()
                            && light.cross_press.is_none()
                            && card_rect.is_positive()
                            && ui.input(|inp| inp.pointer.primary_pressed())
                        {
                            if let Some(origin) =
                                ui.input(|inp| inp.pointer.press_origin())
                            {
                                if card_rect.contains(origin)
                                    && !cover_rect.contains(origin)
                                    && !unbind_rect.contains(origin)
                                {
                                    let now = ui.input(|inp| inp.time);
                                    light.bind_press = Some(BindPress {
                                        from_version_id: s(&light.version, "id"),
                                        from_slot: light.slot as i64,
                                        to_version_id: s(binding, "to_version_id"),
                                        to_slot: i(binding, "to_slot"),
                                        lang: lang.clone(),
                                        bound: true,
                                        occupied: false,
                                        gate: LongPressGate::start(now, origin),
                                        // The ghost is the cover
                                        // at cover size; a press
                                        // that started on the card
                                        // body clamps its grip
                                        // into the cover, as on a
                                        // module card.
                                        grab: egui::vec2(
                                            (origin.x - cover_rect.min.x)
                                                .clamp(0.0, cover_rect.width()),
                                            (origin.y - cover_rect.min.y)
                                                .clamp(0.0, cover_rect.height()),
                                        ),
                                        cover_size: cover_rect.size(),
                                    });
                                }
                            }
                        }
                        // The drag resolve's source dim-out
                        // finds this card by the press's target
                        // (the row's pinned values, as above).
                        card_hits.push(BindCardHit {
                            to_version_id: s(binding, "to_version_id"),
                            to_slot: i(binding, "to_slot"),
                            card_rect,
                            exact: true,
                        });
                        hits.push(CrossCardHit {
                            binding_id: s(binding, "id"),
                            group: lang.clone(),
                            card_rect,
                            live: true,
                        });
                    }
                    CrossTarget::Gone { unit_name, .. } => {
                        let gone_rect = egui::Frame::NONE
                            .fill(palette_color(HOVER_BG))
                            .stroke(egui::Stroke::new(
                                1.0,
                                palette_color(FIELD_BORDER),
                            ))
                            .corner_radius(6)
                            .inner_margin(egui::Margin {
                                left: 12,
                                right: 12,
                                top: 10,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                ui.set_width(side_width - 26.0);
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(tr("来源页已不可用"))
                                                .size(13.0)
                                                .strong()
                                                .color(palette_color(TEXT_FAINT)),
                                        );
                                        if !unit_name.is_empty() {
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new(unit_name.clone())
                                                    .size(12.0)
                                                    .color(palette_color(TEXT_FAINT)),
                                            );
                                        }
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if btn_default(ui, tr("清除")).clicked() {
                                                *unbind = Some(binding.clone());
                                            }
                                        },
                                    );
                                });
                            })
                            .response
                            .rect;
                        hits.push(CrossCardHit {
                            binding_id: s(binding, "id"),
                            group: lang.clone(),
                            card_rect: gone_rect,
                            live: false,
                        });
                    }
                }
            }
            let group_bottom = ui.cursor().min.y;
            let group_left = ui.max_rect().min.x;
            groups.push((
                lang.clone(),
                egui::Rect::from_min_max(
                    egui::pos2(group_left, group_top),
                    egui::pos2(group_left + side_width, group_bottom),
                ),
            ));
        }
    }
}

impl App {
    /// The docked page picker (drag design §2.3): rendered
    /// INSTEAD of the light sidebar's bind face while the
    /// drawer state matches the light's page. Search plus the
    /// content-block / page-wall sections; two completion
    /// paths side by side — drag a card to the stage (the
    /// press is serviced here, the drop is settled by
    /// light_ui against the stage rect), or click-select
    /// (the shared wall selection model) and confirm with
    /// 「绑定所选 N 页」. The drawer never unbinds (PLAN
    /// §3.3(c)): already-bound cards are marked and inert.
    pub(super) fn bind_drawer_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        light: &LightState,
        acts: &mut DrawerActions,
    ) {
        let Some(mut drawer) = self.bind_drawer.take() else {
            return;
        };
        let side_width = 300.0;
        let anchor_lang = anchor_lang(&self.units, &s(&light.version, "id"));
        let (blocks, wall) = collect_drawer_pages(&self.units, &light.unit_id);
        let query = drawer.query.trim().to_lowercase();
        let matches_query = |p: &DrawerPageRef| {
            query.is_empty()
                || p.title.to_lowercase().contains(&query)
                || p.unit_name.to_lowercase().contains(&query)
        };
        // Display order of every selectable page (the shared
        // selection model's range order).
        let mut order: Vec<String> = Vec::new();
        for (_, pages) in &blocks {
            for p in pages.iter().filter(|p| matches_query(p)) {
                order.push(p.page_id.clone());
            }
        }
        for p in wall.iter().filter(|p| matches_query(p)) {
            order.push(p.page_id.clone());
        }

        // Esc layering: an armed/pending drag cancels first,
        // a bare Esc closes the drawer. Consumption is
        // arbitrated in esc_interaction_active (deck_bar).
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if drawer.drag.is_some() || drawer.press.is_some() {
                drawer.drag = None;
                drawer.press = None;
            } else {
                acts.close = true;
            }
        }

        // Service the press: arm into a drag set, or retire.
        if let Some(press) = &mut drawer.press {
            match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => {}
                LongPressStep::Cancel => {
                    drawer.press = None;
                }
                LongPressStep::Arm => {
                    let pressed = press.page.clone();
                    let set = if drawer.selected.contains(&pressed.page_id) {
                        let mut set: Vec<DrawerPageRef> = Vec::new();
                        for (_, pages) in &blocks {
                            for p in pages {
                                if p.lang == pressed.lang
                                    && drawer.selected.contains(&p.page_id)
                                {
                                    set.push(p.clone());
                                }
                            }
                        }
                        for p in &wall {
                            if p.lang == pressed.lang
                                && drawer.selected.contains(&p.page_id)
                            {
                                set.push(p.clone());
                            }
                        }
                        if set.is_empty() {
                            set.push(pressed);
                        }
                        set
                    } else {
                        vec![pressed]
                    };
                    drawer.drag = Some(set);
                }
            }
        }
        // A release with an unarmed press settles as a click
        // on the pressed card (selection toggle through the
        // shared model). An armed drag is settled by
        // light_ui's drop resolution, not here.
        if drawer.drag.is_none() {
            if let Some(press) = &drawer.press {
                if ui.input(|i| i.pointer.primary_released()) {
                    let pos = ui.input(|i| i.pointer.interact_pos());
                    if pos.is_some_and(|p| press.rect.contains(p)) {
                        let mods = ui.input(|i| i.modifiers);
                        apply_wall_select(
                            &mut drawer.anchor,
                            &mut drawer.selected,
                            &order,
                            &press.page.page_id.clone(),
                            mods,
                        );
                    }
                    drawer.press = None;
                }
            }
        }

        ui.horizontal(|ui| {
            if btn_default(ui, "‹ 返回").clicked() {
                acts.close = true;
            }
            ui.add_space(6.0);
            ui.label(egui::RichText::new("选页绑定").strong().size(14.5));
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "绑定到当前页 · 第 {} 页（长按拖到大图上，或点选后确认）",
                drawer.from_slot + 1
            ))
            .size(12.0)
            .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(8.0);
        ui.add(
            egui::TextEdit::singleline(&mut drawer.query)
                .hint_text("搜索页标题 / 内容块名")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(10.0);

        let mut any_shown = false;
        for (unit_name, pages) in &blocks {
            let shown: Vec<&DrawerPageRef> =
                pages.iter().filter(|p| matches_query(p)).collect();
            if shown.is_empty() {
                continue;
            }
            any_shown = true;
            ui.label(
                egui::RichText::new(format!("内容块 · {unit_name}"))
                    .strong()
                    .size(12.5),
            );
            ui.add_space(6.0);
            for page in shown {
                self.drawer_card_ui(
                    ui, light, &mut drawer, page, false, side_width, &anchor_lang,
                );
                ui.add_space(6.0);
            }
            ui.add_space(4.0);
        }
        let wall_shown: Vec<&DrawerPageRef> =
            wall.iter().filter(|p| matches_query(p)).collect();
        if !wall_shown.is_empty() {
            any_shown = true;
            ui.label(egui::RichText::new("页面墙").strong().size(12.5));
            ui.add_space(6.0);
            for page in wall_shown {
                self.drawer_card_ui(
                    ui, light, &mut drawer, page, true, side_width, &anchor_lang,
                );
                ui.add_space(6.0);
            }
        }
        if !any_shown {
            ui.label(
                egui::RichText::new("没有匹配的页")
                    .size(13.0)
                    .color(palette_color(TEXT_FAINT)),
            );
        }

        // The click path's confirm: the selected pages that
        // can still land (not same-language, not already
        // bound to this anchor), bound as one group.
        let bindable: Vec<DrawerPageRef> = {
            let mut all: Vec<DrawerPageRef> = Vec::new();
            for (_, pages) in &blocks {
                all.extend(pages.iter().cloned());
            }
            all.extend(wall.iter().cloned());
            all.into_iter()
                .filter(|p| {
                    drawer.selected.contains(&p.page_id)
                        && p.lang != anchor_lang
                        && !bound_to_anchor(&light.bindings, &drawer, &p.page_id)
                })
                .collect()
        };
        ui.add_space(6.0);
        let bind_label = format!("绑定所选 {} 页", bindable.len());
        let resp = ui.add_enabled(
            !bindable.is_empty(),
            egui::Button::new(
                egui::RichText::new(bind_label)
                    .size(12.5)
                    .strong()
                    .color(egui::Color32::WHITE),
            )
            .fill(ACCENT)
            .corner_radius(6)
            .min_size(egui::vec2(side_width, 30.0)),
        );
        if resp.clicked() {
            acts.bind = bindable;
            drawer.selected.clear();
            drawer.anchor = None;
        }

        if !acts.close {
            self.bind_drawer = Some(drawer);
        }
    }

    /// One drawer card: the sidebar candidate card's form —
    /// cover with an eyebrow (language, and the owning unit
    /// on the flat wall list), title, and a chip row carrying
    /// the state that matters here （已绑 / 同语言 / desc).
    /// Bindable cards take the press; inert cards （同语言 —
    /// a page can only bind as its own language's
    /// correspondence, and the anchor's own language has no
    /// module — and 已绑 cards, which the drawer never
    /// unbinds) render dimmed and take no press at all.
    #[allow(clippy::too_many_arguments)]
    fn drawer_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        light: &LightState,
        drawer: &mut BindDrawerState,
        page: &DrawerPageRef,
        wall_list: bool,
        side_width: f32,
        anchor_lang: &str,
    ) {
        // Normalized (PR #5 follow-up, main chat): a regional
        // variant of the anchor language is the SAME language
        // here too — the drag verdict must match the pick
        // gate's, never its opposite.
        let same_lang = lang_code_of(&page.lang) == lang_code_of(anchor_lang);
        let bound = bound_to_anchor(&light.bindings, drawer, &page.page_id);
        let inert = same_lang || bound;
        let selected = drawer.selected.contains(&page.page_id);
        let eyebrow = if wall_list {
            format!(
                "{} · {}",
                page.unit_name,
                lang_display_name(&page.lang)
            )
        } else {
            craft_i18n::fmt(
                tr("{lang} · 第 {page} 页"),
                &[
                    ("lang", &lang_display_name(&page.lang)),
                    ("page", &(page.slot + 1).to_string()),
                ],
            )
        };
        let title_color = if inert {
            palette_color(TEXT_FAINT)
        } else {
            palette_color(TEXT_MAIN)
        };
        let mut cover_rect = egui::Rect::NOTHING;
        let card_resp = standard_card_v(
            ui,
            selected || bound,
            None,
            true,
            CardVariant::Normal,
            |ui| {
                ui.set_width(side_width - 2.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let cover_resp = self.thumb_response_art(
                    ui,
                    &page.version_id,
                    page.slot,
                    side_width - 2.0,
                    false,
                    &eyebrow,
                    &page.title,
                );
                cover_rect = cover_resp.rect;
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(side_width - 26.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(page.title.clone())
                                        .strong()
                                        .size(13.0)
                                        .color(title_color),
                                )
                                .truncate(),
                            );
                            if bound || same_lang || !page.desc.is_empty() {
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                                    if bound {
                                        chip(
                                            ui,
                                            tr("已绑"),
                                            palette_color(ACCENT_DEEP),
                                            CHIP_BLUE_BG,
                                        );
                                    }
                                    if same_lang {
                                        chip(
                                            ui,
                                            tr("同语言"),
                                            palette_color(TEXT_WEAK),
                                            palette_color(HOVER_BG),
                                        );
                                    }
                                    if !page.desc.is_empty() {
                                        chip(
                                            ui,
                                            &desc_line(&page.desc, 26),
                                            palette_color(ACCENT_DEEP),
                                            CHIP_BLUE_BG,
                                        );
                                    }
                                });
                            }
                        });
                    });
            },
        );
        let card_rect = card_resp.response.rect;
        // Press creation on the whole card (user ruling
        // 2026-12-02: the thumbnail and the card body are one
        // handle). The press used to arm on the cover rect
        // only — the #31 wall's discipline — so a grip on the
        // card's lower body neither dragged nor, the release
        // settling against that same cover rect, selected.
        // The payload is the card's page either way, and the
        // release-side click settlement in
        // bind_drawer_sidebar's press servicing tests this
        // press's rect, so a click anywhere on the card now
        // settles as a select click too.
        if !inert
            && drawer.press.is_none()
            && drawer.drag.is_none()
            && card_rect.is_positive()
            && ui.input(|i| i.pointer.primary_pressed())
        {
            if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                if card_rect.contains(origin) {
                    let now = ui.input(|i| i.time);
                    drawer.press = Some(DrawerPress {
                        page: page.clone(),
                        gate: LongPressGate::start(now, origin),
                        // The ghost is the cover at cover size;
                        // a body-started press clamps its grip
                        // into the cover, so the ghost rides at
                        // the pointer instead of floating above
                        // it.
                        grab: egui::vec2(
                            (origin.x - cover_rect.min.x).clamp(0.0, cover_rect.width()),
                            (origin.y - cover_rect.min.y).clamp(0.0, cover_rect.height()),
                        ),
                        size: cover_rect.size(),
                        rect: card_rect,
                    });
                }
            }
        }
    }
}

// ----------------------------------------------------------------
// #105 绑定按钮 → #30 选页 (user口径 2026-12-01 19:06): a
// language module's 绑定 button no longer arms the #31 pick
// (and no longer dead-ends on a version-less module) — it
// jumps to the page wall in a dedicated bind pick
// (PickState::Bind, hosted by content.rs under the shared
// pick bar). The pick face below reuses this file's
// candidate stock and card form; the write path is the
// drawer's own group-bind shape (plain inserts through the
// page-bindings route, one undo entry for the batch) — the
// single-click replacement / move-confirm semantics of
// content_bind.rs stay with the module-card click path,
// which this flow does not touch. Drag-bind and the docked
// drawer are likewise untouched: the drawer keeps its own
// entry button in the light.
// ----------------------------------------------------------------

/// One candidate page's state on the bind-pick face. A page
/// binds only as its own language's correspondence, so a
/// page of any other language is an invalid target — inert
/// and dimmed, the drag-bind rule for foreign modules —
/// and a same-unit page already bound from another source
/// page is occupied (the group bind never steals it; moving
/// a binding stays the single-click path's confirmed act).
#[derive(Clone, Copy, PartialEq)]
enum BindPickPageState {
    Selectable,
    Bound,
    Occupied,
    WrongLang,
}

fn bind_pick_page_state(
    bindings: &[Value],
    light: &LightState,
    lang: &str,
    page: &DrawerPageRef,
) -> BindPickPageState {
    // Compare normalized language codes, matching the #31
    // target-line resolver. Renditions may carry regional
    // variants (for example zh-CN / zh) while still being the
    // same language for page binding.
    if lang_code_of(&page.lang) != lang_code_of(lang) {
        return BindPickPageState::WrongLang;
    }
    if page.unit_id == light.unit_id {
        let request = PageBindingRequest {
            unit_id: light.unit_id.clone(),
            from_version_id: s(&light.version, "id"),
            from_slot: light.slot as i64,
            to_version_id: page.version_id.clone(),
            to_slot: page.slot as i64,
        };
        if exact_binding(bindings, &request).is_some() {
            return BindPickPageState::Bound;
        }
        if occupied_binding(bindings, &request).is_some() {
            return BindPickPageState::Occupied;
        }
    } else if bindings.iter().any(|b| {
        s(b, "from_version_id") == s(&light.version, "id")
            && i(b, "from_slot") == light.slot as i64
            && s(b, "to_page_id") == page.page_id
            && s(b, "kind") != "missing"
    }) {
        return BindPickPageState::Bound;
    }
    BindPickPageState::Selectable
}

impl App {
    /// Enter the bind pick from a module's 绑定 button: the
    /// light is stashed whole in the pick state (its bindings
    /// snapshot rides along for the face's state tests), the
    /// page it was opened over is the return address, and the
    /// pick itself lives on the content page. The docked
    /// drawer belongs to the light session being left; drop
    /// it rather than letting a stale state meet the restored
    /// light.
    pub(super) fn start_bind_pick(
        &mut self,
        light: LightState,
        lang: String,
        lang_name: String,
    ) {
        let bindings = light.bindings.clone();
        let home_page = self.page;
        self.bind_drawer = None;
        self.pick = Some(PickState::Bind {
            light,
            home_page,
            lang,
            lang_name,
            anchor: None,
            selected: Vec::new(),
            bindings,
        });
        self.page = Page::Content;
    }

    /// The pick face's candidate stock: the subject unit's
    /// own target-language version first (the module that was
    /// clicked — its pages lead, as the module's own cards
    /// lead in the light), then the drawer's cross-source
    /// stock. Own pages without an entity id stay listed
    /// under a synthetic key: a same-unit bind names its
    /// target by (version, slot) and needs no id — only the
    /// selection model keys on it.
    fn bind_pick_stock(
        &self,
        light: &LightState,
        lang: &str,
    ) -> (
        Vec<DrawerPageRef>,
        Vec<(String, Vec<DrawerPageRef>)>,
        Vec<DrawerPageRef>,
    ) {
        let mut own: Vec<DrawerPageRef> = Vec::new();
        if let Some(target) = light.targets.iter().find(|t| t.lang == lang) {
            let version_id = s(&target.version, "id");
            let page_rows = target
                .version
                .get("pages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (slot, page) in page_rows.iter().enumerate() {
                let page_id = s(page, "id");
                own.push(DrawerPageRef {
                    unit_id: light.unit_id.clone(),
                    unit_name: String::new(),
                    version_id: version_id.clone(),
                    slot,
                    page_id: if page_id.is_empty() {
                        format!("{version_id}#{slot}")
                    } else {
                        page_id
                    },
                    lang: lang.to_string(),
                    title: page_title(&target.version, slot),
                    desc: page_desc(&target.version, slot),
                    wall: false,
                });
            }
        }
        let (blocks, wall) = collect_drawer_pages(&self.units, &light.unit_id);
        (own, blocks, wall)
    }

    /// The bind-pick face on the page wall: the drawer's
    /// sections and card form at wall width, click-only (the
    /// shared wall selection model — plain click re-selects,
    /// Ctrl toggles, Shift ranges over the selectable order).
    /// Esc cancels back to the light; the app-level back key
    /// stands down for the pick (deck_bar.rs), and the pick
    /// bar above carries the context and the settle buttons.
    pub(super) fn bind_pick_body(&mut self, ui: &mut egui::Ui) {
        let Some(PickState::Bind {
            light,
            lang,
            lang_name,
            anchor,
            selected,
            bindings,
            ..
        }) = self.pick.clone()
        else {
            return;
        };
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel_bind_pick();
            return;
        }
        let (own, blocks, wall) = self.bind_pick_stock(&light, &lang);
        // Page states, and the range order: selectable pages
        // only, in display order — a Shift range can never
        // sweep an inert card into the selection.
        let state_of = |page: &DrawerPageRef| {
            bind_pick_page_state(&bindings, &light, &lang, page)
        };
        let mut order: Vec<String> = Vec::new();
        for page in own
            .iter()
            .chain(blocks.iter().flat_map(|(_, pages)| pages.iter()))
            .chain(wall.iter())
        {
            if state_of(page) == BindPickPageState::Selectable {
                order.push(page.page_id.clone());
            }
        }
        let effective: Vec<String> = if selected.is_empty() {
            anchor.iter().cloned().collect()
        } else {
            selected.clone()
        };
        let mut clicks: Vec<(String, egui::Modifiers)> = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("bind-pick-wall")
            .show(ui, |ui| {
                let mut any_shown = false;
                if !own.is_empty() {
                    any_shown = true;
                    ui.label(egui::RichText::new(tr("本内容块")).strong().size(12.5));
                    ui.add_space(6.0);
                    self.bind_pick_grid(
                        ui,
                        &own,
                        false,
                        &light,
                        &lang,
                        &lang_name,
                        &bindings,
                        &effective,
                        &mut clicks,
                    );
                    ui.add_space(4.0);
                }
                for (unit_name, pages) in &blocks {
                    any_shown = true;
                    ui.label(
                        egui::RichText::new(craft_i18n::fmt(
                            tr("内容块 · {name}"),
                            &[("name", unit_name.as_str())],
                        ))
                            .strong()
                            .size(12.5),
                    );
                    ui.add_space(6.0);
                    self.bind_pick_grid(
                        ui,
                        pages,
                        false,
                        &light,
                        &lang,
                        &lang_name,
                        &bindings,
                        &effective,
                        &mut clicks,
                    );
                    ui.add_space(4.0);
                }
                if !wall.is_empty() {
                    any_shown = true;
                    ui.label(egui::RichText::new(tr("页面墙")).strong().size(12.5));
                    ui.add_space(6.0);
                    self.bind_pick_grid(
                        ui,
                        &wall,
                        true,
                        &light,
                        &lang,
                        &lang_name,
                        &bindings,
                        &effective,
                        &mut clicks,
                    );
                }
                if !any_shown {
                    ui.label(
                        egui::RichText::new(tr("没有可选的页"))
                            .size(13.0)
                            .color(palette_color(TEXT_FAINT)),
                    );
                }
            });
        if !clicks.is_empty() {
            if let Some(PickState::Bind {
                anchor, selected, ..
            }) = &mut self.pick
            {
                for (id, mods) in &clicks {
                    apply_wall_select(anchor, selected, &order, id, *mods);
                }
            }
        }
    }

    /// One section of the pick face: the section's pages in
    /// wall rows of the standard card width — the shared
    /// showroom_columns rule, not a private constant.
    #[allow(clippy::too_many_arguments)]
    fn bind_pick_grid(
        &mut self,
        ui: &mut egui::Ui,
        pages: &[DrawerPageRef],
        wall_list: bool,
        light: &LightState,
        lang: &str,
        lang_name: &str,
        bindings: &[Value],
        effective: &[String],
        clicks: &mut Vec<(String, egui::Modifiers)>,
    ) {
        // Width (user ruling 2026-12-01): the wall standard —
        // showroom_columns at the 280 minimum, the #30 wall's
        // own rule, with the std card's 2x1.5 stroke backed
        // out of the content width exactly as the #30 wall's
        // caller does (content.rs), so a pick card's painted
        // footprint equals a #30 / #31 card's at the same
        // window width and stretches with it.
        let (cols, grid_w) = showroom_columns(ui, 280.0);
        let card_w = (grid_w - 3.0).max(3.0);
        let gap = 12.0;
        for chunk in pages.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for page in chunk {
                    let state = bind_pick_page_state(bindings, light, lang, page);
                    self.bind_pick_card(
                        ui,
                        page,
                        wall_list,
                        state,
                        effective.contains(&page.page_id),
                        lang_name,
                        card_w,
                        clicks,
                    );
                }
            });
            ui.add_space(gap);
        }
    }

    /// One pick-face card: the standard card's form (the
    /// shared standard_card_v skeleton, std_card's own cover
    /// and body geometry) at the wall width, with a plain
    /// click instead of the drawer's press — the pick face
    /// has no drag of its own (drag-bind lives on the light's
    /// stage). Inert cards take no click and explain
    /// themselves on hover. The cover is the framed art
    /// variant: App::std_card's cover slot is version-level
    /// (page 0 only), a candidate is one specific page, so
    /// the page's art rides thumb_response_art_framed — the
    /// same flush-top painter the #31 thumb wall uses, whose
    /// outline is off: no ring appears around the thumbnail
    /// on hover (user ruling 2026-12-01).
    #[allow(clippy::too_many_arguments)]
    fn bind_pick_card(
        &mut self,
        ui: &mut egui::Ui,
        page: &DrawerPageRef,
        wall_list: bool,
        state: BindPickPageState,
        ring: bool,
        lang_name: &str,
        card_w: f32,
        clicks: &mut Vec<(String, egui::Modifiers)>,
    ) {
        let selectable = state == BindPickPageState::Selectable;
        let bound = state == BindPickPageState::Bound;
        let eyebrow = if wall_list {
            format!(
                "{} · {}",
                page.unit_name,
                lang_display_name(&page.lang)
            )
        } else {
            craft_i18n::fmt(
                tr("{lang} · 第 {page} 页"),
                &[
                    ("lang", &lang_display_name(&page.lang)),
                    ("page", &(page.slot + 1).to_string()),
                ],
            )
        };
        let title_color = if selectable {
            palette_color(TEXT_MAIN)
        } else {
            palette_color(TEXT_FAINT)
        };
        let card_resp = standard_card_v(
            ui,
            ring || bound,
            None,
            true,
            CardVariant::Normal,
            |ui| {
                ui.set_width(card_w);
                ui.set_min_height(card_w * 9.0 / 16.0 + CARD_BODY_H);
                ui.spacing_mut().item_spacing.y = 0.0;
                self.thumb_response_art_framed(
                    ui,
                    &page.version_id,
                    page.slot,
                    card_w,
                    &eyebrow,
                    &page.title,
                );
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 11,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(card_w - 24.0);
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 5.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(page.title.clone())
                                        .strong()
                                        .size(13.0)
                                        .color(title_color),
                                )
                                .truncate(),
                            );
                            if bound
                                || state == BindPickPageState::Occupied
                                || state == BindPickPageState::WrongLang
                                || !page.desc.is_empty()
                            {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                                    if bound {
                                        chip(
                                            ui,
                                            tr("已绑"),
                                            palette_color(ACCENT_DEEP),
                                            CHIP_BLUE_BG,
                                        );
                                    }
                                    if state == BindPickPageState::Occupied {
                                        chip(
                                            ui,
                                            tr("已被其他页占用"),
                                            palette_color(TEXT_WEAK),
                                            palette_color(HOVER_BG),
                                        );
                                    }
                                    if state == BindPickPageState::WrongLang {
                                        chip(
                                            ui,
                                            &lang_display_name(&page.lang),
                                            palette_color(TEXT_WEAK),
                                            palette_color(HOVER_BG),
                                        );
                                    }
                                    if !page.desc.is_empty() {
                                        chip(
                                            ui,
                                            &desc_line(&page.desc, 26),
                                            palette_color(ACCENT_DEEP),
                                            CHIP_BLUE_BG,
                                        );
                                    }
                                });
                            }
                        });
                    });
            },
        );
        if selectable {
            // Raw-pointer click (the #105 module cards'
            // pattern), NOT a layered interact: the cover is
            // allocated with Sense::click() inside
            // thumb_response_art_framed, and that inner
            // widget claims the pointer press — a second
            // interact over the whole card rect never sees
            // clicked(), which is why these cards could not
            // be single-click selected (user report
            // 2026-12-01). The working wall cards pair a
            // Sense::hover() cover with their card interact;
            // this face's cover senses clicks, so the click
            // is read from the release geometry directly.
            // The shared selection model downstream
            // (apply_wall_select) is unchanged.
            if ui.input(|i| i.pointer.primary_clicked())
                && ui
                    .input(|i| i.pointer.interact_pos())
                    .is_some_and(|pos| card_resp.response.rect.contains(pos))
            {
                clicks.push((page.page_id.clone(), ui.input(|i| i.modifiers)));
            }
        } else {
            let hover = match state {
                BindPickPageState::WrongLang => craft_i18n::fmt(
                    tr("这是{lang}页，本次为当前页绑{target}页，不能选"),
                    &[
                        ("lang", &lang_display_name(&page.lang)),
                        ("target", lang_name),
                    ],
                ),
                BindPickPageState::Occupied => tr("这一页已绑在其他页上").to_string(),
                _ => tr("已绑到当前页").to_string(),
            };
            ui.interact(
                card_resp.response.rect,
                egui::Id::new(("bind-pick-card", page.page_id.as_str())),
                egui::Sense::hover(),
            )
            .on_hover_text(hover);
        }
    }

    /// Confirm: bind the effective selection as one group
    /// (the drawer's group shape — plain inserts, no
    /// replacement pass), refresh the unit so the restored
    /// light reads fresh rows, and return to the light.
    pub(super) fn confirm_bind_pick(&mut self) {
        let Some(PickState::Bind {
            light,
            home_page,
            lang,
            anchor,
            selected,
            bindings,
            ..
        }) = self.pick.take()
        else {
            return;
        };
        let effective: Vec<String> = if selected.is_empty() {
            anchor.into_iter().collect()
        } else {
            selected
        };
        let (own, blocks, wall) = self.bind_pick_stock(&light, &lang);
        let pages: Vec<DrawerPageRef> = own
            .into_iter()
            .chain(blocks.into_iter().flat_map(|(_, pages)| pages))
            .chain(wall)
            .filter(|p| {
                effective.contains(&p.page_id)
                    && bind_pick_page_state(&bindings, &light, &lang, p)
                        == BindPickPageState::Selectable
            })
            .collect();
        if !pages.is_empty() {
            self.apply_bind_pick_pages(&light, &pages);
            self.reload_unit_detail_if_open(&light.unit_id);
            self.changed(Change::Units);
        }
        self.finish_bind_pick(light, home_page);
    }

    /// The group write itself: one insert per page through
    /// the page-bindings route — cross-unit pages name their
    /// page by entity id, same-unit pages bind by (version,
    /// slot) exactly as the single-bind route posts them —
    /// and ONE undo entry covering every row the batch
    /// minted (the before/after id diff, the cross bind's
    /// own bookkeeping widened to the batch).
    fn apply_bind_pick_pages(&mut self, light: &LightState, pages: &[DrawerPageRef]) {
        let unit_id = light.unit_id.clone();
        let from_version_id = s(&light.version, "id");
        let from_slot = light.slot as i64;
        let before_ids: Vec<String> = self
            .fetch_page_bindings(&unit_id)
            .map(|rows| rows.iter().map(|b| s(b, "id")).collect())
            .unwrap_or_default();
        let mut landed = 0usize;
        let mut first_error = String::new();
        for page in pages {
            let mut body = json!({
                "from_version_id": from_version_id,
                "from_slot": from_slot,
                "to_version_id": page.version_id,
                "to_slot": page.slot as i64,
            });
            if page.unit_id != unit_id {
                body["to_page_id"] = json!(page.page_id);
            }
            match self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/page-bindings"),
                Some(body),
            ) {
                Ok(_) => landed += 1,
                Err(error) => {
                    if first_error.is_empty() {
                        first_error = error;
                    }
                }
            }
        }
        if landed > 0 {
            if let Ok(rows) = self.fetch_page_bindings(&unit_id) {
                let added_ids: Vec<String> = rows
                    .iter()
                    .filter(|b| {
                        !before_ids.contains(&s(b, "id"))
                            && s(b, "from_version_id") == from_version_id
                            && i(b, "from_slot") == from_slot
                    })
                    .map(|b| s(b, "id"))
                    .collect();
                if !added_ids.is_empty() {
                    self.push_undo(
                        tr("页面绑定").to_string(),
                        UndoAction::PageBindings {
                            unit_id: unit_id.clone(),
                            removed: Vec::new(),
                            added_ids,
                        },
                    );
                }
            }
        }
        let failed = pages.len() - landed;
        if pages.len() == 1 && landed == 1 {
            let page = &pages[0];
            self.msg = if page.unit_id == unit_id {
                craft_i18n::fmt(
                    tr("已绑定：第 {from} 页 · {lang} ↔ 第 {to} 页。"),
                    &[
                        ("from", (from_slot + 1).to_string().as_str()),
                        ("lang", &lang_display_name(&page.lang)),
                        ("to", (page.slot + 1).to_string().as_str()),
                    ],
                )
            } else {
                craft_i18n::fmt(
                    tr("已绑定：第 {from} 页 · {lang} ↔ 第 {to} 页（{unit}）。"),
                    &[
                        ("from", (from_slot + 1).to_string().as_str()),
                        ("lang", &lang_display_name(&page.lang)),
                        ("to", (page.slot + 1).to_string().as_str()),
                        ("unit", page.unit_name.as_str()),
                    ],
                )
            };
        } else if failed == 0 {
            self.msg = craft_i18n::fmt(
                tr("已绑定 {n} 页到当前页。"),
                &[("n", landed.to_string().as_str())],
            );
        } else if landed > 0 {
            self.msg = craft_i18n::fmt(
                tr("已绑定 {n} 页，{failed} 页失败。"),
                &[
                    ("n", landed.to_string().as_str()),
                    ("failed", failed.to_string().as_str()),
                ],
            );
        } else {
            self.msg = craft_i18n::fmt(
                tr("绑定失败：{error}"),
                &[("error", first_error.as_str())],
            );
        }
    }

    /// Cancel: no write, straight back to the light.
    pub(super) fn cancel_bind_pick(&mut self) {
        let Some(PickState::Bind {
            light, home_page, ..
        }) = self.pick.take()
        else {
            return;
        };
        self.finish_bind_pick(light, home_page);
    }

    /// The shared return: refresh the light's bindings (a
    /// confirm's new rows show in the module at once), go
    /// back to the page the light was opened over, and put
    /// the light back — every host that rendered it before
    /// the jump renders it again, because page, stacks and
    /// overlays are exactly the pre-jump state.
    fn finish_bind_pick(&mut self, mut light: LightState, home_page: Page) {
        self.refresh_light_bindings(&mut light);
        self.page = home_page;
        self.overlays
            .retain(|o| !matches!(o, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(light));
    }

    /// Enter the #31 bind pick from a module's 绑定 button
    /// (user ruling 2026-12-01, superseding the 19:06 jump
    /// for this entry): the pick lives on the subject unit's
    /// own detail frame — pushed when the light was opened
    /// elsewhere, reused when it already stands there — with
    /// the frame's line switched to the module's language,
    /// whose latest published version's strip in 版本管理 is
    /// the pick face (click-pick + drag-bind, see
    /// content_history.rs / content_detail.rs). Returns the
    /// light when the entry is refused (the frame would not
    /// open: a lazy page still splitting, an import in
    /// flight) so the caller can simply stay in the light;
    /// None once the pick is live.
    pub(super) fn start_bind31_pick(
        &mut self,
        light: LightState,
        lang: String,
        lang_name: String,
    ) -> Option<LightState> {
        let home_page = self.page;
        let unit_id = light.unit_id.clone();
        self.bind_drawer = None;
        let mut pushed_frame = false;
        let framed = matches!(
            self.content.stack.top(),
            ContentFrame::Unit(st) if st.unit_id == unit_id
        );
        if !framed {
            self.push_unit_detail(&unit_id);
            pushed_frame = true;
            if !matches!(
                self.content.stack.top(),
                ContentFrame::Unit(st) if st.unit_id == unit_id
            ) {
                self.msg = tr("无法打开该内容块详情，绑定未开始").to_string();
                return Some(light);
            }
        }
        let bindings = light.bindings.clone();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                let target_rend = rendition_rows(&st.detail)
                    .iter()
                    .find(|r| lang_code_of(&r.lang) == lang_code_of(&lang))
                    .map(|r| r.rendition_id.clone());
                if let Some(rid) = target_rend {
                    st.selected_rendition = Some(rid);
                    st.selected_version = None;
                    st.selected_working_card = false;
                    st.selected_page = None;
                    st.page_anchor = None;
                    st.page_sel.clear();
                    st.bind_pick = None;
                    st.bind_panel = None;
                }
            }
        }
        self.pick = Some(PickState::Bind31 {
            light,
            home_page,
            lang,
            lang_name,
            anchor: None,
            selected: Vec::new(),
            bindings,
            pushed_frame,
            press: None,
            anchor_rect: None,
        });
        self.page = Page::Content;
        None
    }

    /// Confirm the #31 click-pick: the effective selection
    /// binds to the stashed light's current page as one
    /// group — the same write shape as the #30 pick's
    /// confirm (plain inserts, one undo entry), restricted
    /// to the subject unit's own target-language version,
    /// which is the only stock the #31 face offers.
    pub(super) fn confirm_bind31_pick(&mut self) {
        let Some(PickState::Bind31 {
            light,
            home_page,
            lang,
            anchor,
            selected,
            bindings,
            pushed_frame,
            ..
        }) = self.pick.take()
        else {
            return;
        };
        let effective: Vec<String> = if selected.is_empty() {
            anchor.into_iter().collect()
        } else {
            selected
        };
        let mut pages: Vec<DrawerPageRef> = Vec::new();
        if let Some(target) = light.targets.iter().find(|t| t.lang == lang) {
            let version_id = s(&target.version, "id");
            let page_rows = target
                .version
                .get("pages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (slot, page) in page_rows.iter().enumerate() {
                let page_id = s(page, "id");
                let key = if page_id.is_empty() {
                    format!("{version_id}#{slot}")
                } else {
                    page_id
                };
                if !effective.contains(&key) {
                    continue;
                }
                let page_ref = DrawerPageRef {
                    unit_id: light.unit_id.clone(),
                    unit_name: String::new(),
                    version_id: version_id.clone(),
                    slot,
                    page_id: key,
                    lang: lang.clone(),
                    title: page_title(&target.version, slot),
                    desc: page_desc(&target.version, slot),
                    wall: false,
                };
                if bind_pick_page_state(&bindings, &light, &lang, &page_ref)
                    == BindPickPageState::Selectable
                {
                    pages.push(page_ref);
                }
            }
        }
        if !pages.is_empty() {
            self.apply_bind_pick_pages(&light, &pages);
            self.reload_unit_detail_if_open(&light.unit_id);
            self.changed(Change::Units);
        }
        self.finish_bind31_pick(light, home_page, pushed_frame);
    }

    /// Cancel: no write, straight back to the light.
    pub(super) fn cancel_bind31_pick(&mut self) {
        let Some(PickState::Bind31 {
            light,
            home_page,
            pushed_frame,
            ..
        }) = self.pick.take()
        else {
            return;
        };
        self.finish_bind31_pick(light, home_page, pushed_frame);
    }

    /// The Bind31 return: like finish_bind_pick, plus the
    /// frame bookkeeping — a frame this entry pushed is
    /// popped again when it still stands on top, so the
    /// return lands exactly where the light was opened.
    fn finish_bind31_pick(
        &mut self,
        mut light: LightState,
        home_page: Page,
        pushed_frame: bool,
    ) {
        self.refresh_light_bindings(&mut light);
        if pushed_frame
            && matches!(
                self.content.stack.top(),
                ContentFrame::Unit(st) if st.unit_id == light.unit_id
            )
        {
            self.content.stack.pop();
        }
        self.page = home_page;
        self.overlays
            .retain(|o| !matches!(o, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(light));
    }
}
