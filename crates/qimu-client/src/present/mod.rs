//! 放映域：DeckCraft 控制会话（DcMode/DcControl/dc_watch）、放映编排、普通/演示者视图打开路径与讲稿同步。
//!
//! 子模块划分（2026-12-03 拆分，纯搬移、零行为改动）：
//! - `dc` — DeckCraft 控制会话：`DcMode` / `DcControl` / `dc_watch` 与会话方法。
//! - `hosted` — 托管放映编排：待放映稿导出、各视图打开路径与直达放映。
//! - `notes` — 备注槽：各来源备注的构建、备注视图与恢复 / 同步。
//! - `showroom` — showroom 放映 UI：`showroom_present` 与放映槽 UI（`present_ui`）。
//! 新功能落点规矩：新放映入口进 hosted；DeckCraft 协议与会话进 dc；备注相关进 notes；放映槽 UI 进 showroom；不回填 mod.rs。

use super::*;

mod dc;
mod hosted;
mod notes;
mod showroom;
pub(crate) use dc::*;
pub(crate) use hosted::*;
pub(crate) use notes::*;
pub(crate) use showroom::*;

/// Built-in presenter state (prototype playDlg, A28). One deck,
/// flattened to (version_id, page) pairs like the showroom deck
/// view builds them; scripts align with the flattened pages.
pub(super) struct PresentState {
    pub(super) title: String,
    pub(super) pages: Vec<(String, usize)>,
    pub(super) scripts: Vec<String>,
    pub(super) cur: usize,
    pub(super) speaker: bool,
    pub(super) blackout: bool,
    /// Whether the show's right-click context menu stood
    /// open at the last render (recorded by present_ui
    /// from the menu call's return): the overlay stack's
    /// Esc routing reads it so a press with the menu open
    /// closes the menu only, and the show itself exits on
    /// a later Esc — the in-show layering the 2026-12-07
    /// exit ruling sets for both show views (the hosted
    /// guest layers its own Esc the same way).
    pub(super) menu_open: bool,
    pub(super) started: std::time::Instant,
}

/// The start page every show door opens at: the selected
/// page, clamped into the deck. One definition for the
/// built-in presenter and every hosted door (byte road,
/// direct road, path road) — the clamp used to be spelled
/// five times across hosted/showroom, each free to drift.
/// An empty (or uncounted) deck starts at 0; the doors
/// themselves refuse empty decks before a show exists.
pub(crate) fn clamp_start_page(from: usize, page_count: usize) -> usize {
    from.min(page_count.saturating_sub(1))
}

impl PresentState {
    /// A show over `pages` (scripts aligned by index),
    /// starting at the selected page clamped into the
    /// deck — 选中页起播， with a stale selection past the
    /// end landing on the last page instead of nowhere.
    pub(super) fn new(
        title: String,
        pages: Vec<(String, usize)>,
        scripts: Vec<String>,
        speaker: bool,
        from: usize,
    ) -> Self {
        let cur = clamp_start_page(from, pages.len());
        PresentState {
            title,
            pages,
            scripts,
            cur,
            speaker,
            blackout: false,
            menu_open: false,
            started: std::time::Instant::now(),
        }
    }

    /// Advance one page; the last page is a floor, not an
    /// exit — flipping past the end stays on the end
    /// (the show ends only through its explicit exit).
    pub(super) fn advance(&mut self) {
        if !self.pages.is_empty() {
            self.cur = (self.cur + 1).min(self.pages.len() - 1);
        }
    }

    /// Go back one page; the first page is a floor.
    pub(super) fn retreat(&mut self) {
        self.cur = self.cur.saturating_sub(1);
    }

    pub(super) fn toggle_blackout(&mut self) {
        self.blackout = !self.blackout;
    }

    /// Flip between plain play and the speaker rail. The
    /// current page, timer and blackout are untouched:
    /// the two faces are one show, not two shows.
    pub(super) fn toggle_speaker(&mut self) {
        self.speaker = !self.speaker;
    }

    pub(super) fn is_last(&self) -> bool {
        self.cur + 1 >= self.pages.len()
    }

    /// The next page for the speaker rail's preview, or
    /// None on the last page （the rail shows 最后一页）.
    pub(super) fn next_page(&self) -> Option<&(String, usize)> {
        self.pages.get(self.cur + 1)
    }

    /// The current page's speaker script; a missing or
    /// short scripts vec reads as no script, never a
    /// panic — scripts align by construction, and the
    /// rail must survive a deck that broke the alignment.
    pub(super) fn current_script(&self) -> &str {
        self.scripts.get(self.cur).map(String::as_str).unwrap_or("")
    }

    /// Bottom progress-bar fraction: the current page's
    /// share of the deck, (cur + 1) / len.
    pub(super) fn progress(&self) -> f32 {
        if self.pages.is_empty() {
            0.0
        } else {
            (self.cur + 1) as f32 / self.pages.len() as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(n: usize) -> (Vec<(String, usize)>, Vec<String>) {
        (
            (0..n).map(|i| (format!("v{i}"), i)).collect(),
            (0..n).map(|i| format!("讲稿{i}")).collect(),
        )
    }

    fn state(n: usize, from: usize) -> PresentState {
        let (pages, scripts) = deck(n);
        PresentState::new("演示".into(), pages, scripts, false, from)
    }

    #[test]
    fn start_page_is_the_selected_page_clamped_into_the_deck() {
        assert_eq!(clamp_start_page(0, 5), 0);
        assert_eq!(clamp_start_page(2, 5), 2, "选中页起播： selection is the start");
        assert_eq!(clamp_start_page(4, 5), 4);
        assert_eq!(clamp_start_page(99, 5), 4, "stale selection lands on the last page");
        assert_eq!(clamp_start_page(3, 0), 0, "empty deck starts at 0");
        assert_eq!(clamp_start_page(0, 0), 0);
        assert_eq!(state(5, 2).cur, 2);
        assert_eq!(state(5, 99).cur, 4);
        assert_eq!(state(1, 7).cur, 0);
    }

    #[test]
    fn flipping_stops_at_both_ends_without_exiting() {
        let mut p = state(3, 0);
        p.retreat();
        assert_eq!(p.cur, 0, "first page is a floor");
        p.advance();
        assert_eq!(p.cur, 1);
        p.advance();
        assert_eq!(p.cur, 2);
        assert!(p.is_last());
        p.advance();
        p.advance();
        assert_eq!(p.cur, 2, "past the end stays on the end");
        p.retreat();
        assert_eq!(p.cur, 1);
        assert!(!p.is_last());
    }

    #[test]
    fn empty_deck_state_machine_never_panics() {
        let mut p = state(0, 0);
        p.advance();
        p.retreat();
        assert_eq!(p.cur, 0);
        assert!(p.is_last());
        assert!(p.next_page().is_none());
        assert_eq!(p.current_script(), "");
        assert_eq!(p.progress(), 0.0);
    }

    #[test]
    fn speaker_rail_reads_next_page_and_current_script_in_sync() {
        // 演示者双屏同步的本地面： rail 的下一页预览与讲稿
        // 恒与主屏当前页对齐，翻页后同步跟随。
        let mut p = state(3, 0);
        p.speaker = true;
        assert_eq!(p.current_script(), "讲稿0");
        assert_eq!(p.next_page(), Some(&("v1".to_string(), 1)));
        p.advance();
        assert_eq!(p.current_script(), "讲稿1");
        assert_eq!(p.next_page(), Some(&("v2".to_string(), 2)));
        p.advance();
        assert_eq!(p.current_script(), "讲稿2");
        assert_eq!(p.next_page(), None, "last page has no next preview");
        p.retreat();
        assert_eq!(p.current_script(), "讲稿1", "retreat re-syncs the rail");
    }

    #[test]
    fn short_scripts_vec_reads_as_no_script() {
        let (pages, _) = deck(3);
        let mut p = PresentState::new("演示".into(), pages, vec!["只有第一页".into()], true, 0);
        assert_eq!(p.current_script(), "只有第一页");
        p.advance();
        assert_eq!(p.current_script(), "");
    }

    #[test]
    fn toggles_flip_one_bit_and_keep_the_show() {
        let mut p = state(4, 2);
        let started = p.started;
        p.toggle_blackout();
        assert!(p.blackout);
        assert_eq!(p.cur, 2, "blackout never moves the page");
        p.toggle_blackout();
        assert!(!p.blackout);
        p.toggle_speaker();
        assert!(p.speaker);
        assert_eq!(p.cur, 2, "speaker flip keeps the current page");
        assert_eq!(p.started, started, "speaker flip keeps the timer");
        p.toggle_speaker();
        assert!(!p.speaker);
    }

    #[test]
    fn progress_is_current_share_of_deck() {
        let mut p = state(4, 0);
        assert_eq!(p.progress(), 0.25);
        p.advance();
        assert_eq!(p.progress(), 0.5);
        p.advance();
        p.advance();
        assert_eq!(p.progress(), 1.0);
    }
}
