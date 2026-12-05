//! #105 状态与绑定数据：LightState 家族、打开入口与语言模块派生。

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

/// Where the light was opened from. Unit: the #101 detail's
/// own frame (bindings / targets / editor door live). Plain:
/// an index-side face (#7c cards, the sequence thumbnails
/// view) — the version rides whole, no bind panel. Deck: a
/// showroom deck's page sequence — the deck frame stays
/// beneath, paging writes its selected page back live, and
/// the stage's present door speaks for the whole deck.
#[derive(Clone)]
pub(crate) enum LightCtx {
    Unit,
    Plain,
    Deck { item: Value },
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
    /// An in-progress press on a rail card — a
    /// language-module page card or a cross-source bound
    /// card (the shared drag machine's RailPress, user
    /// ruling 2026-12-03): pending until the long-press
    /// gate arms, a drag from then on. Lives here (not in
    /// a frame) because the light itself is the drag's
    /// whole world — source cards, stage, modules, cross
    /// groups and the unbind zone all render inside
    /// light_ui.
    pub rail_press: Option<RailPress>,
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
pub(crate) struct LangModule {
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
pub(crate) struct PlusPending {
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
pub(crate) struct BindCut {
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
pub(crate) struct BindCardHit {
    pub(crate) to_version_id: String,
    pub(crate) to_slot: i64,
    pub(crate) card_rect: egui::Rect,
    pub(crate) exact: bool,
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
    /// Open #406 (the light view) at one page of one version.
    pub(crate) fn open_light(&mut self, st: &mut UnitState, version: &Value, slot: usize) {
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
            rail_press: None,
            module_sel: None,
            plus_pending: None,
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
    /// 2026-12-01 13:36): the 模块视图 31.1 is abolished —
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
    pub(crate) fn open_unit_light(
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
            rail_press: None,
            module_sel: None,
            plus_pending: None,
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
    pub(crate) fn light_bind_data(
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
    pub(crate) fn refresh_light_bindings(&mut self, light: &mut LightState) {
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
    /// the same slot clamped to the target's list (the
    /// version-set model has no per-page counterpart to
    /// land on: the two lists are independent, and the
    /// position is the only correspondence a swap keeps)
    /// — and record the choice on the light.
    /// The rail then re-derives from the stage version (the
    /// frame derivation reads the stage version's rendition),
    /// so the stage language builds no module and the page's
    /// own language joins the modules, its pages shown as
    /// the standard candidate cards. View-local only: the
    /// choice dies with the light and is never persisted;
    /// choosing the page's own language again clears it.
    pub(crate) fn apply_main_swap(&mut self, light: &mut LightState, code: &str) {
        let Some(target) = light
            .targets
            .iter()
            .find(|t| lang_code_of(&t.lang) == code)
            .cloned()
        else {
            self.msg = tr("尚无此语言版本，无法切换").to_string();
            return;
        };
        let from_slot = light.slot as i64;
        let pages = i(&target.version, "page_count").max(0) as usize;
        if pages == 0 {
            return;
        }
        let landing = (from_slot.max(0) as usize).min(pages - 1);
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
        light.rail_press = None;
        light.sync_to(landing);
        self.refresh_light_bindings(light);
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
    /// code the list does not carry renders as the code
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
            .unwrap_or(code)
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

    /// The #105 entry default (language priority, user
    /// ruling 2026-12-02): a freshly opened light's stage
    /// shows the highest-priority language this page has —
    /// its own language or a target language's — the global
    /// list walked in order. Runs once at open; a pick equal
    /// to the page's own language leaves the light
    /// untouched. The module switch button is the manual
    /// override afterwards: this default is applied at open
    /// only and never re-applied while the light lives.
    pub(crate) fn apply_priority_default(&mut self, light: &mut LightState) {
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
