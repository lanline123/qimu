//! #105 状态：LightState 家族、打开入口与语言模块派生。

use super::*;

/// One page of the light's sequence (#406 convergence,
/// user ruling 2026-12-01: one #406, the content-side form):
/// the page's own version payload plus its slot in it. The
/// version rides whole so the note editor's full-array save
/// and the stage render read exactly what the unit-side
/// light reads today; a page whose version payload could
/// not be resolved carries a minimal `{id}` placeholder —
/// the stage still renders by (id, slot) and the note falls
/// back to `note`, read-only (the #212 uncovered rule).
#[derive(Clone)]
pub(crate) struct LightPage {
    pub version: Value,
    pub slot: usize,
    /// The note text captured when the sequence was built:
    /// the display fallback for pages whose version carries
    /// no full scripts array (deck pages resolved from a
    /// payload that kept only the flattened note).
    pub note: String,
}

/// Where the light was opened from. Deck: a showroom
/// deck's page sequence — the deck frame stays beneath,
/// paging writes its selected page back live, and the
/// stage's present door speaks for the whole deck.
/// (The legacy Unit context retired with the old object
/// face, retire batch 5: a module page's light is the
/// Canon context below.)
#[derive(Clone)]
pub(crate) enum LightCtx {
    Deck {
        item: Value,
    },
    /// Canon: a canonical module version's language group
    /// (line VM, VG item 20 — the #105 half of the UD
    /// stop-point): the sequence is that group's pages,
    /// each a canonical page entity. The stage renders
    /// through local_stage_image's canonical leg (module
    /// version id + group slot, the unified language
    /// resolution), the note save base rides `canon_notes`
    /// on the state. There is no unit frame and no bind
    /// targets; the language rail reads the version's own
    /// page groups (`canon_groups`) — one module per
    /// language, the switch button swapping the stage's
    /// group in place (the canonical counterpart of the
    /// legacy rail, user report 2026-12-11).
    Canon,
}

/// The page sequence of a single version, in slot order —
/// the Unit / Plain construction: every page of the version,
/// each carrying the version payload and its own note.
pub(crate) fn light_pages_of(version: &Value) -> Vec<LightPage> {
    let total = i(version, "page_count").max(0) as usize;
    (0..total)
        .map(|slot| LightPage {
            version: version.clone(),
            slot,
            note: page_note(version, slot),
        })
        .collect()
}

#[derive(Clone)]
pub(crate) struct LightState {
    pub unit_id: String,
    pub version: Value,
    pub slot: usize,
    /// The page sequence this light pages through, and the
    /// current page's position in it. `version` / `slot`
    /// above are the current page's own pair, re-synced from
    /// `pages[index]` on every page change (sync_light_page),
    /// so every existing reader of the pair keeps working.
    pub pages: Vec<LightPage>,
    pub index: usize,
    pub ctx: LightCtx,
    /// #406 note inline edit (user ruling 2026-11-30): the
    /// edit buffer while the note box is being edited in
    /// place; None renders the note itself. Focus loss
    /// commits through save_light_note (full scripts array
    /// PUT, never a version bump); Esc cancels — the
    /// overlay Esc routing cancels an active edit before
    /// it would close the light view.
    pub note_edit: Option<String>,
    /// One-shot focus request for the note editor (the
    /// renum_focus / idx_edit_focus pattern).
    pub note_edit_focus: bool,
    /// #406 dual-track notes (org mode, user ruling
    /// 2026-11-30): which track the note box shows — the
    /// official script (read-only in org mode) or the
    /// personal note. Meaningful only while an organization
    /// session is attached; outside org mode the box is the
    /// single official note, edited as before.
    pub note_mine: bool,
    /// The personal note loaded for (version, slot); None =
    /// none stored on this machine. While none exists, the
    /// mine track displays the official text as its base.
    pub my_note: Option<String>,
    /// The (version id, slot) `my_note` was loaded for; a
    /// mismatch reloads it (page and version switches reuse
    /// this same LightState).
    pub my_note_key: Option<(String, usize)>,
    /// The canonical note-save base (line VM): for a Canon
    /// light, each sequence page's canonical page entity
    /// (id + standing meta), keyed (module version id,
    /// group slot) exactly as SrPresentState keys its
    /// canon_notes — a note edit writes the entity's
    /// notes_text through PUT /v1/module-pages/{id} (the
    /// notes view's canonical save shape). Empty for every
    /// other context.
    pub canon_notes: std::collections::HashMap<(String, usize), CanonNoteRef>,
    /// The canonical version's language groups (Canon
    /// lights only): every group the version holds, with
    /// its pages' titles/descriptions for the rail cards,
    /// read at open from the version detail + one pages
    /// read per group. Empty for every other context.
    pub canon_groups: Vec<CanonGroup>,
    /// The current page's own language, resolved when the
    /// light was opened (from the unit detail's rendition
    /// rows). The language modules exclude it; lights over
    /// their own unit frame re-derive it from the frame every
    /// frame and ignore this copy, but a Plain light has no
    /// frame — this is its only source. Empty = unknown.
    pub cur_lang: String,
    /// The language the #105 stage is switched to, away
    /// from the page's own (user ruling 2026-12-01; switch
    /// button, user ruling 2026-12-02):
    /// while set, the stage pages through that language's
    /// version instead of the page's own, and the rail's
    /// modules are derived from the stage version — so the
    /// page's own language joins the modules with its
    /// standard candidate cards. Moved only by a module's
    /// switch button.
    /// View-local state of this light only, never persisted;
    /// None = the page's own language is on stage.
    /// `cur_lang` above stays the record of the page's own
    /// language (set at open, never rewritten), which is
    /// what a swap back compares to.
    pub main_lang: Option<String>,
    /// The add-language panel under the sidebar's 语言 header
    /// is expanded (language module phase 1). An inline
    /// expansion, not a floating popup: it lives inside the
    /// scrolling rail, so no popup positioning or Esc
    /// interplay arises — the overlay Esc routing closes the
    /// panel before it would close the light (see main.rs).
    pub lang_menu_open: bool,
    /// The add-language panel's custom-name input buffer.
    pub lang_input: String,
    /// The rail cards' selection (user ruling 2026-12-15:
    /// a rail card's single click SELECTS, its double
    /// click performs the stage switch the single click
    /// used to): reference ids in click order plus the
    /// range anchor, the shared wall selection model's
    /// pair (apply_wall_select). The display order the
    /// range walks is the rail's own — language modules
    /// in rail order, slots within — so a Shift range may
    /// cross language modules. Cleared when the stage
    /// swaps group (the selected cards leave the rail)
    /// and on a blank rail click. Canon lights only.
    pub rail_selected: Vec<String>,
    pub rail_anchor: Option<String>,
    /// The rail card drag in flight (reorder within its
    /// language group, or move into another rail group),
    /// armed on drag start and resolved on release in
    /// the rail render, the #31 page wall's shape.
    pub rail_drag: Option<RailDrag>,
}

/// One rail card drag: the dragged reference, the
/// language group it started in (its code as the rail
/// names it), and the ghost's grip/size/title.
#[derive(Clone)]
pub(crate) struct RailDrag {
    pub reference_id: String,
    pub from_code: String,
    /// The shared card-drag seat (line B): the whole
    /// dragged set in rail display order (S5 batch drag
    /// -- the rail selection when the pressed card stands
    /// in it, else the pressed card alone), the ghost's
    /// title / grip / size, and the site-wide 0.25s
    /// long-press gate.
    pub seat: CardDragSeat,
}

/// One language group of a canonical module version, as
/// the #105 rail reads it: the group's language code and
/// its page rows in group order. The rows ride whole
/// (reference id, group id, entity fields — the pages
/// read's own shape) because the rail's gestures act on
/// references: selection, the insertion seam's anchors,
/// drag reorder and cross-group move all name
/// reference ids, never slots (user ruling 2026-12-15).
/// The rail builds one module per group (plus the
/// global list's languages the version holds no group
/// for).
#[derive(Clone)]
pub(crate) struct CanonGroup {
    pub language: String,
    /// The group's own id, carried beside its rows so
    /// an empty group is still a paste landing (user
    /// ruling 2026-12-15: empty lists seat seam 0) —
    /// the first row's group_id cannot name a group
    /// with no rows.
    pub group_id: String,
    pub pages: Vec<crate::content_detail::CanonicalPage>,
}

/// One language module of the #105 sidebar (language module
/// phase 1, PLAN §3.1): a language of the global list (or a
/// target language the list does not name), its display name,
/// and the block's latest version in that language when one
/// exists — None is the module's 尚无此语言版本 state.
pub(crate) struct LangModule {
    pub code: String,
    pub name: String,
    pub target: Option<LangTarget>,
}

/// One language module's target: the canonical version's
/// group in that language, carried in the synthetic
/// version-row shape the rail renders (id = the module
/// version, page_count + per-page title/desc from the
/// group inventory).
#[derive(Clone)]
pub(crate) struct LangTarget {
    pub lang: String,
    pub version: Value,
}

impl LightState {
    /// The current page of the sequence, if any.
    pub(crate) fn cur_page(&self) -> Option<&LightPage> {
        self.pages.get(self.index)
    }

    /// Move the current page to `index` (clamped) and re-sync
    /// the `version` / `slot` pair from it. Returns the new
    /// index. Every page change in light_ui goes through
    /// here, so the pair can never drift from the sequence.
    pub(crate) fn sync_to(&mut self, index: usize) -> usize {
        if self.pages.is_empty() {
            self.index = 0;
            return 0;
        }
        self.index = index.min(self.pages.len() - 1);
        let page = &self.pages[self.index];
        self.version = page.version.clone();
        self.slot = page.slot;
        self.index
    }
}

impl App {
    /// Open #105 over a canonical module version's page
    /// group (line VM, VG item 20): the construction the
    /// sequence doors (the thumbnails wall's and the
    /// normal view rail's double-click) fall back to when
    /// the held legacy context does not cover the page's
    /// version id — a module version id is exactly that
    /// case, and the legacy context can never cover it
    /// (its payloads are the old model's). The reads are
    /// the canonical faces' own: the version detail for
    /// the module / number, then the pages read in the
    /// content-language preference, resolved along the
    /// base-language chain by the route — the group the
    /// faces present. The light's sequence is that group
    /// alone (the Plain construction's shape: the clicked
    /// page's version whole, landing on its own slot),
    /// each page carrying its entity's note as the
    /// sequence note and its canonical save base in
    /// `canon_notes`. The version payload the light rides
    /// is a synthetic row in the shape the light's
    /// readers consume (id / page_count / lang / semver /
    /// per-page title+desc for the stage's fallback face);
    /// it deliberately carries NO scripts array (the note
    /// editor's canonical gate reads `canon_notes`, never
    /// the legacy full-array path) and NO page ids in its
    /// page rows (the historical-variants loader keys off
    /// them and belongs to the legacy page tables).
    /// Returns false when the id is not a canonical module
    /// version in this library, a read fails, the group is
    /// empty, or the slot names no page of the group —
    /// the caller then keeps its standing not-ready
    /// report instead of opening a hollow light.
    pub(crate) fn open_canonical_light(&mut self, version_id: &str, slot: usize) -> bool {
        self.open_canonical_light_for_language(version_id, slot, None)
    }

    pub(crate) fn open_canonical_light_for_language(
        &mut self, version_id: &str, slot: usize, language: Option<&str>,
    ) -> bool {
        let Ok(detail) = self.call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
        else {
            return false;
        };
        let version_row = &detail["version"];
        if s(version_row, "id") != version_id {
            return false;
        }
        // A trashed version never opens in the light (line
        // XT-7, gap G12): the bin's previews are read-only
        // by construction, and this constructor is the one
        // door every #105 / #106 landing over a canonical
        // version passes through — a version in the bin
        // keeps its data readable through the version
        // channels, but no light (and so no editor) stands
        // over it.
        if version_row.get("trashed_ms").is_some_and(|v| !v.is_null()) {
            return false;
        }
        let module_id = s(version_row, "module_id");
        let module_name = s(&detail["module"], "name");
        let number = version_row
            .get("number")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let requested = language.map(str::to_owned).unwrap_or_else(|| self.pref_lang());
        let Ok(resp) = self.call_work(
            "GET",
            &format!("/v1/module-versions/{version_id}/pages?language={requested}"),
            None,
        ) else {
            return false;
        };
        let (resolved, _fallback, pages) = crate::content_detail::canonical_pages_from(&resp);
        if pages.is_empty() || slot >= pages.len() {
            return false;
        }
        // The rail's group inventory: every language group
        // the version holds (the detail's `languages`), each
        // with its pages' titles for the module cards. The
        // stage group reuses the read above; other groups
        // read their own pages by exact language — the
        // route resolves along the fallback chain, so a
        // group whose read lands on another language is
        // dropped rather than mislabelled. A failed read
        // keeps the group with no cards (its page count
        // still rides the detail's page_counts in the
        // status line through the module target below).
        let mut canon_groups: Vec<CanonGroup> = Vec::new();
        if let Some(langs) = detail.get("languages").and_then(Value::as_array) {
            for row in langs {
                let language = s(row, "language");
                if language.is_empty()
                    || canon_groups.iter().any(|g| g.language == language)
                {
                    continue;
                }
                let group_pages: Vec<crate::content_detail::CanonicalPage> =
                    if language == resolved {
                    pages.clone()
                } else {
                    match self.call_work(
                        "GET",
                        &format!(
                            "/v1/module-versions/{version_id}/pages?language={language}"
                        ),
                        None,
                    ) {
                        Ok(resp) => {
                            let (landed, _fb, group) =
                                crate::content_detail::canonical_pages_from(&resp);
                            if landed == language {
                                group
                            } else {
                                Vec::new()
                            }
                        }
                        Err(_) => Vec::new(),
                    }
                };
                canon_groups.push(CanonGroup {
                    language,
                    group_id: s(row, "page_group_id"),
                    pages: group_pages,
                });
            }
        }
        if !canon_groups.iter().any(|g| g.language == resolved) {
            canon_groups.push(CanonGroup {
                language: resolved.clone(),
                group_id: pages
                    .first()
                    .map(|p| p.group_id.clone())
                    .unwrap_or_default(),
                pages: pages.clone(),
            });
        }
        let version = json!({
            "id": version_id,
            "page_count": pages.len() as i64,
            "lang": resolved.clone(),
            "semver": number,
            "module_name": module_name,
            "pages": pages
                .iter()
                .map(|p| json!({ "title": p.title, "desc": p.description }))
                .collect::<Vec<_>>(),
        });
        let mut canon_notes: std::collections::HashMap<(String, usize), CanonNoteRef> =
            std::collections::HashMap::new();
        let light_pages: Vec<LightPage> = pages
            .iter()
            .enumerate()
            .map(|(at, p)| {
                canon_notes.insert(
                    (version_id.to_string(), at),
                    CanonNoteRef {
                        page_id: p.id.clone(),
                        reference_id: p.reference_id.clone(),
                        content_hash: p.content_hash.clone(),
                        title: p.title.clone(),
                        description: p.description.clone(),
                    },
                );
                LightPage {
                    version: version.clone(),
                    slot: at,
                    note: p.notes_text.clone(),
                }
            })
            .collect();
        let light = LightState {
            unit_id: module_id,
            version,
            slot,
            pages: light_pages,
            index: slot,
            ctx: LightCtx::Canon,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            canon_notes,
            canon_groups,
            cur_lang: resolved,
            main_lang: None,
            lang_menu_open: false,
            lang_input: String::new(),
            rail_selected: Vec::new(),
            rail_anchor: None,
            rail_drag: None,
        };
        self.overlays
            .retain(|overlay| !matches!(overlay, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(light));
        true
    }

    /// Swap a Canon light's stage to another language
    /// group of the same version (the rail switch button
    /// and its module cards): the sequence rebuilds from
    /// that group's pages, landing on `landing` clamped to
    /// the group's list — the position is the only
    /// correspondence a swap keeps. View-local: the global
    /// content-language preference never moves. A read
    /// that lands on a different language (the group is
    /// gone) refuses with the standing words and leaves
    /// the light untouched.
    pub(crate) fn switch_canonical_light_group(
        &mut self,
        light: &mut LightState,
        code: &str,
        landing: usize,
    ) {
        if !matches!(light.ctx, LightCtx::Canon) {
            return;
        }
        let version_id = s(&light.version, "id");
        let Ok(resp) = self.call_work(
            "GET",
            &format!("/v1/module-versions/{version_id}/pages?language={code}"),
            None,
        ) else {
            self.msg = tr("尚无此语言版本，无法切换").to_string();
            return;
        };
        let (resolved, _fallback, pages) =
            crate::content_detail::canonical_pages_from(&resp);
        if resolved != code || pages.is_empty() {
            self.msg = tr("尚无此语言版本，无法切换").to_string();
            return;
        }
        let module_name = s(&light.version, "module_name");
        let number = s(&light.version, "semver");
        let version = json!({
            "id": version_id,
            "page_count": pages.len() as i64,
            "lang": resolved.clone(),
            "semver": number,
            "module_name": module_name,
            "pages": pages
                .iter()
                .map(|pg| json!({ "title": pg.title, "desc": pg.description }))
                .collect::<Vec<_>>(),
        });
        let mut canon_notes: std::collections::HashMap<(String, usize), CanonNoteRef> =
            std::collections::HashMap::new();
        light.pages = pages
            .iter()
            .enumerate()
            .map(|(at, pg)| {
                canon_notes.insert(
                    (version_id.clone(), at),
                    CanonNoteRef {
                        page_id: pg.id.clone(),
                        reference_id: pg.reference_id.clone(),
                        content_hash: pg.content_hash.clone(),
                        title: pg.title.clone(),
                        description: pg.description.clone(),
                    },
                );
                LightPage {
                    version: version.clone(),
                    slot: at,
                    note: pg.notes_text.clone(),
                }
            })
            .collect();
        light.canon_notes = canon_notes;
        // Keep the rail inventory honest for the group just
        // landed on (its titles may have moved since open).
        if let Some(group) = light
            .canon_groups
            .iter_mut()
            .find(|g| g.language == resolved)
        {
            group.pages = pages.clone();
        }
        let home = {
            let c = lang_code_of(&light.cur_lang);
            if c.is_empty() {
                "zh".to_string()
            } else {
                c
            }
        };
        light.main_lang = if code == home {
            None
        } else {
            Some(code.to_string())
        };
        let landing = landing.min(pages.len() - 1);
        light.sync_to(landing);
        // The swap moves the selected cards' group onto
        // the stage and another group into the rail: the
        // rail selection (and any drag) belongs to the
        // old display set and clears with it, the
        // language-rebuild caliber.
        light.rail_selected.clear();
        light.rail_anchor = None;
        light.rail_drag = None;
    }

    /// Re-read a Canon light's whole rail inventory and
    /// stage sequence after a rail data operation
    /// (reorder / cross-group move / paste into a rail
    /// group): every group's rows re-read by exact
    /// language, the stage rebuilds on its standing
    /// language and slot (clamped). The selection clears
    /// — reference ids it named may have been consumed
    /// by a move — and the drag ends. A group whose read
    /// lands elsewhere keeps its standing rows rather
    /// than mislabelling.
    pub(crate) fn refresh_canonical_light(&mut self, light: &mut LightState) {
        if !matches!(light.ctx, LightCtx::Canon) {
            return;
        }
        let version_id = s(&light.version, "id");
        let stage_lang = s(&light.version, "lang");
        let stage_slot = light.slot;
        let mut groups: Vec<CanonGroup> = Vec::new();
        if let Ok(detail) =
            self.call_work("GET", &format!("/v1/module-versions/{version_id}"), None)
        {
            if let Some(langs) = detail.get("languages").and_then(Value::as_array) {
                for row in langs {
                    let language = s(row, "language");
                    if language.is_empty()
                        || groups.iter().any(|g| g.language == language)
                    {
                        continue;
                    }
                    let pages = match self.call_work(
                        "GET",
                        &format!(
                            "/v1/module-versions/{version_id}/pages?language={language}"
                        ),
                        None,
                    ) {
                        Ok(resp) => {
                            let (landed, _fb, rows) =
                                crate::content_detail::canonical_pages_from(&resp);
                            if landed == language {
                                rows
                            } else {
                                light
                                    .canon_groups
                                    .iter()
                                    .find(|g| g.language == language)
                                    .map(|g| g.pages.clone())
                                    .unwrap_or_default()
                            }
                        }
                        Err(_) => light
                            .canon_groups
                            .iter()
                            .find(|g| g.language == language)
                            .map(|g| g.pages.clone())
                            .unwrap_or_default(),
                    };
                    groups.push(CanonGroup {
                        group_id: s(row, "page_group_id"),
                        language,
                        pages,
                    });
                }
            }
        }
        if !groups.is_empty() {
            light.canon_groups = groups;
        }
        light.rail_selected.clear();
        light.rail_anchor = None;
        light.rail_drag = None;
        if !stage_lang.is_empty() {
            // Rebuild the stage sequence on its standing
            // group (a cut-paste out of it, or a move,
            // changes its rows under the light).
            let main_lang = light.main_lang.clone();
            self.switch_canonical_light_group(light, &stage_lang, stage_slot);
            light.main_lang = main_lang;
        }
    }

    /// The Canon light when it is the TOPMOST overlay —
    /// the face keyboard and bottom-bar seats resolve
    /// against (#105 above #31 above #30): a modal above
    /// the light takes the keys, and the face beneath
    /// never receives them through it.
    pub(crate) fn canon_light_topmost(&self) -> Option<&LightState> {
        match self.overlays.last() {
            Some(Overlay::Light(l)) if matches!(l.ctx, LightCtx::Canon) => {
                Some(l)
            }
            _ => None,
        }
    }

    /// The rail selection's effective set (the shared
    /// selection model: a plain click stands in the
    /// anchor alone) — the one read every rail consumer
    /// (card stroke, copy/cut, delete, translate) spends.
    pub(crate) fn light_rail_effective_selection(
        light: &LightState,
    ) -> Vec<String> {
        effective_selection(&light.rail_anchor, &light.rail_selected)
    }

    /// The rail selection as a Delete context: (all rail
    /// pages for the history enrichment, selected
    /// reference ids in rail display order), or None
    /// when no Canon light tops the stack or nothing is
    /// selected. The Delete key and the bottom bar spend
    /// this one resolution.
    pub(crate) fn light_rail_delete_ctx(
        &self,
    ) -> Option<(Vec<crate::content_detail::CanonicalPage>, Vec<String>)> {
        let light = self.canon_light_topmost()?;
        let selected = Self::light_rail_effective_selection(light);
        if selected.is_empty() {
            return None;
        }
        let mut pages = Vec::new();
        let mut ids = Vec::new();
        for group in &light.canon_groups {
            for page in &group.pages {
                if selected.contains(&page.reference_id) {
                    ids.push(page.reference_id.clone());
                }
                pages.push(page.clone());
            }
        }
        if ids.is_empty() {
            return None;
        }
        Some((pages, ids))
    }

    /// The #105 rail list identity of one language
    /// group: Other + light:{version}:{code} — the seam
    /// and card targets the rail activates name the
    /// group by its version and language, the identity
    /// that survives the group's rows reordering.
    pub(crate) fn light_rail_list_id(
        version_id: &str,
        code: &str,
    ) -> crate::page_ref_state::ListId {
        crate::page_ref_state::ListId::light_rail(version_id, code)
    }

    /// The rail selection as a clipboard payload (the
    /// copy/cut chords while a Canon light stands):
    /// items in rail display order, source the first
    /// selected card's group list. None when no Canon
    /// light is open or nothing is selected.
    pub(crate) fn light_rail_clip_source(
        &self,
    ) -> Option<(Vec<crate::page_ref_state::ClipItem>, crate::page_ref_state::ListId)>
    {
        let light = self.canon_light_topmost()?;
        let selected = Self::light_rail_effective_selection(light);
        if selected.is_empty() {
            return None;
        }
        let version_id = s(&light.version, "id");
        let mut items = Vec::new();
        let mut source = None;
        for group in &light.canon_groups {
            for page in &group.pages {
                if selected.contains(&page.reference_id) {
                    if source.is_none() {
                        source = Some(Self::light_rail_list_id(
                            &version_id,
                            &lang_code_of(&group.language),
                        ));
                    }
                    items.push(crate::page_ref_state::ClipItem {
                        reference_id: page.reference_id.clone(),
                        page_id: page.id.clone(),
                    });
                }
            }
        }
        if items.is_empty() {
            return None;
        }
        Some((items, source?))
    }

    /// Ctrl+V while a Canon light stands and the active
    /// target is a rail seam/card: paste into that
    /// language group at the seam (the unified service's
    /// copy/move anchor — cross-group insertion is its
    /// standing capability), then re-read the light.
    /// Returns true when the chord was this seat's.
    pub(crate) fn light_rail_paste_key(&mut self) -> bool {
        use crate::page_ref_state::ActivationTarget;
        let target_list = match self.page_ref.target.current() {
            ActivationTarget::Seam(anchor) => anchor.list.clone(),
            ActivationTarget::Card(card) => card.list.clone(),
            ActivationTarget::None => return false,
        };
        if !target_list.key.starts_with("light:") {
            return false;
        }
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Canon)))
        else {
            return false;
        };
        let Overlay::Light(mut light) = self.overlays.remove(pos) else {
            return false;
        };
        let version_id = s(&light.version, "id");
        // Resolve the target group from the list key's
        // language code against the rail inventory.
        let code = target_list
            .key
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_string();
        let group = light
            .canon_groups
            .iter()
            .find(|g| lang_code_of(&g.language) == code)
            .cloned();
        let result = match group {
            Some(group) => {
                let group_id = if group.group_id.is_empty() {
                    group
                        .pages
                        .first()
                        .map(|p| p.group_id.clone())
                        .unwrap_or_default()
                } else {
                    group.group_id.clone()
                };
                if group_id.is_empty() {
                    Err("目标语言组不存在，无法粘贴".to_string())
                } else {
                    self.page_ref_paste(
                        &group_id,
                        &group.pages,
                        &version_id,
                        &group.language,
                    )
                }
            }
            None => Err("激活的插入位置不属于当前页面组".to_string()),
        };
        match result {
            Ok(msg) => {
                self.say(msg);
                self.refresh_canonical_light(&mut light);
            }
            Err(e) => self.say(format!("粘贴失败：{e}")),
        }
        self.overlays.insert(pos, Overlay::Light(light));
        true
    }

    /// The global content-language list as (code, name)
    /// pairs, in list order: the loaded options, or the
    /// zh/en/ja fallback bind_lang_codes uses before the
    /// list has loaded.
    pub(crate) fn content_language_pairs(&self) -> Vec<(String, String)> {
        if self.lang_options.is_empty() {
            ["zh", "en", "ja"]
                .iter()
                .map(|c| (c.to_string(), lang_display_name(c)))
                .collect()
        } else {
            self.lang_options.clone()
        }
    }

    /// The name one language wears on a card (user ruling
    /// 2026-12-03: names, not codes): resolved from the
    /// global language list itself — the (code, name) pairs
    /// of content_language_pairs, the one list the #105
    /// modules and the settings language manager read — so
    /// a language added to or renamed in the list shows
    /// under its list name, never a built-in table's. A
    /// code the list does not carry renders through the
    /// one display-name helper (user ruling 2026-12-07
    /// 13:24): its localized name, and only a code the
    /// name table does not know renders as the code
    /// itself. Display only: the stored language strings
    /// and every grouping stay codes.
    pub(crate) fn lang_list_name(&self, lang: &str) -> String {
        let code = lang_code_of(lang);
        if code.is_empty() {
            return lang.to_string();
        }
        self.content_language_pairs()
            .into_iter()
            .find(|(c, _)| c == &code)
            .map(|(_, name)| name)
            .unwrap_or_else(|| lang_display_name(&code))
    }

    /// The global language list's codes in list order —
    /// the priority order every display resolution walks
    /// (language priority, user ruling 2026-12-02): index 0
    /// is the primary language.
    pub(crate) fn lang_priority_codes(&self) -> Vec<String> {
        self.content_language_pairs()
            .into_iter()
            .map(|(code, _)| code)
            .collect()
    }

    /// Resolve one object's display name for a language
    /// context (names-by-language, user ruling 2026-12-04):
    /// the payload may carry a `names` map (lang code ->
    /// name, present only for languages that have one);
    /// resolution walks the context language's slot first,
    /// then the global preference's slot (the
    /// content-language preference), and falls back to the scalar base
    /// field — the object's standing name — when neither
    /// slot carries a name. `lang` None means the surface
    /// has no switched context: the preference slot and
    /// the base field decide, in that order.
    ///
    /// The fallback slot follows the PREFERENCE, not the
    /// base-language chain and not the content list's head
    /// (line L2, closing line L1's leftover): a name is read
    /// in the language the user asked to read -- the
    /// preference is the system's one requested language --
    /// while the base chain is the fallback order for
    /// version page-group resolution (spec SS3), a mechanism
    /// name maps do not participate in (and whose order the
    /// client draw seats do not hold). Before line L1 the
    /// list head WAS the preference, so the old call read
    /// correctly by accident; with the preference its own
    /// setting, the list head is just a list position and
    /// must not steer names.
    pub(crate) fn obj_name(&self, item: &Value, base_field: &str, lang: Option<&str>) -> String {
        obj_name_resolved(item, base_field, lang, &[self.pref_lang()])
    }

    /// #105's add-language (language module D1/D2, user
    /// ruling 2026-12-01): append one language NAME to the
    /// global content-language list. The write goes to the
    /// organization server while a session is attached (where
    /// the append-only rule admits any signed-in role) and to
    /// the local library's own list otherwise — one list per
    /// store, and #105 edits the one its pages belong to. On
    /// success the loaded options re-read from the same
    /// channel, so every #105 shows the new module at once.
    /// A name whose derived code already appears in the list
    /// is refused as 已在清单中 (the PLAN §3.3(a) collision
    /// rule). Returns whether the language was added.
    pub(crate) fn add_content_language(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            self.msg = "先输入要添加的语言名称".into();
            return false;
        }
        // P4 sync-registered: read-modify-write of the
        // language list — the PUT body is computed from the
        // GET verdict (the collision rule above), so the
        // chain cannot ride a plain TM chain; user-initiated
        // and rare, and the GET legs ride the backoff gate.
        let server = self.token.is_some();
        let cur = if server {
            self.call("GET", "/v1/settings/languages", None)
        } else {
            self.call_work("GET", "/v1/settings/languages", None)
        };
        let Ok(v) = cur else {
            self.msg = "读取语言清单失败".into();
            return false;
        };
        let mut names: Vec<String> = v
            .get("languages")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let code = lang_code_of(name);
        if names.iter().any(|n| n == name || lang_code_of(n) == code) {
            self.msg = format!("「{name}」已在清单中");
            return false;
        }
        names.push(name.to_string());
        let put = if server {
            self.call(
                "PUT",
                "/v1/settings/languages",
                Some(json!({ "languages": names })),
            )
        } else {
            self.call_work(
                "PUT",
                "/v1/settings/languages",
                Some(json!({ "languages": names })),
            )
        };
        match put {
            Ok(_) => {
                let back = if server {
                    self.call("GET", "/v1/settings/languages", None)
                } else {
                    self.call_work("GET", "/v1/settings/languages", None)
                };
                if let Ok(v) = back {
                    self.apply_languages_payload(&v);
                }
                self.msg = format!("已加入「{name}」");
                true
            }
            Err(e) => {
                self.msg = e;
                false
            }
        }
    }

    /// Set the global content-language preference
    /// (language spec 2026-12-06 §二.2/§四, line L1 —
    /// superseding the 2026-12-04 "one pick, two effects"
    /// promotion this seat used to perform). A toolbar
    /// Swap pick writes THIS and nothing else: the
    /// preference is a single-value setting of its own
    /// (`content_language`), served by the settings
    /// content-language route of whichever store serves
    /// the client (the organization's while a session
    /// stands, the local library's otherwise — the same
    /// channel choice the language list's writes make).
    /// The write NEVER reorders the content-language list
    /// and NEVER touches the base-language table: the
    /// promotion's whole-list rewrite is gone, so a pick
    /// can no longer re-rank the old model's presentation
    /// derivations as a side effect. A code the content
    /// list does not carry sets nothing and reports false
    /// (the standing refusal, kept from the promotion: a
    /// bound language never added to the list is a
    /// face-local switch target, not a global preference);
    /// picking the standing preference again is a no-op
    /// success. On success the in-memory mirror moves at
    /// once, so `pref_lang` and every reader follow in the
    /// same frame; the written value also rides back with
    /// the next languages payload.
    // P4 sync-registered: a single-value settings write —
    // no read-modify-write (the value is the pick itself),
    // user-initiated and rare, riding the same synchronous
    // seat as add_content_language above.
    pub(crate) fn set_content_language_preference(&mut self, code: &str) -> bool {
        let code = lang_code_of(code);
        if code.is_empty() || !self.lang_priority_codes().iter().any(|c| c == &code) {
            return false;
        }
        if self.content_lang_pref.as_deref() == Some(code.as_str()) {
            return true;
        }
        // The effective preference before the write (the
        // stored value, or the list head standing in for
        // it): line L3's rebuild fires only when this
        // actually moves — writing the standing effective
        // language for the first time changes the stored
        // setting but not one presented page, so it must
        // not cost the user their selections.
        let pref_before = self.pref_lang();
        let server = self.token.is_some();
        let put = if server {
            self.call(
                "PUT",
                "/v1/settings/content-language",
                Some(json!({ "code": code.as_str() })),
            )
        } else {
            self.call_work(
                "PUT",
                "/v1/settings/content-language",
                Some(json!({ "code": code.as_str() })),
            )
        };
        match put {
            Ok(_) => {
                self.content_lang_pref = Some(code);
                // A moved preference is a full display-
                // context rebuild (language spec §五,
                // line L3): selections, unsaved edits,
                // drags and insertion seams of the old
                // display set are dropped where they
                // stand, and the canonical faces
                // re-resolve under the new preference.
                // This write is the one trigger — every
                // seat that sets the preference (the
                // toolbar's two picks, the settings
                // card's 设为偏好, the old detail face's
                // segctl) passes through here, so the
                // rebuild fires exactly once per real
                // change, whoever asked.
                if self.pref_lang() != pref_before {
                    self.rebuild_display_context_for_language_change();
                }
                true
            }
            Err(e) => {
                self.msg = e;
                false
            }
        }
    }
}

/// The shared names-by-language resolution behind
/// App::obj_name, in free-function form for the seats
/// that hold a priority list but no App (the folder-path
/// resolver): context-language slot, then the priority
/// list's head slot, then the scalar base field. A slot
/// counts only when it carries a non-empty string.
pub(crate) fn obj_name_resolved(
    item: &Value,
    base_field: &str,
    lang: Option<&str>,
    priority: &[String],
) -> String {
    let slot = |code: &str| -> Option<String> {
        item.get("names")
            .and_then(|n| n.get(code))
            .and_then(|x| x.as_str())
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    if let Some(l) = lang.filter(|l| !l.is_empty()) {
        if let Some(v) = slot(l) {
            return v;
        }
        let code = lang_code_of(l);
        if code != l {
            if let Some(v) = slot(&code) {
                return v;
            }
        }
    }
    if let Some(first) = priority.first() {
        if let Some(v) = slot(first) {
            return v;
        }
    }
    s(item, base_field)
}
