//! 文件夹域：文件夹树、编辑/拖拽/删除、文件夹同步与分组名查表。

use super::*;


/// Inline folder-tree editing (right-click menu): rename an existing
/// folder, or create one under `parent` (None = root level).
#[derive(Clone)]
pub(super) struct FolderEdit {
    pub(super) target: Option<String>,
    pub(super) parent: Option<String>,
    pub(super) text: String,
    /// Sidebar scope of the surface that opened the editor
    /// (sidebar isolation, user ruling 2026-11-24): a create
    /// lands in that surface's tree and no other.
    pub(super) scope: String,
    /// Landing anchor for a create (user ruling 2026-12-02):
    /// the row the new folder sits directly beneath — the
    /// right-clicked folder for a sibling create, the parent
    /// itself for a child create (core reads anchor == parent
    /// as "first among the children"). The editor row renders
    /// under that same row, so the input position and the
    /// committed landing agree. None = the unanchored entries
    /// (blank area, 目录 header button): the editor sits at
    /// the top and the folder lands at the group's end, as
    /// before.
    pub(super) after: Option<String>,
}


/// The gestures one folder_tree pass reports to its
/// consumer (dual-state tree, user ruling 2026-12-04):
/// the tree itself keeps owning the `selected` write (the
/// click half of every gesture, the long-press drag arm,
/// the collapse retreat), and the consumer reads the
/// gestures to run the two states the selection now
/// carries — a plain click is the default state (locate /
/// landing only, never a display filter), a double-click
/// names the folder the wall's filter state anchors on.
/// The two can arrive on the same frame (a double-click's
/// release is also a click); the consumer gives the
/// double-click precedence.
#[derive(Clone, Default)]
pub(super) struct TreeGestures {
    /// A row was plain-clicked this frame — a folder row,
    /// the 未分类 sentinel, or the 全部 row. The value is
    /// the selection the click produced (None = 全部).
    pub(super) clicked: Option<Option<String>>,
    /// A folder row (or the 未分类 sentinel) was
    /// double-clicked this frame: the filter anchor it
    /// names ("" = the 未分类 sentinel). Double-click no
    /// longer renames anywhere (user ruling 2026-12-04);
    /// renaming lives on the rows' right-click menu alone.
    pub(super) double_clicked: Option<String>,
}

/// The sidebar folder trees whose click landings run
/// through the one outlet below — one variant per tree.
/// The domains' seats (selection / filter anchor / scroll
/// slot / drill stack) stay on their own states; the
/// outlet is the single place that reads a tree gesture
/// into them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeDomain {
    Content,
    Index,
    ShowroomOrg,
    ShowroomLibrary,
    ShowroomInbox,
    Products,
}

impl App {
    /// THE folder-click landing (user ruling 2026-12-05,
    /// superseding the 2026-11-26 discipline — deep pages
    /// not scrolling, the resident folder not reacting —
    /// wholesale): every sidebar folder tree reports its
    /// gestures here, and this one function decides what a
    /// click does, for every domain, from any depth:
    ///
    /// - double-click: the domain's filter state anchors
    ///   on the folder (the dual-state caliber, user ruling
    ///   2026-12-04, carried through unchanged), and the
    ///   view returns to the domain's wall, from any depth.
    /// - plain click: the filter state retires, a one-shot
    ///   scroll intent is registered for the clicked
    ///   folder, and the view returns to the domain's wall,
    ///   from any depth. The intent is registered on the
    ///   click itself, never derived from a selection
    ///   difference — clicking the folder you already sit
    ///   in lands exactly like any other click.
    ///
    /// The scroll slots share one shape across the walls
    /// (Option<Option<String>>: Some(None) = scroll to the
    /// wall's top, Some(Some(id)) = that folder's group,
    /// "" = the folder-less group) and one consumption
    /// idiom (the wall takes the slot at its top; the
    /// target group always builds for real; its header
    /// scrolls to the top). Two domains carry no folder
    /// groups on their walls and so register no intent:
    /// the inbox wall is one flat flow (the landing is the
    /// wall itself), and the library wall's folder-filed
    /// decks live in its 本地演示 source group, so its
    /// intent is a bare flag spent on that group's header.
    ///
    /// `selected` is the selection the tree wrote for the
    /// gesture (its click half, or its drag arm); the
    /// outlet writes it back onto the domain's seat — the
    /// seat is the locate / create landing in both states,
    /// never a display filter.
    pub(super) fn tree_click_landing(
        &mut self,
        domain: TreeDomain,
        gestures: &TreeGestures,
        selected: Option<String>,
    ) {
        let gestured = gestures.clicked.is_some() || gestures.double_clicked.is_some();
        // The one exception to the any-depth landing (user
        // ruling 2026-12-05, kept when the linkage was
        // restored by line WM): while a pick session stands
        // on the index face — the insert picker, a module
        // replacement, a version change — a tree click is
        // inert. Folding the workspace back to the wall
        // mid-session would discard the session's picks,
        // which is exactly what the exception protects.
        // The guard sits at this one outlet so every
        // index-tree caller inherits it; the moment the
        // session ends, the same clicks land as everywhere
        // else.
        //
        // The build-an-index session (line XN-1, ruling
        // 2026-12-07 03:32) widened the exception to the
        // Content tree wholesale. That overshot once the
        // four sessions (build / reselect / insert /
        // replace, user rulings 2026-12-11) came to live ON
        // the #30 wall itself: on the wall the Content
        // landing pops nothing — a plain click clears the
        // anchor and registers the scroll intent the wall
        // spends the same frame, a double-click anchors
        // the filter — and the session's picks are never
        // touched, so the left tree controls the picking
        // wall exactly as it controls the plain wall (user
        // report 2026-12-12: from 重选页面 the tree had
        // gone dead). The exception now covers only the
        // seats where a landing would actually tear the
        // session's context: drilled into #31 (the landing
        // would pop the very frame being drilled in, gap
        // G9 — the change-version session stands there
        // outright), the thumbnail sort face standing in
        // the wall's place (a scroll intent registered
        // there would fire stale on return), and the Index
        // tree while any session stands (its landing folds
        // the open index the session returns to).
        let session_standing = self.build_index.is_some()
            || self.insert_pick.is_some()
            || self.change_version.is_some();
        let sort_face_open = self
            .build_index
            .as_ref()
            .is_some_and(|sess| sess.sort_draft.is_some())
            || self
                .insert_pick
                .as_ref()
                .is_some_and(|sess| sess.sort_draft.is_some());
        if gestured
            && ((domain == TreeDomain::Index
                && (self.index.canonical_pick_open || session_standing))
                || (domain == TreeDomain::Content
                    && session_standing
                    && (self.content.stack.depth() > 1 || sort_face_open)))
        {
            return;
        }
        if let Some(dbl) = &gestures.double_clicked {
            let dbl = dbl.clone();
            match domain {
                TreeDomain::Content => {
                    self.content.folder_anchor = Some(dbl);
                    if self.content.stack.depth() > 1 {
                        self.close_unit_detail();
                    }
                }
                TreeDomain::Index => {
                    // Line DF3: the canonical face's own
                    // filter anchor takes the gesture.
                    self.index.canonical_filter = Some(dbl);
                }
                TreeDomain::ShowroomOrg => {
                    self.showroom.folder_anchor = Some(dbl);
                    self.showroom.stack.pop_to(0);
                }
                TreeDomain::ShowroomLibrary => {
                    self.showroom.library_anchor = Some(dbl);
                    self.showroom.stack.pop_to(0);
                }
                TreeDomain::ShowroomInbox => {
                    self.showroom.inbox_anchor = Some(dbl);
                    self.showroom.stack.pop_to(0);
                }
                TreeDomain::Products => {
                    self.products.folder_filter = Some(dbl);
                    self.products.stack.pop_to(0);
                }
            }
        } else if gestures.clicked.is_some() {
            match domain {
                TreeDomain::Content => {
                    self.content.folder_anchor = None;
                    self.content.scroll_intent = Some(selected.clone());
                    if self.content.stack.depth() > 1 {
                        self.close_unit_detail();
                    }
                }
                TreeDomain::Index => {
                    self.index.canonical_filter = None;
                    self.index.canonical_scroll = Some(selected.clone());
                }
                TreeDomain::ShowroomOrg => {
                    self.showroom.folder_anchor = None;
                    self.showroom.folder_scroll = Some(selected.clone());
                    self.showroom.stack.pop_to(0);
                }
                TreeDomain::ShowroomLibrary => {
                    self.showroom.library_anchor = None;
                    // Land on the 本地演示 group header:
                    // the folder's decks live in that group.
                    self.showroom.library_scroll = true;
                    self.showroom.stack.pop_to(0);
                }
                TreeDomain::ShowroomInbox => {
                    self.showroom.inbox_anchor = None;
                    self.showroom.stack.pop_to(0);
                }
                TreeDomain::Products => {
                    self.products.folder_filter = None;
                    self.products.folder_scroll = Some(selected.clone());
                    self.products.stack.pop_to(0);
                }
            }
        }
        // The index face's return (line WM): its drill is
        // not a stack — the open index IS the depth — so
        // the landing folds it explicitly, with the same
        // write set the bottom bar's back seat spends on
        // the same step (deck_bar/keys.rs): the open field
        // clears, the activation target leaves the
        // workspace, and no half-open history or pins
        // ride into the wall. Without this,
        // a gesture from the detail wrote a scroll intent
        // the detail branch takes and drops, and the user
        // stayed in the detail — the any-depth return this
        // outlet promises was lost on this one face.
        if gestured && domain == TreeDomain::Index && self.index.canonical_selected_id.is_some() {
            self.index.canonical_selected_id = None;
            self.page_ref.target.leave_workspace();
            self.index.canonical_history = None;
            self.index.canonical_pins_open = false;
        }
        match domain {
            TreeDomain::Content => self.content.folder_filter = selected,
            TreeDomain::Index => {
                // Line DF3: the canonical face's seat — the
                // locate / create / import landing — follows
                // the tree outright.
                self.index.canonical_folder = selected;
            }
            TreeDomain::ShowroomOrg => {
                if self.showroom.folder != selected {
                    self.showroom.selected_card = None;
                    self.showroom.multi.clear();
                }
                self.showroom.folder = selected;
            }
            TreeDomain::ShowroomLibrary => self.showroom.library_folder = selected,
            TreeDomain::ShowroomInbox => self.showroom.inbox_folder = selected,
            TreeDomain::Products => self.products.folder_sel = selected,
        }
    }
}


/// A finished folder delete, posted by its worker thread:
/// (generation, folder id, mode, result). See
/// `App::folder_delete_window` for why the delete runs off the
/// UI thread at all.
/// One scope's folder positions as the history records them
/// (line YS), read from the folder list the client already
/// holds — the same rows the sidebar tree renders, in list
/// order.
fn folder_positions_of(
    folders: &[Value],
    scope: &str,
) -> Vec<qimu_core::store::FolderPosition> {
    folders
        .iter()
        .filter(|f| s(f, "scope") == scope)
        .map(|f| qimu_core::store::FolderPosition {
            id: s(f, "id"),
            parent_id: f
                .get("parent_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            sort: f.get("sort").and_then(Value::as_i64).unwrap_or(0),
        })
        .collect()
}

pub(super) type FolderDeleteEvent = (
    u64,
    String,
    String,
    Result<Value, String>,
    // Line YS: the delete's undo pre-image (the core
    // FolderDeleteSnapshot, serialized), captured by the
    // worker through the delete-snapshot route immediately
    // before the delete ran; the completion drain records it
    // into the application history. None when no local
    // library is open (a server-side delete is not this
    // client's history) or the capture failed.
    Option<String>,
);
impl App {
    pub(super) fn group_name(&self, id: &str) -> String {
        self.groups
            .iter()
            .find(|g| g.get("id").and_then(|x| x.as_str()) == Some(id))
            .and_then(|g| g.get("name").and_then(|x| x.as_str()))
            .unwrap_or(id)
            .to_string()
    }

    pub(super) fn folder_name(&self, id: &str) -> String {
        self.folders
            .iter()
            .find(|f| f.get("id").and_then(|x| x.as_str()) == Some(id))
            .map(|f| self.obj_name(f, "name", None))
            .unwrap_or_default()
    }

    /// The subtree id set of `root` within one folder
    /// scope (the root itself included), over the loaded
    /// folder table: the membership the dual-state tree's
    /// filter state shows (user ruling 2026-12-04 — a
    /// double-clicked folder displays its whole subtree).
    /// The "" root is the 未分类 sentinel: its set is
    /// itself alone, because top-level folders carry
    /// parent_id "" too and are NOT its children (the
    /// index set's standing caliber, index_selection_
    /// folder_set, which keeps its own copy beside the
    /// overview partition cache).
    pub(super) fn folder_subtree_set(
        &self,
        scope: &str,
        root: &str,
    ) -> std::collections::HashSet<String> {
        let mut set = std::collections::HashSet::new();
        set.insert(root.to_string());
        if root.is_empty() {
            return set;
        }
        let mut frontier = vec![root.to_string()];
        while let Some(parent) = frontier.pop() {
            for f in self
                .folders
                .iter()
                .filter(|f| s(f, "scope") == scope && s(f, "parent_id") == parent)
            {
                let id = s(f, "id");
                if set.insert(id.clone()) {
                    frontier.push(id);
                }
            }
        }
        set
    }

}

impl App {
    /// Folder tree used by the index page, the content page and the
    /// showroom: the left column holds folders; the right side shows what
    /// lives in the selected folder. `selected` None = 全部. Folder rows
    /// carry a right-click menu （新建子文件夹 / 新建文件夹 / 重命名 / 删除）;
    /// right-clicking the blank area below the tree offers 新建文件夹.
    /// A folder with children also carries a collapse arrow in the
    /// indent band left of its icon (folder collapse, our own
    /// addition — the prototype tree is always fully expanded;
    /// user ruling 2026-12-02): the arrow folds the subtree away
    /// and persists in `folder_collapsed`.
    /// Click states (dual-state tree, user ruling 2026-12-04):
    /// the tree writes the click half of every gesture into
    /// `selected` as it always has, and reports the pass's
    /// gestures (see TreeGestures) for the consumer's two
    /// states — plain click = locate / landing, double-click
    /// = the wall filter's anchor. `anchor` is the consumer's
    /// live filter anchor, painted on its row as an accent
    /// bar at the row's right edge so the filter state is
    /// visible in the tree itself.
    pub(super) fn folder_tree(
        &mut self,
        ui: &mut egui::Ui,
        selected: &mut Option<String>,
        uncat: bool,
        scope: &str,
        anchor: Option<&str>,
    ) -> TreeGestures {
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut gestures = TreeGestures::default();
        // The filter anchor's mark: a short accent bar at
        // the row's right edge (the name end stays free for
        // the origin badge, the indent band for the
        // collapse arrow).
        let paint_anchor = |ui: &egui::Ui, rect: egui::Rect| {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(rect.max.x - 6.0, rect.center().y - 7.0),
                    egui::vec2(3.0, 14.0),
                ),
                2.0,
                palette_color(ACCENT),
            );
        };
        enum Act {
            NewChild(String),
            NewSibling(Option<String>, Option<String>),
            Rename(String, String),
            Delete(String, String),
            Color(String, Option<String>),
            ToggleCollapse(String),
        }
        let mut action: Option<Act> = None;
        // Long-press gate (user ruling 2026-11-24): a folder drag
        // starts only after the pointer has rested on the row for
        // LONG_PRESS_SECS without wandering past
        // FOLDER_PRESS_MOVE_TOLERANCE. Until then the row is a
        // plain click target and the sidebar scrolls exactly as
        // before — the drag state is managed here rather than by
        // egui's drag detection, which arms on the first few
        // points of movement (the old "一点就拖"). While a press
        // is pending we ask for steady repaints so the threshold
        // still fires with the pointer held perfectly still.
        enum PressStep {
            Keep,
            Cancel,
            Arm(String),
        }
        let step = match &mut self.folder_press {
            None => PressStep::Keep,
            Some(press) => match press.gate.update(ui.ctx()) {
                LongPressStep::Keep => PressStep::Keep,
                LongPressStep::Cancel => PressStep::Cancel,
                LongPressStep::Arm => PressStep::Arm(press.id.clone()),
            },
        };
        match step {
            PressStep::Cancel => self.folder_press = None,
            PressStep::Arm(id) => {
                *selected = Some(id.clone());
                egui::DragAndDrop::set_payload(ui.ctx(), FolderDrag(id));
            }
            PressStep::Keep => {}
        }
        if let Some(press) = &self.folder_press {
            if press.gate.armed {
                // Keep the payload warm every frame, the way
                // dnd_drag_source does for its own drags.
                egui::DragAndDrop::set_payload(ui.ctx(), FolderDrag(press.id.clone()));
            }
        }
        let all_icon = ChromeIcon::Settings;
        let width = ui.available_width();
        // The inbox （分享） tree carries no 全部 row of its
        // own (user ruling 2026-11-30): the share sidebar
        // already has a 「全部 · N」 source-filter row above
        // the tree, and the duplicate lower 全部 goes. Every
        // other scope keeps its root row.
        if scope != "inbox" {
            ui.horizontal(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.x = 0.0;
                // The 全部 row spans the full width: the new-folder
                // button moved to the sidebar's 目录 header row (user
                // ruling 2026-11-24).
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(width.max(1.0), 28.0),
                    egui::Sense::click(),
                );
                let selected_all = selected.is_none();
                if selected_all {
                    ui.painter().rect_filled(rect, 6.0, palette_color(SEL_BG));
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 6.0, palette_color(HOVER_BG));
                }
                let icon_rect = egui::Rect::from_min_size(
                    egui::pos2(rect.min.x + 10.0, rect.center().y - 7.5),
                    egui::vec2(15.0, 15.0),
                );
                ChromeIcons.paint(
                    ui,
                    all_icon,
                    icon_rect.center(),
                    15.0,
                    if selected_all {
                        palette_color(ACCENT)
                    } else {
                        palette_color(ICON_TINT)
                    },
                );
                let text_color = if selected_all {
                    palette_color(ACCENT)
                } else {
                    palette_color(TEXT_MAIN)
                };
                ui.painter().text(
                    egui::pos2(rect.min.x + 31.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    tr("全部"),
                    egui::FontId::proportional(12.5),
                    text_color,
                );
                if response.clicked() {
                    *selected = None;
                    gestures.clicked = Some(None);
                }

                // (No add button on this row any more — it lives on
                // the 目录 header row; see the allocation note above.)
            });
        }
        // an inline editor for a NEW root folder sits right under 全部
        // (unanchored creates only: an anchored root create renders
        // under its anchor row in the loop below)
        if matches!(&self.folder_edit, Some(e) if e.target.is_none() && e.parent.is_none() && e.after.is_none()) {
            self.folder_edit_row(ui, 0.0, ChromeIcon::Folder, palette_color(ICON_TINT));
            ui.add_space(2.0);
        }
        // Index page only (uncat): 未分类, the home of every index
        // whose folder_id is NULL — where every new index lands by
        // default. It is a filter sentinel (selected == Some("")),
        // not a folder row: it sits with 全部 above the user's own
        // folders, carries the folder icon like its neighbours, and
        // has no context menu, so it cannot be renamed or deleted.
        if uncat {
            let uncat_sel = selected.as_deref() == Some("");
            let uncat_icon = if uncat_sel {
                ChromeIcon::FolderOpen
            } else {
                ChromeIcon::Folder
            };
            // The product domain's word for the folder-less
            // seat is 未分组 (its wall's lead group has
            // always gone by it); every other tree says
            // 未分类.
            let uncat_label = if scope == "products" {
                tr("未分组")
            } else {
                tr("未分类")
            };
            let uncat_resp = tree_row(ui, uncat_sel, 0.0, Some(uncat_icon), uncat_label, 12.5);
            if anchor == Some("") {
                paint_anchor(ui, uncat_resp.rect);
            }
            if uncat_resp.clicked() {
                *selected = Some(String::new());
                gestures.clicked = Some(Some(String::new()));
            }
            if uncat_resp.double_clicked() {
                // The sentinel double-clicks like a folder:
                // its filter is the folder-less set alone.
                gestures.double_clicked = Some(String::new());
            }
        }
        // Sidebar isolation (user ruling 2026-11-24): the tree
        // lists only its own scope's folders; self.folders keeps
        // the cross-scope union for id-based name lookups.
        let mut folders: Vec<Value> = self
            .folders
            .iter()
            .filter(|f| s(*f, "scope") == scope)
            .cloned()
            .collect();
        folders.sort_by_key(|f| i(f, "sort"));
        // depth-first order by parent chain
        fn depth_of(folders: &[Value], f: &Value) -> usize {
            let mut d = 0;
            let mut cur = s(f, "parent_id");
            while !cur.is_empty() && d < 8 {
                d += 1;
                match folders.iter().find(|x| s(x, "id") == cur) {
                    Some(p) => cur = s(p, "parent_id"),
                    None => break,
                }
            }
            d
        }
        let mut ordered: Vec<Value> = Vec::new();
        fn walk(folders: &[Value], parent: &str, out: &mut Vec<Value>) {
            for f in folders {
                if s(f, "parent_id") == parent {
                    out.push(f.clone());
                    let id = s(f, "id");
                    walk(folders, &id, out);
                }
            }
        }
        walk(&folders, "", &mut ordered);
        for f in &folders {
            if !ordered.iter().any(|x| s(x, "id") == s(f, "id")) {
                ordered.push(f.clone());
            }
        }
        // Drag-and-drop (user ruling 2026-11-24; the prototype tree
        // behaves the same way): drag a folder ONTO another folder
        // to make it that folder's child, or into the SEAM between
        // two rows to insert it at that position among the below
        // row's siblings. Row geometry is collected during the
        // loop and hover/drop is resolved after it, when every row
        // rect is known. The 全部 and 未分类 rows take no part:
        // they are neither drag sources nor drop targets.
        //
        // The payload is managed by hand (set at the long-press
        // gate, read here) instead of via Ui::dnd_drag_source:
        // at the pinned egui rev that helper repaints the dragged
        // body on a Tooltip layer translated by
        // `pointer_pos - response.rect.center()` — it re-anchors
        // the row's CENTRE on the pointer, so the row jumps by up
        // to half its width the moment a drag starts and then
        // drifts freely in both axes (the user's "文件夹偏移出去
        // 很远"). Painting the lifted row ourselves (below) keeps
        // it locked to the sidebar and to vertical motion only.
        let drag_id: Option<String> =
            egui::DragAndDrop::payload::<FolderDrag>(ui.ctx()).map(|p| p.0.clone());
        // Escape aborts a drag at the plugin level (the payload
        // is cleared at pass start): mirror that in the press
        // state so the floating row disappears too.
        if matches!(&self.folder_press, Some(p) if p.gate.armed)
            && drag_id.is_none()
            && ui.input(|i| i.pointer.primary_down())
        {
            self.folder_press = None;
        }
        // True when `start` is `needle` itself or sits inside
        // `needle`'s subtree (walk start's parent chain up).
        let chain_hits = |folders: &[Value], start: &str, needle: &str| -> bool {
            let mut cur = start.to_string();
            for _ in 0..64 {
                if cur == needle {
                    return true;
                }
                match folders.iter().find(|x| s(x, "id") == cur) {
                    Some(f) => {
                        cur = s(f, "parent_id");
                        if cur.is_empty() {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
            false
        };
        // Folder collapse (our own addition — the prototype
        // tree is always fully expanded; user ruling
        // 2026-12-02): a row with a collapsed folder anywhere
        // in its ancestor chain is not rendered at all.
        // Filtering here, before any geometry is collected,
        // removes hidden rows from every hit test at once —
        // the drag resolutions below only ever see row_rects
        // of rows that were actually painted. The collapsed
        // folder's own row stays (it carries the arrow that
        // reopens it); only its descendants go.
        if !self.folder_collapsed.is_empty() {
            ordered.retain(|f| {
                let fid = s(f, "id");
                !self
                    .folder_collapsed
                    .iter()
                    .any(|c| fid != *c && chain_hits(&folders, &fid, c))
            });
        }
        let mut row_rects: Vec<(String, String, egui::Rect)> = Vec::new();
        for f in &ordered {
            let fid = s(f, "id");
            let fname = self.obj_name(f, "name", None);
            let fparent = s(f, "parent_id");
            let d = depth_of(&folders, f);
            let editing_this =
                matches!(&self.folder_edit, Some(e) if e.target.as_deref() == Some(fid.as_str()));
            if editing_this {
                // The editor row carries the same icon and tint
                // the normal row (else branch) paints for this
                // folder: selected = FolderOpen in accent, a
                // custom folder color next, default tint last.
                let esel = selected.as_deref() == Some(fid.as_str());
                let eicon = if esel {
                    ChromeIcon::FolderOpen
                } else {
                    ChromeIcon::Folder
                };
                let etint = if esel {
                    palette_color(ACCENT)
                } else {
                    folder_color_of(f).unwrap_or_else(|| palette_color(ICON_TINT))
                };
                self.folder_edit_row(ui, d as f32 * 15.0, eicon, etint);
            } else {
                let is_sel = selected.as_deref() == Some(fid.as_str());
                let ficon = if is_sel {
                    ChromeIcon::FolderOpen
                } else {
                    ChromeIcon::Folder
                };
                // The row itself is a plain click target (see
                // the long-press gate at the top): it is NOT a
                // dnd_drag_source, so clicks and sidebar scrolling
                // behave exactly like every other tree row.
                let fcolor = folder_color_of(f);
                let resp = tree_row_ex(
                    ui,
                    is_sel,
                    d as f32 * 15.0,
                    Some(ficon),
                    fcolor,
                    &fname,
                    12.5,
                    egui::Sense::click(),
                );
                if anchor == Some(fid.as_str()) {
                    paint_anchor(ui, resp.rect);
                }
                if s(f, "origin") == "server" {
                    // Origin badge (user ruling 2026-11-25): a
                    // small globe right after the name marks a
                    // folder that was synced down from a server.
                    // It is a local copy like any other — the
                    // badge only states where it came from.
                    let label_x = resp.rect.min.x + 10.0 + d as f32 * 15.0 + 15.0 + 6.0;
                    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                    let galley = ui.painter().layout_no_wrap(fname.clone(), font, egui::Color32::WHITE);
                    let badge_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            label_x + galley.size().x + 5.0,
                            resp.rect.center().y - 5.5,
                        ),
                        egui::vec2(11.0, 11.0),
                    );
                    let tint = if is_sel {
                        palette_color(ACCENT)
                    } else {
                        palette_color(ICON_TINT)
                    };
                    ChromeIcon::Globe.image(11.0, tint).paint_at(ui, badge_rect);
                    ui.interact(
                        badge_rect,
                        egui::Id::new(("folder_origin_badge", fid.as_str())),
                        egui::Sense::hover(),
                    )
                    .on_hover_text("来自服务器");
                }
                // Collapse arrow (folder collapse, our own
                // addition; user ruling 2026-12-02): a folder
                // with children carries a small triangle in the
                // indent band just left of its icon — pointing
                // right while collapsed, down while expanded.
                // The ~12px band is the arrow's own hot zone:
                // a click there toggles the subtree and is
                // fenced out of the row's select / rename /
                // drag-press handling below. Leaf rows draw
                // nothing and leave the band empty.
                let has_children =
                    folders.iter().any(|x| s(x, "parent_id") == fid);
                let mut arrow_zone: Option<egui::Rect> = None;
                if has_children {
                    let icon_x = resp.rect.min.x + 10.0 + d as f32 * 15.0;
                    let zone = egui::Rect::from_min_max(
                        egui::pos2(
                            (icon_x - 14.0).max(resp.rect.min.x),
                            resp.rect.min.y,
                        ),
                        egui::pos2(icon_x - 2.0, resp.rect.max.y),
                    );
                    arrow_zone = Some(zone);
                    let collapsed = self.folder_collapsed.contains(&fid);
                    let glyph = if collapsed {
                        ChromeIcon::ChevronRight
                    } else {
                        ChromeIcon::ChevronDown
                    };
                    let tint = if is_sel {
                        palette_color(ACCENT)
                    } else {
                        palette_color(ICON_TINT)
                    };
                    let arrow_resp = ui.interact(
                        zone,
                        egui::Id::new(("folder_collapse_arrow", fid.as_str())),
                        egui::Sense::click(),
                    );
                    if arrow_resp.hovered() {
                        ui.painter()
                            .rect_filled(zone, 4.0, palette_color(HOVER_BG));
                    }
                    let gs = zone.width().min(10.0);
                    glyph.image(gs, tint).paint_at(
                        ui,
                        egui::Rect::from_center_size(
                            zone.center(),
                            egui::vec2(gs, gs),
                        ),
                    );
                    if arrow_resp.clicked() {
                        action = Some(Act::ToggleCollapse(fid.clone()));
                    }
                }
                let is_dragged =
                    matches!(&self.folder_press, Some(p) if p.gate.armed && p.id == fid);
                if is_dragged {
                    // The lifted copy is painted after the loop;
                    // the row's own slot stays behind, dimmed.
                    ui.painter().rect_filled(
                        resp.rect,
                        6.0,
                        palette_color(APP_BG).gamma_multiply(0.55),
                    );
                }
                row_rects.push((fid.clone(), fparent.clone(), resp.rect));
                // A fresh primary press on this row starts the
                // long-press watch.
                if self.folder_press.is_none()
                    && ui.input(|i| {
                        i.pointer.primary_pressed()
                            && i.pointer.interact_pos().is_some_and(|p| {
                                resp.rect.contains(p)
                                    && !arrow_zone.is_some_and(|z| z.contains(p))
                            })
                    })
                {
                    let origin = ui
                        .input(|i| i.pointer.interact_pos())
                        .unwrap_or(resp.rect.center());
                    let now = ui.input(|i| i.time);
                    self.folder_press = Some(FolderPress {
                        id: fid.clone(),
                        name: fname.clone(),
                        depth: d,
                        gate: LongPressGate::start(now, origin),
                    });
                }
                // A click that lands on the collapse arrow is
                // the arrow's alone (folder collapse, user
                // ruling 2026-12-02): it toggles and never
                // selects; a double-click there toggles twice
                // and never renames.
                let ptr_in_arrow = arrow_zone.is_some_and(|z| {
                    ui.input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| z.contains(p))
                });
                if resp.clicked() && !ptr_in_arrow {
                    *selected = Some(fid.clone());
                    gestures.clicked = Some(Some(fid.clone()));
                }
                if resp.double_clicked() && !ptr_in_arrow {
                    // Double-click names the wall filter's
                    // anchor (dual-state tree, user ruling
                    // 2026-12-04) — it no longer renames:
                    // renaming lives on the context menu's
                    // 重命名 alone. Collapse lives on the
                    // arrow's own hot zone, fenced out above,
                    // so nothing is displaced; the click half
                    // still just selects.
                    gestures.double_clicked = Some(fid.clone());
                }
                let (a, b, c, dd) = (
                    fid.clone(),
                    if fparent.is_empty() {
                        None
                    } else {
                        Some(fparent.clone())
                    },
                    fname.clone(),
                    fid.clone(),
                );
                let mut color_pick: Option<Option<String>> = None;
                resp.context_menu(|ui| {
                    if ui.button("新建子文件夹").clicked() {
                        action = Some(Act::NewChild(a.clone()));
                        ui.close();
                    }
                    if ui.button("新建文件夹").clicked() {
                        action = Some(Act::NewSibling(b.clone(), Some(a.clone())));
                        ui.close();
                    }
                    if ui.button("重命名").clicked() {
                        action = Some(Act::Rename(dd.clone(), c.clone()));
                        ui.close();
                    }
                    ui.separator();
                    ui.menu_button("颜色", |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("默认").clicked() {
                                color_pick = Some(None);
                                ui.close();
                            }
                            for (cname, hex) in FOLDER_COLORS {
                                let col = parse_folder_hex(hex)
                                    .unwrap_or_else(|| palette_color(ICON_TINT));
                                let (srect, sresp) = ui.allocate_exact_size(
                                    egui::vec2(20.0, 20.0),
                                    egui::Sense::click(),
                                );
                                ui.painter().rect_filled(srect, 5.0, col);
                                if fcolor == Some(col) {
                                    ui.painter().rect_stroke(
                                        srect,
                                        5.0,
                                        egui::Stroke::new(2.0, palette_color(ACCENT)),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if sresp.on_hover_text(cname).clicked() {
                                    color_pick = Some(Some(hex.to_string()));
                                    ui.close();
                                }
                            }
                        });
                    });
                    if ui.button("删除").clicked() {
                        action = Some(Act::Delete(dd.clone(), c.clone()));
                        ui.close();
                    }
                });
                if let Some(cp) = color_pick {
                    action = Some(Act::Color(dd.clone(), cp));
                }
            }
            // an inline editor for a NEW child of this folder
            // (a child create is the one whose anchor IS the
            // parent; a sibling create shares the same parent
            // value but anchors on a sibling row, and its editor
            // renders under that sibling — see below)
            if matches!(&self.folder_edit, Some(e) if e.target.is_none()
                && e.parent.as_deref() == Some(fid.as_str())
                && e.after == e.parent)
            {
                self.folder_edit_row(
                    ui,
                    (d + 1) as f32 * 15.0,
                    ChromeIcon::Folder,
                    palette_color(ICON_TINT),
                );
                ui.add_space(2.0);
            }
            // an inline editor for a NEW sibling of this folder
            // (anchored create, user ruling 2026-12-02): the
            // input row sits directly under the folder the menu
            // was opened on, at that folder's own depth — which
            // is also where the new folder lands on commit. The
            // child case is excluded by the anchor differing
            // from the parent (there anchor == parent, and the
            // child editor above owns that row).
            if matches!(&self.folder_edit, Some(e) if e.target.is_none()
                && e.after.as_deref() == Some(fid.as_str())
                && e.after != e.parent)
            {
                self.folder_edit_row(
                    ui,
                    d as f32 * 15.0,
                    ChromeIcon::Folder,
                    palette_color(ICON_TINT),
                );
                ui.add_space(2.0);
            }
        }
        // blank area: right-click creates a root folder
        let blank = ui.allocate_response(
            egui::vec2(ui.available_width(), ui.available_height().max(16.0)),
            egui::Sense::click(),
        );
        blank.context_menu(|ui| {
            if ui.button("新建文件夹").clicked() {
                action = Some(Act::NewSibling(None, None));
                ui.close();
            }
        });
        // Resolve the folder drag against the collected geometry.
        // The two targets are mutually exclusive by pointer
        // position: a row's centre band means ONTO (becomes that
        // folder's child), its edge bands mean the seam next to
        // that row (same-level insert in front of the below row,
        // among the below row's siblings). Feedback while
        // hovering: a thin DASHED frame around the ONTO row; a
        // horizontal line in the exact middle of the gap between
        // the two rows for a seam. Drops onto the dragged folder
        // itself or into its own subtree show no feedback and do
        // nothing; dropping in front of itself is a no-op.
        if let (Some(drag), Some(pos)) = (
            &drag_id,
            ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())),
        ) {
            if !row_rects.is_empty() {
                let first = row_rects[0].2;
                let last = row_rects[row_rects.len() - 1].2;
                let in_x = pos.x >= first.left() - 4.0 && pos.x <= first.right() + 4.0;
                let in_y = pos.y >= first.top() - 6.0 && pos.y <= blank.rect.bottom();
                if in_x && in_y {
                    enum Drop {
                        Onto(usize),
                        Seam(usize),
                    }
                    let mut target: Option<Drop> = None;
                    if pos.y < first.top() {
                        target = Some(Drop::Seam(0));
                    } else if pos.y > last.bottom() {
                        target = Some(Drop::Seam(row_rects.len()));
                    } else {
                        for (idx, (_, _, rect)) in row_rects.iter().enumerate() {
                            if pos.y >= rect.top() && pos.y <= rect.bottom() {
                                let rel = (pos.y - rect.top()) / rect.height().max(1.0);
                                target = Some(if rel < 0.25 {
                                    Drop::Seam(idx)
                                } else if rel > 0.75 {
                                    Drop::Seam(idx + 1)
                                } else {
                                    Drop::Onto(idx)
                                });
                                break;
                            }
                            if pos.y > rect.bottom()
                                && idx + 1 < row_rects.len()
                                && pos.y < row_rects[idx + 1].2.top()
                            {
                                target = Some(Drop::Seam(idx + 1));
                                break;
                            }
                        }
                    }
                    let mut go: Option<(Option<String>, Option<String>)> = None;
                    match target {
                        Some(Drop::Onto(idx)) => {
                            let (tid, _, rect) = &row_rects[idx];
                            if !chain_hits(&folders, tid, drag) {
                                let r = rect.shrink(0.5);
                                let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                                let corners = [
                                    r.left_top(),
                                    r.right_top(),
                                    r.right_bottom(),
                                    r.left_bottom(),
                                    r.left_top(),
                                ];
                                for shape in
                                    egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0)
                                {
                                    ui.painter().add(shape);
                                }
                                go = Some((Some(tid.clone()), None));
                            }
                        }
                        Some(Drop::Seam(idx)) => {
                            let (parent, before) = if idx < row_rects.len() {
                                let (bid, bparent, _) = &row_rects[idx];
                                (bparent.clone(), Some(bid.clone()))
                            } else {
                                let (_, lparent, _) = &row_rects[row_rects.len() - 1];
                                (lparent.clone(), None)
                            };
                            let parent_opt = if parent.is_empty() {
                                None
                            } else {
                                Some(parent)
                            };
                            let invalid = parent_opt
                                .as_deref()
                                .map_or(false, |p| chain_hits(&folders, p, drag));
                            let noop = before.as_deref() == Some(drag.as_str());
                            if !invalid && !noop {
                                // The line sits in the exact middle
                                // of the gap between the two rows —
                                // equidistant from the row above and
                                // the row below.
                                let y = if idx == 0 {
                                    first.top() - 1.0
                                } else if idx >= row_rects.len() {
                                    last.bottom() + 1.0
                                } else {
                                    (row_rects[idx - 1].2.bottom() + row_rects[idx].2.top())
                                        / 2.0
                                };
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(first.left() + 4.0, y),
                                        egui::pos2(first.right() - 4.0, y),
                                    ],
                                    egui::Stroke::new(2.0, palette_color(ACCENT)),
                                );
                                go = Some((parent_opt, before));
                            }
                        }
                        None => {}
                    }
                    if let Some((parent, before)) = go {
                        if ui.input(|i| i.pointer.any_released()) {
                            self.folder_drag_move(drag, parent, before);
                        }
                    }
                }
            }
        }
        // Deck drag-and-drop from the showroom walls (user
        // ruling 2026-12-02: move-to-folder is one site-wide
        // gesture): while a deck drag is armed, hovering a
        // folder row of the deck's own tree marks it as the
        // move target (the card drag's dashed onto frame), and
        // releasing there files the dragged decks into that
        // folder through the channel the drag belongs to —
        // plaza items through the plaza assignment (the
        // right-click move menu's backend), local decks
        // through the library assignment map. Each tree takes
        // only its own channel's drags. The sidebar renders
        // before the wall, so consuming the drop here (and
        // retiring the press) keeps the wall's housekeeping
        // from resolving the same release as a cancel. The
        // 全部 row is not in row_rects and is not a drop
        // target; neither are the library tree's fixed view
        // rows above it (they are not folder rows).
        if scope == "showroom" || scope == "library" {
            let want_library = scope == "library";
            let deck_drag: Option<DeckFolderDrag> =
                egui::DragAndDrop::payload::<DeckFolderDrag>(ui.ctx())
                    .filter(|p| p.library == want_library)
                    .map(|p| DeckFolderDrag {
                        ids: p.ids.clone(),
                        library: p.library,
                    });
            let deck_pos = ui
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
            if let (Some(drag), Some(pos)) = (deck_drag, deck_pos) {
                if let Some((tid, _, rect)) =
                    row_rects.iter().find(|(_, _, r)| r.contains(pos))
                {
                    let (tid, rect) = (tid.clone(), *rect);
                    let r = rect.shrink(0.5);
                    let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                        ui.painter().add(shape);
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        self.showroom.deck_press = None;
                        self.deck_folder_drop(want_library, drag.ids, tid);
                    }
                }
            }
        }
        // (The page drag-and-drop onto folder rows that stood
        // here retired with the legacy clipboard domain, phase
        // 6 line R4, ruling D3: its payload had no setter left
        // after the #31 old face retired in line R3, and its
        // landing minted legacy single-page blocks.)

        // Module drag-and-drop from the #30 wall (line WK,
        // restoring the landing the canonical shell swap
        // dropped; user ruling 2026-12-02: move-to-folder is
        // one site-wide gesture): while a module drag is
        // armed, hovering a folder row of the CONTENT tree
        // marks it as the move target (the card drag's dashed
        // onto frame), and releasing there files the dragged
        // modules into that folder through the standing
        // module folder route — the card menu's own backend.
        // The content tree consumes only the ModuleFolderDrag
        // payload, exactly as each other tree consumes only
        // its own channel's drags. The sidebar renders before
        // the wall, so consuming the drop here (and retiring
        // the wall's drag state) keeps the wall's own resolve
        // from resolving the same release as a cancel. The
        // 全部 / 未分类 rows are not in row_rects and are not
        // drop targets.
        if scope == "content" {
            let module_drag: Option<ModuleFolderDrag> =
                egui::DragAndDrop::payload::<ModuleFolderDrag>(ui.ctx())
                    .map(|p| ModuleFolderDrag {
                        ids: p.ids.clone(),
                    });
            let module_pos = ui
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
            if let (Some(drag), Some(pos)) = (module_drag, module_pos) {
                if let Some((tid, _, rect)) =
                    row_rects.iter().find(|(_, _, r)| r.contains(pos))
                {
                    let (tid, rect) = (tid.clone(), *rect);
                    let r = rect.shrink(0.5);
                    let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                        ui.painter().add(shape);
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        self.content.module_card_drag = None;
                        for id in &drag.ids {
                            self.module_move_to_folder(id, &tid);
                        }
                    }
                }
            }
        }

        // Inbox drag-and-drop from the share wall (user ruling
        // 2026-12-02: move-to-folder is one site-wide gesture,
        // and the inbox wall is its last surface): while an
        // inbox drag is armed, hovering a folder row of the
        // INBOX tree marks it as the move target (the card
        // drag's dashed onto frame), and releasing there files
        // the dragged shares into that folder through the
        // client-side inbox assignment map — the wall filters
        // by that map, so the drop is read as well as written.
        // The inbox tree is the third scope tree: this segment
        // reads only the InboxFolderDrag payload and only
        // under the inbox scope, so a share drag can never
        // land in the showroom / library / content trees, nor
        // theirs here. The sidebar renders before the wall, so
        // consuming the drop here (and retiring the press)
        // keeps the wall's housekeeping from resolving the
        // same release as a cancel. The 全部 row is not in
        // row_rects and is not a drop target.
        if scope == "inbox" {
            let inbox_drag: Option<InboxFolderDrag> =
                egui::DragAndDrop::payload::<InboxFolderDrag>(ui.ctx()).map(|p| InboxFolderDrag {
                    ids: p.ids.clone(),
                });
            let inbox_pos =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
            if let (Some(drag), Some(pos)) = (inbox_drag, inbox_pos) {
                if let Some((tid, _, rect)) =
                    row_rects.iter().find(|(_, _, r)| r.contains(pos))
                {
                    let (tid, rect) = (tid.clone(), *rect);
                    let r = rect.shrink(0.5);
                    let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                        ui.painter().add(shape);
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        self.showroom.inbox_press = None;
                        self.inbox_folder_drop(drag.ids, tid);
                    }
                }
            }
        }
        // Index drag-and-drop from the #20 wall (user ruling
        // 2026-12-02: move-to-folder is one site-wide
        // gesture; restored to the canonical wall by line
        // WJ): while an index drag is armed, hovering a
        // folder row of the INDEX tree marks it as the move
        // target (the card drag's dashed onto frame), and
        // releasing there files the dragged indexes into
        // that folder through the canonical update the
        // wall's move dialog applies. The index tree is its
        // own scope: this segment reads only the
        // IndexFolderDrag payload and only under the index
        // scope, so an index drag can never land in the
        // content / showroom / inbox trees, nor theirs here.
        // The sidebar renders before the wall, so consuming
        // the drop here (and retiring the press) keeps the
        // wall's housekeeping from resolving the same
        // release as a cancel. The 全部 / 未分类 rows are
        // not in row_rects and are not drop targets.
        if scope == "index" {
            let index_drag: Option<IndexFolderDrag> =
                egui::DragAndDrop::payload::<IndexFolderDrag>(ui.ctx())
                    .map(|p| IndexFolderDrag { ids: p.ids.clone() });
            let index_pos =
                ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
            if let (Some(drag), Some(pos)) = (index_drag, index_pos) {
                if let Some((tid, _, rect)) = row_rects.iter().find(|(_, _, r)| r.contains(pos)) {
                    let (tid, rect) = (tid.clone(), *rect);
                    let r = rect.shrink(0.5);
                    let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                        ui.painter().add(shape);
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        self.index.canonical_wall_press = None;
                        self.canonical_index_folder_drop(drag.ids, tid);
                    }
                }
            }
        }
        // OS file drag-and-drop (drag-and-drop import, user
        // ruling 2026-12-02): files / folders dragged in from
        // the OS file manager over the INDEX or CONTENT tree —
        // hovering a folder row marks it as the drop's parent
        // (the card drag's dashed onto frame), and releasing
        // there imports under that folder (drop_import.rs).
        // The paths ride egui's raw input (hovered_files /
        // dropped_files, fed by egui-winit from the OS), a
        // channel no in-app drag uses, so this segment can never
        // steal an in-app drop. A drop that lands anywhere else
        // (the wall, the tree's blank area) is NOT claimed here:
        // os_drop_wall_catch files it at the current directory's
        // top level after the workspace draws. The 全部 / 未分类
        // rows are not in row_rects and are not drop targets,
        // exactly as for the in-app drags.
        if scope == "index" || scope == "content" {
            let os_hover = ui.input(|i| !i.raw.hovered_files.is_empty());
            let os_dropped: Vec<std::path::PathBuf> = ui.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .collect()
            });
            if os_hover || !os_dropped.is_empty() {
                let pos = ui
                    .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
                if let Some(pos) = pos {
                    if let Some((tid, _, rect)) =
                        row_rects.iter().find(|(_, _, r)| r.contains(pos))
                    {
                        let (tid, rect) = (tid.clone(), *rect);
                        let r = rect.shrink(0.5);
                        let stroke = egui::Stroke::new(1.0, palette_color(ACCENT));
                        let corners = [
                            r.left_top(),
                            r.right_top(),
                            r.right_bottom(),
                            r.left_bottom(),
                            r.left_top(),
                        ];
                        for shape in egui::Shape::dashed_line(&corners, stroke, 5.0, 4.0) {
                            ui.painter().add(shape);
                        }
                        if os_hover {
                            self.os_drop_hint = Some(format!(
                                "松手导入到「{}」",
                                self.folder_name(&tid)
                            ));
                        }
                        if !os_dropped.is_empty() {
                            self.os_drop_claimed = true;
                            self.handle_os_drop(os_dropped, scope, Some(tid));
                        }
                    }
                }
            }
        }
        // The lifted row: painted after the drop resolution so
        // it floats above the tree. Its x and width are locked to
        // the row's own slot; its y is the slot's y plus the
        // pointer's vertical travel, clamped to the tree's
        // extent — it moves only up and down, inside the sidebar.
        // The lift is drawn transparent — accent outline, icon and
        // name only — so the drop seam and the rows underneath
        // stay visible through it (user report 2026-11-25).
        if let Some(press) = &self.folder_press {
            if press.gate.armed {
                let slot = row_rects
                    .iter()
                    .find(|(id, _, _)| *id == press.id)
                    .map(|(_, _, r)| *r);
                let pos = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                });
                if let (Some(slot), Some(pos)) = (slot, pos) {
                    let top_limit = row_rects
                        .first()
                        .map_or(slot.top(), |(_, _, r)| r.top());
                    let bottom_limit = blank.rect.bottom();
                    let y = (slot.top() + (pos.y - press.gate.origin.y))
                        .clamp(top_limit, (bottom_limit - slot.height()).max(top_limit));
                    let ghost = egui::Rect::from_min_size(
                        egui::pos2(slot.left(), y),
                        slot.size(),
                    );
                    let painter = ui.painter();
                    // No plate under the ghost (user report
                    // 2026-11-25): this used to stack a drop
                    // shadow and an opaque APP_BG fill (SEL_BG
                    // tint on top), which hid the insertion seam
                    // and the rows below while dragging. Only the
                    // outline, icon and name are painted now, all
                    // in accent, exactly as before.
                    painter.rect_stroke(
                        ghost,
                        6.0,
                        egui::Stroke::new(1.0, palette_color(ACCENT)),
                        egui::StrokeKind::Inside,
                    );
                    let indent = press.depth as f32 * 15.0;
                    let ir = egui::Rect::from_min_size(
                        egui::pos2(ghost.min.x + 10.0 + indent, ghost.center().y - 7.5),
                        egui::vec2(15.0, 15.0),
                    );
                    ChromeIcon::FolderOpen
                        .image(15.0, palette_color(ACCENT))
                        .paint_at(ui, ir);
                    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                    let galley = painter.layout_no_wrap(
                        press.name.clone(),
                        font,
                        palette_color(ACCENT),
                    );
                    let ty = ghost.center().y - galley.size().y / 2.0;
                    painter.galley(
                        egui::pos2(ghost.min.x + 31.0 + indent, ty),
                        galley,
                        palette_color(ACCENT),
                    );
                }
            }
        }
        // The press watch ends with the gesture (the drop above
        // has already read the payload for this release frame).
        if !ui.input(|i| i.pointer.primary_down()) {
            self.folder_press = None;
        }
        match action {
            Some(Act::ToggleCollapse(id)) => {
                if self.folder_collapsed.remove(&id) {
                    save_folder_collapsed(&self.folder_collapsed);
                } else {
                    self.folder_collapsed.insert(id.clone());
                    save_folder_collapsed(&self.folder_collapsed);
                    // Selection retreat (folder collapse, user
                    // ruling 2026-12-02): when the selection
                    // sits inside the subtree being folded away,
                    // it steps out to the folder being collapsed
                    // itself — the tree never shows a selection
                    // it has folded away.
                    if let Some(sel) = selected.as_deref() {
                        if sel != id && chain_hits(&folders, sel, &id) {
                            *selected = Some(id.clone());
                        }
                    }
                }
            }
            Some(Act::NewChild(parent)) => {
                // A collapsed parent opens for its new child
                // (folder collapse, user ruling 2026-12-02):
                // the editor row renders directly under the
                // parent, and a folded subtree would leave it
                // hanging under a closed row with the child's
                // siblings invisible.
                if self.folder_collapsed.remove(&parent) {
                    save_folder_collapsed(&self.folder_collapsed);
                }
                self.folder_edit = Some(FolderEdit {
                    target: None,
                    parent: Some(parent.clone()),
                    text: "新文件夹".into(),
                    scope: scope.into(),
                    // Anchor == parent: the new folder lands
                    // first among the children, directly under
                    // the parent row (user ruling 2026-12-02).
                    after: Some(parent),
                });
                self.folder_edit_focus = true;
            }
            Some(Act::NewSibling(parent, anchor)) => {
                self.folder_edit = Some(FolderEdit {
                    target: None,
                    parent,
                    text: "新文件夹".into(),
                    scope: scope.into(),
                    after: anchor,
                });
                self.folder_edit_focus = true;
            }
            Some(Act::Rename(id, name)) => {
                self.folder_edit = Some(FolderEdit {
                    target: Some(id),
                    parent: None,
                    text: name,
                    scope: scope.into(),
                    after: None,
                });
                self.folder_edit_focus = true;
            }
            Some(Act::Color(id, color)) => self.folder_set_color(&id, color),
            Some(Act::Delete(id, name)) => self.folder_try_delete(&id, &name),
            None => {}
        }
        self.folder_delete_window(ui);
        gestures
    }

    /// One inline folder-name editor row (rename or new folder).
    /// Built exactly like a normal tree row (`tree_row_ex`): the
    /// folder icon leads at the same offset under the same tint
    /// rules and the text field starts where the label would, so
    /// entering edit mode never makes the icon vanish (user
    /// report 2026-11-25).
    pub(super) fn folder_edit_row(
        &mut self,
        ui: &mut egui::Ui,
        indent: f32,
        icon: ChromeIcon,
        icon_tint: egui::Color32,
    ) {
        let mut commit = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(10.0 + indent);
            let (irect, _) =
                ui.allocate_exact_size(egui::vec2(15.0, 15.0), egui::Sense::empty());
            icon.image(15.0, icon_tint).paint_at(ui, irect);
            ui.add_space(6.0);
            if let Some(edit) = &mut self.folder_edit {
                let w = ui.available_width().min(190.0).max(60.0);
                // Vertical centering (user report 2026-11-25):
                // this fork's TextEdit places its galley by its
                // `align`, whose default resolves to LEFT_TOP,
                // so in a box taller than one line the glyphs
                // hug the top and read as shifted up. Pin the
                // align to LEFT_CENTER and give the box the
                // tree row's exact 28px height, so the editor
                // row is indistinguishable in height from the
                // rows around it and the text sits centered.
                let resp = ui.add_sized(
                    [w, 28.0],
                    egui::TextEdit::singleline(&mut edit.text).align(egui::Align2::LEFT_CENTER),
                );
                if self.folder_edit_focus {
                    resp.request_focus();
                    self.folder_edit_focus = false;
                }
                // Ending the edit (user report 2026-11-25): Enter
                // commits, clicking anywhere else commits too, Esc
                // cancels — every path clears `folder_edit` so the
                // row snaps back to its normal rendering. The old
                // code committed ONLY on lost_focus+Enter, so a
                // plain click-away left the editor open forever:
                // the row stayed in editor form (no icon, no
                // normal styling) until some later Enter happened
                // by. Esc is checked first because egui also
                // surrenders the TextEdit's focus on Escape, and
                // that blur must not be misread as a commit.
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                } else if resp.lost_focus() {
                    commit = true;
                }
            }
        });
        if commit {
            self.folder_edit_commit();
        }
        if cancel {
            self.folder_edit = None;
        }
    }

    pub(super) fn folder_edit_commit(&mut self) {
        if !self.need_identity_local("编辑文件夹") {
            return;
        }
        // Validate BEFORE taking the edit state (audit L6): an
        // empty-name commit used to consume the editor row along
        // with the error, so the user lost the name they were
        // typing along with the message. The row now survives a
        // rejected commit.
        let name = match self.folder_edit.as_ref() {
            Some(edit) => edit.text.trim().to_string(),
            None => return,
        };
        if name.is_empty() {
            self.say("文件夹名不能为空");
            return;
        }
        let Some(edit) = self.folder_edit.take() else {
            return;
        };
        match &edit.target {
            Some(id) => {
                // Line YS: the rename's history record needs
                // the pre-image name and the exact language
                // slot the rename writes, captured before the
                // call.
                let old_name = self
                    .folders
                    .iter()
                    .find(|f| s(f, "id") == id.as_str())
                    .map(|f| s(f, "name"))
                    .unwrap_or_default();
                let lang = self.lang_priority_codes().first().cloned();
                match self.call_work(
                    "POST",
                    &format!("/v1/folders/{id}/rename"),
                    Some(json!({ "name": name, "lang": lang })),
                ) {
                    Ok(_) => {
                        self.msg = "已重命名".into();
                        if old_name != name {
                            self.hist_record_local(
                                crate::page_history::RefOpRecord::FolderRenamed {
                                    id: id.clone(),
                                    old_name,
                                    new_name: name.clone(),
                                    lang,
                                },
                            );
                        }
                        self.reload_folders();
                    }
                    Err(e) => self.msg = format!("重命名失败：{e}"),
                }
            }
            None => {
                match self.call_work(
                    "POST",
                    "/v1/folders",
                    Some(json!({
                        "name": name,
                        "parent_id": edit.parent,
                        "scope": edit.scope,
                        "after_id": edit.after
                    })),
                ) {
                    Ok(resp) => {
                        self.msg = "已新建文件夹".into();
                        // Line YS: record the creation with
                        // the row the create returned, so the
                        // undo can delete it and the redo can
                        // re-insert it verbatim.
                        if let Ok(folder) =
                            serde_json::from_value::<qimu_core::store::FolderRec>(resp)
                        {
                            self.hist_record_local(
                                crate::page_history::RefOpRecord::FolderCreated { folder },
                            );
                        }
                        self.reload_folders();
                    }
                    Err(e) => self.msg = format!("新建失败：{e}"),
                }
            }
        }
    }

    /// Drag-and-drop move from the sidebar folder tree: reparent
    /// and/or reorder through the store's move endpoint (shared by
    /// the local dispatch and the server REST route), then reload
    /// the folder list so the tree shows the persisted order.
    pub(super) fn folder_drag_move(&mut self, id: &str, parent: Option<String>, before: Option<String>) {
        if !self.need_identity_local("移动文件夹") {
            return;
        }
        // Line YS: a folder move renumbers its whole scope, so
        // the record is the scope's position image on both
        // sides of the call, read from the folder list this
        // face already holds (the same list the tree renders).
        let scope = self
            .folders
            .iter()
            .find(|f| s(f, "id") == id)
            .map(|f| s(f, "scope"))
            .unwrap_or_default();
        let positions_before = folder_positions_of(&self.folders, &scope);
        match self.call_work(
            "POST",
            &format!("/v1/folders/{id}/move"),
            Some(json!({ "parent_id": parent, "before_id": before })),
        ) {
            Ok(_) => {
                self.msg = "已移动文件夹".into();
                self.reload_folders();
                let positions_after = folder_positions_of(&self.folders, &scope);
                if positions_before != positions_after {
                    self.hist_record_local(
                        crate::page_history::RefOpRecord::FolderMoved {
                            positions: positions_before,
                            post: positions_after,
                        },
                    );
                }
            }
            Err(e) => self.msg = format!("移动失败：{e}"),
        }
    }

    /// Set or clear a folder's sidebar color (the context menu's
    /// 颜色 submenu; None restores the default icon tint).
    pub(super) fn folder_set_color(&mut self, id: &str, color: Option<String>) {
        if !self.need_identity_local("设置文件夹颜色") {
            return;
        }
        match self.call_work(
            "POST",
            &format!("/v1/folders/{id}/color"),
            Some(json!({ "color": color })),
        ) {
            Ok(_) => {
                self.msg = "已设置文件夹颜色".into();
                self.reload_folders();
            }
            Err(e) => self.msg = format!("设置颜色失败：{e}"),
        }
    }

    pub(super) fn reload_folders(&mut self) {
        if let Ok(v) = self.call_work("GET", "/v1/folders", None) {
            self.folders = v
                .get("folders")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
            self.folders_gen += 1;
        }
    }

    /// Deleting a folder always opens the two-choice dialog
    /// (user ruling 2026-11-24): 只删除文件夹 (contents lift to
    /// the parent) or 连同内容移到回收站. There is deliberately
    /// no non-empty pre-check any more — both shapes are valid
    /// for empty and non-empty folders alike, and the store
    /// performs the chosen one atomically.
    pub(super) fn folder_try_delete(&mut self, id: &str, name: &str) {
        // A deleted folder leaves the collapse set (folder
        // collapse, user ruling 2026-12-02): its id would
        // otherwise linger as a stale entry — harmless to the
        // filter, but the set stays honest this way.
        if self.folder_collapsed.remove(id) {
            save_folder_collapsed(&self.folder_collapsed);
        }
        self.folder_delete_confirm = Some((id.to_string(), name.to_string()));
    }

    /// Open the folder sync dialog (user ruling 2026-11-25):
    /// fetch the ACTIVE server's folder list and let the user
    /// pick which folders to pull into the local library. This
    /// is the only way server folders arrive — connecting or
    /// refreshing never pulls any on its own. In REST-fallback
    /// mode the working folders already ARE the server's, so
    /// there is nothing to sync; with no reachable server (or a
    /// guest session, which the server's folder list refuses)
    /// the fetch error is surfaced and no dialog opens.
    ///
    /// The dialog also carries a deck section (user ruling
    /// 2026-12-02): the server decks this machine cannot
    /// currently see — above all the ones the user deleted
    /// locally (org_shadowed) — fetched alongside the folders
    /// by `fetch_folder_sync_decks`. A failed deck fetch does
    /// not block the dialog; the section reports it honestly.
    pub(super) fn open_folder_sync(&mut self) {
        if self.local.is_none() {
            self.msg = "当前直接使用服务器目录，无需同步".into();
            return;
        }
        if self.conns.is_empty() {
            // The sync button rides the local folder-tree
            // headers; with no server configured the honest
            // answer is one plain sentence, not a raw transport
            // error from probing the seed address (local-first
            // presentation, 2026-11-30).
            self.msg = "尚未添加服务器，无法同步服务器目录".into();
            return;
        }
        // P4 sync-registered: the sync dialog reads its list
        // inline before opening (a failed read must not open
        // an empty dialog); the GET rides the backoff gate.
        match self.call("GET", "/v1/folders", None) {
            Ok(v) => {
                self.folder_sync_list = v
                    .get("folders")
                    .and_then(|f| f.as_array())
                    .cloned()
                    .unwrap_or_default();
                self.folder_sync_checked.clear();
                self.fetch_folder_sync_decks();
                self.folder_sync_open = true;
            }
            Err(e) => {
                self.msg = format!("读取服务器目录失败：{e}");
            }
        }
    }

    /// Fetch the sync dialog's deck candidates: the server's
    /// showroom decks (live and pending, the same list calls
    /// the wall's refresh slices make) minus the ones this
    /// machine currently shows. A locally deleted deck is
    /// shadowed out of the live list, so it qualifies through
    /// the shadow set even if a stale face still carries it;
    /// a deck the wall has not picked up yet qualifies by its
    /// absence from both faces. The full item payloads are
    /// kept — the pull-down path (`cache_showroom_deck`)
    /// consumes the same item shape the wall hands it. Any
    /// fetch failure empties the list and records the error
    /// for the section to surface; nothing is listed on a
    /// partial read.
    fn fetch_folder_sync_decks(&mut self) {
        self.folder_sync_decks.clear();
        self.folder_sync_decks_checked.clear();
        self.folder_sync_decks_err = None;
        let mut server: Vec<Value> = Vec::new();
        // P4 sync-registered: the same dialog chain as
        // open_folder_sync above (partial reads list nothing).
        for state in ["live", "pending"] {
            match self.call("GET", &format!("/v1/showroom?state={state}"), None) {
                Ok(v) => {
                    if let Some(items) = v.get("items").and_then(|f| f.as_array()) {
                        for it in items {
                            if !server.iter().any(|x| s(x, "id") == s(it, "id")) {
                                server.push(it.clone());
                            }
                        }
                    }
                }
                Err(e) => {
                    self.folder_sync_decks.clear();
                    self.folder_sync_decks_err = Some(e);
                    return;
                }
            }
        }
        let visible: std::collections::HashSet<String> = self
            .showroom_live
            .iter()
            .chain(self.showroom_pending.iter())
            .map(|it| s(it, "id"))
            .collect();
        self.folder_sync_decks = server
            .into_iter()
            .filter(|it| {
                let id = s(it, "id");
                !id.is_empty()
                    && (self.org_shadowed.contains(&id) || !visible.contains(&id))
            })
            .collect();
    }

    /// Carry out a sync pick from the dialog: `all` pulls every
    /// server folder not yet local, otherwise only the ticked
    /// ones. Reconciliation by id lives in the core store —
    /// folders already local are skipped and keep their local
    /// names. Afterwards the working folder list is re-read from
    /// the local library, like every other local mutation.
    /// Returns how many folders landed and the result sentence;
    /// the dialog window owns closing and the final message, so
    /// a combined folder + deck run reports as one summary.
    /// None when there is no local library to pull into (the
    /// dialog never opens in that mode; the window just closes).
    pub(super) fn run_folder_sync(&mut self, all: bool) -> Option<(usize, String)> {
        let local = self.local.clone()?;
        let local_ids: std::collections::HashSet<String> =
            self.folders.iter().map(|f| s(f, "id")).collect();
        let mut recs: Vec<qimu_core::store::FolderRec> = Vec::new();
        for v in &self.folder_sync_list {
            let id = s(v, "id");
            if id.is_empty() || local_ids.contains(&id) {
                continue;
            }
            if !all && !self.folder_sync_checked.contains(&id) {
                continue;
            }
            if let Ok(rec) = serde_json::from_value::<qimu_core::store::FolderRec>(v.clone()) {
                recs.push(rec);
            }
        }
        let n = local.sync_server_folders(&recs);
        self.folders = local.list_folders();
        self.folders_gen += 1;
        let msg = if n > 0 {
            format!("已同步 {n} 个服务器目录到本地")
        } else {
            "所选目录已全部在本地".into()
        };
        Some((n, msg))
    }

    /// Pull down the sync dialog's ticked decks (user ruling
    /// 2026-12-02: the bring-back path for locally deleted
    /// server decks). Each ticked deck goes through the one
    /// existing cache channel — `cache_showroom_deck`, the
    /// wall's own 缓存到本地 path: the item's pinned export
    /// plus its index-and-blocks bundle. A shadowed deck's
    /// shadow is lifted only once its bundle is really on
    /// this machine again; a deck that fails keeps its shadow
    /// (it stays deleted locally) and is reported with the
    /// cache path's own failure wording. Successes are never
    /// rolled back for a sibling's failure. Afterwards the
    /// showroom wall re-reads through the standing refresh
    /// slice, so restored decks rejoin it at once. Returns
    /// the summary sentence for the dialog's result message.
    pub(super) fn run_deck_sync(&mut self) -> String {
        let picks: Vec<Value> = self
            .folder_sync_decks
            .iter()
            .filter(|it| self.folder_sync_decks_checked.contains(&s(it, "id")))
            .cloned()
            .collect();
        let mut synced = 0usize;
        let mut failed: Vec<String> = Vec::new();
        for item in &picks {
            let id = s(item, "id");
            let title = {
                let t = s(item, "title");
                if t.is_empty() {
                    tr("演示稿").to_string()
                } else {
                    t
                }
            };
            let key = format!("sr_{id}");
            let had = self.cache_entries.iter().any(|e| s(e, "key") == key);
            self.cache_showroom_deck(item);
            let has = self.cache_entries.iter().any(|e| s(e, "key") == key);
            // The cache path reports through `msg`: success is
            // the bundle's own 已缓存到本地 sentence (an entry
            // that merely survived a failed re-cache — the
            // two-phase publish keeps the old bundle — does not
            // count as this sync landing).
            let ok = has && (!had || self.msg.starts_with("已缓存到本地"));
            if ok {
                if self.org_shadowed.contains(&id) {
                    self.org_shadow_remove(&id);
                }
                synced += 1;
            } else {
                failed.push(format!("《{title}》（{}）", self.msg.clone()));
            }
        }
        if synced > 0 {
            self.refresh_showroom_live();
        }
        let mut parts: Vec<String> = Vec::new();
        if synced > 0 {
            parts.push(craft_i18n::fmt(
                tr("已同步 {n} 份演示稿到本地"),
                &[("n", &synced.to_string())],
            ));
        }
        if !failed.is_empty() {
            parts.push(craft_i18n::fmt(
                tr("{m} 份演示稿未能同步：{list}"),
                &[
                    ("m", &failed.len().to_string()),
                    ("list", &failed.join("、")),
                ],
            ));
        }
        parts.join("；")
    }

    /// The sync dialog: the server's folders as per-scope trees
    /// with checkboxes; folders already in the local library are
    /// shown ticked and marked 已同步 (unticking is not a delete
    /// — removing a local copy is the tree's own delete, and it
    /// can be re-ticked here afterwards). 「全量同步」 pulls
    /// everything not yet local in one click. Below the folders,
    /// the deck section lists the server decks this machine
    /// cannot currently see (locally deleted ones are marked
    /// as such); decks pull down only when ticked, via
    /// 「同步所选」 — 「全量同步」 stays folders-only, so no
    /// deck ever arrives unpicked.
    pub(super) fn folder_sync_window(&mut self, ui: &mut egui::Ui) {
        if !self.folder_sync_open {
            return;
        }
        let mut open = true;
        let mut act: Option<bool> = None;
        let mut cancel = false;
        let mut toggles: Vec<(String, bool)> = Vec::new();
        let mut deck_toggles: Vec<(String, bool)> = Vec::new();
        let local_ids: std::collections::HashSet<String> =
            self.folders.iter().map(|f| s(f, "id")).collect();
        // Names-by-language for the tree rows below,
        // cloned out with the rest (the window's closures
        // mutate self fields, so the resolution rides the
        // free helper on this list, not an App call).
        let name_priority = self.lang_priority_codes();
        let list = self.folder_sync_list.clone();
        let checked = self.folder_sync_checked.clone();
        let decks = self.folder_sync_decks.clone();
        let decks_checked = self.folder_sync_decks_checked.clone();
        let decks_err = self.folder_sync_decks_err.clone();
        let shadowed = self.org_shadowed.clone();
        egui::Window::new("同步服务器目录")
            .open(&mut open)
            .title_bar(false)
            .frame(dlg_frame())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.set_width(520.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.label(dialog_title_text("同步服务器目录"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if dlg_close_x(ui) {
                            cancel = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("勾选要同步到本地的服务器目录。同步后它们会一直保存在本机：可以改名，断开服务器也能用；删除本地副本不影响服务器，需要时可在这里重新勾选同步。")
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if list.is_empty() {
                            ui.label(
                                egui::RichText::new("服务器上暂无目录。")
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                        for (scope, caption) in [
                            ("showroom", "演示"),
                            ("content", "模块"),
                            ("index", "索引"),
                            ("library", "我的"),
                            ("inbox", "分享"),
                        ] {
                            let mut rows: Vec<Value> = list
                                .iter()
                                .filter(|f| s(*f, "scope") == scope)
                                .cloned()
                                .collect();
                            if rows.is_empty() {
                                continue;
                            }
                            rows.sort_by_key(|f| i(f, "sort"));
                            let mut ordered: Vec<Value> = Vec::new();
                            fn walk(rows: &[Value], parent: &str, out: &mut Vec<Value>) {
                                for f in rows {
                                    if s(f, "parent_id") == parent {
                                        out.push(f.clone());
                                        let id = s(f, "id");
                                        walk(rows, &id, out);
                                    }
                                }
                            }
                            walk(&rows, "", &mut ordered);
                            for f in &rows {
                                if !ordered.iter().any(|x| s(x, "id") == s(f, "id")) {
                                    ordered.push(f.clone());
                                }
                            }
                            ui.label(
                                egui::RichText::new(caption)
                                    .size(12.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                            ui.add_space(2.0);
                            for f in &ordered {
                                let fid = s(f, "id");
                                let fname = crate::content_light::obj_name_resolved(
                                    f,
                                    "name",
                                    None,
                                    &name_priority,
                                );
                                let mut depth = 0usize;
                                let mut cur = s(f, "parent_id");
                                while !cur.is_empty() && depth < 8 {
                                    match rows.iter().find(|x| s(x, "id") == cur) {
                                        Some(p) => {
                                            depth += 1;
                                            cur = s(p, "parent_id");
                                        }
                                        None => break,
                                    }
                                }
                                let is_local = local_ids.contains(&fid);
                                ui.horizontal(|ui| {
                                    ui.add_space(depth as f32 * 15.0);
                                    if is_local {
                                        let mut dummy = true;
                                        ui.add_enabled(
                                            false,
                                            egui::Checkbox::new(&mut dummy, ""),
                                        );
                                    } else {
                                        let mut on = checked.contains(&fid);
                                        if ui.checkbox(&mut on, "").changed() {
                                            toggles.push((fid.clone(), on));
                                        }
                                    }
                                    ui.add(ChromeIcon::Folder.image(
                                        15.0,
                                        palette_color(ICON_TINT),
                                    ));
                                    ui.label(
                                        egui::RichText::new(&fname)
                                            .size(12.5)
                                            .color(palette_color(TEXT_MAIN)),
                                    );
                                    if is_local {
                                        ui.label(
                                            egui::RichText::new("已同步")
                                                .size(11.0)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                });
                                ui.add_space(2.0);
                            }
                            ui.add_space(8.0);
                        }
                        // The deck section (user ruling
                        // 2026-12-02): server decks this
                        // machine cannot currently see. A fetch
                        // failure is stated, never papered over
                        // with an empty list.
                        ui.label(
                            egui::RichText::new(tr("演示稿"))
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                        ui.add_space(2.0);
                        if let Some(err) = &decks_err {
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("读取服务器演示稿失败：{e}"),
                                    &[("e", err.as_str())],
                                ))
                                .size(12.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                        } else if decks.is_empty() {
                            ui.label(
                                egui::RichText::new(tr("服务器上的演示稿都已在本机显示。"))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        } else {
                            for item in &decks {
                                let did = s(item, "id");
                                let dtitle = {
                                    let t = s(item, "title");
                                    if t.is_empty() {
                                        tr("演示稿").to_string()
                                    } else {
                                        t
                                    }
                                };
                                ui.horizontal(|ui| {
                                    let mut on = decks_checked.contains(&did);
                                    if ui.checkbox(&mut on, "").changed() {
                                        deck_toggles.push((did.clone(), on));
                                    }
                                    ui.add(ChromeIcon::Showroom.image(
                                        15.0,
                                        palette_color(ICON_TINT),
                                    ));
                                    ui.label(
                                        egui::RichText::new(&dtitle)
                                            .size(12.5)
                                            .color(palette_color(TEXT_MAIN)),
                                    );
                                    if shadowed.contains(&did) {
                                        ui.label(
                                            egui::RichText::new(tr("本机已删除"))
                                                .size(11.0)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                });
                                ui.add_space(2.0);
                            }
                            ui.label(
                                egui::RichText::new(tr("演示稿仅同步勾选的，「全量同步」只作用于目录。"))
                                    .size(11.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if btn_default(ui, "同步所选").clicked() {
                            act = Some(false);
                        }
                        if btn_weak(ui, "全量同步").clicked() {
                            act = Some(true);
                        }
                        if btn_weak(ui, "取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            });
        for (id, on) in toggles {
            if on {
                self.folder_sync_checked.insert(id);
            } else {
                self.folder_sync_checked.remove(&id);
            }
        }
        for (id, on) in deck_toggles {
            if on {
                self.folder_sync_decks_checked.insert(id);
            } else {
                self.folder_sync_decks_checked.remove(&id);
            }
        }
        if let Some(all) = act {
            self.folder_sync_open = false;
            let folder_part = self.run_folder_sync(all);
            if !all && !self.folder_sync_decks_checked.is_empty() {
                // A combined run reports as one summary; the
                // folder sentence only leads when folders
                // actually landed (its nothing-pulled sentence
                // would just be noise next to the deck result).
                let deck_msg = self.run_deck_sync();
                self.msg = match folder_part {
                    Some((n, m)) if n > 0 => format!("{m}；{deck_msg}"),
                    _ => deck_msg,
                };
            } else if let Some((_, m)) = folder_part {
                self.msg = m;
            }
        }
        if cancel || !open {
            self.folder_sync_open = false;
        }
    }

    pub(super) fn folder_delete_window(&mut self, ui: &mut egui::Ui) {
        let Some((id, name)) = self.folder_delete_confirm.clone() else {
            return;
        };
        let mut mode: Option<&'static str> = None;
        let mut cancel = false;
        // The standard modal component (line WR): frame,
        // header and the close × are modal_kit's; the body
        // keeps this face's copy and its three-way choice —
        // 连同内容移到回收站 (danger) / 只删除文件夹
        // (default) / 取消 (weak) — in the same
        // right-aligned row. The folder name rides the
        // title as a plain string, the standard component's
        // form (the index delete's idiom); the hand-drawn
        // Window with its in-body accent title is retired.
        let title = format!("删除文件夹「{}」？", name);
        let is_server_copy = self
            .folders
            .iter()
            .find(|f| s(f, "id") == id)
            .map_or(false, |f| s(f, "origin") == "server");
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("folder-delete"),
                &title,
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(640.0),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    egui::RichText::new("只删除文件夹：里面的子文件夹、模块和索引提升到上一级；顶层文件夹的内容回到根目录（索引回到「未分类」）。")
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("连同内容删除：文件夹、子文件夹和里面的全部内容一起移到回收站。")
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                if is_server_copy {
                    // A synced folder deleted here loses only
                    // its local copy (user ruling 2026-11-25):
                    // anyone may delete their own copy, the
                    // server's original stays, and the folder
                    // can be pulled down again from the sync
                    // dialog.
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("这是从服务器同步到本地的副本：删除只影响你这台电脑，服务器上仍在，需要时可在「同步服务器目录」里重新勾选同步。")
                            .size(13.5)
                            .color(palette_color(TEXT_MAIN)),
                    );
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if btn_danger(ui, "连同内容移到回收站").clicked() {
                            mode = Some("trash");
                        }
                        if btn_default(ui, "只删除文件夹").clicked() {
                            mode = Some("lift");
                        }
                        if btn_weak(ui, "取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            },
        );
        if dialog.should_close() {
            cancel = true;
        }
        if let Some(mode) = mode {
            // Picking a mode closes the dialog IMMEDIATELY and the
            // delete runs on a worker thread (freeze fix,
            // 2026-11-25): this used to call call_work
            // synchronously right here, with the dialog held open
            // until it returned. In "trash" mode the work scales
            // with the subtree — per-folder content queries,
            // per-index showroom scans, one trash insert per
            // object — and in REST-fallback mode it is a network
            // call on the REST agent's 120s read timeout, so a
            // big folder (or a wedged server) parked the UI
            // thread inside the click, dialog frozen on screen,
            // indistinguishable from a hang. "lift" is four SQL
            // statements, which is why it never showed the
            // symptom. The worker posts its result to
            // folder_del_rx; the per-frame drain applies the same
            // message / filter clearing / refresh the synchronous
            // path did. Semantics are unchanged: same route, same
            // body, same core operation with its guards.
            self.folder_delete_confirm = None;
            if self.folder_deleting.is_some() {
                self.msg = "正在删除文件夹，请稍候".into();
            } else {
                self.folder_deleting = Some((id.clone(), mode.to_string()));
                let gen = self.folder_del_gen;
                let local = self.local.clone();
                let server = self.server.clone();
                let token = self.token.clone();
                let tx = self.folder_del_tx.clone();
                let wake = self.egui_ctx.clone();
                let path = format!("/v1/folders/{id}/delete");
                let body = json!({ "mode": mode });
                std::thread::spawn(move || {
                    // Line YS: capture the delete's undo
                    // pre-image first, through the local
                    // dispatch's read-only snapshot route —
                    // only with a local library open, since a
                    // server-side delete is not this client's
                    // history (and the server has no such
                    // route). A failed capture simply leaves
                    // the delete unrecorded; it never blocks
                    // the delete itself.
                    let snap = if local.is_some() {
                        work_call_thread(
                            &local,
                            &server,
                            token.as_deref(),
                            "POST",
                            &format!("/v1/folders/{id}/delete-snapshot"),
                            Some(json!({ "mode": mode })),
                        )
                        .ok()
                        .map(|v| v.to_string())
                    } else {
                        None
                    };
                    let res = work_call_thread(
                        &local,
                        &server,
                        token.as_deref(),
                        "POST",
                        &path,
                        Some(body),
                    );
                    let _ = tx.send((gen, id, mode.to_string(), res, snap));
                    if let Some(ctx) = &wake {
                        ctx.request_repaint();
                    }
                });
            }
        }
        if cancel {
            self.folder_delete_confirm = None;
        }
    }

}
