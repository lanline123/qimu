use super::*;

// ----------------------------------------------------------------
// #101 内容块详情 — Light 大图预览簇 (#406 / 105). Split from
// content_detail.rs (structure audit §4): LightPage / LightCtx /
// LightState, the light open/save methods, the light stage UI,
// and the in-page deck views (31.2 缩略 / 31.3 备注 forms) that
// render a unit version inside the detail page.
// ----------------------------------------------------------------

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
pub(super) struct LightPage {
    pub version: Value,
    pub slot: usize,
    /// The note text captured when the sequence was built:
    /// the display fallback for pages whose version carries
    /// no full scripts array (deck pages resolved from a
    /// payload that kept only the flattened note).
    pub note: String,
}

/// Where the light was opened from. Unit: the #101 detail's
/// own frame (bindings / targets / editor door live). Plain:
/// an index-side face (#7c cards, the sequence thumbnails
/// view) — the version rides whole, no bind panel. Deck: a
/// showroom deck's page sequence — the deck frame stays
/// beneath, paging writes its selected page back live, and
/// the stage's present door speaks for the whole deck.
#[derive(Clone)]
pub(super) enum LightCtx {
    Unit,
    Plain,
    Deck { item: Value },
}

/// The page sequence of a single version, in slot order —
/// the Unit / Plain construction: every page of the version,
/// each carrying the version payload and its own note.
pub(super) fn light_pages_of(version: &Value) -> Vec<LightPage> {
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
pub(super) struct LightState {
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
    pub bindings: Vec<Value>,
    pub targets: Vec<UnitVersion>,
    pub target_index: usize,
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
    /// Page historical variants (fingerprint dedup phase 2,
    /// design §5.5): the pages merged into the page on show,
    /// each restorable as an independent page. Loaded per
    /// page id like the personal note.
    pub variants: Option<Vec<Value>>,
    /// The page id `variants` was loaded for; a mismatch
    /// reloads (page and version switches reuse this same
    /// LightState). A restore clears it to force a reload.
    pub variants_for: Option<String>,
    /// The current page's own language, resolved when the
    /// light was opened (from the unit detail's rendition
    /// rows). The language modules exclude it; lights over
    /// their own unit frame re-derive it from the frame every
    /// frame and ignore this copy, but a Plain light has no
    /// frame — this is its only source. Empty = unknown.
    pub cur_lang: String,
    /// The language the #105 stage is switched to, away
    /// from the page's own (user ruling 2026-12-01; switch
    /// button and priority default, user ruling 2026-12-02):
    /// while set, the stage pages through that language's
    /// version instead of the page's own, and the rail's
    /// modules are derived from the stage version — so the
    /// page's own language joins the modules with its
    /// standard candidate cards. Seeded at open by the
    /// language-priority default (apply_priority_default),
    /// afterwards moved only by a module's switch button.
    /// View-local state of this light only, never persisted;
    /// None = the page's own language is on stage.
    /// `cur_lang` above stays the record of the page's own
    /// language (set at open, never rewritten), which is
    /// what a swap back compares to.
    pub main_lang: Option<String>,
    /// An in-progress press on a language-module page card
    /// (drag-bind design, 2026-12-01): pending until the
    /// long-press gate arms, a drag from then on. Lives here
    /// (not in a frame) because the light itself is the drag's
    /// whole world — source cards, stage and unbind zone all
    /// render inside light_ui.
    pub bind_press: Option<BindPress>,
    /// The language-module card selection (user ruling
    /// 2026-12-02: a module card's thumbnail takes the same
    /// click the card itself does): (anchor version, anchor
    /// slot, target version, target slot) of the card last
    /// clicked in a language module. Single-select — the
    /// module had no card selection at all before this (a
    /// click on an unbound card only bound; a click on a
    /// bound card was a silent no-op), so the selection is
    /// the #31 page wall's model transplanted: one card,
    /// accent-marked, retired when its context moves on.
    /// It renders only while the anchor still names the
    /// stage's current page, so paging retires it without a
    /// write path. View-local, never persisted.
    pub module_sel: Option<(String, i64, String, i64)>,
    /// An in-progress press on a cross-source bound card
    /// (binding maintenance, user ruling 2026-12-02): the
    /// CrossPress counterpart of bind_press for the
    /// cross-source groups — its drag re-binds the row to
    /// another language group or re-orders it inside its
    /// own. Lives on the light for the same reason
    /// bind_press does.
    pub cross_press: Option<CrossPress>,
    /// A cross-source binding row marked by the right-click
    /// cut (binding maintenance, user ruling 2026-12-02),
    /// waiting for its paste onto a group header: the row
    /// stays in place, dimmed, until the paste lands the
    /// re-bind or the cut is cancelled — the deferred-cut
    /// discipline the page cuts use site-wide. The anchor
    /// (from_version_id / from_slot) and the group it was
    /// cut from ride along: the paste targets only render
    /// while the light still shows that anchor page, and a
    /// paste back onto the home group is a plain return.
    pub bind_cut: Option<BindCut>,
    /// A single click on a language module's merged "+"
    /// button — or on an unbound language's panel row,
    /// which carries the same gestures (user ruling
    /// 2026-12-03) — waiting out the double-click window
    /// before it commits to the #31 bind pick (user
    /// ruling 2026-12-02: one "+" carries both picks —
    /// single click #31, double click #30). Governed by
    /// the light_ui epilogue: it fires only if nothing
    /// else happened in the meantime; every other
    /// gesture retires it silently. Lives here so it
    /// dies with the light.
    pub plus_pending: Option<PlusPending>,
    /// The add-language panel under the sidebar's 语言 header
    /// is expanded (language module phase 1). An inline
    /// expansion, not a floating popup: it lives inside the
    /// scrolling rail, so no popup positioning or Esc
    /// interplay arises — the overlay Esc routing closes the
    /// panel before it would close the light (see main.rs).
    pub lang_menu_open: bool,
    /// The add-language panel's custom-name input buffer.
    pub lang_input: String,
}

/// One language module of the #105 sidebar (language module
/// phase 1, PLAN §3.1): a language of the global list (or a
/// target language the list does not name), its display name,
/// and the block's latest version in that language when one
/// exists — None is the module's 尚无此语言版本 state.
pub(super) struct LangModule {
    pub code: String,
    pub name: String,
    pub target: Option<UnitVersion>,
}

/// The deferred commit behind a language module's "+"
/// button (user ruling 2026-12-02) and behind an unbound
/// panel row (user ruling 2026-12-03 — the same gestures
/// from the panel seat): the language it was clicked
/// for, the frame time by which it must fire, and the
/// page context it was clicked in — the epilogue refuses
/// to fire it for any other page.
#[derive(Clone)]
pub(super) struct PlusPending {
    pub code: String,
    pub name: String,
    pub deadline: f64,
    pub page_index: usize,
    pub version_id: String,
}

/// A cross-source binding row held by the #105 cut
/// (binding maintenance, user ruling 2026-12-02): which row,
/// the anchor page it binds (the paste targets render only
/// for that page), and the group it was cut from (a paste
/// back onto it is a return, not a re-bind).
#[derive(Clone)]
pub(super) struct BindCut {
    pub binding_id: String,
    pub from_version_id: String,
    pub from_slot: i64,
    pub group: String,
}

/// One rendered language-module card's hit geometry, kept for
/// the frame's drag resolve pass (the bound source card's
/// dim-out paints over its card rect). The cross-source bound
/// cards register here too (user ruling 2026-12-02: that
/// section takes the module cards' gestures whole), so the
/// type is visible to the drawer's section code.
pub(super) struct BindCardHit {
    pub(super) to_version_id: String,
    pub(super) to_slot: i64,
    pub(super) card_rect: egui::Rect,
    pub(super) exact: bool,
}

impl LightState {
    /// The current page of the sequence, if any.
    pub(super) fn cur_page(&self) -> Option<&LightPage> {
        self.pages.get(self.index)
    }

    /// Move the current page to `index` (clamped) and re-sync
    /// the `version` / `slot` pair from it. Returns the new
    /// index. Every page change in light_ui goes through
    /// here, so the pair can never drift from the sequence.
    pub(super) fn sync_to(&mut self, index: usize) -> usize {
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

    /// Open #406 (the light view) at one page of one version.
    pub(super) fn open_light(&mut self, st: &mut UnitState, version: &Value, slot: usize) {
        let page_count = i(version, "page_count").max(0) as usize;
        if page_count == 0 || slot >= page_count {
            return;
        }
        let unit_id = st.unit_id.clone();
        let version_id = s(version, "id");
        let bindings = st.bindings.clone();
        let targets = binding_targets(&st.detail, &version_id);
        // The stage version's OWN language (per-version
        // model, user ruling 2026-12-03); its row's birth
        // language stands in while the stamp is empty, and
        // an unfindable version defaults to Chinese.
        let cur_lang = {
            let own = s(version, "lang");
            if !own.is_empty() {
                own
            } else {
                rendition_rows(&st.detail)
                    .iter()
                    .find(|r| {
                        r.working.as_ref().is_some_and(|w| s(w, "id") == version_id)
                            || r.versions.iter().any(|v| s(v, "id") == version_id)
                    })
                    .map(|r| r.lang.clone())
                    .unwrap_or_else(|| "zh".to_string())
            }
        };
        st.selected_page = Some(slot);
        st.visual_sel = Some(UnitVisualSel::Page(slot));
        st.bind_pick = None;
        let mut light = LightState {
            unit_id,
            version: version.clone(),
            slot,
            pages: light_pages_of(version),
            index: slot,
            ctx: LightCtx::Unit,
            bindings,
            targets,
            target_index: 0,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            variants: None,
            variants_for: None,
            cur_lang,
            main_lang: None,
            bind_press: None,
            module_sel: None,
            plus_pending: None,
            cross_press: None,
            bind_cut: None,
            lang_menu_open: false,
            lang_input: String::new(),
        };
        // Entry default (language priority, user ruling
        // 2026-12-02): the stage opens on the
        // highest-priority language this page has.
        self.apply_priority_default(&mut light);
        self.overlays
            .retain(|overlay| !matches!(overlay, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(light));
    }

    /// The rerouted content-block view entry (user ruling
    /// 2026-12-01 13:36): the 内容块视图 31.1 is abolished —
    /// what used to open it (the bottom bar's 普通视图 button
    /// on a unit target, from the block detail 31, the pages
    /// wall or an index detail's single entry) now opens the
    /// 大图预览 105 on the same version at the same page.
    /// The light carries the Unit context: over the block's
    /// own detail frame it takes the frame's bindings /
    /// targets and syncs the frame's page selection, exactly
    /// like open_light; from the wall or an index entry no
    /// unit frame stands underneath, so the bind data is read
    /// directly for the unit (light_bind_data — it used to
    /// ride empty, which made the sidebar falsely claim
    /// 暂无其他语言版本 there, PLAN §2.6) while the context
    /// stays Unit — a light never survives page
    /// navigation (navigate_to drops it), so the editor
    /// door's own frame check (open_light_editor) can only
    /// ever pair this light with the frame it was opened
    /// over, and the 106 path 详情 → 105 → 编辑这一页 stays
    /// whole. A single-page target holds just its page —
    /// the retired view's single-page form, one page in the
    /// sequence, not the whole version at that page.
    pub(super) fn open_unit_light(
        &mut self,
        unit_id: &str,
        version: &Value,
        from: usize,
        single_page: bool,
    ) {
        let page_count = i(version, "page_count").max(0) as usize;
        if page_count == 0 {
            return;
        }
        let slot = from.min(page_count - 1);
        let version_id = s(version, "id");
        let mut bindings: Vec<Value> = Vec::new();
        let mut targets: Vec<UnitVersion> = Vec::new();
        let mut cur_lang = String::new();
        let mut framed = false;
        if self.page == Page::Content {
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                if st.unit_id == unit_id {
                    bindings = st.bindings.clone();
                    targets = binding_targets(&st.detail, &version_id);
                    // The stage version's OWN language
                    // (per-version model, user ruling
                    // 2026-12-03); its row's birth language
                    // stands in while the stamp is empty.
                    cur_lang = {
                        let own = s(version, "lang");
                        if !own.is_empty() {
                            own
                        } else {
                            rendition_rows(&st.detail)
                                .iter()
                                .find(|r| {
                                    r.working
                                        .as_ref()
                                        .is_some_and(|w| s(w, "id") == version_id)
                                        || r.versions
                                            .iter()
                                            .any(|v| s(v, "id") == version_id)
                                })
                                .map(|r| r.lang.clone())
                                .unwrap_or_else(|| "zh".to_string())
                        }
                    };
                    framed = true;
                    st.selected_page = Some(slot);
                    st.visual_sel = Some(UnitVisualSel::Page(slot));
                    st.bind_pick = None;
                }
            }
        }
        if !framed {
            // No unit frame underneath (the pages wall, an
            // index entry): read the bind data directly instead
            // of riding empty — riding empty is what made the
            // sidebar claim 暂无其他语言版本 for blocks that
            // have other-language versions (PLAN §2.6, fixed
            // with the language modules).
            let (b, t, lang) = self.light_bind_data(unit_id, &version_id);
            bindings = b;
            targets = t;
            cur_lang = lang;
        }
        let pages = if single_page {
            vec![LightPage {
                version: version.clone(),
                slot,
                note: page_note(version, slot),
            }]
        } else {
            light_pages_of(version)
        };
        let index = if single_page { 0 } else { slot };
        let mut light = LightState {
            unit_id: unit_id.to_string(),
            version: version.clone(),
            slot,
            pages,
            index,
            ctx: LightCtx::Unit,
            bindings,
            targets,
            target_index: 0,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            variants: None,
            variants_for: None,
            cur_lang,
            main_lang: None,
            bind_press: None,
            module_sel: None,
            plus_pending: None,
            cross_press: None,
            bind_cut: None,
            lang_menu_open: false,
            lang_input: String::new(),
        };
        // Entry default (language priority, user ruling
        // 2026-12-02): the stage opens on the
        // highest-priority language this page has. A
        // single-page light keeps its one page — the
        // retired view's single-page form names its page,
        // not a language line, so no swap applies.
        if !single_page {
            self.apply_priority_default(&mut light);
        }
        self.overlays
            .retain(|overlay| !matches!(overlay, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(light));
    }

    /// Bind data for a light whose unit frame is not
    /// underneath (Plain lights; wall- / index-opened Unit
    /// lights): the unit detail and its binding rows, read
    /// directly — the fix for the sidebar's false
    /// 暂无其他语言版本 on those faces (PLAN §2.6). Returns
    /// (bindings, targets, the version's own language —
    /// empty when the detail cannot be read).
    pub(super) fn light_bind_data(
        &mut self,
        unit_id: &str,
        version_id: &str,
    ) -> (Vec<Value>, Vec<UnitVersion>, String) {
        let Ok(detail) = self.call_work("GET", &format!("/v1/units/{unit_id}"), None) else {
            return (Vec::new(), Vec::new(), String::new());
        };
        let bindings = self.fetch_page_bindings(unit_id).unwrap_or_default();
        let targets = binding_targets(&detail, version_id);
        // The version's OWN language (per-version model,
        // user ruling 2026-12-03), read off the version
        // object itself; its row's birth language stands in
        // while the stamp is empty.
        let lang = rendition_rows(&detail)
            .iter()
            .find_map(|r| {
                r.working
                    .iter()
                    .chain(r.latest.iter())
                    .chain(r.versions.iter())
                    .find(|v| s(v, "id") == version_id)
                    .map(|v| {
                        let own = s(v, "lang");
                        if own.is_empty() {
                            r.lang.clone()
                        } else {
                            own
                        }
                    })
            })
            .unwrap_or_default();
        (bindings, targets, lang)
    }

    /// Refresh a light's bindings / targets after a binding
    /// write: from its own unit frame when that frame is the
    /// stack top (the frame's reload already syncs open
    /// lights, this just mirrors its state), otherwise by
    /// direct read — a Plain light's writes must show on its
    /// cards at once, never read as "not bound" (drag-bind
    /// design §八).
    pub(super) fn refresh_light_bindings(&mut self, light: &mut LightState) {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == light.unit_id {
                light.bindings = st.bindings.clone();
                light.targets = binding_targets(&st.detail, &s(&light.version, "id"));
                return;
            }
        }
        if light.unit_id.is_empty() {
            return;
        }
        let (bindings, targets, _) =
            self.light_bind_data(&light.unit_id, &s(&light.version, "id"));
        light.bindings = bindings;
        light.targets = targets;
    }

    /// Switch the stage language (user ruling 2026-12-01;
    /// the module switch button and the priority entry
    /// default, user ruling 2026-12-02): swap the light's
    /// stage to the target language's version — landing on
    /// the bound counterpart of the current page when a
    /// binding links the pair (either direction: after a
    /// swap the stored rows run stage-ward), else the same
    /// slot clamped — and record the choice on the light.
    /// The rail then re-derives from the stage version (the
    /// frame derivation reads the stage version's rendition),
    /// so the stage language builds no module and the page's
    /// own language joins the modules, its pages shown as
    /// the standard candidate cards. View-local only: the
    /// choice dies with the light and is never persisted;
    /// choosing the page's own language again clears it.
    pub(super) fn apply_main_swap(&mut self, light: &mut LightState, code: &str) {
        let Some(target) = light
            .targets
            .iter()
            .find(|t| lang_code_of(&t.lang) == code)
            .cloned()
        else {
            self.msg = tr("尚无此语言版本，无法切换").to_string();
            return;
        };
        let from_vid = s(&light.version, "id");
        let from_slot = light.slot as i64;
        let to_vid = s(&target.version, "id");
        let pages = i(&target.version, "page_count").max(0) as usize;
        if pages == 0 {
            return;
        }
        let link = light.bindings.iter().find(|b| {
            s(b, "kind") != "missing"
                && ((s(b, "from_version_id") == from_vid
                    && i(b, "from_slot") == from_slot
                    && s(b, "to_version_id") == to_vid)
                    || (s(b, "to_version_id") == from_vid
                        && i(b, "to_slot") == from_slot
                        && s(b, "from_version_id") == to_vid))
        });
        let landing = link
            .map(|b| {
                if s(b, "from_version_id") == from_vid {
                    i(b, "to_slot")
                } else {
                    i(b, "from_slot")
                }
            })
            .map(|v| v.max(0) as usize)
            .unwrap_or(from_slot.max(0) as usize)
            .min(pages - 1);
        light.pages = light_pages_of(&target.version);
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
        light.bind_press = None;
        light.cross_press = None;
        light.sync_to(landing);
        self.refresh_light_bindings(light);
    }

    /// The global content-language list as (code, name)
    /// pairs, in list order: the loaded options, or the
    /// zh/en/ja fallback bind_lang_codes uses before the
    /// list has loaded.
    pub(super) fn content_language_pairs(&self) -> Vec<(String, String)> {
        if self.lang_options.is_empty() {
            ["zh", "en", "ja"]
                .iter()
                .map(|c| (c.to_string(), lang_display_name(c)))
                .collect()
        } else {
            self.lang_options.clone()
        }
    }

    /// The global language list's codes in list order —
    /// the priority order every display resolution walks
    /// (language priority, user ruling 2026-12-02): index 0
    /// is the primary language.
    pub(super) fn lang_priority_codes(&self) -> Vec<String> {
        self.content_language_pairs()
            .into_iter()
            .map(|(code, _)| code)
            .collect()
    }

    /// The #105 entry default (language priority, user
    /// ruling 2026-12-02): a freshly opened light's stage
    /// shows the highest-priority language this page has —
    /// its own language or a target language's — the global
    /// list walked in order. Runs once at open; a pick equal
    /// to the page's own language leaves the light
    /// untouched. The module switch button is the manual
    /// override afterwards: this default is applied at open
    /// only and never re-applied while the light lives.
    pub(super) fn apply_priority_default(&mut self, light: &mut LightState) {
        let own = {
            let c = lang_code_of(&light.cur_lang);
            if c.is_empty() {
                "zh".to_string()
            } else {
                c
            }
        };
        let mut owned: Vec<String> = vec![light.cur_lang.clone()];
        owned.extend(light.targets.iter().map(|t| t.lang.clone()));
        let Some(pick) = resolve_priority_lang(&self.lang_priority_codes(), &owned) else {
            return;
        };
        if pick != own {
            self.apply_main_swap(light, &pick);
        }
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
    pub(super) fn add_content_language(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            self.msg = "先输入要添加的语言名称".into();
            return false;
        }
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

    /// Scripts save with a live-base merge (page edit lock
    /// phase 2, design ~/workspace/qimu-pagelock/DESIGN.md
    /// §5.7): the commit sites used to PUT the full array
    /// they were seeded with, so two windows editing
    /// DIFFERENT pages' scripts of one version silently
    /// reverted each other — the later PUT restored the
    /// earlier window's slot from its stale base. This save
    /// re-reads the version's current array (the dispatch
    /// GET scripts arm), lays only the slots that differ
    /// from `base` — the slots this site actually edited —
    /// over it, and PUTs the merged array; the merged array
    /// comes back so the caller adopts it as its new base.
    /// When the re-read cannot be had (a server-resident
    /// version, outside the local lock's scope) the merge
    /// degenerates to the caller's own array — the
    /// pre-phase-2 behavior. A slot BOTH sides edited still
    /// goes to the later writer: no merge can reconcile one
    /// slot, and the dispatch gate already refuses outright
    /// while another window holds the version's edit lock.
    pub(super) fn put_scripts_merged(
        &mut self,
        version_id: &str,
        base: &[String],
        edited: &[String],
    ) -> Result<Vec<String>, String> {
        // A server version whose deck was materialized into
        // a local copy (org-copy line, user ruling
        // 2026-12-02) writes its local counterpart instead:
        // the caller's arrays and bookkeeping stay keyed on
        // the version it knows — only the wire target
        // changes, for the re-read and the PUT alike.
        let wire_id = self
            .org_local_version(version_id)
            .unwrap_or_else(|| version_id.to_string());
        let version_id = wire_id.as_str();
        let n = base.len().max(edited.len());
        let changed: Vec<usize> = (0..n)
            .filter(|&i| {
                base.get(i).map(String::as_str).unwrap_or("")
                    != edited.get(i).map(String::as_str).unwrap_or("")
            })
            .collect();
        if changed.is_empty() {
            return Ok(edited.to_vec());
        }
        let current: Option<Vec<String>> = self
            .call_work(
                "GET",
                &format!("/v1/versions/{version_id}/scripts"),
                None,
            )
            .ok()
            .and_then(|r| {
                r.get("scripts").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .map(|x| x.as_str().unwrap_or("").to_string())
                        .collect()
                })
            });
        let mut merged = current.unwrap_or_else(|| base.to_vec());
        if merged.len() < edited.len() {
            merged.resize(edited.len(), String::new());
        }
        for i in changed {
            merged[i] = edited.get(i).cloned().unwrap_or_default();
        }
        self.call_work(
            "PUT",
            &format!("/v1/versions/{version_id}/scripts"),
            Some(json!({ "scripts": merged })),
        )?;
        Ok(merged)
    }

    /// Commit the #406 note editor (user ruling 2026-11-30):
    /// fold the buffer into the version's FULL scripts array
    /// and PUT it — the exact path save_present_script uses;
    /// saving never bumps the version. The payload starts
    /// from the version's complete array (cloned verbatim,
    /// only the edited slot replaced): rebuilding a partial
    /// array would blank scripts at slots this view never
    /// loaded. A failed save keeps the buffer (the next
    /// focus loss retries) and reports through the status
    /// line; an unchanged buffer closes without a request.
    fn save_light_note(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        // Phase 2: the Light's array is the merge BASE, not
        // the payload — put_scripts_merged lays this one
        // edited slot over the library's live array, so a
        // slot another window saved meanwhile survives.
        let base: Vec<String> = light
            .version
            .get("scripts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|x| x.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        let mut edited = base.clone();
        if edited.len() <= light.slot {
            edited.resize(light.slot + 1, String::new());
        }
        if edited[light.slot] == new_text {
            light.note_edit = None;
            return;
        }
        edited[light.slot] = new_text;
        // A deck-hosted light over a server deck files the
        // note onto the deck's local copy (org-copy line):
        // materialize first; the merged save below then
        // writes the copy's version through the version
        // map. A deck that cannot be materialized fails
        // like a save failure — the buffer stays.
        if let LightCtx::Deck { item } = &light.ctx {
            let item_id = s(item, "id");
            if let Err(e) = self.ensure_org_materialized(&item_id) {
                self.msg = format!("讲稿保存失败：{e}");
                return;
            }
        }
        match self.put_scripts_merged(&vid, &base, &edited) {
            Ok(merged) => {
                let merged_v: Vec<Value> = merged
                    .iter()
                    .map(|x| Value::String(x.clone()))
                    .collect();
                light.version["scripts"] = Value::Array(merged_v.clone());
                // Propagate into the sequence: the same
                // version can appear at several positions of
                // a deck's page order, and those pages hold
                // their own clones — without this they would
                // keep showing (and re-saving) the old array.
                for page in &mut light.pages {
                    if s(&page.version, "id") == vid {
                        page.version["scripts"] = Value::Array(merged_v.clone());
                        page.note = merged
                            .get(page.slot)
                            .cloned()
                            .unwrap_or_default();
                    }
                }
                light.note_edit = None;
            }
            Err(e) => self.msg = format!("讲稿保存失败：{e}"),
        }
    }

    /// Open one of the detail's native deck views (缩略 /
    /// 备注) for the bar version, from the bottom bar's view
    /// buttons. Leaving the notes view folds its buffers
    /// back through the scripts
    /// PUT before the switch, so a view switch never drops
    /// an edit. The switch is view state only — the detail's
    /// governance state is not touched.
    pub(super) fn open_unit_deck_view(&mut self, view: UnitDeckView) {
        self.commit_top_unit_notes();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            // The commit above filed (or deliberately kept)
            // the buffers; an editor left marked open would
            // point at a stale slot in the next view.
            st.notes_editing = None;
            st.notes_edit_base = None;
            st.notes_edit_failed = None;
            st.deck_view = view;
            if view == UnitDeckView::Notes {
                seed_unit_notes(st);
            }
        }
    }

    /// Fold the top unit frame's deck view back to the
    /// detail face (bottom-bar back / Esc / opening the
    /// embedded normal view). Returns true when a view was
    /// open and is now closed; the notes view commits on
    /// the way out.
    pub(super) fn close_top_unit_deck_view(&mut self) -> bool {
        if self.top_unit_deck_view() == UnitDeckView::Detail {
            return false;
        }
        self.commit_top_unit_notes();
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.notes_editing = None;
            st.notes_edit_base = None;
            st.notes_edit_failed = None;
            st.deck_view = UnitDeckView::Detail;
        }
        true
    }

    /// The top unit frame's deck view, for the badge and
    /// the bar's selected states: Detail everywhere else
    /// (other pages, the wall), so a view left open on a
    /// block never leaks its number or its lit button onto
    /// another page.
    pub(super) fn top_unit_deck_view(&self) -> UnitDeckView {
        if self.page != Page::Content {
            return UnitDeckView::Detail;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) => st.deck_view,
            _ => UnitDeckView::Detail,
        }
    }

    /// Commit the in-stack notes view's buffers (the frame
    /// is inside the content stack here, so the payload is
    /// folded out under a short borrow, the PUT runs, and
    /// the result lands back under a second short borrow).
    /// On failure the buffers stay seeded, so re-entering
    /// the notes view shows the unsaved text instead of
    /// losing it.
    pub(super) fn commit_top_unit_notes(&mut self) {
        // A personal-track editor open in the notes view
        // files to the local KV first (never the scripts
        // array) — settle it before the official fold below,
        // so a view switch never drops it.
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.deck_view == UnitDeckView::Notes {
                if let Some(slot) = st.notes_editing {
                    settle_unit_mine_edit(st, slot);
                }
            }
        }
        let pending = match self.content.stack.top_mut() {
            ContentFrame::Unit(st) if st.deck_view == UnitDeckView::Notes => {
                unit_notes_payload(st)
            }
            _ => None,
        };
        let Some((vid, base, scripts)) = pending else {
            return;
        };
        // Phase 2 merged save: only the slots this view
        // edited land, over the library's live array; the
        // detail adopts the merged array as its new base.
        let base_s: Vec<String> = base
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        let edited_s: Vec<String> = scripts
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        match self.put_scripts_merged(&vid, &base_s, &edited_s) {
            Ok(merged) => {
                let merged_v: Vec<Value> = merged
                    .iter()
                    .map(|x| Value::String(x.clone()))
                    .collect();
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    set_version_scripts(&mut st.detail, &vid, &merged_v);
                    st.scripts_for = None;
                    st.scripts_edit = Vec::new();
                }
            }
            Err(e) => self.msg = format!("讲稿保存失败：{e}"),
        }
    }

    /// Commit the notes view's buffers while the frame is
    /// out of the stack (the detail body's render path):
    /// the same fold + PUT as commit_top_unit_notes, with
    /// the state in hand. A failed save keeps the buffers
    /// (the next focus loss or view switch retries).
    /// Returns whether the save filed — the notes body's
    /// per-row discipline (the #212 failure retention) keys
    /// on it; a nothing-to-save fold counts as filed.
    pub(super) fn commit_unit_notes(&mut self, st: &mut UnitState) -> bool {
        // A personal-track editor files to the KV first —
        // it never rides this fold.
        if let Some(slot) = st.notes_editing {
            settle_unit_mine_edit(st, slot);
        }
        let Some((vid, base, scripts)) = unit_notes_payload(st) else {
            return true;
        };
        // Phase 2 merged save, same shape as
        // commit_top_unit_notes.
        let base_s: Vec<String> = base
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        let edited_s: Vec<String> = scripts
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect();
        match self.put_scripts_merged(&vid, &base_s, &edited_s) {
            Ok(merged) => {
                let merged_v: Vec<Value> = merged
                    .iter()
                    .map(|x| Value::String(x.clone()))
                    .collect();
                set_version_scripts(&mut st.detail, &vid, &merged_v);
                st.scripts_for = None;
                st.scripts_edit = Vec::new();
                true
            }
            Err(e) => {
                self.msg = format!("讲稿保存失败：{e}");
                false
            }
        }
    }

    /// Commit one notes-view row's editor by its track (the
    /// #212 commit_present_row discipline, converged here):
    /// the mine track files to the local KV and always
    /// files; the official track goes through
    /// commit_unit_notes and reports whether the save
    /// filed, so the caller can keep a failed row's editor
    /// open with its buffer.
    pub(super) fn commit_unit_note_edit(
        &mut self,
        st: &mut UnitState,
        slot: usize,
    ) -> bool {
        let mine = st.scripts_for.as_ref().is_some_and(|vid| {
            st.notes_tracks
                .get(&(vid.clone(), slot))
                .is_some_and(|t| t.mine)
        });
        if mine {
            settle_unit_mine_edit(st, slot);
            true
        } else {
            self.commit_unit_notes(st)
        }
    }

    /// The detail body while a native deck view is open:
    /// the view replaces the detail face inside the same
    /// scroll area, under the unit header (the header, the
    /// Esc/back order and the bottom bar are the detail's
    /// own and stay).
    pub(super) fn unit_deck_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        match st.deck_view {
            UnitDeckView::Thumbnails => self.unit_thumbs_view_body(ui, st),
            UnitDeckView::Notes => self.unit_notes_view_body(ui, st),
            UnitDeckView::Detail => {}
        }
    }

    /// 缩略视图 (#211) of the bar version, natively in the
    /// detail body: the version's pages as a 280-standard
    /// tile wall — the same tile the detail's own wall
    /// draws (frame, art, caption), minus the governance
    /// strips (bind bar / drag), which belong to the
    /// detail face. One page is a one-tile wall: the wall
    /// never short-circuits on count (user report
    /// 2026-11-30: a single-page drill must still switch).
    /// Click selects the page (the bar's single-page rule
    /// follows it), double-click opens #406 on it.
    fn unit_thumbs_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        // No leading add_space(20) (user ruling 2026-12-01):
        // the gap under the header is the std_title B segment
        // composed in unit_header_ui, on this face too.
        let Some((uv, _)) = resolve_unit_bar_version(st) else {
            ui.label(egui::RichText::new("暂无可查看的版本").color(palette_color(TEXT_WEAK)));
            return;
        };
        let version = uv.version.clone();
        let version_id = s(&version, "id");
        let page_count = i(&version, "page_count").max(0) as usize;
        if page_count == 0 {
            ui.label(egui::RichText::new("该版本暂无页面").color(palette_color(TEXT_WEAK)));
            return;
        }
        // The bind session's page face (user ruling
        // 2026-12-03): while the session is live, the tiles
        // are page picks — each tile's key is its page's
        // entity id (the synthetic version#slot key for
        // id-less stock, the session stock's own rule), its
        // state reads the session's binding snapshot, and
        // its click feeds the session's shared selection
        // model over the shown version's selectable keys in
        // slot order. Pages bound to the anchor wear the
        // accent stroke; pages bound to other anchors are
        // inert. A double-click opens nothing — the light
        // is the session's own host, restored at settle.
        // Outside the session the face is untouched.
        let bind_keys: Vec<String> = if matches!(self.pick, Some(PickState::Bind { .. })) {
            version
                .get("pages")
                .and_then(Value::as_array)
                .map(|ps| {
                    ps.iter()
                        .enumerate()
                        .map(|(slot, pg)| {
                            let pid = s(pg, "id");
                            if pid.is_empty() {
                                format!("{version_id}#{slot}")
                            } else {
                                pid
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let bind_states: Vec<Option<BindPickPageState>> = bind_keys
            .iter()
            .enumerate()
            .map(|(slot, key)| match &self.pick {
                Some(PickState::Bind { light, bindings, .. }) => {
                    let page = DrawerPageRef {
                        unit_id: st.unit_id.clone(),
                        unit_name: String::new(),
                        version_id: version_id.clone(),
                        slot,
                        page_id: key.clone(),
                        lang: String::new(),
                        title: String::new(),
                        desc: String::new(),
                        wall: false,
                    };
                    Some(bind_pick_page_state(bindings, light, &page))
                }
                _ => None,
            })
            .collect();
        let bind_selected: Vec<String> = match &self.pick {
            Some(PickState::Bind {
                anchor, selected, ..
            }) => {
                if selected.is_empty() {
                    anchor.iter().cloned().collect()
                } else {
                    selected.clone()
                }
            }
            _ => Vec::new(),
        };
        let (cols, cell_w) = showroom_columns(ui, 280.0);
        let inner_w = (cell_w - 4.0).max(120.0);
        let mut open_slot: Option<usize> = None;
        for row_start in (0..page_count).step_by(cols) {
            let row_end = (row_start + cols).min(page_count);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for slot in row_start..row_end {
                    egui::Frame::NONE
                        .fill(palette_color(PANEL_BG))
                        .stroke(egui::Stroke::new(
                            1.5,
                            if !bind_keys.is_empty() {
                                // The bind session's tile
                                // states (see the prelude):
                                // picked and bound-to-anchor
                                // tiles wear the accent
                                // stroke; everything else
                                // keeps the plain line.
                                let key = bind_keys.get(slot);
                                let picked = key
                                    .is_some_and(|k| bind_selected.contains(k));
                                let bound = matches!(
                                    bind_states.get(slot),
                                    Some(Some(BindPickPageState::Bound))
                                );
                                if picked || bound {
                                    ACCENT
                                } else {
                                    palette_color(LINE_34)
                                }
                            } else if matches!(&st.visual_sel, Some(UnitVisualSel::Page(s)) if *s == slot) {
                                ACCENT
                            } else {
                                palette_color(LINE_34)
                            },
                        ))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(0))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(inner_w);
                                let response = self.thumb_response_art_framed(
                                    ui,
                                    &version_id,
                                    slot,
                                    inner_w,
                                    &format!("{} / {}", slot + 1, page_count),
                                    &page_title(&version, slot),
                                );
                                if response.clicked() {
                                    if !bind_keys.is_empty() {
                                        // The bind session's
                                        // tile click (see the
                                        // prelude): selectable
                                        // tiles only, into the
                                        // session's selection
                                        // model; the frame's
                                        // own page selection is
                                        // not the session's to
                                        // move.
                                        if matches!(
                                            bind_states.get(slot),
                                            Some(Some(BindPickPageState::Selectable))
                                        ) {
                                            if let Some(key) =
                                                bind_keys.get(slot).cloned()
                                            {
                                                let order: Vec<String> = bind_keys
                                                    .iter()
                                                    .zip(bind_states.iter())
                                                    .filter(|(_, state)| {
                                                        matches!(
                                                            state,
                                                            Some(BindPickPageState::Selectable)
                                                        )
                                                    })
                                                    .map(|(k, _)| k.clone())
                                                    .collect();
                                                let mods =
                                                    ui.input(|i| i.modifiers);
                                                if let Some(PickState::Bind {
                                                    anchor,
                                                    selected,
                                                    ..
                                                }) = &mut self.pick
                                                {
                                                    apply_wall_select(
                                                        anchor, selected, &order,
                                                        &key, mods,
                                                    );
                                                }
                                            }
                                        }
                                    } else {
                                        st.selected_page = Some(slot);
                                        st.visual_sel =
                                            Some(UnitVisualSel::Page(slot));
                                    }
                                }
                                if response.double_clicked() && bind_keys.is_empty() {
                                    open_slot = Some(slot);
                                }
                                match bind_states.get(slot) {
                                    Some(Some(BindPickPageState::Bound)) => {
                                        response.on_hover_text(tr("已绑到当前页"));
                                    }
                                    Some(Some(BindPickPageState::Occupied)) => {
                                        response
                                            .on_hover_text(tr("这一页已绑在其他页上"));
                                    }
                                    _ => {}
                                }
                                ui.add_space(10.0);
                            });
                        });
                }
            });
            ui.add_space(12.0);
        }
        if let Some(slot) = open_slot {
            self.open_light(st, &version, slot);
        }
    }

    /// 备注视图 (#212) of the bar version, natively in the
    /// detail body: one row per page. Since the all-notes
    /// convergence (user ruling 2026-12-01 00:57: every
    /// notes view site-wide is #212's implementation and
    /// shape) the row IS the #212 row — the slide at the
    /// prototype's 0.55 / 1.55 share, the note box beside
    /// it at the slide's height (fill HOVER_BG, radius 6),
    /// the meta row inside the box as its first row (page
    /// number + page title), the org dual-track toggle
    /// under it, and the editor discipline identical: a
    /// double-click on the box body opens the editor, Esc
    /// cancels to the open-time text, focus loss commits,
    /// a failed official save keeps the editor open with
    /// its buffer. What stays this page's own is the host:
    /// a page-local form inside #101, never a view-slot
    /// occupant (slot ruling 2026-12-01 00:30) — and the
    /// state it edits: the UnitState scripts pair seeded
    /// from the bar version's full scripts array, folded
    /// back through the same full-array PUT #212 uses
    /// (save_present_script), never a version bump, never
    /// a partial array.
    ///
    /// Two deliberate mappings, stated rather than skipped:
    /// (1) Page order. #212's meta row carries 前移 / 后移
    /// buttons and its rows take a long-press drag, because
    /// a deck's view holds a WORKING order that folds back
    /// into the deck frame on close. A version's page
    /// sequence has no working-order counterpart: it is
    /// canonical data (a numbered version is immutable),
    /// and its order is governed on this detail's own face
    /// — the page wall's drag, which lands in the working
    /// draft (the standing publish governance). So the meta
    /// row here carries the page number and title only: no
    /// move buttons, no row drag — reordering is one wall
    /// away, in the surface that owns it.
    /// (2) Tracks. In org mode #212's official track is
    /// read-only (a published deck's scripts are the org's,
    /// not the viewer's to rewrite); this view is the
    /// block's own authoring surface — the official track
    /// stays editable here, through the same full PUT, or
    /// the block's scripts would have no in-place editor
    /// in org mode at all. The mine track is identical to
    /// #212's: local KV only, never folded into the array.
    fn unit_notes_view_body(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        // No leading add_space(20) (user ruling 2026-12-01):
        // the gap under the header is the std_title B segment
        // composed in unit_header_ui, on this face too.
        let Some((uv, _)) = resolve_unit_bar_version(st) else {
            ui.label(egui::RichText::new("暂无可查看的版本").color(palette_color(TEXT_WEAK)));
            return;
        };
        let version = uv.version.clone();
        let version_id = s(&version, "id");
        let page_count = i(&version, "page_count").max(0) as usize;
        if st.scripts_for.as_deref() != Some(version_id.as_str())
            || st.scripts_edit.len() != page_count
        {
            seed_unit_notes(st);
            // The dual-track state belongs to the version
            // just seeded: another version's tracks, mine
            // buffers and failure marks do not carry over.
            // (The open-editor marker is NOT reset here: a
            // filed official commit also lands in this reseed
            // — it clears the buffers by design — and the
            // editor opened over that commit must survive
            // into the re-seeded buffers, the standing
            // behavior.)
            st.notes_tracks.clear();
            st.notes_mine_edit.clear();
            st.notes_edit_failed = None;
        }
        if page_count == 0 {
            ui.label(egui::RichText::new("该版本暂无页面").color(palette_color(TEXT_WEAK)));
            return;
        }
        // An editor marker past the page list (the version
        // changed under it) is void.
        if st.notes_editing.is_some_and(|slot| slot >= page_count) {
            st.notes_editing = None;
            st.notes_edit_base = None;
        }
        if st.notes_edit_failed.is_some_and(|slot| slot >= page_count) {
            st.notes_edit_failed = None;
        }
        let org_on = self.org_attached();
        // Row outcomes, collected during the render and
        // applied after the rows (the #212 pattern: a commit
        // addresses the row state as rendered, and applying
        // inline would fight the borrows the rows hold).
        let mut save_slot: Option<usize> = None;
        let mut cancel_slot: Option<usize> = None;
        let mut open_slot: Option<usize> = None;
        let mut track_flip: Option<((String, usize), bool)> = None;
        for slot in 0..page_count {
            let title = version["pages"]
                .get(slot)
                .map(|p| s(p, "title"))
                .unwrap_or_default();
            let covered = slot < st.scripts_edit.len();
            // Dual-track state for this page identity,
            // loaded lazily on first render (org mode only —
            // outside it the box is the one official note,
            // edited as before). An existing personal note
            // makes its track the default (the #406
            // derivation, as in #212).
            let (track_mine, track_my) = if org_on {
                let t = st
                    .notes_tracks
                    .entry((version_id.clone(), slot))
                    .or_insert_with(|| {
                        let my = load_my_note(&version_id, slot);
                        PresentNoteTrack {
                            mine: my.is_some(),
                            my_note: my,
                        }
                    });
                (t.mine, t.my_note.clone())
            } else {
                (false, None)
            };
            let mine_track = org_on && track_mine;
            let shown = unit_note_shown(st, slot, org_on);
            let is_editing = st.notes_editing == Some(slot);
            ui.horizontal_top(|ui| {
                let avail = ui.available_width();
                let gap = 14.0;
                // The #212 row caliber: the slide at the
                // prototype's 0.55 / 1.55 share of the
                // post-gap row, 16:9; the note box beside it
                // matches its height. The row-height floor
                // matches the notes view's 150 (user ruling
                // 2026-12-01 19:12), applied to the width
                // through the 9 / 16 ratio so the slide
                // keeps its exact shape.
                let slide_w = ((avail - gap) * (0.55 / 1.55))
                    .max(200.0)
                    .max(150.0 * 16.0 / 9.0);
                let img_h = slide_w * 9.0 / 16.0;
                // The left column is the slide alone (the
                // #212 row layout: no caption rides under it).
                ui.allocate_ui(egui::vec2(slide_w, img_h), |ui| {
                    self.thumb_ui(ui, &version_id, slot, slide_w);
                });
                let note_w = (avail - gap - slide_w).max(160.0);
                let mut box_rect: Option<egui::Rect> = None;
                // The in-box track toggle's union rect (org
                // mode), captured while the frame renders so
                // the hit layer below can carve it out.
                let mut toggle_rect: Option<egui::Rect> = None;
                // The in-box meta row's rect, captured the
                // same way: the hit layer's header band ends
                // below it (and below the toggle).
                let mut meta_rect: Option<egui::Rect> = None;
                ui.allocate_ui(egui::vec2(note_w, img_h), |ui| {
                    ui.with_layout(
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            // The note box is the column's
                            // only frame (the #212 form): it
                            // fills the column's whole height
                            // — the slide's height — and the
                            // row's meta rides inside it as
                            // its first row.
                            let box_h = ui.available_height();
                            let frame = egui::Frame::NONE
                                .fill(palette_color(HOVER_BG))
                                .corner_radius(egui::CornerRadius::same(6))
                                .inner_margin(egui::Margin {
                                    left: 14,
                                    right: 14,
                                    top: 12,
                                    bottom: 12,
                                })
                                .show(ui, |ui| {
                                    ui.set_min_width(note_w - 28.0);
                                    ui.set_min_height((box_h - 24.0).max(0.0));
                                    // The meta row — the
                                    // box's first row, on one
                                    // line: the page number,
                                    // then the page title
                                    // (12px, faint / weak; an
                                    // empty title takes no
                                    // space). No move buttons
                                    // ride here — the
                                    // page-order mapping in
                                    // this function's doc.
                                    let meta_row = ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "第 {} 页",
                                                slot + 1
                                            ))
                                            .size(12.0)
                                            .color(palette_color(TEXT_FAINT)),
                                        );
                                        if !title.is_empty() {
                                            ui.add_space(6.0);
                                            // Truncated, the full
                                            // title on hover (the
                                            // #212 notes-overflow
                                            // fix, user ruling
                                            // 2026-12-01, plan A):
                                            // nothing follows the
                                            // title in this row, so
                                            // it takes the rest of
                                            // the box width and
                                            // cuts there instead
                                            // of widening the
                                            // frame.
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&title)
                                                        .size(12.0)
                                                        .color(palette_color(TEXT_WEAK)),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&title);
                                        }
                                    });
                                    meta_rect = Some(meta_row.response.rect);
                                    ui.add_space(6.0);
                                    if org_on {
                                        // Dual-track toggle at
                                        // the right end of the
                                        // box's own top row
                                        // (the #406 / #212
                                        // placement); disabled
                                        // while this row's
                                        // editor is open.
                                        ui.horizontal(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(
                                                    egui::Align::Center,
                                                ),
                                                |ui| {
                                                    ui.add_enabled_ui(!is_editing, |ui| {
                                                        let mine_resp = ui
                                                            .selectable_label(
                                                                track_mine,
                                                                tr("我的备注"),
                                                            );
                                                        if mine_resp.clicked() {
                                                            track_flip = Some((
                                                                (version_id.clone(), slot),
                                                                true,
                                                            ));
                                                        }
                                                        let official_resp = ui
                                                            .selectable_label(
                                                                !track_mine,
                                                                tr("官方备注"),
                                                            );
                                                        if official_resp.clicked() {
                                                            track_flip = Some((
                                                                (version_id.clone(), slot),
                                                                false,
                                                            ));
                                                        }
                                                        toggle_rect = Some(
                                                            mine_resp
                                                                .rect
                                                                .union(official_resp.rect),
                                                        );
                                                    });
                                                },
                                            );
                                        });
                                        ui.add_space(6.0);
                                    }
                                    // The body region (the #212 notes-overflow
                                    // fix, user ruling 2026-12-01, plan A):
                                    // everything below the header band lives in
                                    // a scroll area whose height is what the
                                    // band leaves of the box — measured here,
                                    // not estimated, so the meta row and, in org
                                    // mode, the toggle row are accounted
                                    // exactly, and the hint line below rides
                                    // inside the same budget. A long note
                                    // scrolls inside its box; the box itself
                                    // never grows past the slide height.
                                    // Drag scrolling stays at the egui
                                    // default (touch only), so mouse drags
                                    // stay with text selection. The salt is
                                    // per version and page, so rows never
                                    // share a scroll state.
                                    let body_h = ui.available_height().max(0.0);
                                    let edit_rows =
                                        ((body_h / 19.0).floor() as usize).clamp(2, 5);
                                    egui::ScrollArea::vertical()
                                        .id_salt((
                                            "note-body-101",
                                            version_id.as_str(),
                                            slot,
                                        ))
                                        .max_height(body_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                        if is_editing {
                                            // The editor binds the
                                            // active track's buffer:
                                            // the mine track's own
                                            // buffer (seeded from
                                            // its shown text on
                                            // first edit), never
                                            // scripts_edit — the
                                            // official fold must
                                            // never see it.
                                            let buf = if mine_track {
                                                st.notes_mine_edit
                                                    .entry(slot)
                                                    .or_insert_with(|| shown.clone())
                                            } else {
                                                &mut st.scripts_edit[slot]
                                            };
                                            let resp = ui.add(
                                                egui::TextEdit::multiline(buf)
                                                    .desired_width(ui.available_width())
                                                    .desired_rows(edit_rows)
                                                    .frame(egui::Frame::NONE)
                                                    .hint_text("暂无讲稿"),
                                            );
                                            if st.notes_edit_focus {
                                                resp.request_focus();
                                                st.notes_edit_focus = false;
                                            }
                                            // Esc cancels (the
                                            // site-wide edit
                                            // rule): surrender
                                            // focus and let the
                                            // cancel handling
                                            // below restore the
                                            // buffer; the
                                            // focus-loss save the
                                            // surrender sets up is
                                            // suppressed there.
                                            if resp.has_focus()
                                                && ui.input(|i| {
                                                    i.key_pressed(egui::Key::Escape)
                                                })
                                            {
                                                cancel_slot = Some(slot);
                                                resp.surrender_focus();
                                            }
                                            if resp.lost_focus() {
                                                save_slot = Some(slot);
                                            }
                                        } else {
                                            // Display state (the
                                            // #212 box's form):
                                            // the note as weak
                                            // text; the editor
                                            // exists only while
                                            // the row is being
                                            // edited.
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(if shown.is_empty() {
                                                        "这一页暂无备注。"
                                                    } else {
                                                        &shown
                                                    })
                                                    .size(13.5)
                                                    .color(palette_color(TEXT_WEAK)),
                                                )
                                                .wrap(),
                                            );
                                        }
                                        if mine_track && track_my.is_none() {
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new(
                                                    "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                )
                                                .size(11.5)
                                                .color(palette_color(TEXT_FAINT)),
                                            );
                                        }
                                    });
                                });
                            box_rect = Some(frame.response.rect);
                        },
                    );
                });
                if !is_editing {
                    // Note-body hit layer (the #212
                    // discipline): laid over the frame's rect
                    // below its header band, so the padding
                    // ring and blank space are live too — a
                    // double-click on the body opens the
                    // editor, a single click deliberately does
                    // nothing. The header band — the meta row
                    // and, in org mode, the track toggle under
                    // it — is carved out whole, so its controls
                    // stay clickable and a double-click on them
                    // never opens the editor.
                    if let Some(full_rect) = box_rect {
                        let header_bottom = [
                            meta_rect.map(|r| r.max.y),
                            toggle_rect.map(|r| r.max.y),
                        ]
                        .into_iter()
                        .flatten()
                        .fold(full_rect.min.y, |a: f32, b: f32| a.max(b));
                        let body_rect = egui::Rect::from_min_max(
                            egui::pos2(full_rect.min.x, header_bottom),
                            full_rect.max,
                        );
                        if body_rect.height() > 0.0 {
                            let box_resp = ui.interact(
                                body_rect,
                                ui.scope_id().with(("note_box_101", slot)),
                                if covered {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::hover()
                                },
                            );
                            if covered {
                                if box_resp.double_clicked() {
                                    open_slot = Some(slot);
                                }
                                let _ = box_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("双击编辑备注");
                            } else {
                                let _ = box_resp.on_hover_text(
                                    "此版本讲稿数据不完整，备注只读。",
                                );
                            }
                        }
                    }
                }
            });
            ui.add_space(16.0);
        }
        // An Esc-cancelled edit restores its buffer from
        // the open-time text and never reaches the save
        // path — Esc means the edit did not happen. The
        // editor closes with it, and a recorded save failure
        // for the row is moot once its buffer is restored.
        if let Some(slot) = cancel_slot {
            if save_slot == Some(slot) {
                save_slot = None;
            }
            if let Some(base) = st.notes_edit_base.clone() {
                let mine = org_on
                    && st
                        .notes_tracks
                        .get(&(version_id.clone(), slot))
                        .is_some_and(|t| t.mine);
                if mine {
                    st.notes_mine_edit.insert(slot, base);
                } else if let Some(buf) = st.scripts_edit.get_mut(slot) {
                    *buf = base;
                }
            }
            if st.notes_editing == Some(slot) {
                st.notes_editing = None;
            }
            st.notes_edit_base = None;
            if st.notes_edit_failed == Some(slot) {
                st.notes_edit_failed = None;
            }
        }
        if let Some(slot) = save_slot {
            // Focus-loss commit, by track: a filed save
            // closes the editor; a failed official save
            // keeps it open with its buffer and marks the
            // row (the #212 failure discipline — the old
            // close-anyway behavior retires with the
            // convergence).
            let filed = self.commit_unit_note_edit(st, slot);
            if filed {
                if st.notes_editing == Some(slot) {
                    st.notes_editing = None;
                }
                st.notes_edit_base = None;
                if st.notes_edit_failed == Some(slot) {
                    st.notes_edit_failed = None;
                }
            } else {
                st.notes_edit_failed = Some(slot);
            }
        }
        // A dual-track toggle flip lands in the
        // identity-keyed track map; the row's shown text
        // re-derives from it next frame (the #212 pattern).
        if let Some(((fvid, fslot), mine)) = track_flip {
            let entry = st
                .notes_tracks
                .entry((fvid.clone(), fslot))
                .or_insert_with(|| {
                    let my = load_my_note(&fvid, fslot);
                    PresentNoteTrack {
                        mine: my.is_some(),
                        my_note: my,
                    }
                });
            entry.mine = mine;
        }
        // Opening a row's editor: another row's open editor
        // commits first (the notes-view (101) page-switch rule) — and
        // if that commit does not file, the old editor
        // stays and the new one does not open (the #212
        // guard). The new editor's base is the row's shown
        // text as it stands — which may be an earlier
        // failed commit's unsaved text, and a later Esc
        // returns to exactly that, never further back.
        if let Some(slot) = open_slot {
            // The new editor's base is captured BEFORE the
            // current row's commit: a filed official commit
            // clears the buffers (they re-seed from the saved
            // array next render), and the base must be the
            // row's text as it stood when its editor opened,
            // not the cleared state.
            let base = unit_note_shown(st, slot, org_on);
            if let Some(cur) = st.notes_editing {
                if cur != slot {
                    let filed = self.commit_unit_note_edit(st, cur);
                    if filed {
                        st.notes_editing = None;
                        st.notes_edit_base = None;
                        if st.notes_edit_failed == Some(cur) {
                            st.notes_edit_failed = None;
                        }
                    } else {
                        st.notes_edit_failed = Some(cur);
                    }
                }
            }
            if st.notes_editing != Some(slot) {
                st.notes_editing = Some(slot);
                st.notes_edit_base = Some(base);
                st.notes_edit_focus = true;
            }
        }
    }

    /// Commit the #406 personal-note editor (org dual-track,
    /// user ruling 2026-11-30): the buffer goes to the local
    /// client-settings KV only — the version's official
    /// scripts are never touched, so an official update can
    /// never overwrite a personal note (it only re-seeds the
    /// base shown while no personal note exists). An empty
    /// buffer deletes the personal note.
    fn save_my_note(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        store_my_note(&vid, light.slot, &new_text);
        light.my_note = if new_text.is_empty() {
            None
        } else {
            Some(new_text)
        };
        light.note_edit = None;
    }

    /// Close the Deck-context light ahead of a deck view-page
    /// switch: the switch opens its page over the deck frame,
    /// and the light may not stay floating above it (the
    /// #406 convergence disposition). An editor still open
    /// on the light commits first, through the same dispatch
    /// light_ui's focus loss uses — a close never eats an
    /// unsaved script (the #212 close discipline). No-op
    /// when no Deck light is open.
    pub(super) fn close_deck_light(&mut self) {
        let Some(pos) = self.overlays.iter().rposition(|o| {
            matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Deck { .. }))
        }) else {
            return;
        };
        if let Overlay::Light(mut light) = self.overlays.remove(pos) {
            if light.note_edit.is_some() {
                if self.org_attached() && light.note_mine {
                    self.save_my_note(&mut light);
                } else {
                    self.save_light_note(&mut light);
                }
            }
        }
    }

    /// Close the open light, whichever context it carries
    /// (Unit / Plain / Deck) — the bottom-bar view
    /// switches' close-first. #105 is an overlay that every
    /// view body renders in its own place (the substitution
    /// in the content / index / showroom bodies and in
    /// seq_thumbs_body / notes_body / normal_slot_body), so
    /// a switch that leaves it open installs its view where
    /// nobody can see it: the slot lands, the lit state
    /// follows, and the screen stays on the light. The
    /// close runs the same note commit as close_deck_light
    /// — an editor still open on the light files first, a
    /// close never eats an unsaved script. No-op when no
    /// light is open.
    pub(super) fn close_light(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        else {
            return;
        };
        if let Overlay::Light(mut light) = self.overlays.remove(pos) {
            if light.note_edit.is_some() {
                if self.org_attached() && light.note_mine {
                    self.save_my_note(&mut light);
                } else {
                    self.save_light_note(&mut light);
                }
            }
        }
    }

    /// Whether this light is the Deck-context light of the
    /// deck frame currently on top of the showroom stack —
    /// the gate both the showroom host (showroom_body) and
    /// the overlay stack's keep condition read, so a light
    /// whose deck is gone is never rendered or kept.
    pub(super) fn deck_light_matches(&self, light: &LightState) -> bool {
        let LightCtx::Deck { item } = &light.ctx else {
            return false;
        };
        match self.showroom.stack.top() {
            SrFrame::Deck(d) => s(&d.item, "id") == s(item, "id"),
            _ => false,
        }
    }
}

impl App {

    /// Render #406 stage slide (.big-slide): full-resolution real page
    /// rendered directly from the PPTX package (never reuses thumbnails).
    /// Returns true when the stage was double-clicked to launch live show.
    /// Renders the stage; returns (double-clicked → present,
    /// the stage's rect). The rect rides along for the
    /// drag-bind resolve pass: the stage is the drag's primary
    /// drop target (drag-bind design §2.4).
    fn light_stage_ui(
        &mut self,
        ui: &mut egui::Ui,
        version: &Value,
        slot: usize,
        width: f32,
        eyebrow: &str,
        version_tag: &str,
    ) -> (bool, egui::Rect) {
        let h = width * 9.0 / 16.0;
        let version_id = s(version, "id");
        let target_px = (width * ui.ctx().pixels_per_point()).round().max(1280.0) as u32;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        let state = self.stage_slide(&version_id, slot, target_px);
        match state {
            ThumbState::Ready(tex) => {
                ui.painter().rect_filled(rect, 6.0, palette_color(PANEL_BG));
                let inner = rect.shrink(1.0);
                let ts = tex.size_vec2();
                let draw_rect = if ts.x > 0.0 && ts.y > 0.0 {
                    let scale = (inner.width() / ts.x).min(inner.height() / ts.y);
                    egui::Rect::from_center_size(inner.center(), ts * scale)
                } else {
                    inner
                };
                // The stage is a radius-6 panel (the rounded
                // ground above, the Inside stroke below); the
                // slide texture must wear the panel's inner arc
                // (5) or its square corners poke past the
                // panel's rounded corners (user report
                // 2026-11-30).
                paint_tex_rounded(
                    ui.painter(),
                    tex.id(),
                    draw_rect,
                    egui::CornerRadius::same(5),
                );
                ui.painter().rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
            }
            ThumbState::Loading => {
                let painter = ui.painter();
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "正在渲染真实页面…",
                    egui::FontId::new(13.5, egui::FontFamily::Proportional),
                    palette_color(TEXT_WEAK),
                );
            }
            ThumbState::Failed(_) => {
                let painter = ui.painter();
                painter.rect_filled(rect, 6.0, palette_color(HOVER_BG));
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, palette_color(LINE_34)),
                    egui::StrokeKind::Inside,
                );
                let inner = rect.shrink(24.0);
                let clip = painter.with_clip_rect(inner);
                let mut y = inner.min.y;
                if !eyebrow.is_empty() {
                    let g = clip.layout_no_wrap(
                        eyebrow.to_string(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        palette_color(TEXT_FAINT),
                    );
                    y += g.size().y + 8.0;
                    clip.galley(inner.min, g, palette_color(TEXT_FAINT));
                }
                let title = page_title(version, slot);
                if !title.is_empty() {
                    let title_size = (width * 0.032).clamp(20.0, 32.0);
                    let g = clip.layout(
                        title,
                        egui::FontId::new(title_size, egui::FontFamily::Proportional),
                        palette_color(TEXT_MAIN),
                        inner.width(),
                    );
                    let g_h = g.size().y;
                    clip.galley(egui::pos2(inner.min.x, y), g, palette_color(TEXT_MAIN));
                    y += g_h + 10.0;
                }
                let desc = page_desc(version, slot);
                if !desc.is_empty() && y < inner.max.y - 36.0 {
                    let g = clip.layout(
                        desc.clone(),
                        egui::FontId::new(14.5, egui::FontFamily::Proportional),
                        palette_color(TEXT_WEAK),
                        inner.width(),
                    );
                    clip.galley(egui::pos2(inner.min.x, y), g, palette_color(TEXT_WEAK));
                }
                let foot_h = 24.0;
                let rule_y = inner.max.y - foot_h - 8.0;
                if rule_y > inner.min.y + 40.0 {
                    painter.line_segment(
                        [
                            egui::pos2(inner.min.x, rule_y),
                            egui::pos2(inner.max.x, rule_y),
                        ],
                        egui::Stroke::new(1.0, palette_color(LINE_34)),
                    );
                }
                let foot_left = if desc.is_empty() {
                    format!("第 {} 页", slot + 1)
                } else {
                    desc
                };
                let fl = clip.layout_no_wrap(
                    foot_left,
                    egui::FontId::new(12.0, egui::FontFamily::Proportional),
                    palette_color(TEXT_FAINT),
                );
                clip.galley(
                    egui::pos2(inner.min.x, inner.max.y - fl.size().y),
                    fl,
                    palette_color(TEXT_FAINT),
                );
                if !version_tag.is_empty() {
                    let fr = clip.layout_no_wrap(
                        version_tag.to_string(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        palette_color(TEXT_FAINT),
                    );
                    clip.galley(
                        egui::pos2(inner.max.x - fr.size().x, inner.max.y - fr.size().y),
                        fr,
                        palette_color(TEXT_FAINT),
                    );
                }
            }
        }
        (
            resp.on_hover_text("真实页面预览 · ←/→ 翻页 · 双击进入放映")
                .double_clicked(),
            rect,
        )
    }

    pub(super) fn light_ui(&mut self, ui: &mut egui::Ui, mut light: LightState) -> Option<Overlay> {
        let mut request = None;
        let mut unbind = None;
        // The language-module card clicked this frame
        // (target version + slot), recorded by the render
        // pass and applied to the light's module selection
        // in the epilogue, beside the bind it may ride with.
        let mut select_card: Option<(String, i64)> = None;
        // The module whose "+" button was double-clicked
        // this frame (language code + display name); the
        // epilogue jumps to the #30 wall bind pick for
        // exactly that language.
        let mut bind_jump: Option<(String, String)> = None;
        // The module whose deferred "+" single click came
        // due this frame — set by the pending-commit
        // governor in the epilogue, never by the render
        // pass; the epilogue jumps to the #31 bind pick.
        let mut bind31_jump: Option<(String, String)> = None;
        // A module's "+" was clicked this frame, in either
        // form: the pending-commit governor stands down —
        // the render pass has already written the pending
        // item's new state.
        let mut plus_touched = false;
        // The module whose switch button was clicked this
        // frame (language code); the epilogue swaps the
        // stage to that language's version.
        let mut set_main: Option<String> = None;
        // A drag-bind drop on the stage / own module: applied
        // directly in the epilogue, WITHOUT the move-bind
        // confirm the click path keeps (drag-bind design §六,
        // D8 — the drag's hover copy already promised the
        // outcome, and Ctrl+Z is the way back).
        let mut drag_request: Option<PageBindingRequest> = None;
        // A language name chosen in the add-language panel.
        let mut add_lang: Option<String> = None;
        // Drag geometry collected while rendering: the stage
        // rect (the primary drop target), each module's rect
        // (secondary targets / invalid dimming), each card's
        // rect (the bound source's dim-out), and the sidebar
        // column's (left, width, body bottom) for the unbind
        // zone the resolve pass paints at the rail's foot.
        let mut stage_rect = egui::Rect::NOTHING;
        let mut module_rects: Vec<(String, egui::Rect)> = Vec::new();
        let mut card_hits: Vec<BindCardHit> = Vec::new();
        // Cross-source binding maintenance (user ruling
        // 2026-12-02): the cross section's group geometry
        // and card hits for the CrossPress resolve pass, and
        // its deferred cut / paste actions for the epilogue.
        let mut cross_groups: Vec<(String, egui::Rect)> = Vec::new();
        let mut cross_hits: Vec<CrossCardHit> = Vec::new();
        let mut cross_acts = CrossActs::default();
        let mut side_zone: Option<(f32, f32, f32)> = None;
        // The language rail's collapse toggle clicked this
        // frame (user ruling 2026-12-03): recorded by the
        // render pass (the rail header's fold button, or the
        // folded strip's expand button) and applied to the
        // App state in the epilogue, beside the other
        // deferred actions. Some(true) folds, Some(false)
        // reopens.
        let mut rail_toggle: Option<bool> = None;
        // #105 drawer (phase 2): its rail entry button was
        // removed by the 2026-12-01 module redesign (the
        // cross-source pick now lives on each module's +
        // button), so `open_drawer` never arms; the drawer
        // face and its settlement below stay in place,
        // unreachable, until a later cleanup line retires
        // them (see this line's REPORT).
        let open_drawer = false;
        let mut drawer_acts = DrawerActions::default();
        // A drawer anchored to another page (paged away, or a
        // different light's page) retires on sight: its binds
        // were snapshotted to that page (drag design §3.2),
        // and the language faces recompute per page.
        if let Some(drawer) = &self.bind_drawer {
            if !drawer.matches(&light) {
                self.bind_drawer = None;
            }
        }
        if light.targets.is_empty() {
            light.target_index = 0;
        } else {
            light.target_index = light.target_index.min(light.targets.len() - 1);
        }

        // Keyboard page navigation (←/→, PageUp/PageDown)
        // matching #406 slide flips: it walks the light's
        // page sequence (a single version's pages for the
        // Unit / Plain contexts, the deck's flattened order
        // for Deck), wrapping at both ends, and writes the
        // landing page back into the parent frame live — the
        // unit frame's selected page, or the deck frame's
        // (the convergence's form of the old preview's
        // close-time fold: the write happens as you flip, so
        // closing needs no fold at all).
        if !ui.ctx().egui_wants_keyboard_input() {
            let total = light.pages.len();
            if total > 1 {
                let prev = ui.input(|inp| {
                    inp.key_pressed(egui::Key::ArrowLeft) || inp.key_pressed(egui::Key::PageUp)
                });
                let next = ui.input(|inp| {
                    inp.key_pressed(egui::Key::ArrowRight) || inp.key_pressed(egui::Key::PageDown)
                });
                let landed = if prev {
                    Some(if light.index == 0 {
                        total - 1
                    } else {
                        light.index - 1
                    })
                } else if next {
                    Some((light.index + 1) % total)
                } else {
                    None
                };
                if let Some(index) = landed {
                    light.sync_to(index);
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.unit_id == light.unit_id {
                            st.selected_page = Some(light.slot);
                            st.visual_sel = Some(UnitVisualSel::Page(light.slot));
                        }
                    }
                    if let LightCtx::Deck { item } = &light.ctx {
                        let item_id = s(item, "id");
                        if let SrFrame::Deck(deck) = self.showroom.stack.top_mut() {
                            if s(&deck.item, "id") == item_id {
                                deck.selected_page = Some(light.index);
                            }
                        }
                    }
                }
            }
        }

        // Resolve version eyebrow, version-policy footer, and optional Chinese original (#lbOrig).
        let ver_id = s(&light.version, "id");
        let page_count = i(&light.version, "page_count").max(1) as usize;
        // The frame derivations below speak for the light's
        // OWN unit frame only: a light opened from the index
        // detail (#7c, user ruling 2026-11-30) renders above
        // the index page while the content stack may hold
        // another unit's frame — that frame must not lend
        // this light its name, language or original. On the
        // content page the invariant already holds
        // (open_light builds the light from that very frame),
        // so the guard changes nothing there.
        let top_unit = match self.content.stack.top() {
            ContentFrame::Unit(st) if st.unit_id == light.unit_id => Some(st),
            _ => None,
        };
        let (unit_name, cur_lang, version_tag, zh_orig) = if let Some(st) = top_unit {
                let uname = st
                    .detail
                    .get("unit")
                    .map(|u| s(u, "name"))
                    .unwrap_or_default();
                let rows = rendition_rows(&st.detail);
                let cur_row = rows.iter().find(|r| {
                    r.working.as_ref().is_some_and(|w| s(w, "id") == ver_id)
                        || r.versions.iter().any(|v| s(v, "id") == ver_id)
                });
                // The stage version's OWN language
                // (per-version model, user ruling
                // 2026-12-03); its row's birth language
                // stands in while the stamp is empty.
                let lang = {
                    let own = s(&light.version, "lang");
                    if !own.is_empty() {
                        own
                    } else {
                        cur_row
                            .map(|r| r.lang.clone())
                            .unwrap_or_else(|| "zh".to_string())
                    }
                };
                let semver = s(&light.version, "semver");
                let ver_txt = if semver.is_empty() {
                    "草稿".to_string()
                } else {
                    format!("v{semver}")
                };
                let policy_txt = match &st.entry_policy {
                    Some(EntryPolicyView::Locked { .. }) => "锁定版本",
                    _ => "跟随最新",
                };
                let tag = format!("{ver_txt} · {policy_txt}");
                let orig = if lang != "zh" {
                    // The Chinese original: the first version
                    // whose OWN language is Chinese (per-version
                    // model), rows in payload order, a row's
                    // working / latest / numbered versions in
                    // that order.
                    let zh_version = rows.iter().find_map(|zr| {
                        zr.working
                            .iter()
                            .chain(zr.latest.iter())
                            .chain(zr.versions.iter())
                            .find(|v| {
                                let own = lang_code_of(&s(v, "lang"));
                                (if own.is_empty() {
                                    lang_code_of(&zr.lang)
                                } else {
                                    own
                                }) == "zh"
                            })
                            .cloned()
                    });
                    zh_version.and_then(|zv| {
                            let zvid = s(&zv, "id");
                            let zpages = i(&zv, "page_count").max(0) as usize;
                            if zpages == 0 {
                                return None;
                            }
                            let mapped_slot = light
                                .bindings
                                .iter()
                                .find(|b| {
                                    s(b, "from_version_id") == zvid
                                        && s(b, "to_version_id") == ver_id
                                        && i(b, "to_slot") == light.slot as i64
                                        && s(b, "kind") != "missing"
                                })
                                .map(|b| i(b, "from_slot").max(0) as usize)
                                .unwrap_or(light.slot)
                                .min(zpages - 1);
                            let zsem = s(&zv, "semver");
                            let zlabel = if zsem.is_empty() {
                                "草稿".to_string()
                            } else {
                                format!("v{zsem}")
                            };
                            Some((
                                page_title(&zv, mapped_slot),
                                page_desc(&zv, mapped_slot),
                                page_note(&zv, mapped_slot),
                                zlabel,
                            ))
                        })
                } else {
                    None
                };
                (uname, lang, tag, orig)
            } else {
                (String::new(), "zh".to_string(), String::new(), None)
            };

        // The eyebrow's position counts the sequence the
        // user is actually paging: a version's own pages for
        // Unit / Plain (the same numbers as before), the
        // deck's flattened order for Deck.
        let (pos, total) = match &light.ctx {
            LightCtx::Deck { .. } => (light.index + 1, light.pages.len().max(1)),
            _ => (light.slot + 1, page_count),
        };
        let eyebrow = if cur_lang != "zh" {
            format!(
                "{} · {} / {} · {}",
                unit_name,
                pos,
                total,
                cur_lang.to_uppercase()
            )
        } else if unit_name.is_empty() {
            format!("{} / {}", pos, total)
        } else {
            format!("{} · {} / {}", unit_name, pos, total)
        };

        let mut launch_present = false;

        // Language modules (language module phase 1, PLAN
        // §3.1): one candidate module per language of the
        // global list, in list order — the current page's own
        // language builds none — then any target language the
        // list does not name, in target order. A module's
        // target is the block's latest version in that
        // language, when one exists. The candidate set is
        // what replaces the old single-target segctl rail;
        // which candidates reach the rail is the membership
        // filter below (language priority, user ruling
        // 2026-12-02: bound languages only).
        // The current page's own language, as a CODE: the
        // derivations above hand back the rendition row's raw
        // `lang` string, which is not guaranteed code-form (it
        // may carry a display name — import's normalization
        // helper exists for exactly those rows — or be empty
        // when unset). The module codes are codes, so the raw
        // string can fail to match its own module and the
        // current language renders a module for itself (user
        // ruling 2026-12-01: the language rail lists only the
        // OTHER languages). Normalize with the same table the
        // import / marking paths use; an unset language is
        // Chinese by the standing default.
        let bind_cur_lang = {
            // With a main-language swap live, the language
            // the modules exclude is the MAIN language (the
            // stage's language), not the page's own — the
            // 19:05 exclusion follows the main view (user
            // ruling 2026-12-01). Frame lights derive the
            // same value from the stage version below; Plain
            // lights have no frame to derive from, so the
            // recorded choice leads for every context.
            let raw = if let Some(main) = &light.main_lang {
                main.clone()
            } else if top_unit.is_some() {
                cur_lang.clone()
            } else if !light.cur_lang.is_empty() {
                light.cur_lang.clone()
            } else {
                cur_lang.clone()
            };
            let code = lang_code_of(&raw);
            if code.is_empty() {
                "zh".to_string()
            } else {
                code
            }
        };
        let mut modules: Vec<LangModule> = Vec::new();
        for (code, name) in self.content_language_pairs() {
            if code == bind_cur_lang || modules.iter().any(|m| m.code == code) {
                continue;
            }
            let target = light
                .targets
                .iter()
                .find(|t| t.lang == code)
                .cloned();
            modules.push(LangModule {
                code,
                name,
                target,
            });
        }
        for t in &light.targets {
            if lang_code_of(&t.lang) == bind_cur_lang
                || modules.iter().any(|m| m.code == t.lang)
            {
                continue;
            }
            modules.push(LangModule {
                code: t.lang.clone(),
                name: lang_display_name(&t.lang),
                target: Some(t.clone()),
            });
        }
        // Module order (phase 2): the global list order is
        // the base; modules with bound pages come first as a
        // stable partition — group-internal order stays the
        // list order (bound measured by the same predicate
        // the module status line uses).
        // Rail membership (language priority, user ruling
        // 2026-12-02): only languages the current page is
        // actually bound into keep a module — a language the
        // list names but this page has nothing in (one added
        // a moment ago included) builds none. It is reached
        // through the 新增语言 panel instead, whose rows
        // jump straight into the bind pick; the module
        // appears once the first binding lands. Bound is the
        // status line's own measure: a binding between the
        // stage version and the module's target version, in
        // either direction while a main-language swap is
        // live (the stored rows may run stage-ward).
        {
            let cur_vid = s(&light.version, "id");
            let bound_of = |m: &LangModule| -> bool {
                m.target.as_ref().is_some_and(|t| {
                    let tid = s(&t.version, "id");
                    light.bindings.iter().any(|b| {
                        (s(b, "from_version_id") == cur_vid
                            && s(b, "to_version_id") == tid)
                            || (light.main_lang.is_some()
                                && s(b, "from_version_id") == tid
                                && s(b, "to_version_id") == cur_vid)
                    })
                })
            };
            modules.sort_by_key(|m| if bound_of(m) { 0 } else { 1 });
            modules.retain(|m| bound_of(m));
        }
        // The drag state at render time: an armed press
        // suppresses the cards' click-bind (the release that
        // ends a drag must not also read as a click — the
        // resolve pass owns that release).
        let bind_drag_armed = light
            .bind_press
            .as_ref()
            .is_some_and(|p| p.gate.armed);

        // Render inside CentralPanel (.sheetpage #lightDlg inside #pageHost):
        // top bar, 268px left sidebar, and 46px bottom bar remain visible.
        egui::Frame::NONE
            .fill(palette_color(APP_BG))
            .inner_margin(egui::Margin {
                left: 22,
                right: 22,
                top: 16,
                bottom: 16,
            })
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let avail_h = ui.available_height();
                // Language-rail collapse (user ruling
                // 2026-12-03): folded, the rail leaves only
                // a slim expand strip and the stage column
                // takes the rest of the content width; the
                // stage's own fit below re-derives from
                // left_width, so the slide grows into the
                // freed space on its own.
                let rail_collapsed = self.light_rail_collapsed;
                let side_width = if rail_collapsed { 30.0 } else { 300.0 };
                let left_width = (avail_w - 14.0 - side_width).max(260.0);
                // The unbind zone's anchor for the drag resolve
                // pass: the sidebar column's left edge and the
                // light body's bottom (the zone is painted
                // viewport-fixed at the rail's foot, below the
                // scrolling rail content).
                side_zone = Some((
                    ui.max_rect().min.x + left_width + 14.0,
                    side_width,
                    ui.max_rect().max.y,
                ));
                // Notes split (user ruling 2026-12-03): the
                // stage's height budget is whatever the
                // notes pane leaves behind — the pane's
                // dragged height plus the invisible split
                // band while open, just the slim reopen
                // edge while closed — where a fixed 140
                // used to be reserved no matter what the
                // notes held. Together with left_width
                // (set by the rail above) the stage's fit
                // frame is now driven on both axes, and
                // the slide follows a change to either.
                let note_h_max =
                    (avail_h * LIGHT_NOTE_H_MAX_RATIO).max(LIGHT_NOTE_H_MIN);
                let note_h =
                    self.light_note_h.clamp(LIGHT_NOTE_H_MIN, note_h_max);
                let note_reserve = if self.light_note_closed {
                    LIGHT_NOTE_EDGE_H
                } else {
                    LIGHT_NOTE_SPLIT_H + note_h
                };
                let stage_width = left_width
                    .min(((avail_h - note_reserve).max(220.0)) * 16.0 / 9.0)
                    .max(260.0);
                let stage_px = (stage_width * ui.ctx().pixels_per_point())
                    .round()
                    .max(1280.0) as u32;
                if let Some(next) = light.pages.get(light.index + 1) {
                    let _ = self.stage_slide(&s(&next.version, "id"), next.slot, stage_px);
                }
                if light.index > 0 {
                    let prev = &light.pages[light.index - 1];
                    let _ = self.stage_slide(&s(&prev.version, "id"), prev.slot, stage_px);
                }

                // Scrollbar hidden, scrolling kept (user
                // ruling 2026-12-02): the language rail
                // shares this one body ScrollArea, and its
                // floating bar overlays the rail's right
                // edge — the bound-page cards under it.
                // AlwaysHidden drops the bar entirely;
                // wheel / drag scrolling is untouched, and
                // the width the bar floated over returns
                // to the content.
                egui::ScrollArea::vertical()
                    .id_salt("light_406_body")
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                    )
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            // ---- Left: .lb-main (stage + .note-box + optional .orig-box) ----
                            ui.vertical(|ui| {
                                ui.set_width(left_width);
                                if stage_width < left_width {
                                    ui.horizontal(|ui| {
                                        ui.add_space(((left_width - stage_width) / 2.0).max(0.0));
                                        let (present, rect) = self.light_stage_ui(
                                            ui,
                                            &light.version,
                                            light.slot,
                                            stage_width,
                                            &eyebrow,
                                            &version_tag,
                                        );
                                        stage_rect = rect;
                                        if present {
                                            launch_present = true;
                                        }
                                    });
                                } else {
                                    let (present, rect) = self.light_stage_ui(
                                        ui,
                                        &light.version,
                                        light.slot,
                                        stage_width,
                                        &eyebrow,
                                        &version_tag,
                                    );
                                    stage_rect = rect;
                                    if present {
                                        launch_present = true;
                                    }
                                }
                                // Notes split band (user ruling
                                // 2026-12-03): an invisible hit
                                // strip in the seam between the
                                // stage and the notes box — no
                                // line is ever painted; hovering
                                // it shows the vertical-resize
                                // cursor. Dragging moves the
                                // seam: down shrinks the notes
                                // box and the stage grows, up
                                // grows the box; a drag that
                                // would take the box below
                                // LIGHT_NOTE_CLOSE_UNDER closes
                                // the pane instead, and while
                                // closed this same slot is the
                                // slim edge an upward drag
                                // reopens from — close and open
                                // are the one gesture, no button.
                                // Press discipline is the
                                // sidebar stripe's: only a press
                                // that starts inside the strip
                                // engages it, so stage clicks,
                                // page flips and drag-bind
                                // gestures never see it. While
                                // the note editor is open the
                                // strip is hover-only: the pane
                                // cannot be resized or closed
                                // mid-edit. The drag writes the
                                // App state directly (the
                                // sidebar stripe's pattern) and
                                // persists on release; the
                                // stage above re-fits next frame
                                // from the new reserve, the box
                                // below follows live.
                                let band_h = if self.light_note_closed {
                                    LIGHT_NOTE_EDGE_H
                                } else {
                                    LIGHT_NOTE_SPLIT_H
                                };
                                let (_, band_resp) = ui.allocate_exact_size(
                                    egui::vec2(left_width, band_h),
                                    if light.note_edit.is_some() {
                                        egui::Sense::hover()
                                    } else {
                                        egui::Sense::click_and_drag()
                                    },
                                );
                                if band_resp.dragged() {
                                    let dy = band_resp.drag_delta().y;
                                    if self.light_note_closed {
                                        if dy < 0.0 {
                                            self.light_note_closed = false;
                                            self.light_note_h = LIGHT_NOTE_H_MIN;
                                        }
                                    } else {
                                        let h = self.light_note_h - dy;
                                        if h < LIGHT_NOTE_CLOSE_UNDER {
                                            self.light_note_closed = true;
                                        } else {
                                            self.light_note_h = h
                                                .clamp(LIGHT_NOTE_H_MIN, note_h_max);
                                        }
                                    }
                                }
                                if band_resp.drag_stopped() {
                                    save_light_note_h(self.light_note_h);
                                    save_light_note_closed(self.light_note_closed);
                                }
                                if band_resp.hovered() || band_resp.dragged() {
                                    ui.ctx().set_cursor_icon(
                                        egui::CursorIcon::ResizeVertical,
                                    );
                                }
                                let _ = band_resp.on_hover_text(tr(
                                    if self.light_note_closed {
                                        "向上拖动打开备注栏"
                                    } else {
                                        "拖动调整备注栏高度，拖到底关闭"
                                    },
                                ));
                                // The notes box itself (rendered
                                // live from the App state the
                                // band may have just moved): a
                                // closed pane skips the whole
                                // block below — data loads, the
                                // frame, its hit layer and the
                                // commit all resume untouched on
                                // reopen.
                                if !self.light_note_closed {
                                // #406 dual-track notes (org mode,
                                // user ruling 2026-11-30): with an
                                // organization session attached, a
                                // toggle — official (the version's
                                // script, read-only) vs mine (a
                                // personal note stored only on this
                                // machine) — rides at the right
                                // end of the note box's own top row
                                // (placement ruling 2026-11-30,
                                // option B: inside the box, where
                                // the deleted caption row's right
                                // corner would have put it; it is
                                // rendered inside the frame below
                                // and carved out of the box's
                                // double-click hit layer). The
                                // personal note reloads whenever
                                // the light's version or page
                                // changes, and an existing one
                                // makes its track the default.
                                let org_on = self.org_attached();
                                // Notes split sizing (user ruling
                                // 2026-12-03): the box's height is
                                // the App's dragged height, read
                                // live so a band drag lands the
                                // same frame. The read-only text
                                // gets whatever the frame margins
                                // and (in org mode) the track
                                // toggle leave of it.
                                let note_box_h = self
                                    .light_note_h
                                    .clamp(LIGHT_NOTE_H_MIN, note_h_max);
                                let note_text_cap = (note_box_h
                                    - 24.0
                                    - if org_on { 30.0 } else { 0.0 })
                                .max(24.0);
                                let note_vid = s(&light.version, "id");
                                if light.my_note_key.as_ref()
                                    != Some(&(note_vid.clone(), light.slot))
                                {
                                    light.my_note = load_my_note(&note_vid, light.slot);
                                    light.note_mine = light.my_note.is_some();
                                    light.my_note_key = Some((note_vid, light.slot));
                                }
                                let mut commit_note = false;
                                let mut note = page_note(&light.version, light.slot);
                                if note.is_empty() {
                                    // A page whose version payload
                                    // carries no full scripts array
                                    // (a deck page resolved to a
                                    // placeholder) still shows the
                                    // note its sequence was built
                                    // with — read-only, the #212
                                    // uncovered disposition.
                                    if let Some(page) = light.cur_page() {
                                        note = page.note.clone();
                                    }
                                }
                                // #406 note inline edit (user
                                // ruling 2026-11-30): when the
                                // version carries its FULL
                                // scripts array the note is
                                // editable in place — a multiline
                                // editor opens, focus loss commits
                                // through save_light_note (full-array
                                // PUT, never a bump), Esc cancels
                                // (the overlay Esc routing cancels
                                // an active edit before closing). A
                                // version without the full array
                                // stays read-only: PUTting a partial
                                // array would blank scripts at
                                // slots this view never loaded (the
                                // SrPresentState warning in main.rs).
                                // Entry gesture (user ruling
                                // 2026-11-30, option B, superseding
                                // the same day's click-to-edit for
                                // this box only): a DOUBLE-click
                                // anywhere in the box — padding,
                                // blank space and the hint line
                                // included — opens the editor; a
                                // single click does nothing. The
                                // hit layer is the interact laid
                                // over the frame rect right after
                                // the frame below.
                                let has_scripts = light
                                    .version
                                    .get("scripts")
                                    .is_some_and(Value::is_array);
                                // Dual-track derivation (org
                                // mode): the official track
                                // is read-only; the mine
                                // track shows the personal
                                // note — or the official
                                // text as its not-yet-saved
                                // base — and is always
                                // editable (it writes only
                                // the local KV, never the
                                // version's scripts, so the
                                // full-array guard does not
                                // apply to it). Outside org
                                // mode the box is the one
                                // official note, editable
                                // exactly as before.
                                let mine_track = org_on && light.note_mine;
                                let shown: String = if mine_track {
                                    light
                                        .my_note
                                        .clone()
                                        .unwrap_or_else(|| note.clone())
                                } else {
                                    note.clone()
                                };
                                let editable =
                                    if org_on { mine_track } else { has_scripts };
                                // Union rect of the in-box track
                                // toggle's labels, captured while
                                // the frame renders; the whole-box
                                // hit layer below carves it out so
                                // the toggle stays clickable and a
                                // double-click on it never opens
                                // the editor. None when org mode
                                // is off (no toggle in the box).
                                let mut toggle_rect: Option<egui::Rect> = None;
                                // Prototype .note-box: --panel2 fill, 12/14 padding;
                                // radius 6 here, not the prototype's 12px — pulled
                                // back into the site radius scale 0/2/4/6 (user
                                // ruling 2026-11-30).
                                let note_frame = egui::Frame::NONE
                                    .fill(palette_color(HOVER_BG))
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin {
                                        left: 14,
                                        right: 14,
                                        top: 12,
                                        bottom: 12,
                                    })
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width((left_width - 28.0).max(120.0));
                                            if org_on {
                                                // Track toggle at the
                                                // right end of the
                                                // box's own top row
                                                // (placement ruling
                                                // 2026-11-30, option
                                                // B); disabled while
                                                // the editor is open,
                                                // as before. Its
                                                // labels' union rect
                                                // is captured so the
                                                // hit layer below
                                                // can carve it out.
                                                ui.horizontal(|ui| {
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add_enabled_ui(
                                                                light.note_edit.is_none(),
                                                                |ui| {
                                                                    let mine_resp = ui
                                                                        .selectable_label(
                                                                            light.note_mine,
                                                                            tr("我的备注"),
                                                                        );
                                                                    if mine_resp.clicked() {
                                                                        light.note_mine = true;
                                                                    }
                                                                    let official_resp = ui
                                                                        .selectable_label(
                                                                            !light.note_mine,
                                                                            tr("官方备注"),
                                                                        );
                                                                    if official_resp.clicked() {
                                                                        light.note_mine = false;
                                                                    }
                                                                    toggle_rect = Some(
                                                                        mine_resp
                                                                            .rect
                                                                            .union(official_resp.rect),
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                                ui.add_space(6.0);
                                            }
                                            if light.note_edit.is_some() {
                                                let resp = ui.add(
                                                    egui::TextEdit::multiline(
                                                        light
                                                            .note_edit
                                                            .as_mut()
                                                            .expect("note editor open"),
                                                    )
                                                    .desired_width(
                                                        (left_width - 28.0).max(120.0),
                                                    )
                                                    .desired_rows(4),
                                                );
                                                if light.note_edit_focus {
                                                    resp.request_focus();
                                                    light.note_edit_focus = false;
                                                }
                                                if resp.lost_focus() {
                                                    commit_note = true;
                                                }
                                            } else {
                                                // The read-only text
                                                // rides in a capped
                                                // scroll area so the
                                                // box keeps the
                                                // dragged height
                                                // however long the
                                                // note runs (notes
                                                // split, user ruling
                                                // 2026-12-03); the
                                                // mine-track hint
                                                // travels with it.
                                                egui::ScrollArea::vertical()
                                                    .id_salt("light_note_text")
                                                    .max_height(note_text_cap)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(if shown.is_empty() {
                                                                    "这一页暂无备注。"
                                                                } else {
                                                                    &shown
                                                                })
                                                                .size(13.5)
                                                                .color(palette_color(TEXT_WEAK)),
                                                            )
                                                            .wrap(),
                                                        );
                                                        if mine_track && light.my_note.is_none() {
                                                            ui.add_space(4.0);
                                                            ui.label(
                                                                egui::RichText::new(
                                                                    "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                                )
                                                                .size(11.5)
                                                                .color(palette_color(TEXT_FAINT)),
                                                            );
                                                        }
                                                    });
                                            }
                                            if light.note_edit.is_some()
                                                && mine_track
                                                && light.my_note.is_none()
                                            {
                                                ui.add_space(4.0);
                                                ui.label(
                                                    egui::RichText::new(
                                                        "尚无我的备注：当前显示官方备注，双击备注框即可在此基础上新建（只存本机）。",
                                                    )
                                                    .size(11.5)
                                                    .color(palette_color(TEXT_FAINT)),
                                                );
                                            }
                                            // Hold the box at the
                                            // dragged height when its
                                            // content runs shorter
                                            // (the frame's vertical
                                            // margins ride on top of
                                            // this floor).
                                            ui.set_min_height(
                                                (note_box_h - 24.0).max(0.0),
                                            );
                                        });
                                    });
                                // Whole-box hit layer for the note
                                // box (user ruling 2026-11-30,
                                // option B): laid over the frame's
                                // rect, so the padding ring,
                                // blank space beside/below the text
                                // and the mine-track hint line are
                                // live too — not just the text's
                                // layout rect. Editable: a
                                // double-click anywhere in the box
                                // opens the editor (a single click
                                // deliberately does nothing);
                                // read-only: hover explains why.
                                // Click/hover senses only — drags
                                // fall through to the page
                                // ScrollArea, so scrolling from
                                // inside the box still works. The
                                // in-box toggle's rect is carved
                                // out (placement ruling
                                // 2026-11-30): a single rect
                                // cannot have a hole, so the
                                // remaining surface is laid as up
                                // to four strips — above the
                                // toggle's band, the band's left
                                // and right remainders, and below
                                // the band — each its own
                                // interact under an indexed salt.
                                if light.note_edit.is_none() {
                                    let full_rect = note_frame.response.rect;
                                    let mut hit_rects: Vec<egui::Rect> = Vec::new();
                                    match toggle_rect {
                                        Some(t) => {
                                            let strips = [
                                                egui::Rect::from_min_max(
                                                    full_rect.min,
                                                    egui::pos2(full_rect.max.x, t.min.y),
                                                ),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(full_rect.min.x, t.min.y),
                                                    egui::pos2(t.min.x, t.max.y),
                                                ),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(t.max.x, t.min.y),
                                                    egui::pos2(full_rect.max.x, t.max.y),
                                                ),
                                                egui::Rect::from_min_max(
                                                    egui::pos2(full_rect.min.x, t.max.y),
                                                    full_rect.max,
                                                ),
                                            ];
                                            for r in strips {
                                                if r.width() > 0.0 && r.height() > 0.0 {
                                                    hit_rects.push(r);
                                                }
                                            }
                                        }
                                        None => hit_rects.push(full_rect),
                                    }
                                    for (part, hit_rect) in hit_rects.iter().enumerate() {
                                        let box_resp = ui.interact(
                                            *hit_rect,
                                            ui.scope_id().with((
                                                "note_box_406",
                                                s(&light.version, "id"),
                                                light.slot,
                                                part,
                                            )),
                                            if editable {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        if editable {
                                            if box_resp.double_clicked() {
                                                light.note_edit = Some(shown.clone());
                                                light.note_edit_focus = true;
                                            }
                                            let _ = box_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("双击编辑备注");
                                        } else if org_on {
                                            let _ = box_resp.on_hover_text(
                                                "官方备注只读；要记录个人备注，请切换到「我的备注」。",
                                            );
                                        } else {
                                            let _ = box_resp.on_hover_text(
                                                "此版本讲稿数据不完整，备注只读。",
                                            );
                                        }
                                    }
                                }
                                if commit_note {
                                    if org_on && light.note_mine {
                                        self.save_my_note(&mut light);
                                    } else {
                                        self.save_light_note(&mut light);
                                    }
                                }
                                } // notes split: end of the open-pane block (see the band above)
                                if let Some((zt, zd, zn, zver)) = &zh_orig {
                                    ui.add_space(10.0);
                                    egui::Frame::NONE
                                        .fill(palette_color(PANEL_BG))
                                        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width((left_width - 26.0).max(120.0));
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "中文原文对照（中文 {zver}）"
                                                    ))
                                                    .size(12.5)
                                                    .strong(),
                                                );
                                                ui.add_space(4.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(format!(
                                                            "中文原题：{zt}"
                                                        ))
                                                        .size(12.5)
                                                        .color(palette_color(TEXT_WEAK)),
                                                    )
                                                    .wrap(),
                                                );
                                                if !zd.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(format!(
                                                                "中文说明：{zd}"
                                                            ))
                                                            .size(12.5)
                                                            .color(palette_color(TEXT_FAINT)),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                if !zn.is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(format!(
                                                                "中文讲稿：{zn}"
                                                            ))
                                                            .size(12.5)
                                                            .color(palette_color(TEXT_FAINT)),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                            });
                                        });
                                }
                                // Page historical variants
                                // (fingerprint dedup phase 2,
                                // design §5.5): pages merged
                                // into the page on show, listed
                                // under the stage column with a
                                // per-variant restore. Loaded
                                // per page id like the personal
                                // note; a restore clears the key
                                // so the list reloads without
                                // the restored page.
                                let cur_page_id = light
                                    .version
                                    .get("pages")
                                    .and_then(|ps| ps.get(light.slot))
                                    .map(|p| s(p, "id"))
                                    .unwrap_or_default();
                                if !cur_page_id.is_empty()
                                    && light.variants_for.as_deref()
                                        != Some(cur_page_id.as_str())
                                {
                                    let loaded = self
                                        .call_work(
                                            "GET",
                                            &format!("/v1/pages/{cur_page_id}/variants"),
                                            None,
                                        )
                                        .ok()
                                        .and_then(|v| {
                                            v.get("variants")
                                                .and_then(|a| a.as_array())
                                                .cloned()
                                        });
                                    light.variants = Some(loaded.unwrap_or_default());
                                    light.variants_for = Some(cur_page_id.clone());
                                }
                                let variants = light.variants.clone().unwrap_or_default();
                                if !variants.is_empty() {
                                    ui.add_space(10.0);
                                    let mut restore: Option<String> = None;
                                    egui::Frame::NONE
                                        .fill(palette_color(PANEL_BG))
                                        .stroke(egui::Stroke::new(1.0, palette_color(LINE_34)))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width((left_width - 26.0).max(120.0));
                                                ui.label(
                                                    egui::RichText::new(
                                                        "历史版本（含合并来的变体）",
                                                    )
                                                    .size(12.5)
                                                    .strong(),
                                                );
                                                ui.add_space(4.0);
                                                for var in &variants {
                                                    let vtitle = s(var, "title");
                                                    let vtitle = if vtitle.is_empty() {
                                                        "（无标题）"
                                                    } else {
                                                        vtitle.as_str()
                                                    };
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            egui::RichText::new(vtitle)
                                                                .size(12.5)
                                                                .color(palette_color(
                                                                    TEXT_MAIN,
                                                                )),
                                                        );
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Min,
                                                            ),
                                                            |ui| {
                                                                if ui
                                                                    .button("还原为独立页")
                                                                    .clicked()
                                                                {
                                                                    restore = Some(s(
                                                                        var,
                                                                        "loser_id",
                                                                    ));
                                                                }
                                                            },
                                                        );
                                                    });
                                                    let vorigin = s(var, "origin");
                                                    let merged = i(var, "created_ms");
                                                    let mut meta =
                                                        format!("合并于 {}", fmt_time(merged));
                                                    if !vorigin.is_empty() {
                                                        meta = format!(
                                                            "来源：{vorigin} · {meta}"
                                                        );
                                                    }
                                                    ui.label(
                                                        egui::RichText::new(meta)
                                                            .size(12.0)
                                                            .color(palette_color(TEXT_FAINT)),
                                                    );
                                                    ui.add_space(4.0);
                                                }
                                            });
                                        });
                                    if let Some(loser_id) = restore {
                                        match self.call_work(
                                            "POST",
                                            "/v1/pages/unmerge",
                                            Some(json!({ "loser_id": loser_id })),
                                        ) {
                                            Ok(_) => {
                                                light.variants_for = None;
                                                self.thumbs.clear();
                                                self.changed(Change::Units);
                                                self.msg = "已还原为独立页".into();
                                            }
                                            Err(e) => {
                                                self.msg = format!("还原失败：{e}")
                                            }
                                        }
                                    }
                                }
                            });

                            // ---- Right: .lb-side (fixed 300px, direct on APP_BG) ----
                            // Language modules (language module phase 1,
                            // PLAN §3): the rail is the module stack — a
                            // 语言 header with the add-language tool, then
                            // one module per language of the global list.
                            // A deck page has no language-bind panel: the
                            // column stays entirely empty rather than
                            // claiming 暂无其他语言版本 for a face that
                            // never had variants.
                            ui.vertical(|ui| {
                                ui.set_width(side_width);
                                let side_left = ui.cursor().min.x;
                                if rail_collapsed {
                                    // Folded rail (user ruling
                                    // 2026-12-03): only the
                                    // expand entry rides the
                                    // strip — every module face
                                    // below stays unrendered
                                    // until it reopens. The
                                    // click is recorded, not
                                    // applied; the epilogue
                                    // moves the App state.
                                    if ChromeIcons
                                        .tool(
                                            ui,
                                            ChromeIcon::ChevronLeft,
                                            "展开语言栏",
                                            true,
                                            false,
                                            true,
                                        )
                                        .clicked()
                                    {
                                        rail_toggle = Some(false);
                                    }
                                    return;
                                }
                                if matches!(light.ctx, LightCtx::Deck { .. }) {
                                    return;
                                }
                                // The docked drawer (phase 2)
                                // replaces the module face in
                                // place while it matches this
                                // page — Deck lights never reach
                                // here (returned above).
                                if self
                                    .bind_drawer
                                    .as_ref()
                                    .is_some_and(|d| d.matches(&light))
                                {
                                    self.bind_drawer_sidebar(
                                        ui,
                                        &light,
                                        &mut drawer_acts,
                                    );
                                    return;
                                }
                                // ---- Rail header: 语言 + 新增语言 ----
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("语言").strong().size(14.5));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ChromeIcons
                                                .tool(
                                                    ui,
                                                    ChromeIcon::Plus,
                                                    "新增语言",
                                                    true,
                                                    light.lang_menu_open,
                                                    true,
                                                )
                                                .clicked()
                                            {
                                                light.lang_menu_open = !light.lang_menu_open;
                                            }
                                            // Rail fold button
                                            // (user ruling
                                            // 2026-12-03): sits
                                            // beside 新增语言 in
                                            // the same
                                            // right-to-left group;
                                            // the click is
                                            // recorded for the
                                            // epilogue like the
                                            // strip's expand
                                            // button.
                                            if ChromeIcons
                                                .tool(
                                                    ui,
                                                    ChromeIcon::ChevronRight,
                                                    "折叠语言栏",
                                                    true,
                                                    false,
                                                    true,
                                                )
                                                .clicked()
                                            {
                                                rail_toggle = Some(true);
                                            }
                                        },
                                    );
                                });
                                if light.lang_menu_open {
                                    // The add-language panel (D1/D2): the
                                    // unbound listed languages' bind door
                                    // above, plus a custom name. The
                                    // preset nine were removed (user
                                    // ruling 2026-12-03) — custom input
                                    // alone covers every language. #105
                                    // only ever adds — removal stays on
                                    // the settings page.
                                    ui.add_space(8.0);
                                    egui::Frame::NONE
                                        .fill(palette_color(PANEL_BG))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin {
                                            left: 10,
                                            right: 10,
                                            top: 10,
                                            bottom: 10,
                                        })
                                        .show(ui, |ui| {
                                            ui.set_width(side_width - 20.0);
                                            // Listed languages this
                                            // page has nothing bound
                                            // in yet (rail membership,
                                            // user ruling 2026-12-02):
                                            // they build no module, so
                                            // this panel is their bind
                                            // door — a row carries the
                                            // module "+" gestures from
                                            // another seat (single
                                            // click, deferred, into
                                            // the #31 bind pick;
                                            // double click into the
                                            // #30 wall pick; user
                                            // ruling 2026-12-03);
                                            // once the first binding
                                            // lands the module
                                            // appears.
                                            let unbound_listed: Vec<(String, String)> =
                                                self.content_language_pairs()
                                                    .into_iter()
                                                    .filter(|(code, _)| {
                                                        *code != bind_cur_lang
                                                            && !modules
                                                                .iter()
                                                                .any(|m| &m.code == code)
                                                    })
                                                    .collect();
                                            if !unbound_listed.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(tr("尚未绑定"))
                                                        .size(12.0)
                                                        .color(palette_color(TEXT_FAINT)),
                                                );
                                                ui.add_space(4.0);
                                                for (code, name) in &unbound_listed {
                                                    let row = ui
                                                        .add(
                                                            egui::Button::new(format!(
                                                                "{} · {}",
                                                                name,
                                                                tr("去绑定")
                                                            ))
                                                            .min_size(egui::vec2(
                                                                side_width - 20.0,
                                                                26.0,
                                                            )),
                                                        )
                                                        .on_hover_text(tr(
                                                            "单击：从版本中选页绑定 · 双击：从页面墙选页",
                                                        ));
                                                    // The module "+"
                                                    // pattern from
                                                    // another seat (user
                                                    // ruling 2026-12-03):
                                                    // the second click
                                                    // of a double-click
                                                    // reports clicked()
                                                    // as well, so the
                                                    // double form is
                                                    // tested first — it
                                                    // cancels the pending
                                                    // single click and
                                                    // jumps to the #30
                                                    // wall pick at once.
                                                    // The single form
                                                    // registers the same
                                                    // deferred pending
                                                    // the module "+"
                                                    // uses; the light_ui
                                                    // epilogue fires the
                                                    // #31 jump at the
                                                    // deadline and closes
                                                    // this menu then. The
                                                    // menu stays open
                                                    // during the window —
                                                    // closing it on the
                                                    // first click would
                                                    // remove the row from
                                                    // the next frame and
                                                    // no second click
                                                    // could ever land on
                                                    // it.
                                                    if row.double_clicked() {
                                                        light.plus_pending = None;
                                                        bind_jump = Some((
                                                            code.clone(),
                                                            name.clone(),
                                                        ));
                                                        light.lang_menu_open = false;
                                                        plus_touched = true;
                                                    } else if row.clicked() {
                                                        let now =
                                                            ui.input(|inp| inp.time);
                                                        let window =
                                                            ui.ctx().options(|o| {
                                                                o.input_options
                                                                    .max_double_click_delay
                                                            });
                                                        light.plus_pending =
                                                            Some(PlusPending {
                                                                code: code.clone(),
                                                                name: name.clone(),
                                                                deadline: now + window,
                                                                page_index: light.index,
                                                                version_id: s(
                                                                    &light.version,
                                                                    "id",
                                                                ),
                                                            });
                                                        plus_touched = true;
                                                        ui.ctx().request_repaint_after(
                                                            std::time::Duration::from_secs_f64(
                                                                window,
                                                            ),
                                                        );
                                                    }
                                                }
                                                ui.add_space(6.0);
                                                ui.separator();
                                                ui.add_space(6.0);
                                            }
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut light.lang_input,
                                                    )
                                                    .hint_text("自定义语言名称")
                                                    .desired_width(side_width - 20.0 - 62.0),
                                                );
                                                if ui.button("添加").clicked() {
                                                    add_lang =
                                                        Some(light.lang_input.clone());
                                                }
                                            });
                                        });
                                }
                                // ---- Language modules ----
                                if modules.is_empty() {
                                    // The D5 residue: the hint survives
                                    // only when there is no other
                                    // language to build a module for.
                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new("暂无其他语言版本")
                                            .size(13.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                }
                                for (mi, module) in modules.iter().enumerate() {
                                    if mi > 0 {
                                        // Module divider (spacing
                                        // ruling 2026-12-02): the
                                        // old 6 + separator + 6
                                        // stack, on top of the
                                        // retired action row's
                                        // trailing 8, left a ~36px
                                        // blank band between
                                        // modules. The hairline
                                        // stays; its band is
                                        // pinned to 2px, so the
                                        // whole gap is the
                                        // standing item_spacing
                                        // (5) + 2 + 5 = 12px —
                                        // the rail's own rhythm
                                        // (cross-source rows sit
                                        // 11px apart).
                                        ui.add(egui::Separator::default().spacing(2.0));
                                    }
                                    let module_top = ui.cursor().min.y;
                                    let bound_count = module.target.as_ref().map_or(0, |t| {
                                        let tid = s(&t.version, "id");
                                        let cur_vid = s(&light.version, "id");
                                        light
                                            .bindings
                                            .iter()
                                            .filter(|b| {
                                                (s(b, "from_version_id") == cur_vid
                                                    && s(b, "to_version_id") == tid)
                                                    || (light.main_lang.is_some()
                                                        && s(b, "from_version_id") == tid
                                                        && s(b, "to_version_id")
                                                            == cur_vid)
                                            })
                                            .count()
                                    });
                                    let status = match &module.target {
                                        None => tr("尚无此语言版本").to_string(),
                                        Some(_) if bound_count > 0 => {
                                            craft_i18n::fmt(
                                                tr("已绑 {bound_count} 页"),
                                                &[(
                                                    "bound_count",
                                                    bound_count.to_string().as_str(),
                                                )],
                                            )
                                        }
                                        Some(_) => tr("未绑定").to_string(),
                                    };
                                    // Name row (layout ruling
                                    // 2026-12-02): the language
                                    // name on the left; on the
                                    // same row at its right, the
                                    // module's two tool buttons —
                                    // the merged "+" and the
                                    // switch button. There is no
                                    // separate action row any
                                    // more: the retired 绑定 text
                                    // button's #31 bind pick is
                                    // the "+" single click
                                    // (deferred past the
                                    // double-click window), the
                                    // old "+" button's #30 wall
                                    // pick is the "+" double
                                    // click, and the switch
                                    // button (user ruling
                                    // 2026-12-02, replacing the
                                    // set-main star) swaps this
                                    // language onto the stage —
                                    // its jump and its no-target
                                    // disabling unchanged from
                                    // the star's. In the
                                    // right-to-left row the add
                                    // order is rightmost-first,
                                    // so the switch is added
                                    // first and the visual order
                                    // reads + then 切换.
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(&module.name)
                                                .strong()
                                                .size(14.5),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                if ui
                                                    .add_enabled(
                                                        module.target.is_some(),
                                                        egui::Button::new(
                                                            egui::RichText::new(tr("切换"))
                                                                .size(12.5),
                                                        ),
                                                    )
                                                    .on_hover_text(tr("切换到此语言显示"))
                                                    .clicked()
                                                {
                                                    set_main = Some(module.code.clone());
                                                }
                                                let plus = ChromeIcons.tool_with_tip(
                                                    ui,
                                                    ChromeIcon::Plus,
                                                    "选页绑定",
                                                    "单击：从版本中选页绑定 · 双击：从页面墙选页",
                                                    true,
                                                    false,
                                                    true,
                                                );
                                                // The second click of a
                                                // double-click reports
                                                // clicked() as well, so
                                                // the double form is
                                                // tested first (the
                                                // toolbar tabs' standing
                                                // pattern): it cancels
                                                // the pending single
                                                // click and jumps to
                                                // the #30 wall pick at
                                                // once.
                                                if plus.double_clicked() {
                                                    light.plus_pending = None;
                                                    bind_jump = Some((
                                                        module.code.clone(),
                                                        module.name.clone(),
                                                    ));
                                                    plus_touched = true;
                                                } else if plus.clicked() {
                                                    // Deferred commit:
                                                    // the #31 bind pick
                                                    // waits out the
                                                    // fork's double-click
                                                    // window, read live
                                                    // from the context
                                                    // options so the two
                                                    // can never drift
                                                    // apart. The light_ui
                                                    // epilogue governs
                                                    // the pending item
                                                    // from here (fire /
                                                    // retire); this
                                                    // repaint request
                                                    // guarantees a frame
                                                    // at the deadline.
                                                    let now = ui.input(|inp| inp.time);
                                                    let window = ui.ctx().options(|o| {
                                                        o.input_options.max_double_click_delay
                                                    });
                                                    light.plus_pending = Some(PlusPending {
                                                        code: module.code.clone(),
                                                        name: module.name.clone(),
                                                        deadline: now + window,
                                                        page_index: light.index,
                                                        version_id: s(&light.version, "id"),
                                                    });
                                                    plus_touched = true;
                                                    ui.ctx().request_repaint_after(
                                                        std::time::Duration::from_secs_f64(window),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                    // The module's status line
                                    // rides under the name row
                                    // (layout ruling 2026-12-02):
                                    // no longer right-aligned on
                                    // the name row, and never on
                                    // the buttons' line.
                                    ui.label(
                                        egui::RichText::new(status)
                                            .size(12.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                    match &module.target {
                                        Some(t) => {
                                            // Status line to first
                                            // card: the rail's
                                            // standing 6px step (11px
                                            // with item_spacing).
                                            ui.add_space(6.0);
                                            let target = t.clone();
                                            let target_id = s(&target.version, "id");
                                            let pages =
                                                i(&target.version, "page_count").max(0) as usize;
                                            for slot in 0..pages {
                                                if slot > 0 {
                                                    ui.add_space(6.0);
                                                }
                                                let candidate = PageBindingRequest {
                                                    unit_id: light.unit_id.clone(),
                                                    from_version_id: s(&light.version, "id"),
                                                    from_slot: light.slot as i64,
                                                    to_version_id: target_id.clone(),
                                                    to_slot: slot as i64,
                                                };
                                                let mut exact =
                                                    exact_binding(&light.bindings, &candidate);
                                                let mut occupied =
                                                    occupied_binding(&light.bindings, &candidate);
                                                if light.main_lang.is_some() {
                                                    // Main swap live: the
                                                    // stored rows may run
                                                    // in the reverse
                                                    // direction (written
                                                    // while the page's own
                                                    // language was the
                                                    // stage). A pair linked
                                                    // either way is the
                                                    // same correspondence:
                                                    // it reads as bound
                                                    // here, never as a
                                                    // fresh candidate, so
                                                    // the swap cannot mint
                                                    // a duplicate reverse
                                                    // binding.
                                                    let reversed = PageBindingRequest {
                                                        unit_id: light.unit_id.clone(),
                                                        from_version_id: target_id.clone(),
                                                        from_slot: slot as i64,
                                                        to_version_id: s(&light.version, "id"),
                                                        to_slot: light.slot as i64,
                                                    };
                                                    if exact.is_none() {
                                                        exact = exact_binding(
                                                            &light.bindings,
                                                            &reversed,
                                                        );
                                                    }
                                                    if occupied.is_none() {
                                                        occupied = occupied_binding(
                                                            &light.bindings,
                                                            &reversed,
                                                        );
                                                    }
                                                }
                                                let mut cover_rect = egui::Rect::NOTHING;
                                                let mut unbind_rect = egui::Rect::NOTHING;
                                                let card_resp = standard_card_v(
                                                    ui,
                                                    exact.is_some(),
                                                    None,
                                                    true,
                                                    CardVariant::Normal,
                                                    |ui| {
                                                        ui.set_width(side_width - 2.0);
                                                        ui.spacing_mut().item_spacing.y = 0.0;
                                                        let cover_resp = self.thumb_response_art(
                                                            ui,
                                                            &target_id,
                                                            slot,
                                                            side_width - 2.0,
                                                            false,
                                                            &format!(
                                                                "{} · {} / {}",
                                                                module.name,
                                                                slot + 1,
                                                                pages
                                                            ),
                                                            &page_title(&target.version, slot),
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
                                                                    ui.set_width(
                                                                        side_width - 26.0,
                                                                    );
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(
                                                                                page_title(
                                                                                    &target
                                                                                        .version,
                                                                                    slot,
                                                                                ),
                                                                            )
                                                                            .strong()
                                                                            .size(13.0),
                                                                        )
                                                                        .truncate(),
                                                                    );
                                                                    let cand_desc =
                                                                        page_desc(
                                                                            &target.version,
                                                                            slot,
                                                                        );
                                                                    if !cand_desc.is_empty()
                                                                        || occupied.is_some()
                                                                    {
                                                                        ui.add_space(6.0);
                                                                        ui.horizontal_wrapped(
                                                                            |ui| {
                                                                                ui.spacing_mut()
                                                                                    .item_spacing =
                                                                                    egui::vec2(
                                                                                        5.0, 4.0,
                                                                                    );
                                                                                if !cand_desc
                                                                                    .is_empty()
                                                                                {
                                                                                    chip(
                                                                                        ui,
                                                                                        &desc_line(
                                                                                            &cand_desc,
                                                                                            26,
                                                                                        ),
                                                                                        palette_color(
                                                                                            ACCENT_DEEP,
                                                                                        ),
                                                                                        CHIP_BLUE_BG,
                                                                                    );
                                                                                }
                                                                                if occupied
                                                                                    .is_some()
                                                                                {
                                                                                    chip(
                                                                                        ui,
                                                                                        tr("已被其他页占用"),
                                                                                        palette_color(
                                                                                            CHIP_ORANGE_FG,
                                                                                        ),
                                                                                        CHIP_ORANGE_BG,
                                                                                    );
                                                                                }
                                                                            },
                                                                        );
                                                                    }
                                                                });
                                                            });
                                                    },
                                                );
                                                let card_rect = card_resp.response.rect;
                                                // The module's card selection,
                                                // anchor-checked (the selection
                                                // names the stage page it was
                                                // made against; paging retires
                                                // it silently): a SEL_BG tint
                                                // over the whole card — the
                                                // rail's own over-card paint,
                                                // the same technique as the
                                                // bound source's dim-out in the
                                                // drag resolve below. The ×
                                                // button painted next lands
                                                // over the tint.
                                                if light.module_sel.as_ref().is_some_and(
                                                    |(av, aslot, tv, tslot)| {
                                                        av == &s(&light.version, "id")
                                                            && *aslot == light.slot as i64
                                                            && tv == &target_id
                                                            && *tslot == slot as i64
                                                    },
                                                ) {
                                                    ui.painter().rect_filled(
                                                        card_rect,
                                                        6.0,
                                                        SEL_BG,
                                                    );
                                                }
                                                // Top-right corner × button on bound cards (.cache-corner > .cache-ic).
                                                if exact.is_some() && cover_rect.is_positive() {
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
                                                        ui.scope_id().with((
                                                            "lb_unbind",
                                                            &target_id,
                                                            slot,
                                                        )),
                                                        egui::Sense::click(),
                                                    );
                                                    let bg = if u_resp.hovered() {
                                                        egui::Color32::from_rgba_unmultiplied(
                                                            8, 10, 9, 210,
                                                        )
                                                    } else {
                                                        egui::Color32::from_rgba_unmultiplied(
                                                            8, 10, 9, 150,
                                                        )
                                                    };
                                                    ui.painter().rect(
                                                        btn_rect,
                                                        6.0,
                                                        bg,
                                                        egui::Stroke::new(
                                                            1.0,
                                                            egui::Color32::from_rgba_unmultiplied(
                                                                255, 255, 255, 80,
                                                            ),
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
                                                    if u_resp.clicked() {
                                                        unbind = exact.clone();
                                                    }
                                                    let _ = u_resp
                                                        .on_hover_text("解除绑定")
                                                        .on_hover_cursor(
                                                            egui::CursorIcon::PointingHand,
                                                        );
                                                }
                                                // Whole-card click selects the card
                                                // and, on an unbound card, binds
                                                // (unless the click landed on ×).
                                                // While a drag press is armed the release
                                                // belongs to the resolve pass, not to this
                                                // click (drag-bind design §三).
                                                if card_rect.is_positive()
                                                    && !bind_drag_armed
                                                    && ui.input(|inp| {
                                                        inp.pointer.primary_clicked()
                                                    })
                                                {
                                                    if let Some(pos) =
                                                        ui.input(|inp| inp.pointer.interact_pos())
                                                    {
                                                        if card_rect.contains(pos)
                                                            && !unbind_rect.contains(pos)
                                                        {
                                                            // Every card click
                                                            // lands on the
                                                            // module's card
                                                            // selection — the
                                                            // thumbnail takes
                                                            // the same click
                                                            // the card does
                                                            // (user ruling
                                                            // 2026-12-02). An
                                                            // unbound card's
                                                            // bind rides along
                                                            // exactly as
                                                            // before; a bound
                                                            // card's click,
                                                            // previously a
                                                            // silent no-op,
                                                            // now selects.
                                                            select_card = Some((
                                                                target_id.clone(),
                                                                slot as i64,
                                                            ));
                                                            if exact.is_none() {
                                                                request =
                                                                    Some(candidate.clone());
                                                            }
                                                        }
                                                    }
                                                }
                                                // Drag-bind press (drag-bind design §三,
                                                // widened by user ruling 2026-12-02):
                                                // a primary press starting anywhere
                                                // on the card — its thumbnail or its
                                                // body — (not on the ×) becomes a
                                                // candidate drag; the long-press gate
                                                // arms it after 0.25s. The press used
                                                // to arm on the cover rect only, so
                                                // the card's two halves took different
                                                // gestures; the payload, targets and
                                                // ghost are the one BindPress either
                                                // way. The click path above stays as
                                                // it was — an armed release is owned
                                                // by the resolve pass.
                                                if light.bind_press.is_none()
                                                    && card_rect.is_positive()
                                                    && ui.input(|inp| {
                                                        inp.pointer.primary_pressed()
                                                    })
                                                {
                                                    if let Some(origin) =
                                                        ui.input(|inp| inp.pointer.press_origin())
                                                    {
                                                        if card_rect.contains(origin)
                                                            && !unbind_rect.contains(origin)
                                                        {
                                                            let now = ui.input(|inp| inp.time);
                                                            light.bind_press = Some(BindPress {
                                                                from_version_id: s(
                                                                    &light.version,
                                                                    "id",
                                                                ),
                                                                from_slot: light.slot as i64,
                                                                to_version_id: target_id
                                                                    .clone(),
                                                                to_slot: slot as i64,
                                                                lang: module.code.clone(),
                                                                bound: exact.is_some(),
                                                                occupied: occupied.is_some(),
                                                                gate: LongPressGate::start(
                                                                    now, origin,
                                                                ),
                                                                // The ghost is the
                                                                // cover at cover
                                                                // size; a press that
                                                                // started on the
                                                                // card body below
                                                                // the cover clamps
                                                                // its grip into the
                                                                // cover, so the
                                                                // ghost rides at
                                                                // the pointer
                                                                // instead of
                                                                // floating above
                                                                // it.
                                                                grab: egui::vec2(
                                                                    (origin.x
                                                                        - cover_rect.min.x)
                                                                        .clamp(
                                                                            0.0,
                                                                            cover_rect
                                                                                .width(),
                                                                        ),
                                                                    (origin.y
                                                                        - cover_rect.min.y)
                                                                        .clamp(
                                                                            0.0,
                                                                            cover_rect
                                                                                .height(),
                                                                        ),
                                                                ),
                                                                cover_size: cover_rect.size(),
                                                            });
                                                        }
                                                    }
                                                }
                                                card_hits.push(BindCardHit {
                                                    to_version_id: target_id.clone(),
                                                    to_slot: slot as i64,
                                                    card_rect,
                                                    exact: exact.is_some(),
                                                });
                                            }
                                        }
                                        None => {
                                            // No version in this language
                                            // yet: the module is its
                                            // name row and status line
                                            // only.
                                        }
                                    }
                                    let module_bottom = ui.cursor().min.y;
                                    module_rects.push((
                                        module.code.clone(),
                                        egui::Rect::from_min_max(
                                            egui::pos2(side_left, module_top),
                                            egui::pos2(side_left + side_width, module_bottom),
                                        ),
                                    ));
                                }
                                // Cross-source bound rows (phase
                                // 2): pages bound to this page
                                // from other blocks, grouped by
                                // their own language below the
                                // modules.
                                self.cross_bound_section(
                                    ui,
                                    &mut light,
                                    &mut unbind,
                                    &mut select_card,
                                    &mut card_hits,
                                    bind_drag_armed,
                                    &mut cross_groups,
                                    &mut cross_hits,
                                    &mut cross_acts,
                                );
                            });
                        });
                    });
            });

        // Rail collapse toggle (user ruling 2026-12-03):
        // the render pass only recorded the click; the App
        // state and its persisted copy move here, so the
        // next frame lays out with the new rail width.
        if let Some(collapsed) = rail_toggle {
            self.light_rail_collapsed = collapsed;
            save_light_rail_collapsed(collapsed);
        }

        // ---- Drag-bind resolve (drag-bind design §三/§四) ----
        // The press lives on the light; its gate advances here,
        // after the rail rendered (the cards created it during
        // the render). A release while armed resolves the drop
        // against the geometry this frame collected: the stage,
        // the press's own-language module, or — for an
        // already-bound card — the unbind zone at the rail's
        // foot. The anchor is the press's snapshot from the
        // drag-start frame (§七): the current page may have
        // been flipped mid-drag; the drop still binds the page
        // the drag started from.
        if light.bind_press.is_some() {
            let released = ui.input(|inp| inp.pointer.primary_released());
            let mut press = light.bind_press.take().unwrap();
            let mut keep = false;
            if released {
                if press.gate.armed {
                    let pos = ui.input(|inp| inp.pointer.interact_pos());
                    if press.bound {
                        if let (Some(pos), Some((zx, zw, zb))) = (pos, side_zone) {
                            let zone = egui::Rect::from_min_max(
                                egui::pos2(zx, zb - 44.0),
                                egui::pos2(zx + zw, zb - 8.0),
                            );
                            if zone.contains(pos) {
                                let probe = PageBindingRequest {
                                    unit_id: light.unit_id.clone(),
                                    from_version_id: press.from_version_id.clone(),
                                    from_slot: press.from_slot,
                                    to_version_id: press.to_version_id.clone(),
                                    to_slot: press.to_slot,
                                };
                                if let Some(row) = exact_binding(&light.bindings, &probe) {
                                    unbind = Some(row);
                                }
                            }
                        }
                    } else if let Some(pos) = pos {
                        let own_module = module_rects
                            .iter()
                            .find(|(code, _)| *code == press.lang)
                            .map(|(_, r)| *r);
                        if stage_rect.contains(pos)
                            || own_module.is_some_and(|r| r.contains(pos))
                        {
                            drag_request = Some(PageBindingRequest {
                                unit_id: light.unit_id.clone(),
                                from_version_id: press.from_version_id.clone(),
                                from_slot: press.from_slot,
                                to_version_id: press.to_version_id.clone(),
                                to_slot: press.to_slot,
                            });
                        }
                    }
                }
                // An unarmed release was a click; the click path
                // already handled it during the render.
            } else {
                match press.gate.update(ui.ctx()) {
                    LongPressStep::Cancel => {}
                    LongPressStep::Arm | LongPressStep::Keep => {
                        keep = true;
                    }
                }
            }
            if keep {
                // Paint the drag: invalid targets dim (for a
                // bound source every module is invalid — its
                // only target is the unbind zone), the stage /
                // own module preview the drop with the promised
                // outcome, the unbind zone rises for a bound
                // source, and the ghost follows the pointer.
                let pos = ui.input(|inp| inp.pointer.interact_pos());
                let painter = ui.painter().clone();
                let dim = egui::Color32::from_rgba_unmultiplied(10, 10, 14, 150);
                for (code, r) in &module_rects {
                    if press.bound || *code != press.lang {
                        painter.rect_filled(*r, 0.0, dim);
                    }
                }
                // Valid-target previews (design §七): dashed
                // ACCENT frames on the stage and on the press's
                // own-language module for the whole drag, hovered
                // or not — the drop targets announce themselves
                // before the pointer arrives.
                let press_lang_name = modules
                    .iter()
                    .find(|m| m.code == press.lang)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| lang_display_name(&press.lang));
                if !press.bound {
                    let dashed = |r: egui::Rect| {
                        let r = r.shrink(0.5);
                        let corners = [
                            r.left_top(),
                            r.right_top(),
                            r.right_bottom(),
                            r.left_bottom(),
                            r.left_top(),
                        ];
                        for shape in egui::Shape::dashed_line(
                            &corners,
                            egui::Stroke::new(1.0, ACCENT),
                            5.0,
                            4.0,
                        ) {
                            painter.add(shape);
                        }
                    };
                    dashed(stage_rect);
                    if let Some((_, r)) =
                        module_rects.iter().find(|(code, _)| *code == press.lang)
                    {
                        dashed(*r);
                    }
                }
                if let Some(pos) = pos {
                    if !press.bound {
                        let own_module = module_rects
                            .iter()
                            .find(|(code, _)| *code == press.lang)
                            .map(|(_, r)| *r);
                        let on_stage = stage_rect.contains(pos);
                        let on_own = own_module.is_some_and(|r| r.contains(pos));
                        let drop_rect = if on_stage {
                            Some(stage_rect)
                        } else if on_own {
                            own_module
                        } else {
                            None
                        };
                        if let Some(target_rect) = drop_rect {
                            painter.rect_filled(target_rect, 6.0, ACCENT.gamma_multiply(0.10));
                            painter.rect_stroke(
                                target_rect,
                                6.0,
                                egui::Stroke::new(1.5, ACCENT),
                                egui::StrokeKind::Inside,
                            );
                            // Hover copy (design §3.3): the chip
                            // names the target it sits on, and an
                            // occupied page's chip promises the
                            // move-bind in the orange family.
                            let (text, chip_bg, chip_fg) = if press.occupied {
                                (
                                    if on_stage {
                                        "松开：把这一页改绑到当前页".to_string()
                                    } else {
                                        format!("松开：改绑到{press_lang_name}")
                                    },
                                    palette_color(CHIP_ORANGE_BG),
                                    palette_color(CHIP_ORANGE_FG),
                                )
                            } else if on_stage {
                                (
                                    "松开：绑定到当前页".to_string(),
                                    palette_color(PANEL_BG),
                                    ACCENT,
                                )
                            } else {
                                (
                                    format!("松开：绑定到{press_lang_name}"),
                                    palette_color(PANEL_BG),
                                    ACCENT,
                                )
                            };
                            let galley = painter.layout_no_wrap(
                                text,
                                egui::FontId::proportional(12.5),
                                chip_fg,
                            );
                            let chip_rect = egui::Rect::from_min_size(
                                target_rect.center()
                                    - galley.size() / 2.0
                                    - egui::vec2(10.0, 5.0),
                                galley.size() + egui::vec2(20.0, 10.0),
                            );
                            painter.rect_filled(chip_rect, 6.0, chip_bg);
                            painter.galley(
                                chip_rect.min + egui::vec2(10.0, 5.0),
                                galley,
                                chip_fg,
                            );
                        }
                    }
                    if press.bound {
                        // The source card dims to 40% (design §七):
                        // the binding row itself is being carried.
                        if let Some(hit) = card_hits.iter().find(|h| {
                            h.exact
                                && h.to_version_id == press.to_version_id
                                && h.to_slot == press.to_slot
                        }) {
                            painter.rect_filled(
                                hit.card_rect,
                                6.0,
                                egui::Color32::from_rgba_unmultiplied(10, 10, 14, 153),
                            );
                        }
                        if let Some((zx, zw, zb)) = side_zone {
                            let zone = egui::Rect::from_min_max(
                                egui::pos2(zx, zb - 44.0),
                                egui::pos2(zx + zw, zb - 8.0),
                            );
                            let hover = zone.contains(pos);
                            if hover {
                                painter.rect_filled(
                                    zone,
                                    6.0,
                                    palette_color(ROSE).gamma_multiply(0.10),
                                );
                                painter.rect_stroke(
                                    zone,
                                    6.0,
                                    egui::Stroke::new(1.5, palette_color(ROSE)),
                                    egui::StrokeKind::Inside,
                                );
                            } else {
                                let r = zone.shrink(0.5);
                                let corners = [
                                    r.left_top(),
                                    r.right_top(),
                                    r.right_bottom(),
                                    r.left_bottom(),
                                    r.left_top(),
                                ];
                                for shape in egui::Shape::dashed_line(
                                    &corners,
                                    egui::Stroke::new(1.0, palette_color(TEXT_WEAK)),
                                    5.0,
                                    4.0,
                                ) {
                                    painter.add(shape);
                                }
                            }
                            painter.text(
                                zone.center(),
                                egui::Align2::CENTER_CENTER,
                                if hover {
                                    "松开：解除绑定"
                                } else {
                                    "拖到这里解除绑定"
                                },
                                egui::FontId::proportional(12.5),
                                if hover {
                                    palette_color(ROSE)
                                } else {
                                    palette_color(TEXT_WEAK)
                                },
                            );
                        }
                    }
                    // The ghost: the dragged page's own thumbnail.
                    let ghost_rect =
                        egui::Rect::from_min_size(pos - press.grab, press.cover_size);
                    match self.thumb(&press.to_version_id, press.to_slot as usize) {
                        Some(tex) => {
                            painter.image(
                                tex.id(),
                                ghost_rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                            );
                        }
                        None => {
                            painter.rect_filled(
                                ghost_rect,
                                0.0,
                                palette_color(HOVER_BG).gamma_multiply(0.85),
                            );
                        }
                    }
                    painter.rect_stroke(
                        ghost_rect,
                        0.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Middle,
                    );
                }
                light.bind_press = Some(press);
            }
        }

        // ---- Cross-source re-bind / re-order resolve
        // (binding maintenance, user ruling 2026-12-02) ----
        // The CrossPress counterpart of the drag-bind resolve
        // above: the press carries one cross-source binding
        // row; an armed release over ANOTHER language group
        // — or over that language's module — re-binds it (the
        // row's attribution is rewritten to that group and it
        // lands at the group's end), a release inside its OWN
        // group re-orders it among the group's rows. Both
        // writes ride apply_binding_meta —
        // one undo entry each, group and order restored
        // verbatim by Ctrl+Z. A release anywhere else is a
        // no-op, and an unarmed release was never a gesture
        // on these cards at all.
        if light.cross_press.is_some() {
            let released = ui.input(|inp| inp.pointer.primary_released());
            let mut press = light.cross_press.take().unwrap();
            let mut keep = false;
            if released {
                if press.gate.armed {
                    let pos = ui.input(|inp| inp.pointer.interact_pos());
                    if let Some(pos) = pos {
                        // Drop targets: the cross groups
                        // themselves, and the language modules
                        // above them — a cross card dropped on
                        // a language module re-binds to that
                        // language exactly as if it had landed
                        // on the language's cross group (the
                        // two are one language's two faces in
                        // this rail; cross cards participate
                        // with full rights, user ruling
                        // 2026-12-02 22:35). The home cross
                        // group is the re-order landing; the
                        // home language's module is a plain
                        // return (no-op).
                        let over_group = cross_groups
                            .iter()
                            .find(|(_, r)| r.contains(pos))
                            .map(|(g, _)| g.clone());
                        let over_module = module_rects
                            .iter()
                            .find(|(_, r)| r.contains(pos))
                            .map(|(g, _)| g.clone());
                        let home =
                            over_group.as_deref() == Some(press.group.as_str());
                        let target = over_group
                            .filter(|g| *g != press.group)
                            .or_else(|| over_module.filter(|c| *c != press.group));
                        if home {
                                // Re-order inside the group:
                                // the insertion index counts
                                // the group's OTHER cards whose
                                // centers sit above the pointer
                                // (the hits ride in display
                                // order), then the group's
                                // sorts are rewritten whole —
                                // one meta write, one undo
                                // entry.
                                let group_hits: Vec<&CrossCardHit> = cross_hits
                                    .iter()
                                    .filter(|h| h.group == press.group)
                                    .collect();
                                let old_idx = group_hits
                                    .iter()
                                    .position(|h| h.binding_id == press.binding_id);
                                if let Some(old_idx) = old_idx {
                                    let new_idx = group_hits
                                        .iter()
                                        .enumerate()
                                        .filter(|(i2, h)| {
                                            *i2 != old_idx
                                                && h.card_rect.center().y < pos.y
                                        })
                                        .count();
                                    if new_idx != old_idx {
                                        let mut order: Vec<String> = group_hits
                                            .iter()
                                            .map(|h| h.binding_id.clone())
                                            .collect();
                                        let moved = order.remove(old_idx);
                                        order.insert(new_idx, moved);
                                        let changes: Vec<(
                                            String,
                                            Option<String>,
                                            Option<i64>,
                                        )> = order
                                            .iter()
                                            .enumerate()
                                            .map(|(i2, bid)| {
                                                (
                                                    bid.clone(),
                                                    None,
                                                    Some(((i2 + 1) * 1024) as i64),
                                                )
                                            })
                                            .collect();
                                        if self.apply_binding_meta(
                                            &light.unit_id,
                                            &changes,
                                            "绑定排序",
                                        ) {
                                            self.msg = tr("已调整绑定顺序").to_string();
                                            self.refresh_light_bindings(&mut light);
                                        }
                                    }
                                }
                            } else if let Some(group) = target {
                                // Re-bind: attribution becomes
                                // the drop group; the row lands
                                // at the group's end.
                                let max_sort = cross_hits
                                    .iter()
                                    .filter(|h| h.group == group)
                                    .filter_map(|h| {
                                        light
                                            .bindings
                                            .iter()
                                            .find(|b| s(b, "id") == h.binding_id)
                                    })
                                    .map(|b| i(b, "sort"))
                                    .max()
                                    .unwrap_or(0);
                                let changes = vec![(
                                    press.binding_id.clone(),
                                    Some(group.clone()),
                                    Some(max_sort + 1024),
                                )];
                                if self.apply_binding_meta(
                                    &light.unit_id,
                                    &changes,
                                    "换绑",
                                ) {
                                    self.msg = craft_i18n::fmt(
                                        tr("已换绑到{lang}。"),
                                        &[("lang", &lang_display_name(&group))],
                                    );
                                    self.refresh_light_bindings(&mut light);
                                }
                            }
                    }
                }
            } else {
                match press.gate.update(ui.ctx()) {
                    LongPressStep::Cancel => {}
                    LongPressStep::Arm | LongPressStep::Keep => {
                        keep = true;
                    }
                }
            }
            if keep {
                // Paint the drag in the drag-bind family form:
                // every cross group and every language module
                // announces itself with the dashed valid-target
                // frame, the hovered target previews its
                // outcome (a re-bind chip, or the insertion
                // seam inside the home group), the source card
                // dims, and the ghost follows the pointer.
                let pos = ui.input(|inp| inp.pointer.interact_pos());
                let painter = ui.painter().clone();
                let dashed = |r: egui::Rect| {
                    let r = r.shrink(0.5);
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    for shape in egui::Shape::dashed_line(
                        &corners,
                        egui::Stroke::new(1.0, ACCENT),
                        5.0,
                        4.0,
                    ) {
                        painter.add(shape);
                    }
                };
                for (_, r) in &cross_groups {
                    dashed(*r);
                }
                for (_, r) in &module_rects {
                    dashed(*r);
                }
                if let Some(hit) = cross_hits
                    .iter()
                    .find(|h| h.binding_id == press.binding_id)
                {
                    painter.rect_filled(
                        hit.card_rect,
                        6.0,
                        egui::Color32::from_rgba_unmultiplied(10, 10, 14, 153),
                    );
                }
                if let Some(pos) = pos {
                    if let Some((group, r)) =
                        cross_groups.iter().find(|(_, r)| r.contains(pos))
                    {
                        painter.rect_filled(
                            *r,
                            6.0,
                            ACCENT.gamma_multiply(0.10),
                        );
                        painter.rect_stroke(
                            *r,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                        let chip_text = if *group == press.group {
                            // The insertion seam inside the
                            // home group, at the position the
                            // release would take.
                            let group_hits: Vec<&CrossCardHit> = cross_hits
                                .iter()
                                .filter(|h| h.group == press.group)
                                .collect();
                            if let Some(old_idx) = group_hits
                                .iter()
                                .position(|h| h.binding_id == press.binding_id)
                            {
                                let others: Vec<&&CrossCardHit> = group_hits
                                    .iter()
                                    .enumerate()
                                    .filter(|(i2, _)| *i2 != old_idx)
                                    .map(|(_, h)| h)
                                    .collect();
                                let new_idx = others
                                    .iter()
                                    .filter(|h| h.card_rect.center().y < pos.y)
                                    .count();
                                if new_idx != old_idx && !others.is_empty() {
                                    let seam_y = if new_idx == 0 {
                                        others[0].card_rect.top() - 3.0
                                    } else if new_idx >= others.len() {
                                        others[others.len() - 1].card_rect.bottom()
                                            + 3.0
                                    } else {
                                        (others[new_idx - 1].card_rect.bottom()
                                            + others[new_idx].card_rect.top())
                                            / 2.0
                                    };
                                    painter.rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(r.left() + 2.0, seam_y - 1.0),
                                            egui::pos2(r.right() - 2.0, seam_y + 1.0),
                                        ),
                                        1.0,
                                        ACCENT,
                                    );
                                }
                            }
                            tr("松开：调整顺序").to_string()
                        } else {
                            craft_i18n::fmt(
                                tr("松开：换绑到{lang}"),
                                &[("lang", &lang_display_name(group))],
                            )
                        };
                        let galley = painter.layout_no_wrap(
                            chip_text,
                            egui::FontId::proportional(12.5),
                            ACCENT,
                        );
                        let chip_rect = egui::Rect::from_min_size(
                            r.center()
                                - galley.size() / 2.0
                                - egui::vec2(10.0, 5.0),
                            galley.size() + egui::vec2(20.0, 10.0),
                        );
                        painter.rect_filled(
                            chip_rect,
                            6.0,
                            palette_color(PANEL_BG),
                        );
                        painter.galley(
                            chip_rect.min + egui::vec2(10.0, 5.0),
                            galley,
                            ACCENT,
                        );
                    } else if let Some((code, r)) = module_rects
                        .iter()
                        .find(|(_, r)| r.contains(pos))
                        .filter(|(code, _)| *code != press.group)
                    {
                        // Hovering another language's module:
                        // the same re-bind preview the cross
                        // groups paint (the drop lands the
                        // row in that language's cross group).
                        painter.rect_filled(
                            *r,
                            6.0,
                            ACCENT.gamma_multiply(0.10),
                        );
                        painter.rect_stroke(
                            *r,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                        let chip_text = craft_i18n::fmt(
                            tr("松开：换绑到{lang}"),
                            &[("lang", &lang_display_name(code))],
                        );
                        let galley = painter.layout_no_wrap(
                            chip_text,
                            egui::FontId::proportional(12.5),
                            ACCENT,
                        );
                        let chip_rect = egui::Rect::from_min_size(
                            r.center()
                                - galley.size() / 2.0
                                - egui::vec2(10.0, 5.0),
                            galley.size() + egui::vec2(20.0, 10.0),
                        );
                        painter.rect_filled(
                            chip_rect,
                            6.0,
                            palette_color(PANEL_BG),
                        );
                        painter.galley(
                            chip_rect.min + egui::vec2(10.0, 5.0),
                            galley,
                            ACCENT,
                        );
                    }
                    // The ghost: the bound page's own
                    // thumbnail, the BindPress form.
                    let ghost_rect =
                        egui::Rect::from_min_size(pos - press.grab, press.cover_size);
                    match self.thumb(&press.to_version_id, press.to_slot as usize) {
                        Some(tex) => {
                            painter.image(
                                tex.id(),
                                ghost_rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                            );
                        }
                        None => {
                            painter.rect_filled(
                                ghost_rect,
                                0.0,
                                palette_color(HOVER_BG).gamma_multiply(0.85),
                            );
                        }
                    }
                    painter.rect_stroke(
                        ghost_rect,
                        0.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Middle,
                    );
                }
                light.cross_press = Some(press);
            }
        }

        // ---- #105 drawer settlement (phase 2) ----
        if open_drawer {
            self.bind_drawer = Some(BindDrawerState::new(
                light.unit_id.clone(),
                s(&light.version, "id"),
                light.slot as i64,
            ));
        }
        if drawer_acts.close {
            self.bind_drawer = None;
        }
        let mut drawer_bind: Vec<DrawerPageRef> = drawer_acts.bind;
        // An armed drawer drag: paint the stage feedback and
        // the ghost, and settle the drop against the stage
        // rect captured this frame. The drag set and the
        // press ride out of the drawer state first, so the
        // thumbnail cache can be borrowed freely.
        let drag_view = self.bind_drawer.as_ref().and_then(|d| {
            d.drag
                .as_ref()
                .map(|set| (set.clone(), d.press.clone()))
        });
        if let Some((set, press)) = drag_view {
            let painter = ui.painter().clone();
            match ui.input(|i| i.pointer.interact_pos()) {
                Some(pos) => {
                    let over_stage =
                        stage_rect.is_positive() && stage_rect.contains(pos);
                    if over_stage {
                        painter.rect_filled(
                            stage_rect,
                            6.0,
                            egui::Color32::from_rgba_unmultiplied(
                                ACCENT.r(),
                                ACCENT.g(),
                                ACCENT.b(),
                                26,
                            ),
                        );
                        painter.rect_stroke(
                            stage_rect,
                            6.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Inside,
                        );
                        let label = if set.len() > 1 {
                            format!("松开：绑定所选 {} 页到当前页", set.len())
                        } else {
                            "松开：绑定到当前页".to_string()
                        };
                        let font = egui::FontId::new(
                            12.5,
                            egui::FontFamily::Proportional,
                        );
                        let galley = painter.layout_no_wrap(
                            label,
                            font,
                            palette_color(ACCENT),
                        );
                        let chip_size = galley.size() + egui::vec2(20.0, 12.0);
                        let chip_rect = egui::Rect::from_center_size(
                            egui::pos2(
                                stage_rect.center().x,
                                stage_rect.max.y - 14.0 - chip_size.y / 2.0,
                            ),
                            chip_size,
                        );
                        painter.rect_filled(
                            chip_rect,
                            6.0,
                            palette_color(PANEL_BG),
                        );
                        painter.galley(
                            chip_rect.min + egui::vec2(10.0, 6.0),
                            galley,
                            palette_color(ACCENT),
                        );
                    } else if stage_rect.is_positive() {
                        let corners = [
                            stage_rect.min,
                            egui::pos2(stage_rect.max.x, stage_rect.min.y),
                            stage_rect.max,
                            egui::pos2(stage_rect.min.x, stage_rect.max.y),
                            stage_rect.min,
                        ];
                        for shape in egui::Shape::dashed_line(
                            &corners,
                            egui::Stroke::new(1.0, ACCENT),
                            5.0,
                            4.0,
                        ) {
                            painter.add(shape);
                        }
                    }
                    // The ghost: the first page's real
                    // thumbnail, alpha 205, 1.5px accent
                    // stroke — the #31 wall's ghost verbatim
                    // (drag design §7), with the group count
                    // as a corner chip.
                    if let Some(first) = set.first() {
                        let size = press
                            .as_ref()
                            .map(|p| p.size)
                            .unwrap_or(egui::vec2(180.0, 101.0));
                        let grab = press
                            .as_ref()
                            .map(|p| p.grab)
                            .unwrap_or(size * 0.5);
                        let ghost =
                            egui::Rect::from_min_size(pos - grab, size);
                        if let Some(tex) =
                            self.thumb(&first.version_id, first.slot)
                        {
                            painter.image(
                                tex.id(),
                                ghost,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::from_rgba_unmultiplied(
                                    255, 255, 255, 205,
                                ),
                            );
                        } else {
                            painter.rect_filled(
                                ghost,
                                0.0,
                                palette_color(HOVER_BG),
                            );
                        }
                        painter.rect_stroke(
                            ghost,
                            0.0,
                            egui::Stroke::new(1.5, ACCENT),
                            egui::StrokeKind::Middle,
                        );
                        if set.len() > 1 {
                            let font = egui::FontId::new(
                                12.5,
                                egui::FontFamily::Proportional,
                            );
                            let galley = painter.layout_no_wrap(
                                format!("共 {} 页", set.len()),
                                font,
                                palette_color(ACCENT),
                            );
                            let chip_size =
                                galley.size() + egui::vec2(16.0, 8.0);
                            let chip_rect = egui::Rect::from_min_max(
                                ghost.max - chip_size,
                                ghost.max,
                            );
                            painter.rect_filled(
                                chip_rect,
                                6.0,
                                palette_color(PANEL_BG),
                            );
                            painter.galley(
                                chip_rect.min + egui::vec2(8.0, 4.0),
                                galley,
                                palette_color(ACCENT),
                            );
                        }
                    }
                    if ui.input(|i| i.pointer.primary_released()) {
                        if over_stage {
                            drawer_bind.extend(set);
                        }
                        if let Some(d) = &mut self.bind_drawer {
                            d.drag = None;
                            d.press = None;
                        }
                    }
                }
                None => {
                    if !ui.input(|i| i.pointer.primary_down()) {
                        if let Some(d) = &mut self.bind_drawer {
                            d.drag = None;
                            d.press = None;
                        }
                    }
                }
            }
        }
        if !drawer_bind.is_empty() {
            // Every bind lands on the drawer's anchor snapshot
            // (drag design §3.2), never on a page the light
            // may have moved to in the meantime.
            let (from_version_id, from_slot) = self
                .bind_drawer
                .as_ref()
                .map(|d| (d.from_version_id.clone(), d.from_slot))
                .unwrap_or_else(|| (s(&light.version, "id"), light.slot as i64));
            let mut landed = 0usize;
            for page in &drawer_bind {
                let request = CrossBindingRequest {
                    unit_id: light.unit_id.clone(),
                    from_version_id: from_version_id.clone(),
                    from_slot,
                    to_version_id: page.version_id.clone(),
                    to_slot: page.slot as i64,
                    to_page_id: page.page_id.clone(),
                    to_lang: page.lang.clone(),
                    to_unit_name: page.unit_name.clone(),
                };
                if self.apply_cross_page_binding(&request) {
                    landed += 1;
                }
            }
            if landed > 1 {
                self.msg = format!("已绑定 {landed} 页到当前页。");
            }
            if landed > 0 {
                // Refresh the light's own binding rows from
                // the store (the Unit-frame backfill below
                // only speaks for the frame's unit face; the
                // drawer also serves Plain lights).
                if let Ok(v) = self.call_work(
                    "GET",
                    &format!("/v1/units/{}/page-bindings", light.unit_id),
                    None,
                ) {
                    light.bindings =
                        v["bindings"].as_array().cloned().unwrap_or_default();
                }
                if let Some(d) = &mut self.bind_drawer {
                    d.selected.clear();
                    d.anchor = None;
                }
            }
        }

        // Merged "+" pending commit (user ruling
        // 2026-12-02; unbound panel rows joined the same
        // pending 2026-12-03): a module "+" or an unbound
        // panel row single click registered
        // a deferred #31 bind jump in the render pass; this
        // governor is its only consumer. Frames where a "+"
        // was clicked (plus_touched) stand down — the
        // render pass already wrote the pending item's new
        // state (a fresh item, or none after a double
        // click). On any other frame the item fires only
        // when its deadline has passed AND the frame's
        // final state still matches the click's context;
        // every other gesture retires it silently instead:
        // Esc pressed this frame; any other click this
        // frame (another module's "+" replaces it by
        // re-registering — the plus_touched path above;
        // the star, a card, the stage, empty space — any
        // click at all retires it); the page flipped since
        // the click (index / version no longer the
        // click's); a drag-bind press in flight; the
        // click's seat vanished (the module left the
        // rail, or the panel language was removed or
        // became the stage's own — main-language swap
        // re-derivation, language removed). A light that
        // closes or navigates away takes the item with it
        // (it lives on LightState), and the bind jumps
        // below consume the light whole — no path leaves
        // a pending item behind to fire later.
        if !plus_touched {
            if let Some(pending) = light.plus_pending.take() {
                let now = ui.input(|inp| inp.time);
                // The click's seat must still exist: a
                // module of that code in the rail, or —
                // for a pending registered by an unbound
                // panel row — the language still listed,
                // still not the stage's own, and still
                // without a module (the panel's own
                // unbound filter, recomputed here).
                let seat_alive = modules.iter().any(|m| m.code == pending.code)
                    || (pending.code != bind_cur_lang
                        && self
                            .content_language_pairs()
                            .iter()
                            .any(|(code, _)| *code == pending.code));
                let retire = pending.page_index != light.index
                    || pending.version_id != s(&light.version, "id")
                    || !seat_alive
                    || light.bind_press.is_some()
                    || ui.input(|inp| inp.key_pressed(egui::Key::Escape))
                    || ui.input(|inp| inp.pointer.any_click());
                if !retire {
                    if now >= pending.deadline {
                        bind31_jump = Some((pending.code, pending.name));
                        // A row-seat pending kept the
                        // add-language menu open during its
                        // window (its second click had to
                        // land somewhere); the jump closes
                        // it, as the row's old immediate
                        // click did.
                        light.lang_menu_open = false;
                    } else {
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(
                            (pending.deadline - now).max(0.0),
                        ));
                        light.plus_pending = Some(pending);
                    }
                }
            }
        }

        if let Some((to_version_id, to_slot)) = select_card {
            light.module_sel = Some((
                s(&light.version, "id"),
                light.slot as i64,
                to_version_id,
                to_slot,
            ));
        }
        if let Some(binding) = unbind {
            // A cut naming the row that just went away dies
            // with it — its paste targets would have nothing
            // left to land.
            if light
                .bind_cut
                .as_ref()
                .is_some_and(|cut| cut.binding_id == s(&binding, "id"))
            {
                light.bind_cut = None;
            }
            self.delete_page_binding(&light.unit_id, &s(&binding, "id"));
            self.refresh_light_bindings(&mut light);
        }
        // Binding maintenance (user ruling 2026-12-02): the
        // cross section's cut / paste actions land here.
        if cross_acts.cancel_cut {
            light.bind_cut = None;
        }
        if let Some((row, group)) = cross_acts.cut {
            light.bind_cut = Some(BindCut {
                binding_id: s(&row, "id"),
                from_version_id: s(&row, "from_version_id"),
                from_slot: i(&row, "from_slot"),
                group,
            });
            self.msg = tr("已剪切绑定卡：在目标语言组点「粘贴到此组」完成换绑").to_string();
        }
        if let Some(target_group) = cross_acts.paste_to {
            if let Some(cut) = light.bind_cut.take() {
                if cut.group == target_group {
                    // Pasted back onto its home group: a
                    // return, not a re-bind — the row never
                    // moved.
                    self.msg = tr("绑定卡已回原位").to_string();
                } else {
                    let anchor_vid = s(&light.version, "id");
                    let max_sort = light
                        .bindings
                        .iter()
                        .filter(|b| {
                            s(b, "from_version_id") == anchor_vid
                                && i(b, "from_slot") == light.slot as i64
                                && is_cross_binding(&self.units, &light.unit_id, b)
                        })
                        .filter(|b| {
                            let fallback = version_owner(
                                &self.units,
                                &s(b, "to_version_id"),
                            )
                            .map(|(_, _, lang, _)| lang)
                            .unwrap_or_default();
                            binding_group_lang(b, &fallback) == target_group
                        })
                        .map(|b| i(b, "sort"))
                        .max()
                        .unwrap_or(0);
                    let changes = vec![(
                        cut.binding_id.clone(),
                        Some(target_group.clone()),
                        Some(max_sort + 1024),
                    )];
                    if self.apply_binding_meta(&light.unit_id, &changes, "换绑") {
                        self.msg = craft_i18n::fmt(
                            tr("已换绑到{lang}。"),
                            &[("lang", &lang_display_name(&target_group))],
                        );
                        self.refresh_light_bindings(&mut light);
                    } else {
                        // The write refused: the cut stands
                        // so the paste can be retried.
                        light.bind_cut = Some(cut);
                    }
                }
            }
        }
        if let Some(request) = request {
            self.request_page_binding(request, &light.bindings);
            self.refresh_light_bindings(&mut light);
        }
        if let Some(request) = drag_request {
            // Drag-bind lands directly (D8): no move-bind
            // confirm — the hover copy promised the outcome,
            // and the write entered the undo stack (D10).
            self.apply_page_binding(request);
            self.refresh_light_bindings(&mut light);
        }
        if let Some(name) = add_lang {
            if self.add_content_language(&name) {
                light.lang_menu_open = false;
                light.lang_input.clear();
                // The bind door (rail membership, user ruling
                // 2026-12-02): a just-added language has no
                // bindings, so it builds no module to carry a
                // "+" — adding it here continues straight
                // into the #31 bind pick for it, and the
                // module appears once the first binding
                // lands.
                bind31_jump = Some((lang_code_of(&name), name.clone()));
            }
            // On failure the panel stays open (its state is
            // untouched) so the name can be corrected.
        }
        if let Some(code) = set_main {
            self.apply_main_swap(&mut light, &code);
        }
        if let Some((lang, lang_name)) = bind31_jump {
            // Jump to the #31 bind pick (user ruling
            // 2026-12-01): the light is stashed whole in the
            // pick state and restored on settle, exactly like
            // the #30 jump below. A refused entry (the unit's
            // detail frame would not open) hands the light
            // back and the view simply stays.
            match self.start_bind31_pick(light, lang, lang_name) {
                Some(returned) => return Some(Overlay::Light(returned)),
                None => return None,
            }
        }
        if let Some((lang, lang_name)) = bind_jump {
            // Jump to the #30 bind pick (user口径 2026-12-01
            // 19:06): the light is stashed whole in the pick
            // state and restored on settle, so the flow works
            // the same over a unit frame and under a Plain
            // light — the old #31 arm below this point needed
            // the frame and dead-ended without one. Returning
            // None closes the overlay for the jump's duration.
            self.start_bind_pick(light, lang, lang_name);
            return None;
        }
        if launch_present {
            match &light.ctx {
                // The stage's present door speaks for the
                // whole deck from the current page — the same
                // landing the retired preview's stage
                // double-click had: DeckCraft first, the
                // built-in show as the fallback, fed the very
                // sequence this light is paging.
                LightCtx::Deck { item } => {
                    let item = item.clone();
                    let pages: Vec<ShowroomPage> = light
                        .pages
                        .iter()
                        .map(|page| {
                            let mut note = page_note(&page.version, page.slot);
                            if note.is_empty() {
                                note = page.note.clone();
                            }
                            ShowroomPage {
                                version_id: s(&page.version, "id"),
                                slot: page.slot,
                                note,
                            }
                        })
                        .collect();
                    if !self.present_via_deckcraft(
                        &s(&item, "id"),
                        &s(&item, "title"),
                        DcMode::Play,
                        light.index,
                    ) {
                        self.start_presentation(ui, &item, &pages, false);
                    }
                }
                _ => {
                    self.present_unit_version(
                        &unit_name,
                        &light.version,
                        DcMode::Play,
                        light.slot,
                    );
                }
            }
        }
        Some(Overlay::Light(light))
    }

    pub(super) fn open_light_editor(&mut self) {
        let Some(Overlay::Light(light_ref)) = self.overlays.last() else {
            return;
        };
        let light = light_ref.clone();
        // The editor door belongs to the Unit context only:
        // a Plain / Deck light's version does not belong to
        // the unit frame underneath, and pairing them would
        // edit the wrong object.
        if !matches!(light.ctx, LightCtx::Unit) {
            return;
        }
        let unit = match self.content.stack.top() {
            ContentFrame::Unit(st) => st.detail["unit"].clone(),
            _ => return,
        };
        self.overlays.pop();
        self.open_page_editor(&unit, &light.version, light.slot);
    }
}
