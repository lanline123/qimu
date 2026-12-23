//! 索引域（#7/#7c）：新基座索引面与页面导航壳。
//!
//! 子模块分工：
//! - `overview`：页面入口——新建索引动作与主体分发（恒 canonical 面）；
//! - `canonical`：新基座索引面（线 E）——canonical resolved 读与
//!   commit、钉板与发布/历史面（同一条解析链）；
//! 本文件只留共享状态类型与页面导航壳（ix_nav_body）。
//! 旧索引面（总览墙/详情/条目粘贴/插入排序/谱系/合并/快照/历史墙）
//! 已于六阶段批次 2 整批删除（线 I-2）。
//! 新功能落点规矩：新职责域开新的子文件，不往 mod.rs 与既有子文件里堆；
//! 只有跨域共用的状态类型与 helpers 才进 mod.rs。

use super::*;

mod build_session;
mod canonical;
mod change_version_session;
mod insert_session;
mod overview;
mod template;


/// One pick in the canonical insert panel (ruling
/// 2026-12-06 03:26: the panel is version-level and
/// two-stage — module first, then the version strategy).
/// A pick names the module and the strategy the new entry
/// is born with: `version_id: None` is the module's
/// follow-latest slot (the default, keeping the panel's
/// established habit); `Some(id)` pins that formal version
/// into a fixed entry. Drafts never appear as a `Some`
/// choice (fixed-purity, ruling 2026-12-06 00:12).
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct CanonicalPick {
    pub(super) module_id: String,
    pub(super) version_id: Option<String>,
}

/// The ticket a seam-side 「插入 PPT 文件」 leaves behind
/// (line ZA): the index and the seam anchor captured at
/// click time. The click starts the standing PPT import
/// (which lands new modules); when the import's terminal
/// beat lands, the drain reads this ticket and runs the
/// standing insertion (ConfirmPick) with the landed
/// modules at this seam. The ticket is the whole new
/// state — import and insertion stay the two standing
/// capabilities; this is only their hand-off.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalImportInsert {
    pub(super) index_id: String,
    pub(super) anchor: crate::page_ref_state::SeamAnchor,
}

/// The template a build session was seeded from (line
/// YW): the existing index whose entry structure the
/// session's picks were copied from. The session's finish
/// records the derivation in the lineage ledger (the
/// 派生关系 tab's store, line YQ) under kind "template".
/// A template is any existing index — there is no
/// separate template-library object or template kind of
/// index.
#[derive(Clone, PartialEq, Eq)]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct CanonicalTemplateSource {
    pub(super) index_id: String,
    pub(super) name: String,
}

/// The build-an-index session (line XN-1): the state of
/// the create-index flow as ruled 2026-12-07 03:32 —
/// clicking 新建索引 lands on the #30 wall in a picking
/// posture, plain clicks toggle modules into `picks`, a
/// top bar (line XN-2) carries the name, the folder
/// landing and the pick order, and a drill into #31
/// (line XN-3) pins one module's version before the
/// bar's 完成 runs the standing create write path. The
/// session is mounted on the App (beside the index
/// state) because three faces read it: the #30 wall, the
/// #31 drill, and the sidebar landing guard (folders.rs),
/// which holds the Content and Index folder trees inert
/// while it stands (the pick-session exception of
/// 2026-12-05, widened per gap G9).
///
/// The picks are the panel's own CanonicalPick values
/// and the slot discipline is untouched (rulings
/// 2026-12-06 02:15 / 02:19 / 03:26): this session only
/// changes WHERE a slot is chosen — a wall click and a
/// #31 confirm instead of the create dialog's chips
/// (the dialog face itself was retired by line XN-4).
/// Two points the ruling left open, settled at line
/// XN-1 on the XN plan's recommendation: the name lives
/// in the session (the top bar edits it; an empty name
/// is refused at finish, exactly the dialog's standing
/// validation), and one module contributes ONE pick in
/// this flow — a wall click starts it at follow-latest
/// and a #31 confirm re-pins that same pick to the
/// chosen formal version. Latest + fixed pairs for one
/// module stay available afterwards through the #20.1.1
/// insert panel, whose slot space is unchanged.
///
/// The session also survives leaving #30 mid-flow
/// (plan Q3): it is spent only by finishing, by
/// cancelling, or by a display-context rebuild for a
/// content-language change (refresh.rs — a pick session
/// over the old display set retires with the rest, per
/// the language spec 2026-12-06 §五).
/// The seed a 重选页面 session (user rulings
/// 2026-12-04 23:28 / 2026-12-11) carries beside the
/// shared pick state: the index being re-picked, the
/// branch its work face stood on, and its stored
/// entries at open time. The session's picks are seeded
/// from those entries (every entry module active on the
/// #30 wall), and the finish commits the entry set to
/// exactly the final picks — surviving slots keep their
/// stored rows verbatim, new picks land by the landing
/// rule, dropped picks leave the index. `None` on the
/// session is the plain build-an-index flow.
#[derive(Clone, PartialEq, Eq)]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct CanonicalReselectSeed {
    pub(super) index_id: String,
    pub(super) index_name: String,
    pub(super) branch: String,
    pub(super) entries: Vec<Value>,
}

#[derive(Clone, PartialEq, Eq)]
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct BuildIndexSession {
    pub(super) pending_shell: Option<String>,
    /// The picks so far, in pick order: the finish writes
    /// them as the new index's first commit in exactly
    /// this order (the top bar's reorder edits this Vec
    /// and nothing else).
    pub(super) picks: Vec<CanonicalPick>,
    /// The new index's name draft (the top bar's field).
    /// Validated at finish: empty after trim refuses.
    pub(super) name: String,
    /// The folder the new index is born into ("" =
    /// unfiled). Seeded at open from the caller's seat
    /// and changeable from the top bar.
    pub(super) folder: String,
    /// The module whose version is being pinned in the
    /// #31 drill, while that drill stands (line XN-3):
    /// the drill's confirm bar keys off this field, and
    /// leaving #31 without confirming clears it without
    /// touching the module's pick.
    pub(super) drill_module: Option<String>,
    /// The template this session was seeded from, when it
    /// was opened through 从模板新建 (line YW): the picks,
    /// the folder landing and the draft name were copied
    /// from that index, and the finish records the
    /// derivation against the new index. A plain session
    /// carries None and writes no provenance.
    pub(super) template: Option<CanonicalTemplateSource>,
    /// The 重选页面 seed when this session re-picks an
    /// existing index instead of building a new one (see
    /// CanonicalReselectSeed); the wall, the drill bar
    /// and the sidebar guard read the session the same
    /// either way — only the bar's head and the finish
    /// differ.
    pub(super) reselect: Option<CanonicalReselectSeed>,
    /// Where cancelling lands (user ruling 2026-12-11:
    /// cancel returns to the page the session was opened
    /// from, writing nothing): true when the entry seat
    /// stood on the index face （新建索引 / 空夹占位 /
    /// 从模板新建 / 重选页面）, false when it stood on
    /// the #30 wall itself （组合为索引 — cancelling
    /// simply stays). The reselect seed's own landing
    /// (its index and branch) rides the seed; this flag
    /// is the plain build's.
    pub(super) cancel_returns_to_index: bool,
    /// The 重选页面 sort face's draft order (user ruling
    /// 2026-12-11): Some while the 页面排序 thumbnail face
    /// stands over the #30 session — the tiles drag this
    /// draft, its 确认 writes it back as the session's
    /// picks, its 取消 discards it and the picks stand
    /// exactly as they were. Both build heads open it —
    /// the plain build and the reselect alike (user
    /// ruling 2026-12-11: the three remaining session
    /// heads take the reselect head's form).
    pub(super) sort_draft: Option<Vec<CanonicalPick>>,
    /// The tile being dragged on the sort face, by draft
    /// index, while the pointer holds it.
    pub(super) sort_drag: Option<usize>,
}

impl BuildIndexSession {
    /// How many single-page entries of one module the
    /// reselect seed holds (0 outside a reselect). The
    /// seed entries are the index's stored rows at open
    /// time; a single-page row names its module in its
    /// payload, exactly as the stored slot read does.
    pub(super) fn reselect_single_page_count(&self, module_id: &str) -> usize {
        let Some(seed) = &self.reselect else {
            return 0;
        };
        seed.entries
            .iter()
            .filter(|entry| {
                canonical::canonical_entry_module_id(entry) == module_id
                    && qimu_core::module_model::entry_single_page(&s(entry, "entry_json"))
                        .is_some()
            })
            .count()
    }

    /// Whether the reselect seed holds several single-page
    /// entries of one module. Their seed picks are
    /// indistinguishable — same module, same pinned
    /// version, no entry or reference identity on a pick —
    /// so no wall gesture can name one of them: a toggle
    /// would strip the whole group at once, and a drill
    /// re-pin would rewrite the first pick and silently
    /// drop the rest at the finish. Both gestures refuse
    /// such a module (the wall and the drill bar say why);
    /// confirming without touching it keeps every
    /// single-page entry, because the finish matches each
    /// seed pick to the next surviving single-page row in
    /// occurrence order. Removing one stays the index
    /// face's per-entry delete.
    pub(super) fn reselect_multi_single_page(&self, module_id: &str) -> bool {
        self.reselect_single_page_count(module_id) >= 2
    }

    /// Toggle one module's pick from a #30 wall click
    /// (line XN-2's gesture): a module with a pick loses
    /// it whole — the pick panel's whole-module toggle
    /// semantics, moved onto the card; a module without
    /// one gains the follow-latest pick. One module, one
    /// pick (see the type's note): there is no second
    /// slot to fall back to in this flow. The one refusal
    /// is a reselect module holding several single-page
    /// entries (see reselect_multi_single_page): the
    /// toggle is disabled for it and false says so, so
    /// the caller can name the reason instead of the
    /// click silently stripping the group.
    pub(super) fn toggle_module(&mut self, module_id: &str) -> bool {
        if self.reselect_multi_single_page(module_id) {
            return false;
        }
        if self.picks.iter().any(|p| p.module_id == module_id) {
            self.picks.retain(|p| p.module_id != module_id);
        } else {
            self.picks.push(CanonicalPick {
                module_id: module_id.to_string(),
                version_id: None,
            });
        }
        true
    }

    /// Pin one module's pick to a formal version (the
    /// #31 drill's confirm, line XN-3): the module's
    /// existing pick is re-pinned in place — its place in
    /// the pick order does not move — or, for a module
    /// drilled into before it was ever clicked, the fixed
    /// pick is appended. A reselect module holding
    /// several single-page entries refuses the re-pin for
    /// the same reason its toggle is disabled; false
    /// tells the drill bar to say so instead of reporting
    /// a pin that never landed.
    pub(super) fn pin_module_fixed(&mut self, module_id: &str, version_id: &str) -> bool {
        if self.reselect_multi_single_page(module_id) {
            return false;
        }
        if let Some(pick) = self.picks.iter_mut().find(|p| p.module_id == module_id) {
            pick.version_id = Some(version_id.to_string());
        } else {
            self.picks.push(CanonicalPick {
                module_id: module_id.to_string(),
                version_id: Some(version_id.to_string()),
            });
        }
        true
    }

    /// The module's current pick, if it has one.
    pub(super) fn pick_for(&self, module_id: &str) -> Option<&CanonicalPick> {
        self.picks.iter().find(|p| p.module_id == module_id)
    }
}

/// The insert-pick session (user ruling 2026-12-11):
/// #20.1.1's 「从页面库选择并插入」 (the seam's circular +
/// and its right-click seat) goes STRAIGHT to the #30 wall
/// in a picking posture — no intermediate panel on the
/// index face. This is an INSERT of new entries at the
/// captured seam, NOT the 重选页面 global re-pick (that
/// entry's semantics — every entry module echoed active,
/// confirm makes the entry set equal the active set —
/// belong to that entry alone and are not reused here):
/// a module already in the index stands GREYED and
/// unselectable on the wall, a plain click toggles a
/// free module's follow-latest pick, and the bar's
/// confirm lands the picks at the seam through the
/// standing ConfirmPick write path, in pick order.
/// Cancel returns to #20.1.1 with the seam still located
/// (spec SS3.5). The session is mounted on the App beside
/// the build session because the #30 wall, the sidebar
/// landing guard and the language rebuild all read it,
/// exactly as they read the build session.
///
/// The same session carries the 模块更换 replacement
/// (user ruling 2026-12-11, replacing the 2026-12-04
/// single-select panel): the entry card's 「模块更换」
/// button lands on the same #30 picking face with the
/// same 确定 / 取消 header, but the confirm DELETES the
/// captured entry and inserts the multi-selected modules
/// at its position in pick order. The gestures differ by
/// the ruling's own words — Ctrl/Shift+click multi-select
/// (plain click single-selects, the wall's standing
/// selection model) instead of the insert's plain toggle
/// — and the greyed set is every module already in the
/// index, the replaced entry's own module included (it
/// is the thing being replaced away). `replace` being
/// Some is the whole mode switch; the seam anchor is
/// then absent.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalReplaceSeed {
    /// The entry being replaced — deleted at confirm,
    /// its position taken by the picks in pick order.
    pub(super) entry_id: String,
    /// The branch the work face stood on: the confirm
    /// commits there and the return lands back on it.
    pub(super) branch: String,
    /// The replaced entry's module: greyed on the wall
    /// with its own reason （当前条目）, never pickable
    /// back into its own replacement.
    pub(super) module_id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct InsertPickSession {
    /// The index the picks insert into — the one open on
    /// #20.1.1 when the seat was clicked.
    pub(super) index_id: String,
    /// The insertion seam captured at click time: the
    /// confirm's landing position, kept through the whole
    /// pick flow (spec SS3.5). None in the 模块更换
    /// replacement mode, whose landing is the replaced
    /// entry's position instead.
    pub(super) anchor: Option<crate::page_ref_state::SeamAnchor>,
    /// The 模块更换 seed when this session replaces an
    /// entry instead of inserting at a seam (see
    /// CanonicalReplaceSeed); the wall, the drill bar and
    /// the sidebar guard read the session the same either
    /// way — only the bar's head, the click gestures and
    /// the confirm differ.
    pub(super) replace: Option<CanonicalReplaceSeed>,
    /// The replacement multi-select's range anchor: the
    /// last module plain- or Ctrl-clicked, whose display
    /// position a Shift+click ranges from (the wall's
    /// standing selection model). Unused in insert mode.
    pub(super) pick_anchor: Option<String>,
    /// Modules already holding an entry in the index when
    /// the session opened: greyed and unselectable on the
    /// wall (user ruling 2026-12-11). The confirm's slot
    /// check re-derives the live truth, so a module that
    /// entered the index mid-session is still refused
    /// there; this list is the wall's pre-check only.
    pub(super) taken_modules: Vec<String>,
    /// The picks so far, in pick order: the confirm
    /// inserts them at the seam in exactly this order.
    /// One module, one pick in this flow — follow-latest
    /// from a wall click, re-pinned by a #31 drill.
    pub(super) picks: Vec<CanonicalPick>,
    /// The module whose version is being chosen in the
    /// #31 drill, while that drill stands (user ruling
    /// 2026-12-11: a double click in this session drills
    /// into #31 to pick the module's concrete version):
    /// the drill's confirm bar keys off this field, and
    /// leaving #31 without confirming clears it without
    /// touching the module's pick.
    pub(super) drill_module: Option<String>,
    /// The 页面排序 sort face's draft order (user ruling
    /// 2026-12-11, the reselect head's form carried to
    /// this session's two modes — seam insert and 模块更换
    /// alike): Some while the thumbnail sort face stands
    /// over the #30 session — the tiles drag this draft,
    /// its 确认 writes it back as the session's picks,
    /// its 取消 discards it and the picks stand exactly
    /// as they were.
    pub(super) sort_draft: Option<Vec<CanonicalPick>>,
    /// The tile being dragged on the sort face, by draft
    /// index, while the pointer holds it.
    pub(super) sort_drag: Option<usize>,
}

impl InsertPickSession {
    /// Whether the module already stands in the index —
    /// the wall greys it and its clicks do nothing.
    pub(super) fn is_taken(&self, module_id: &str) -> bool {
        self.taken_modules.iter().any(|m| m == module_id)
    }

    /// Toggle one free module's pick from a #30 wall
    /// click: a picked module loses its pick, an unpicked
    /// one gains the follow-latest pick. A taken module
    /// never toggles (greyed, unselectable).
    pub(super) fn toggle_module(&mut self, module_id: &str) {
        if self.is_taken(module_id) {
            return;
        }
        if self.picks.iter().any(|p| p.module_id == module_id) {
            self.picks.retain(|p| p.module_id != module_id);
        } else {
            self.picks.push(CanonicalPick {
                module_id: module_id.to_string(),
                version_id: None,
            });
        }
    }

    /// The module's current pick, if it has one.
    pub(super) fn pick_for(&self, module_id: &str) -> Option<&CanonicalPick> {
        self.picks.iter().find(|p| p.module_id == module_id)
    }

    /// One wall click in the 模块更换 replacement mode
    /// (user ruling 2026-12-11): Ctrl/Shift+click
    /// multi-selects the modules that will replace the
    /// entry. The gestures are the wall's standing
    /// selection model carried onto the picks — a plain
    /// click single-selects (the pick set becomes this
    /// module alone), Ctrl+click toggles one module in
    /// or out, Shift+click takes the display-order range
    /// from the anchor. Greyed modules (already in the
    /// index, the replaced entry's own included) never
    /// pick, in any gesture; a range simply passes over
    /// them. Picks already standing keep their version
    /// strategy when a gesture re-selects them.
    pub(super) fn wall_click(
        &mut self,
        module_id: &str,
        ctrl: bool,
        shift: bool,
        display_order: &[String],
    ) {
        if self.is_taken(module_id) {
            return;
        }
        if shift {
            let anchor = self.pick_anchor.clone().unwrap_or_else(|| module_id.to_string());
            let a = display_order.iter().position(|m| m == &anchor);
            let b = display_order.iter().position(|m| m == module_id);
            if let (Some(a), Some(b)) = (a, b) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                let mut next: Vec<CanonicalPick> = Vec::new();
                for id in &display_order[lo..=hi] {
                    if self.is_taken(id) {
                        continue;
                    }
                    next.push(
                        self.pick_for(id).cloned().unwrap_or(CanonicalPick {
                            module_id: id.clone(),
                            version_id: None,
                        }),
                    );
                }
                self.picks = next;
                return;
            }
        }
        if ctrl {
            if self.picks.iter().any(|p| p.module_id == module_id) {
                self.picks.retain(|p| p.module_id != module_id);
            } else {
                self.picks.push(CanonicalPick {
                    module_id: module_id.to_string(),
                    version_id: None,
                });
            }
        } else {
            let keep = self.pick_for(module_id).cloned().unwrap_or(CanonicalPick {
                module_id: module_id.to_string(),
                version_id: None,
            });
            self.picks = vec![keep];
        }
        self.pick_anchor = Some(module_id.to_string());
    }

    /// Land the #31 drill's version choice on the
    /// module's pick, in place — its place in the pick
    /// order does not move — or append the pick for a
    /// module drilled into before it was ever clicked.
    /// `version_id: None` is the follow-latest landing
    /// (the drill chose the module's latest formal: the
    /// entry is born follow-latest, the standing landing
    /// rule); `Some(id)` pins that formal version into a
    /// fixed entry. Drafts never arrive here (the drill
    /// bar refuses them, fixed-purity).
    pub(super) fn set_pick_version(
        &mut self,
        module_id: &str,
        version_id: Option<String>,
    ) {
        if let Some(pick) = self.picks.iter_mut().find(|p| p.module_id == module_id) {
            pick.version_id = version_id;
        } else {
            self.picks.push(CanonicalPick {
                module_id: module_id.to_string(),
                version_id,
            });
        }
    }
}

/// The change-version session (user rulings 2026-12-04
/// 23:20 / 2026-12-11): #20.1.1's 「更换版本」 lands
/// straight on the entry module's #31 — the same
/// selection-session page as the build/insert drills,
/// with the confirm/cancel bar （确认更换 / 取消） at its
/// top — instead of the in-face version panel this flow
/// used to open. The user picks a version on the version
/// wall; the bar's confirm lands it through the standing
/// ChangeVersion write (latest formal -> follow-latest,
/// older formal -> pinned, drafts refused) and returns
/// to the entry's #20.1.1; cancel (or leaving #31
/// unconfirmed) writes nothing and returns the same way.
/// The session is mounted on the App beside the build /
/// insert sessions because the #31 bar, the sidebar
/// landing guard and the language rebuild all read it,
/// exactly as they read those sessions. Its lifecycle is
/// index/change_version_session.rs.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ChangeVersionSession {
    /// The index holding the entry — the one open on
    /// #20.1.1 when the seat was clicked.
    pub(super) index_id: String,
    /// The branch the work face stood on: the confirm
    /// commits there and the return lands back on it.
    pub(super) branch: String,
    /// The entry whose version is being changed.
    pub(super) entry_id: String,
    /// The entry's module — the #31 the session stands on.
    pub(super) module_id: String,
    /// The version the entry resolves to at open time,
    /// consumed by the bar's first draw to pre-select it
    /// on #31 (the standing version is what the user sees
    /// selected on arrival); None once seeded.
    pub(super) seed_version: Option<String>,
}

#[cfg(test)]
mod build_index_session_tests {
    use super::*;

    fn session_with(picks: Vec<(&str, Option<&str>)>) -> BuildIndexSession {
        BuildIndexSession {
            pending_shell: None,
            picks: picks
                .into_iter()
                .map(|(m, v)| CanonicalPick {
                    module_id: m.to_string(),
                    version_id: v.map(str::to_string),
                })
                .collect(),
            name: String::new(),
            folder: String::new(),
            drill_module: None,
            template: None,
            reselect: None,
            cancel_returns_to_index: false,
            sort_draft: None,
            sort_drag: None,
        }
    }

    #[test]
    fn wall_click_toggles_whole_module_starting_at_latest() {
        let mut s = session_with(vec![]);
        s.toggle_module("m1");
        assert_eq!(
            s.pick_for("m1").map(|p| p.version_id.clone()),
            Some(None),
            "a fresh toggle starts at the follow-latest slot"
        );
        s.toggle_module("m2");
        s.toggle_module("m1");
        assert!(s.pick_for("m1").is_none(), "a second click removes the pick whole");
        assert!(s.pick_for("m2").is_some());
        assert_eq!(s.picks.len(), 1);
    }

    #[test]
    fn drill_confirm_repins_in_place_without_moving_order() {
        let mut s = session_with(vec![("m1", None), ("m2", None)]);
        s.pin_module_fixed("m1", "v9");
        assert_eq!(s.picks.len(), 2, "re-pinning replaces, never appends a second pick");
        assert_eq!(s.picks[0].module_id, "m1");
        assert_eq!(s.picks[0].version_id.as_deref(), Some("v9"));
        assert_eq!(s.picks[1].module_id, "m2");
        assert_eq!(s.picks[1].version_id, None);
    }

    #[test]
    fn reselect_multi_single_page_module_refuses_toggle_and_repin() {
        // Two single-page entries of one module seed two
        // indistinguishable picks (same module, same pinned
        // version): the wall toggle must not strip the
        // group whole, and a drill re-pin must not rewrite
        // the first pick and drop the rest at the finish.
        // Both refuse and leave the picks exactly as seeded,
        // so confirming untouched keeps both entries (the
        // finish matches each pick to the next surviving
        // single-page row). Other modules, and a module
        // with a single single-page entry, toggle as before.
        let single = |id: &str, module: &str, reference: &str| {
            json!({
                "version_id": "v1",
                "language": "zh",
                "policy_json": "{\"mode\":\"locked\"}",
                "entry_json": json!({
                    "entry_id": id,
                    "module_id": module,
                    "version_id": "v1",
                    "single_page": {
                        "group_id": "g1",
                        "reference_id": reference,
                        "page_id": format!("p-{reference}"),
                        "slot": 0,
                    },
                }).to_string(),
            })
        };
        let mut s = session_with(vec![
            ("m1", Some("v1")),
            ("m1", Some("v1")),
            ("m2", Some("v1")),
            ("m3", None),
        ]);
        s.reselect = Some(CanonicalReselectSeed {
            index_id: "ix1".to_string(),
            index_name: "ix".to_string(),
            branch: "main".to_string(),
            entries: vec![
                single("e-a", "m1", "ref-a"),
                single("e-b", "m1", "ref-b"),
                single("e-c", "m2", "ref-c"),
            ],
        });
        assert_eq!(s.reselect_single_page_count("m1"), 2);
        assert!(s.reselect_multi_single_page("m1"));
        assert!(!s.reselect_multi_single_page("m2"));
        let seeded = s.picks.clone();
        assert!(!s.toggle_module("m1"), "the group toggle is disabled");
        assert_eq!(s.picks, seeded, "a refused toggle changes nothing");
        assert!(!s.pin_module_fixed("m1", "v9"), "the drill re-pin is disabled");
        assert_eq!(s.picks, seeded, "a refused re-pin changes nothing");
        assert!(s.toggle_module("m2"), "one single-page entry still toggles");
        assert!(s.pick_for("m2").is_none());
        assert!(s.toggle_module("m3"));
        assert!(s.pick_for("m3").is_none());
        assert_eq!(
            s.picks.iter().filter(|p| p.module_id == "m1").count(),
            2,
            "both single-page picks survive for the confirm"
        );
    }

    #[test]
    fn insert_session_greys_taken_modules_and_lands_drill_version() {
        let mut s = InsertPickSession {
            index_id: "ix1".to_string(),
            anchor: Some(crate::page_ref_state::SeamAnchor {
                list: crate::page_ref_state::ListId::new(
                    crate::page_ref_state::WorkspaceKind::Index,
                    "ix1#main",
                ),
                before: None,
                after: None,
            }),
            replace: None,
            pick_anchor: None,
            taken_modules: vec!["m1".to_string()],
            picks: Vec::new(),
            drill_module: None,
            sort_draft: None,
            sort_drag: None,
        };
        s.toggle_module("m1");
        assert!(s.picks.is_empty(), "taken modules are unselectable");
        s.toggle_module("m2");
        s.set_pick_version("m2", Some("v3".to_string()));
        assert_eq!(s.picks.len(), 1);
        assert_eq!(s.picks[0].version_id.as_deref(), Some("v3"));
        s.set_pick_version("m2", None);
        assert_eq!(s.picks[0].version_id, None);
    }

    #[test]
    fn replace_wall_click_multi_selects_with_ctrl_and_shift() {
        let mut s = InsertPickSession {
            index_id: "ix1".to_string(),
            anchor: None,
            replace: Some(CanonicalReplaceSeed {
                entry_id: "e1".to_string(),
                branch: "main".to_string(),
                module_id: "m0".to_string(),
            }),
            pick_anchor: None,
            taken_modules: vec!["m0".to_string(), "m3".to_string()],
            picks: Vec::new(),
            drill_module: None,
            sort_draft: None,
            sort_drag: None,
        };
        let order: Vec<String> = ["m0", "m1", "m2", "m3", "m4", "m5"]
            .iter()
            .map(|m| m.to_string())
            .collect();
        // The replaced entry's own module never picks.
        s.wall_click("m0", false, false, &order);
        assert!(s.picks.is_empty());
        // Plain click single-selects; Ctrl+click adds.
        s.wall_click("m1", false, false, &order);
        s.wall_click("m2", true, false, &order);
        assert_eq!(s.picks.len(), 2);
        // Shift+click ranges from the anchor, passing over
        // the greyed m3.
        s.wall_click("m5", false, true, &order);
        let picked: Vec<&str> = s.picks.iter().map(|p| p.module_id.as_str()).collect();
        assert_eq!(picked, vec!["m2", "m4", "m5"]);
        // Ctrl+click toggles one back out.
        s.wall_click("m4", true, false, &order);
        assert_eq!(s.picks.len(), 2);
    }

    #[test]
    fn drill_confirm_on_unclicked_module_appends_fixed_pick() {
        let mut s = session_with(vec![("m1", None)]);
        s.pin_module_fixed("m3", "v2");
        assert_eq!(s.picks.len(), 2);
        assert_eq!(
            s.pick_for("m3").and_then(|p| p.version_id.as_deref()),
            Some("v2")
        );
    }
}

/// Which index-level management dialog stands open on the
/// canonical surface (line DF4, gap G4).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CanonicalIndexManageKind {
    Rename,
    Note,
    MoveFolder,
    Delete,
}

/// The canonical surface's index-level management dialog
/// state: one dialog at a time, holding a snapshot of the
/// index's stored fields at open time. Rename edits `name`
/// in place and the note dialog edits `note`; a confirm
/// writes the full (name, folder_id, note) triple through
/// the standing PUT, because both route faces treat an
/// absent field as empty — a partial write would blank the
/// fields the user did not mean to touch. MoveFolder needs
/// no draft (picking a folder is the write); Delete needs
/// only the identity and the name it confirms against.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalIndexManage {
    pub(super) index_id: String,
    pub(super) kind: CanonicalIndexManageKind,
    pub(super) name: String,
    pub(super) folder_id: String,
    pub(super) note: String,
    /// Delete kind only: the whole effective selection
    /// when the wall multi-selected indexes (S2/S7);
    /// empty means the single `index_id`.
    pub(super) delete_ids: Vec<String>,
}

/// The canonical surface's new-branch dialog state (line
/// YT): one dialog at a time, snapshotting the open index,
/// the branch it forks from (the working branch at open
/// time — a create forks that branch's current head, so
/// the new branch starts life showing exactly what the
/// user was looking at) and the index's branch names as
/// read when the dialog opened, so a confirm can refuse a
/// duplicate name with a clean message before the write.
/// The core stays the authority: its own refusal (a name
/// taken after the snapshot) still surfaces verbatim. The
/// name is the only draft.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalBranchCreate {
    pub(super) index_id: String,
    pub(super) from_branch: String,
    pub(super) from_commit: Option<String>,
    pub(super) name: String,
    pub(super) existing: Vec<String>,
}

/// What a submission packages (line YH — the submission
/// road takes four object kinds, user ruling 2026-12-07
/// 13:20): an index as it stands on #20, a presentation as
/// it stands on the showroom wall (the same index, named by
/// the commit its showroom item anchors), one module from
/// the #30 wall (its standing resolution, frozen), or one
/// named version of a module from #31 (that version,
/// frozen). Every kind rides the same format-2 package and
/// the same review/landing chain; only the packager and
/// the provenance differ — `source_index_id` is sent for
/// the index/presentation kinds only, since a module or a
/// version has no source index to name.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum CanonicalSubmissionTarget {
    Index {
        index_id: String,
        /// The source commit the package builds from, as
        /// chosen in the dialog's 发布来源 list: Some(id) is
        /// an explicit commit (a presentation's anchor, the
        /// detail head, an opened history commit, or a
        /// source the user picked) and wins over the pin
        /// board in core's packager; None is the published
        /// board source itself (core resolves the board,
        /// then the main-branch head if the board is gone).
        commit_id: Option<String>,
    },
    Module {
        module_id: String,
    },
    Version {
        module_id: String,
        version_id: String,
    },
}

/// The canonical surface's submission dialog state (line
/// XM1; publish retired wholesale, user ruling 2026-12-07
/// 03:29 — the only road into the organization is a
/// submission: package → review → landing; the target set
/// widened to four object kinds by line YH, user ruling
/// 2026-12-07 13:20). The dialog freezes the choices the
/// server's SubmissionReq consumes natively: where the
/// landed item files and how wide its audience is — made
/// here, at submission time, never at index-creation time
/// (the index itself is a local object with no scope field
/// at all). `folder_id` is a showroom-tree folder
/// ("" = unfiled); `scope` carries the §7.8 tier
/// (`org_public` | `parent_org` | `dept_sub` | `dept` |
/// `group:<id>`); `intro` rides as the landed item's intro
/// and `note` is the submitter's note to the reviewers.
/// There is no public/private switch: an object that is
/// not submitted is not public at all, and the scope's
/// lowest tier is the department. The confirm builds the
/// package and POSTs exactly these choices, so the review
/// chain that follows (department gate, then the admin
/// gate) approves the audience the submitter actually
/// picked — approval cannot silently re-file or re-scope
/// the item.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalSubmission {
    pub(super) target: CanonicalSubmissionTarget,
    /// Editable in the dialog (line T7): seeded from the
    /// object's own name, but the submitter may retitle the
    /// package — the CLI's --title, in the dialog. An empty
    /// title refuses at confirm, before any packaging.
    pub(super) title: String,
    pub(super) folder_id: String,
    pub(super) scope: String,
    /// The publish strategy tier chosen in the dialog
    /// (line B2): `latest` （始终最新， the default every
    /// dialog opens on — the standing behaviour) /
    /// `reviewed` （跟随审核版） / `frozen` （完全冻结）.
    pub(super) publish_strategy: String,
    pub(super) intro: String,
    pub(super) note: String,
    /// The rejected/expired submission of mine this one
    /// replaces (line T7; the CLI's --supersedes): "" = a
    /// fresh submission. The server refuses any other
    /// target, so the dialog only offers rows the server
    /// accepts (see canonical_supersedes_options).
    pub(super) supersedes: String,
    /// (id, label) rows the supersedes selector offers,
    /// read once when the dialog arms.
    pub(super) supersedes_options: Vec<(String, String)>,
    /// Single page-set choice (user model 2026-12-20):
    /// "" = the whole version travels; a language code =
    /// only that page set (language group) is submitted,
    /// the rest carried over from the server's current
    /// version at landing. Module/version targets only.
    pub(super) page_set_language: String,
    /// Language groups the carried version owns, read
    /// once when the dialog arms; the selector shows
    /// only when more than one group stands.
    pub(super) page_set_options: Vec<String>,
}

/// One row of the submission create picker (line T7): a
/// local index, or a local presentation anchored on one.
/// Both land on the same index target — a presentation
/// row names its anchored commit (preserved as the dialog
/// default), an index row names no commit and the dialog
/// source list defaults it (published board if any, else
/// the head; the user can switch in the dialog).
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalSubmissionPickRow {
    pub(super) label: String,
    pub(super) presentation: bool,
    pub(super) index_id: String,
    pub(super) commit_id: Option<String>,
}

/// The submission create picker (line T7): choosing WHAT
/// to submit when no face selection names it — the entry
/// the toolbar seat opens with nothing selected, and the
/// submissions face's own create button. A selection
/// session: click selects, double-click or the confirm
/// button arms the submission dialog on the pick.
#[derive(Clone, PartialEq, Eq, Default)]
pub(super) struct CanonicalSubmissionPick {
    /// The offerable rows, read once when the picker
    /// opens — the render never re-reads the lists.
    pub(super) rows: Vec<CanonicalSubmissionPickRow>,
    pub(super) search: String,
    /// (presentation, index_id, commit_id) of the selected
    /// row — keyed, not indexed, so a re-read list never
    /// moves the selection onto a different object.
    pub(super) selected: Option<(bool, String, Option<String>)>,
}

/// The branch-merge face state (line YU): the source
/// branch being merged into the face's working branch, the
/// last plan the merge door returned (kept as the raw value
/// so the face renders exactly what core computed), and
/// the user's rulings by entry ID — "target" / "source" /
/// "drop", the wire spellings of the core choices. The plan
/// is a snapshot: executing re-plans inside the merge
/// transaction, so a head that moved since the preview
/// surfaces as a fresh refusal, never a stale landing.
#[derive(Clone, PartialEq)]
pub(super) struct CanonicalIndexMerge {
    pub(super) source_branch: String,
    pub(super) plan: Option<serde_json::Value>,
    pub(super) resolutions: std::collections::HashMap<String, String>,
}

/// One #20 wall card's derived facts (line UC): the cover
/// version — the index's first entry as resolved for the
/// presentation language — and the entry count, derived
/// from the branch head the working face renders from.
/// `head_commit_id` is the head the facts were derived
/// from: every entry write moves the head, so a standing
/// fact whose head still matches the branches read is
/// current by construction, whoever wrote (this face's
/// commits, history undo/redo, another client).
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalWallFact {
    pub(super) head_commit_id: String,
    pub(super) cover_version_id: String,
    pub(super) cover_page: usize,
    /// Every entry's resolved version id, in entry order —
    /// the wall card's review chip reads the marks fresh
    /// each frame over this list (a version mark shows on
    /// the referencing index card, bottom-to-top ruling
    /// 2026-12-12; the ids ride the memo, the marks never
    /// do, so a flip shows at once).
    pub(super) entry_version_ids: Vec<String>,
    pub(super) entry_count: usize,
    pub(super) page_count: Option<i64>,
    pub(super) fallback_languages: Vec<String>,
    /// Set when the head read failed: the empty fact stands
    /// until this instant instead of being re-derived (two
    /// synchronous reads per listed index) on every frame.
    pub(super) retry_after: Option<std::time::Instant>,
}

/// The #20 wall drag's display state (drag-float batch,
/// user ruling 2026-12-21: the long-press drag floats the
/// card itself, faded, and the wall makes room — the
/// dragged cards leave their seats, placeholder slots open
/// at the landing seat, and the cards between shift over).
/// It lives beside the wall press with exactly the press's
/// lifetime — created when the press is created, retired
/// wherever the press is retired (the workspace clears it
/// lazily when a consumer outside the wall, the sidebar
/// tree, retired the press first) — because the press type
/// itself is the shared drag seat's and carries none of
/// this face's display facts. `face` is the pressed card's
/// captured face for the floating body; `anim` is the
/// shared shift animation the shifted cards ride; `target`
/// is the standing placeholder seat (folder, seat-before
/// id) the render is showing, resolved off the PREVIOUS
/// frame's geometry (`geom_*`, the last wall render's card
/// / block / empty-placeholder / placeholder-slot rects)
/// so the placeholder's own insertion never feeds the hit
/// test that placed it; `flip_guard` is the anti-oscillation
/// hysteresis (the pointer position and the seat a target
/// change just left — flipping straight back to that seat
/// within a few pixels of the crossing is refused, so a
/// stationary pointer can never cycle the placeholder).
pub(super) struct CanonicalWallDragDisplay {
    pub(super) face: Option<DragFloatFace>,
    pub(super) anim: DragShiftAnim,
    pub(super) target: Option<(Option<String>, Option<String>)>,
    pub(super) geom_cards: Vec<(String, Option<String>, egui::Rect)>,
    pub(super) geom_blocks: Vec<(Option<String>, egui::Rect)>,
    pub(super) geom_placeholders: Vec<egui::Rect>,
    pub(super) flip_guard: Option<(egui::Pos2, (Option<String>, Option<String>))>,
}

/// Peer destinations in the selected index. Switching peers replaces the
/// destination at this depth. Only history snapshots add a back step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IndexPage {
    Details, Submissions, History, Exports, Lineage,
}

impl IndexPage {
    pub(crate) const ALL: [Self; 5] = [
        Self::Details, Self::Submissions, Self::History,
        Self::Exports, Self::Lineage,
    ];

    pub(crate) fn identity(self) -> (&'static str, &'static str) {
        match self {
            Self::Details => ("20.1.1", "索引详情"),
            Self::Submissions => ("20.1.2", "提交图"),
            Self::History => ("20.1.4", "历史版本"),
            Self::Exports => ("20.1.5", "导出记录"),
            Self::Lineage => ("20.1.7", "派生关系"),
        }
    }
}

impl IndexState {
    pub(crate) fn page_number(&self) -> &'static str {
        if self.history().is_some_and(|id| !id.is_empty()) {
            "20.1.6"
        } else {
            self.page.identity().0
        }
    }

    pub(crate) fn viewing_pins(&self) -> bool {
        self.page == IndexPage::History && self.history_pins
    }

    pub(crate) fn history(&self) -> Option<&String> {
        (self.page == IndexPage::History && !self.history_pins).then_some(&self.history_commit)
    }

    pub(crate) fn route_to(&mut self, page: IndexPage) {
        self.page = page;
        self.history_commit.clear();
        self.history_pins = false;
        self.canonical_compare = None;
        self.canonical_compare_picks.clear();
        self.canonical_merge = None;
        if page == IndexPage::Submissions {
            self.submission_ledger = None;
        }
    }
}

pub(super) struct IndexState {
    // Line E canonical surface state (#20.1.1 on the new
    // foundation). The surface reads and commits through the
    // canonical module-index routes on every frame, so these
    // fields are its whole state — nothing else is cached.
    /// The index open in the canonical surface.
    pub(super) canonical_selected_id: Option<String>,
    /// The wall's selection, apart from the open index
    /// above (user ruling 2026-12-06 21:42): a wall
    /// card's single click selects without opening —
    /// only a double click sets `canonical_selected_id`
    /// and drills in. The bottom bar's back clears the
    /// open index alone, so this selection survives the
    /// return to the wall.
    pub(super) canonical_wall_selected_id: Option<String>,
    /// The wall's multi set (user report 2026-12-15: Ctrl /
    /// Shift multi-select never worked on #20 — the wall
    /// carried the anchor alone and no click ever read the
    /// modifiers). The shared wall model (select.rs) over
    /// this set + the anchor above, exactly as the
    /// showroom and product walls carry it: plain click
    /// single-selects, Ctrl toggles, Shift ranges over
    /// the wall's display order. Empty = the anchor alone
    /// is the selection.
    pub(super) canonical_wall_multi: Vec<String>,
    /// The wall blank-area context menu (#20 line B, user
    /// ruling 2026-12-21): a right-click on a section's
    /// header, its empty-folder placeholder, or the blank
    /// inside its block opens 粘贴到此文件夹 for that
    /// section's folder — the paste entry an empty folder
    /// (no card to right-click) never had. (folder_id,
    /// menu origin); "" is the folder-less group. The
    /// workspace render owns its whole life: opened by the
    /// secondary click, closed by its pick, Esc, or a
    /// primary click outside it.
    pub(super) canonical_wall_blank_menu: Option<(String, egui::Pos2)>,
    /// The toolbar search's term on this wall (line XW,
    /// user ruling 2026-12-07 09:21): the toolbar run on
    /// the index wall leaves its term here and the wall's
    /// partition narrows by index name / note in place;
    /// an empty term is the full wall (clearing the term
    /// is the search's exit). Read only in wall mode —
    /// an open index's workspace never filters by it.
    pub(super) canonical_search: String,
    /// Branch the canonical surface works on.
    pub(super) canonical_branch: String,
    // No face-private presentation language (line L2 / language
    // spec 2026-12-06 SS2.2): the canonical surface presents in
    // the global content-language preference (App::pref_lang)
    // like every other canonical face; the toolbar is its only
    // switch.
    pub(crate) page: IndexPage,
    pub(crate) history_commit: String,
    history_pins: bool,
    // Session-scoped, short-lived ledger. The cache key holds a
    // hash of the server token, never the token itself.
    pub(super) submission_ledger: Option<(egui::Id, std::time::Instant, Result<Value, String>)>,
    /// Whether the create-from-template picker stands on
    /// the canonical surface (line YW): the list of the
    /// library's indexes, one of which may seed a build
    /// session as its template.
    pub(super) canonical_template_pick_open: bool,
    /// Comparison is scoped to the history page and its selected branch.
    pub(super) canonical_compare: Option<(String, String)>,
    /// The commits picked for comparison in the history
    /// commit list (line YV): zero, one or two commit IDs,
    /// in pick order.
    pub(super) canonical_compare_picks: Vec<String>,
    // The face's activation target and the app clipboard are
    // NOT held here: both live on the App as the single
    // page_ref_state::PageRefState (spec SS11; state layer by
    // line S4, App-level mount by line L4). The target is the
    // shared Target Manager — one mutex target (SS3.2),
    // logical seam anchors (SS3.3), the SS3.5 lifecycle in its
    // methods — and the clipboard is the app-level Clipboard
    // Manager in the same module.
    /// Whether the seam-initiated module picker is open. Opening
    /// it (the circular + on a seam, spec SS3.1) never clears the
    /// target; cancelling keeps it; a successful insert clears it.
    pub(super) canonical_pick_open: bool,
    /// Picks chosen in the insert panel, in the user's pick
    /// order (spec SS7.1): confirmation inserts them at the
    /// seam in exactly this order. One module may contribute
    /// several picks — one per version slot (ruling
    /// 2026-12-06 03:26).
    pub(super) canonical_pick_selection: Vec<CanonicalPick>,
    /// The seam import-insert ticket (line ZA), held
    /// while a PPT import started from an insertion seam
    /// is still running: the import drain consumes it on
    /// the import's terminal beat, and every abandon path
    /// (the plan / duplicate prompts' exits, a branch or
    /// language rebuild, a connection switch) clears it,
    /// so a later import's terminal beat can never fire a
    /// stale insertion.
    pub(super) canonical_import_insert: Option<CanonicalImportInsert>,
    // The canonical face's folder seats (line DF3): the
    // sidebar tree's landings on this face, mirroring the
    // overview_folder / overview_filter / overview_scroll
    // trio's roles for the legacy wall — the tree outlet
    // writes these (never the legacy trio) while the
    // canonical face stands.
    /// 文件夹落座（定位/落点选择，双态口径同
    /// overview_folder）：单击落座、创建与拖入导入的目录
    /// 落点读它；Some("") 是未分类哨兵。
    pub(super) canonical_folder: Option<String>,
    /// 文件夹筛选锚点（双击进入）：列表按它算子树集分节
    /// 显示。None = 不筛选。
    pub(super) canonical_filter: Option<String>,
    /// 一次性滚动意图（单击文件夹登记，列表渲染时消费）：
    /// Some(None) = 回到顶部，Some(Some(id)) = 滚到该夹的
    /// 节（"" = 无夹节）。与 overview_scroll 同纪律：由手势
    /// 驱动，永不由选择差派生。
    pub(super) canonical_scroll: Option<Option<String>>,
    /// The canonical indexes' home folders as last read by
    /// the workspace render (index id → folder_id): the
    /// nav tree's selection derivation reads the open
    /// canonical index's home from here — the canonical
    /// analog of the legacy Detail frame's folder read.
    pub(super) canonical_index_folders: std::collections::HashMap<String, String>,
    /// The canonical indexes' display names as last read
    /// by the workspace render (index id → name): the
    /// page identity layer names the open drill page from
    /// here (line YB) — the same memo discipline as
    /// `canonical_index_folders` above.
    pub(super) canonical_index_names: std::collections::HashMap<String, String>,
    /// The index-level management dialog (rename / note /
    /// move folder / delete) open on the canonical surface,
    /// if any (line DF4, gap G4).
    pub(super) canonical_index_manage: Option<CanonicalIndexManage>,
    /// The submission dialog open on the canonical
    /// surface, if any (line XM1): the folder + audience
    /// choices ride with the package, frozen at submission
    /// time (publish retired, user ruling 2026-12-07).
    pub(super) submission_sources: Vec<(Option<String>, String)>,
    /// Why the publish-source list could not be read in
    /// full (audit B5): non-empty blocks confirmation —
    /// a failed source read must never silently change
    /// which version the dialog defaults to.
    pub(super) submission_source_error: String,
    pub(super) submission_check: String,
    pub(super) submission_preview: Option<serde_json::Value>,
    pub(super) canonical_submission: Option<CanonicalSubmission>,
    /// The submission create picker (line T7), when it
    /// stands: pick an index or a local presentation,
    /// then the submission dialog arms on the pick.
    pub(super) canonical_submission_pick: Option<CanonicalSubmissionPick>,
    /// The branch-merge face state (line YU), when the
    /// merge face stands on the canonical surface.
    pub(super) canonical_merge: Option<CanonicalIndexMerge>,
    /// The new-branch dialog open on the canonical
    /// surface, if any (line YT): the drill header's branch
    /// menu opens it, and a successful create switches the
    /// workspace onto the new branch.
    pub(super) canonical_branch_create: Option<CanonicalBranchCreate>,
    /// Wall card facts by index id (line UC), memoized
    /// across frames and re-derived only when an index's
    /// branch head moves (see CanonicalWallFact). The map
    /// as a whole is keyed by (branch, presentation
    /// language) in `canonical_wall_facts_key`: resolution
    /// is a function of both, so either changing drops the
    /// whole map rather than letting a fact outlive the
    /// context it was resolved in.
    pub(super) canonical_wall_facts: std::collections::HashMap<String, CanonicalWallFact>,
    pub(super) canonical_wall_facts_key: (String, String),
    /// The #20 wall's list read cache (perf batch
    /// 2026-12-12): (change stamp, indexes, modules,
    /// module names) as last read by the workspace render.
    /// While the local library's change stamp stands, the
    /// render borrows these instead of re-running the two
    /// full-list dispatches (and their SQL + Value
    /// serialization) every frame; any committed write —
    /// this process's or another's — moves the stamp and
    /// the next frame re-reads. See
    /// `Store::change_stamp` for why the stamp cannot miss
    /// a write the way hand-placed dirty marks could.
    pub(super) canonical_wall_cache: Option<(
        (u64, i64),
        std::rc::Rc<Vec<Value>>,
        std::rc::Rc<Vec<Value>>,
        std::rc::Rc<std::collections::HashMap<String, String>>,
    )>,
    /// The wall sections cache (perf batch 2026-12-12):
    /// the folder partition is a pure function of (list
    /// stamp, folders generation, search term, filter
    /// anchor, language priority, wall-vs-drill mode), so
    /// it is memoized on exactly that key instead of
    /// rebuilt — rows cloned bucket by bucket — per frame.
    pub(super) canonical_sections_cache: Option<(
        ((u64, i64), u64, String, Option<String>, Vec<String>, bool),
        std::rc::Rc<Vec<canonical::CanonicalIndexSection>>,
    )>,
    /// The change stamp the standing wall facts were
    /// derived under (perf batch 2026-12-12): while it
    /// stands, no branch head can have moved, so the
    /// per-index branches probe read is skipped and the
    /// memo serves directly.
    pub(super) canonical_wall_facts_stamp: Option<(u64, i64)>,
    /// Measured card heights for row virtualization
    /// (perf P2, see widgets::CardHeightCache).
    pub(super) canonical_card_heights: CardHeightCache,
    /// The wall card drag's press (line WJ): ONE press
    /// serves both of the wall's drags — the in-wall reseat
    /// and the move-to-folder filing the sidebar tree
    /// consumes off the IndexFolderDrag payload (user
    /// ruling 2026-12-02: one press, the drop resolved by
    /// target) — on the shared LongPressGate, exactly the
    /// legacy overview's shape, restored to this face.
    pub(super) canonical_wall_press: Option<IndexPress>,
    /// The wall drag's display state (drag-float batch):
    /// the floating face, the shift animation, the standing
    /// placeholder seat and the previous frame's wall
    /// geometry, with the press's exact lifetime (see
    /// CanonicalWallDragDisplay).
    pub(super) canonical_wall_drag_display: Option<CanonicalWallDragDisplay>,
    /// The entry card drag's press on the working face
    /// (line WJ): the shared EntryPress over the same gate.
    /// Its drop is a full-order commit through the entries
    /// door — the ↑/↓ buttons' own landing, at drag
    /// distance.
    pub(super) canonical_entry_press: Option<EntryPress>,
    /// The entry face's multi-selection (tail line A):
    /// the shared wall model's (anchor, multi) pair over
    /// entry ids, exactly the #20 wall's
    /// canonical_wall_selected_id / canonical_wall_multi
    /// one face in. Plain click anchors one entry,
    /// Ctrl toggles, Shift ranges (select.rs); drag /
    /// copy / cut / delete spend the whole set when the
    /// acted-on card belongs to it. Ids are pruned
    /// against the standing head on every render, so a
    /// selection never rides an index or branch switch.
    pub(super) canonical_entry_anchor: Option<String>,
    pub(super) canonical_entry_multi: Vec<String>,
}

impl Default for IndexState {
    fn default() -> Self {
        Self {
            canonical_selected_id: None,
            canonical_wall_selected_id: None,
            canonical_wall_multi: Vec::new(),
            canonical_wall_blank_menu: None,
            canonical_search: String::new(),
            canonical_branch: "main".to_string(),
            page: IndexPage::Details,
            history_commit: String::new(),
            history_pins: false,
            submission_ledger: None,
            canonical_template_pick_open: false,
            canonical_compare: None,
            canonical_compare_picks: Vec::new(),
            canonical_pick_open: false,
            canonical_pick_selection: Vec::new(),
            canonical_import_insert: None,
            canonical_folder: None,
            canonical_filter: None,
            canonical_scroll: None,
            canonical_index_folders: std::collections::HashMap::new(),
            canonical_index_names: std::collections::HashMap::new(),
            canonical_index_manage: None,
            submission_sources: Vec::new(),
            submission_source_error: String::new(),
            submission_check: String::new(),
            submission_preview: None,
            canonical_submission: None,
            canonical_submission_pick: None,
            canonical_merge: None,
            canonical_branch_create: None,
            canonical_wall_facts: std::collections::HashMap::new(),
            canonical_wall_facts_key: (String::new(), String::new()),
            canonical_wall_cache: None,
            canonical_sections_cache: None,
            canonical_wall_facts_stamp: None,
            canonical_card_heights: CardHeightCache::default(),
            canonical_wall_press: None,
            canonical_wall_drag_display: None,
            canonical_entry_press: None,
            canonical_entry_anchor: None,
            canonical_entry_multi: Vec::new(),
        }
    }
}

impl IndexState {
    /// End the canonical face's picker sessions for a
    /// content-language preference rebuild (language spec
    /// 2026-12-06 §五, line L3): the module picker closes
    /// with its pick selection, and the module-replacement
    /// / version-change picker tickets retire — all of
    /// them are temporary interaction state over the old
    /// display set. The index management dialog (line DF4)
    /// retires with them: its drafts are unsaved edits,
    /// which the rebuild discards outright. The publish
    /// panel (line SR3-c) retires on the same ground — its
    /// folder / scope / intro choices are unsaved edits over
    /// the old display set. The new-branch dialog (line YT)
    /// retires with them too: its name draft is an unsaved
    /// edit over the old display set, nothing more. The
    /// face's identity state
    /// (the open index, the branch, which of the working /
    /// history / pin faces stands) is NOT interaction state
    /// and stays; the activation target and the clipboard
    /// live on the App's PageRefState, not here.
    pub(super) fn clear_canonical_pick_session(&mut self) {
        self.canonical_pick_open = false;
        self.canonical_pick_selection.clear();
        // The seam import-insert ticket (line ZA) names a
        // seam of the display set the rebuild retires —
        // the language spec's 全量重建 clears insertion
        // seams wholesale, so the ticket retires with the
        // pick sessions; the import itself runs on and
        // its own receipt still lands.
        self.canonical_import_insert = None;
        self.canonical_index_manage = None;
        self.canonical_submission = None;
        self.submission_sources.clear();
        self.submission_source_error.clear();
        self.submission_check.clear();
        self.submission_preview = None;
        self.canonical_submission_pick = None;
        self.canonical_merge = None;
        self.canonical_branch_create = None;
        // The drags (line WJ) are interaction state over
        // the old display set like the sessions above: a
        // press names cards of the set the rebuild retires,
        // so both retire with it.
        self.canonical_wall_press = None;
        if let Some(mut display) = self.canonical_wall_drag_display.take() {
            display.anim.clear();
        }
        self.canonical_entry_press = None;
        // The entry multi-selection is selection state
        // over the retired display set on the same ground
        // (tail line A).
        self.canonical_entry_anchor = None;
        self.canonical_entry_multi.clear();
        // The comparison picks and the open comparison
        // (line YV) are selection state over the old
        // display set on the same ground: the picks retire
        // and the comparison closes with the rebuild; the
        // history face itself, being face state, stays.
        self.canonical_compare = None;
        self.canonical_compare_picks.clear();
    }

    /// Enter `branch` as the workspace's working branch
    /// (line YT): the face set falls back to the working
    /// face and every picker session ends — the session
    /// clearing an index switch applies, for the same
    /// reason: a commit list, a picker ticket or a dialog
    /// names rows of the branch it was opened on, so none
    /// of them may ride the switch. The open index itself
    /// is identity state and stays; the App-side half of
    /// the clearing (the activation target leaving the
    /// workspace) is the caller's, as on the index switch.
    pub(super) fn canonical_enter_branch(&mut self, branch: String) {
        self.canonical_branch = branch;
        self.route_to(IndexPage::Details);
        // The history face's comparison (line YV) is its
        // sub-state: it clears with the face it rides on.
        self.canonical_compare = None;
        self.canonical_compare_picks.clear();
        self.canonical_pick_open = false;
        // The submission dialog names a source commit of
        // the branch it was opened on (audit B11): it and
        // its source list / preflight state retire with
        // the switch, like the picker below.
        self.canonical_submission = None;
        self.submission_sources.clear();
        self.submission_source_error.clear();
        self.submission_check.clear();
        self.submission_preview = None;
        self.canonical_submission_pick = None;
        self.canonical_branch_create = None;
        // The seam import-insert ticket (line ZA) names a
        // seam of the branch it was armed on — it may not
        // ride the switch either, on this function's own
        // stated ground.
        self.canonical_import_insert = None;
        // The merge face (line YU) names the branch it
        // was opened on — its plan and rulings may not
        // ride a branch switch either.
        self.canonical_merge = None;
    }
}

#[cfg(test)]
mod canonical_pick_session_tests {
    use super::*;

    #[test]
    fn language_rebuild_ends_canonical_pick_sessions() {
        let mut st = IndexState {
            canonical_selected_id: Some("idx-1".to_string()),
            canonical_pick_open: true,
            canonical_pick_selection: vec![
                CanonicalPick { module_id: "m1".to_string(), version_id: None },
                CanonicalPick { module_id: "m2".to_string(), version_id: Some("v1".to_string()) },
            ],
            canonical_index_manage: Some(CanonicalIndexManage {
                index_id: "idx-1".to_string(),
                kind: CanonicalIndexManageKind::Rename,
                name: "草稿名".to_string(),
                folder_id: String::new(),
                note: String::new(),
                delete_ids: Vec::new(),
            }),
            canonical_submission: Some(CanonicalSubmission {
                target: CanonicalSubmissionTarget::Index {
                    index_id: "idx-1".to_string(),
                    commit_id: None,
                },
                title: "索引".to_string(),
                folder_id: String::new(),
                scope: "dept".to_string(),
                publish_strategy: "latest".to_string(),
                intro: "发布说明草稿".to_string(),
                note: String::new(),
                supersedes: String::new(),
                supersedes_options: Vec::new(),
            page_set_language: String::new(),
            page_set_options: Vec::new(),
            }),
            canonical_submission_pick: Some(CanonicalSubmissionPick::default()),
            submission_sources: vec![(None, "已发布版本 · c1".to_string())],
            submission_source_error: "钉板读取失败".to_string(),
            submission_check: "共 1 页".to_string(),
            submission_preview: Some(serde_json::Value::Null),
            ..Default::default()
        };
        st.clear_canonical_pick_session();
        assert!(!st.canonical_pick_open);
        assert!(st.canonical_pick_selection.is_empty());
        // The management dialog's unsaved drafts die with the
        // rebuild like every other piece of interaction state.
        assert!(st.canonical_index_manage.is_none());
        // The submission dialog's unsaved choices die with it
        // too (line XM1): folder, scope and intro are drafts
        // over the old display set, not identity state.
        assert!(st.canonical_submission.is_none());
        assert!(st.canonical_submission_pick.is_none());
        // The publish-source list, its read error, the
        // preflight summary and the preview retire with
        // the dialog they belonged to.
        assert!(st.submission_sources.is_empty());
        assert!(st.submission_source_error.is_empty());
        assert!(st.submission_check.is_empty());
        assert!(st.submission_preview.is_none());
        // Identity state is not interaction state.
        assert_eq!(st.canonical_selected_id.as_deref(), Some("idx-1"));
    }

}

#[cfg(test)]
mod canonical_branch_tests {
    use super::*;

    fn branch_dialog() -> CanonicalBranchCreate {
        CanonicalBranchCreate {
            index_id: "idx-1".to_string(),
            from_branch: "main".to_string(),
            from_commit: None,
            name: "草稿名".to_string(),
            existing: vec!["main".to_string()],
        }
    }

    #[test]
    fn branch_state_defaults_to_main_without_a_dialog() {
        let st = IndexState::default();
        assert_eq!(st.canonical_branch, "main");
        assert!(st.canonical_branch_create.is_none());
        assert!(st.submission_sources.is_empty());
        assert!(st.submission_source_error.is_empty());
        assert!(st.submission_check.is_empty());
    }

    #[test]
    fn entering_a_branch_ends_the_old_branch_sessions() {
        let mut st = IndexState {
            canonical_selected_id: Some("idx-1".to_string()),
            canonical_branch: "main".to_string(),
            page: IndexPage::History,
            history_commit: "c1".to_string(),
            canonical_pick_open: true,
            canonical_branch_create: Some(branch_dialog()),
            canonical_submission: Some(CanonicalSubmission {
                target: CanonicalSubmissionTarget::Index {
                    index_id: "idx-1".to_string(),
                    commit_id: Some("c1".to_string()),
                },
                title: "索引".to_string(),
                folder_id: String::new(),
                scope: "dept".to_string(),
                publish_strategy: "latest".to_string(),
                intro: String::new(),
                note: String::new(),
                supersedes: String::new(),
                supersedes_options: Vec::new(),
                page_set_language: String::new(),
                page_set_options: Vec::new(),
            }),
            submission_sources: vec![(Some("c1".to_string()), "历史版本 · c1".to_string())],
            submission_source_error: "历史读取失败".to_string(),
            submission_check: "共 1 页".to_string(),
            submission_preview: Some(serde_json::Value::Null),
            ..Default::default()
        };
        st.canonical_enter_branch("dev".to_string());
        assert_eq!(st.canonical_branch, "dev");
        // Every face and session the old branch carried
        // falls back / ends; nothing names its rows any more.
        assert!(st.history().is_none());
        assert!(!st.canonical_pick_open);
        assert!(st.canonical_branch_create.is_none());
        // The submission dialog and its source/preflight
        // state named the old branch's commits.
        assert!(st.canonical_submission.is_none());
        assert!(st.submission_sources.is_empty());
        assert!(st.submission_source_error.is_empty());
        assert!(st.submission_check.is_empty());
        assert!(st.submission_preview.is_none());
        // The open index is identity state and stays.
        assert_eq!(st.canonical_selected_id.as_deref(), Some("idx-1"));
    }

    #[test]
    fn language_rebuild_retires_the_branch_dialog() {
        let mut st = IndexState {
            canonical_branch_create: Some(branch_dialog()),
            ..Default::default()
        };
        st.clear_canonical_pick_session();
        // The name draft is an unsaved edit: the rebuild
        // discards it like the other dialogs' drafts.
        assert!(st.canonical_branch_create.is_none());
        // The working branch itself is identity state.
        assert_eq!(st.canonical_branch, "main");
    }
}

/// One entry row's disposition in a switched language
/// view (langswitch line B): how the counterpart
/// resolution (POST /v1/lang-resolve) disposed of the
/// entry. The wall renders the mark beside the row's own
/// chips; the detail payload is never touched.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LangSwitchMark {
    /// Fully switched: the row shows the counterpart's
    /// home version. `backtracked` = at least one page's
    /// counterpart was borrowed from an earlier bound
    /// state along the version history (user ruling
    /// 2026-12-03: 沿版本回溯用旧对偶）.
    Bound { backtracked: bool },
    /// No usable counterpart: the row stays in its own
    /// language in place. `scattered` = counterparts exist
    /// but do not share one home version; `marked` = at
    /// least one page carries an explicit
    /// missing-translation mark (distinct from never
    /// having been bound, PLAN §二.2 甲）.
    Missing { scattered: bool, marked: bool },
    /// Already standing in the target language: the
    /// original row, no chip.
    Kept,
    /// The entry's source version does not stand in the
    /// local library, so the resolve never got to look
    /// for a counterpart: the original row, carrying its
    /// own chip （不在本地库）. Not a missing translation —
    /// the entry never reached the counterpart question —
    /// so the missing-translation treatments (the 缺译
    /// wording, the orange frame) deliberately exclude
    /// it. Split out of `Kept` per the chipdiag report
    /// (2026-12-03, cause 1): the resolve's `unavailable`
    /// outcome used to land in the kept arm, leaving the
    /// row silently unswitched under a fully
    /// switched-looking face.
    Unavailable,
}

impl LangSwitchMark {
}

impl App {
    pub(super) fn ix_nav_body(&mut self, ui: &mut egui::Ui) {
        // 目录 header row, same pattern as the other folder-tree
        // sidebars (user ruling 2026-11-24).
        self.sr_folder_header(ui, "index");
        // Line DF3: the tree's seat on this page belongs
        // to the canonical face — the open canonical
        // index's home folder when one is open (a
        // folder-less index keeps the Some("") 未分类
        // sentinel), else the face's folder seat.
        let mut selected = match self
            .index
            .canonical_selected_id
            .as_ref()
            .and_then(|id| self.index.canonical_index_folders.get(id))
        {
            Some(folder) => Some(folder.clone()),
            None => self.index.canonical_folder.clone(),
        };
        let anchor = self.index.canonical_filter.clone();
        let gestures = self.folder_tree(ui, &mut selected, true, "index", anchor.as_deref());
        // The landing is the shared outlet's now (user ruling
        // 2026-12-05): from any depth — the detail included,
        // and on the resident folder too — a plain click
        // returns to the overview and scrolls to the folder's
        // section; a double-click anchors the filter there
        // （双态口径，用户裁定 2026-12-04). The detail-state
        // no-scroll discipline of 2026-11-26 is superseded.
        self.tree_click_landing(TreeDomain::Index, &gestures, selected);
    }

}
