//! T2 SPIKE — in-process hosting of DeckCraft's slide show
//! (transplant strategy (b): host a `SlideApp`, DeckCraft unchanged).
//!
//! Status: productized (T2). The three presentation entries go
//! through `present_via_deckcraft` / `present_local_via_deckcraft`,
//! which try this shell first on the deck bytes; the external
//! `dc_jump` path (DeckCraft app + control protocol) remains in the
//! tree as the fallback when hosting cannot start — and, since the
//! 2026-11-25 「放映打开方式」 ruling, also as a user-selectable
//! primary engine in 设置 → 演示偏好, so it is NOT retired.
//! Evidence for every claim made here is in
//! `~/workspace/qimu-transplant-t2-spike/SPIKE.md`.
//!
//! The shell mirrors DeckCraft's own desktop host
//! (`apps/deckcraft/src/main.rs`: a 20-line `eframe::App` wrapper
//! forwarding `logic` / `raw_input_hook` / `ui`), with four hosting
//! rules that keep the guest from leaking into qimu:
//!
//! 1. One fresh `SlideApp` per show. `ui()` is forwarded only while
//!    a show is live; on the first frame where `app.show` is `None`
//!    the caller drops the instance and calls `restore_host_ui`.
//!    The guest's editor chrome is therefore unreachable: during a
//!    show `SlideApp::ui` short-circuits to `show::ui`, and outside
//!    a show the guest is never drawn at all.
//! 2. No persistence of any kind: the shell never calls
//!    `enable_update_checks`, never sets `session.recovery_dir`
//!    (stays `None`, so AutoRecover is inert), and never loads or
//!    saves DeckCraft prefs (`ui.json` / `prefs.json` are host-side
//!    concerns in DeckCraft's own app; this shell is not that host).
//! 3. The hosted document is a memory-only copy: it is loaded with
//!    `file.openBytes`, which binds **no path**
//!    (`add_opened(name, None, doc)`), so no save command could ever
//!    write back over a real file. The shell sends no command other
//!    than that one load (guard K5: show-in, nothing out).
//! 4. `SlideApp::ui` owns the egui context's fonts/visuals while it
//!    runs (`ui_setup` installs DeckCraft's interface fonts and
//!    theme). On show end the caller restores qimu's own setup via
//!    `restore_host_ui` (qimu's existing startup functions).

use base64::Engine as _;
use deckcraft_engine::Session;
use deckcraft_ui_egui::{Services, SlideApp, UiLocale, ViewMode};
use serde_json::{Value, json};

/// The guest editing surface's interface language, mirroring the
/// client's own UI language at the moment the guest is built
/// (menu-bar language tray → `ENGLISH_UI`, restored from the
/// client-settings `locale` key by `init_i18n`). English UI →
/// the guest edits in English; Chinese UI → Chinese. The guest
/// takes the value once, at build time: flipping the client's
/// language mid-session does not re-language a live editor —
/// reopen the editing page and it follows.
fn deckcraft_ui_locale() -> UiLocale {
    if crate::workspace_controls::ENGLISH_UI.get() {
        UiLocale::EnUs
    } else {
        UiLocale::ZhHans
    }
}

/// What the load reported about the deck copy: pages or media that
/// could not be read, fonts the deck names that are unavailable.
/// Surfaced so the caller can tell the user the copy is damaged
/// instead of presenting a silently degraded show (T2 acceptance ⑦).
#[derive(Debug, Default, Clone, Copy)]
pub struct DamageNote {
    pub lost_slides: usize,
    pub damaged_media: usize,
    pub missing_fonts: usize,
    pub import_warnings: usize,
}

impl DamageNote {
    fn from_open_result(v: &Value) -> Self {
        fn count(v: Option<&Value>) -> usize {
            match v {
                Some(Value::Array(a)) => a.len(),
                Some(Value::Number(n)) => n.as_u64().unwrap_or(0) as usize,
                _ => 0,
            }
        }
        DamageNote {
            lost_slides: count(v.get("lostSlides")),
            damaged_media: count(v.get("damagedMedia")),
            missing_fonts: count(v.get("missingFonts")),
            import_warnings: count(v.get("importWarnings")),
        }
    }

    pub fn is_clean(&self) -> bool {
        self.lost_slides == 0 && self.damaged_media == 0 && self.import_warnings == 0
    }
}

/// The guest shell itself: services (audio out unless
/// `QIMU_NO_AUDIO`, the caller's display-count wiring) and
/// a fresh `SlideApp` over a fresh session. Shared by the
/// byte road (`load_slide_app`) and the direct road
/// (`HostedShow::start_direct`) so both guests run under
/// exactly the same hosting rules (module doc, rules 1–4).
fn slide_app_shell(
    displays: Option<Box<dyn FnMut() -> Option<usize>>>,
    presenter_pos: Option<egui::Pos2>,
) -> SlideApp {
    let mut services = Services::default();
    services.ui_locale = deckcraft_ui_locale();
    services.displays = displays;
    // Presenter dual-screen arrangement (user ruling 2026-12-01):
    // the caller computed the Presenter View window's target point
    // on the second display (present.rs `presenter_arrange_screens`);
    // the guest asks the service once when the show starts and
    // opens its presenter window there. `None` keeps the
    // platform's default placement — the single-display case (D1)
    // and every non-show guest.
    if let Some(pos) = presenter_pos {
        services.presenter_pos = Some(Box::new(move || Some(pos)));
    }
    services.audio_out = std::env::var_os("QIMU_NO_AUDIO")
        .is_none()
        .then(|| Box::new(crate::hosted_audio::CpalOut::default()) as Box<dyn deckcraft_media::AudioOut>);
    SlideApp::new(Session::new(), services)
}

fn load_slide_app(
    name: &str,
    bytes: &[u8],
    displays: Option<Box<dyn FnMut() -> Option<usize>>>,
    presenter_pos: Option<egui::Pos2>,
) -> Result<(SlideApp, DamageNote), String> {
    let mut app = slide_app_shell(displays, presenter_pos);
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let opened = app
        .session
        .execute("file.openBytes", &json!({ "name": name, "data": data }))
        .map_err(|e| e.to_string())?;
    Ok((app, DamageNote::from_open_result(&opened)))
}

/// One hosted show: a guest `SlideApp` plus the damage reported
/// when its deck copy was loaded.
pub struct HostedShow {
    app: SlideApp,
    pub damage: DamageNote,
    /// The mode the show was started in, reduced to the one
    /// bit the shell's page identity reads (renumber
    /// 2026-12-01: Presenter is view 103, Play is 102).
    /// Recorded at construction as the fallback for when
    /// the guest's show is already gone; while a show is
    /// live, [`HostedShow::presenter`] reads the guest's
    /// live flag instead — the show's own `presenter`
    /// field, the same one the presenter window's close
    /// button writes.
    presenter: bool,
}

impl HostedShow {
    /// Whether this show is in the presenter mode
    /// (演示者视图 103) rather than plain Play （放映 102),
    /// read live from the guest while its show runs: the
    /// guest's own presenter flag is the state its windows
    /// show — the presenter window's close button writes
    /// it, and [`HostedShow::set_presenter`] flips it — so
    /// a presenter window closed inside DeckCraft stops
    /// reading as presenter here on the next frame. The
    /// construction record answers only once the guest's
    /// show is gone.
    pub fn presenter(&self) -> bool {
        self.app.show_presenter().unwrap_or(self.presenter)
    }

    /// Switch the live show's presenter mode in place:
    /// the guest performs the same write its presenter
    /// window's close button performs on itself, so the
    /// one show continues with its current slide, timer
    /// and pen strokes — nothing restarts, nothing is
    /// rebuilt. Returns the show's presenter state after
    /// the call.
    pub fn set_presenter(&mut self, on: bool) -> bool {
        self.app.set_show_presenter(on)
    }

    /// The live show's current slide, read back from the
    /// guest; `None` once its show has ended.
    pub fn current_slide(&self) -> Option<usize> {
        self.app.show_slide()
    }
}

impl HostedShow {
    /// Build the guest, load `bytes` as its only document and start
    /// the show for `mode` at slide `from`.
    ///
    /// `displays` is the D1 wiring point (see SPIKE.md Q3):
    /// - `None` — no display-count service: `second_display()` in
    ///   DeckCraft defaults to *allow*, so Presenter View opens even
    ///   on a single screen (this is also what DeckCraft's own
    ///   Windows desktop build effectively runs today).
    /// - `Some(f)` — `f` reports the real connected-display count
    ///   and the upstream gate applies (presenter only when >= 2).
    /// D1 final ruling (user, 2026-11-24 14:24): callers pass
    /// `None` — the shell does not inject a display count, matching
    /// upstream's Windows factory behavior, so Presenter View opens
    /// on a single screen too.
    ///
    /// `presenter_pos` is the dual-screen arrangement's other half
    /// (user ruling 2026-12-01): the point on the second display
    /// the guest opens its Presenter View window at, computed by
    /// the caller (`presenter_arrange_screens`) when a second
    /// display is connected; `None` on a single display and for
    /// Play starts.
    pub fn start(
        name: &str,
        bytes: &[u8],
        mode: crate::DcMode,
        from: usize,
        displays: Option<Box<dyn FnMut() -> Option<usize>>>,
        presenter_pos: Option<egui::Pos2>,
    ) -> Result<Self, String> {
        if matches!(
            mode,
            crate::DcMode::Normal | crate::DcMode::Thumbnails | crate::DcMode::Notes
        ) {
            return Err("普通视图使用内嵌编辑器；缩略图和备注视图需要 DeckCraft 桌面应用".into());
        }
        let (mut app, damage) = load_slide_app(name, bytes, displays, presenter_pos)?;

        // `UiState::default()` has `presenter_view: true`, so set the
        // flag explicitly per mode — the same discipline dc_jump
        // applies to the persisted flag over the control protocol.
        app.ui.presenter_view = matches!(mode, crate::DcMode::Presenter);
        app.start_show(from, false);
        if app.show.is_none() {
            return Err("DeckCraft did not start a show (no active document)".into());
        }
        Ok(HostedShow {
            app,
            damage,
            presenter: matches!(mode, crate::DcMode::Presenter),
        })
    }

    /// The direct road's start (direct_show.rs): adopt an
    /// already-built document model into a fresh guest —
    /// `add_opened` with no path bound, the same memory-only
    /// discipline as `file.openBytes` (hosting rule 3) — and
    /// start the show. No bytes cross: nothing was assembled,
    /// written, base64-encoded or parsed to get here. The
    /// guest itself is still fresh per show (rule 1): what
    /// is resident across shows is the MODEL (the caller's
    /// `ShowModelStore`), not the show state — `start_show`
    /// rebuilds that state either way, and the renderer's
    /// decode cache is process-global, keyed on the media
    /// byte Arcs the shared model preserves.
    ///
    /// The damage note is assembled from the build's own
    /// accounting plus the font check `add_opened` runs at
    /// adoption — the same four numbers the byte road's
    /// open result reports.
    pub fn start_direct(
        name: &str,
        doc: std::sync::Arc<deckcraft_model::Presentation>,
        build_damage: crate::direct_show::BuildDamage,
        mode: crate::DcMode,
        from: usize,
        displays: Option<Box<dyn FnMut() -> Option<usize>>>,
        presenter_pos: Option<egui::Pos2>,
    ) -> Result<Self, String> {
        if matches!(
            mode,
            crate::DcMode::Normal | crate::DcMode::Thumbnails | crate::DcMode::Notes
        ) {
            return Err("普通视图使用内嵌编辑器；缩略图和备注视图需要 DeckCraft 桌面应用".into());
        }
        let mut app = slide_app_shell(displays, presenter_pos);
        let idx = deckcraft_engine::cmd::file::add_opened(
            &mut app.session,
            name,
            None,
            (*doc).clone(),
        );
        let missing_fonts = app
            .session
            .documents()
            .get(idx)
            .map_or(0, |d| d.missing_fonts.len());
        let damage = DamageNote {
            lost_slides: build_damage.lost_slides,
            damaged_media: 0,
            missing_fonts,
            import_warnings: build_damage.import_warnings,
        };
        app.ui.presenter_view = matches!(mode, crate::DcMode::Presenter);
        app.start_show(from, false);
        if app.show.is_none() {
            return Err("DeckCraft did not start a show (no active document)".into());
        }
        Ok(HostedShow {
            app,
            damage,
            presenter: matches!(mode, crate::DcMode::Presenter),
        })
    }

    /// Per-frame background half, forwarded exactly as DeckCraft's
    /// own host forwards it. With no control receiver, no inbox and
    /// recovery unset, everything in it is inert except the show's
    /// own clocks.
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.app.logic(ctx);
    }

    /// Input hook, forwarded for parity with the vendor host.
    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
    }

    /// Draw one hosted frame into the root `ui`. Returns `false`
    /// once the show has ended; the caller then drops this instance
    /// and calls [`HostedShow::restore_host_ui`]. The guest sends
    /// the fullscreen viewport commands for the root window itself
    /// (enter on show start, exit in its finish path).
    pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        self.app.ui(ui);
        self.app.show.is_some()
    }

    /// Re-apply qimu's own context setup after the guest replaced
    /// the fonts and visuals: qimu's startup functions, unchanged.
    pub fn restore_host_ui(ctx: &egui::Context) {
        crate::install_system_fonts(ctx);
        crate::apply_modern_style(ctx);
    }
}

/// RETAINED, not wired (user ruling 2026-11-30, normal-view
/// convergence): the unit normal view now runs on
/// [`NormalEditCore`] + the deck-frame face in normal_view.rs,
/// which can save. This whole-editor embed stays in the tree
/// as the fallback reference implementation — do not delete
/// without a ruling; nothing constructs it.
#[allow(dead_code)]
pub struct EmbeddedEditor {
    app: SlideApp,
    pub damage: DamageNote,
}

#[allow(dead_code)]
impl EmbeddedEditor {
    pub fn start(name: &str, bytes: &[u8], from: usize) -> Result<Self, String> {
        let (mut app, damage) = load_slide_app(name, bytes, None, None)?;
        app.ui.view = ViewMode::Normal;
        app.ui.presenter_view = false;
        app.ui.notes = false;
        let slides = app.session.active().map_or(0, |doc| doc.doc.slides.len());
        if slides > 0 {
            app.session
                .execute("slide.go", &json!({ "index": from.min(slides - 1) }))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self { app, damage })
    }

    pub fn logic(&mut self, ctx: &egui::Context) {
        self.app.logic(ctx);
    }

    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let host_style = ctx.global_style();
        self.app.embedded_normal_ui(ui);
        ctx.set_global_style(host_style);
    }

    pub fn is_dirty(&self) -> bool {
        self.app.session.active().is_some_and(|doc| doc.is_dirty())
    }
}

/// The new normal view's editing core (user ruling 2026-11-30:
/// the deck-frame normal view with the editor's right detail
/// pane embedded wholesale). Where [`EmbeddedEditor`] hosted
/// the editor's thumbs + canvas and dropped every edit on
/// close, this core hosts ONLY the session + the task pane
/// (`deckcraft_ui_egui::panes::show`, the editor's right detail
/// block): qimu draws the page rail, the stage and the notes
/// box itself, and the pane edits the session's current slide.
///
/// The hosting discipline is the embedded editor's: the
/// document is a memory-only copy loaded with `file.openBytes`
/// (no path bound), autosave stays inert (no recovery dir is
/// ever set), and nothing leaves the session except through
/// [`NormalEditCore::export_bytes`], which the view calls ONLY
/// from its two explicit save actions (overwrite / save-as) —
/// saves are user-invoked and go through qimu's publish
/// governance, never through the guest's own file services.
///
/// Declared approximation (DESIGN §5): the pane is drawn
/// without the editor's frame discipline (`ui_setup`'s font /
/// theme install, `drain_requests`, IME tracking are SlideApp
/// privates with no public pane-only entry), so it renders
/// with host fonts and DeckCraft's default tokens, and pane
/// actions that queue UiRequests (file pickers) may not
/// complete. The clean fix is a fork-side `embedded_pane_ui`
/// hook mirroring `embedded_normal_ui` — a follow-up, not
/// this line.
pub struct NormalEditCore {
    app: SlideApp,
    pub damage: DamageNote,
    /// The session slide the view last navigated to (the
    /// pane's editing target); tracked host-side because the
    /// view drives navigation.
    current: usize,
}

impl NormalEditCore {
    pub fn start(name: &str, bytes: &[u8], from: usize) -> Result<Self, String> {
        let (mut app, damage) = load_slide_app(name, bytes, None, None)?;
        app.ui.view = ViewMode::Normal;
        app.ui.presenter_view = false;
        app.ui.notes = false;
        // The detail block starts on the Format pane (the
        // editor's own default detail face); the view's pane
        // switcher moves it from there.
        app.ui.pane = Some("format".to_string());
        let slides = app.session.active().map_or(0, |doc| doc.doc.slides.len());
        let current = if slides > 0 {
            from.min(slides - 1)
        } else {
            0
        };
        if slides > 0 && current > 0 {
            app.session
                .execute("slide.go", &json!({ "index": current }))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self {
            app,
            damage,
            current,
        })
    }

    /// Rebuild the session from bytes that were just saved
    /// (the view's post-save reload): the document the user
    /// sees afterwards is exactly the document that landed,
    /// and the dirty flag clears with the fresh load. The
    /// pane choice survives; the reading position is the
    /// caller's.
    pub fn reload(&mut self, name: &str, bytes: &[u8], at: usize) -> Result<(), String> {
        let pane = self.app.ui.pane.clone();
        let pane_width = self.app.ui.pane_width;
        let (mut app, damage) = load_slide_app(name, bytes, None, None)?;
        app.ui.view = ViewMode::Normal;
        app.ui.presenter_view = false;
        app.ui.notes = false;
        app.ui.pane = pane;
        app.ui.pane_width = pane_width;
        let slides = app.session.active().map_or(0, |doc| doc.doc.slides.len());
        let current = if slides > 0 {
            at.min(slides - 1)
        } else {
            0
        };
        if slides > 0 && current > 0 {
            app.session
                .execute("slide.go", &json!({ "index": current }))
                .map_err(|e| e.to_string())?;
        }
        self.app = app;
        self.damage = damage;
        self.current = current;
        Ok(())
    }

    pub fn logic(&mut self, ctx: &egui::Context) {
        self.app.logic(ctx);
    }

    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
    }

    /// Draw the editor's right detail block into `ui`: the
    /// task pane docks itself at the region's right edge and
    /// takes its width from the remaining space, exactly as
    /// it does inside the full editor.
    pub fn pane_ui(&mut self, ui: &mut egui::Ui) {
        deckcraft_ui_egui::panes::show(&mut self.app, ui);
    }

    pub fn pane(&self) -> Option<&str> {
        self.app.ui.pane.as_deref()
    }

    pub fn set_pane(&mut self, pane: Option<&str>) {
        self.app.ui.pane = pane.map(str::to_string);
    }

    pub fn slide_count(&self) -> usize {
        self.app.session.active().map_or(0, |doc| doc.doc.slides.len())
    }

    pub fn current(&self) -> usize {
        self.current
    }

    /// Point the session (and therefore the pane) at slide
    /// `idx`; a no-op when already there.
    pub fn go_to(&mut self, idx: usize) {
        if idx == self.current {
            return;
        }
        let slides = self.slide_count();
        if slides == 0 || idx >= slides {
            return;
        }
        if self
            .app
            .session
            .execute("slide.go", &json!({ "index": idx }))
            .is_ok()
        {
            self.current = idx;
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.app.session.active().is_some_and(|doc| doc.is_dirty())
    }

    /// The edited document as PPTX bytes — the one way content
    /// leaves this core, called only by the view's explicit
    /// save actions.
    pub fn export_bytes(&self) -> Result<Vec<u8>, String> {
        let doc = self
            .app
            .session
            .active()
            .ok_or_else(|| "编辑器没有活动文档".to_string())?;
        deckcraft_engine::cmd::file::save_bytes(&doc.doc, "pptx")
            .map_err(|e| e.to_string())
    }
}


/// One save the full editor handed to the host through
/// `Services::host_save` (106 full replication, S1/S4): the guest
/// exported its document as PPTX bytes and reported which of the
/// host's two save channels it means — plain Save is the
/// overwrite channel (`save_as == false`), Save As is the
/// new-version channel (`save_as == true`). The queue is drained
/// by the overlay that owns the editor; the landing itself is a
/// qimu version-governance call, never a file write.
pub struct HostSaveRequest {
    pub name: String,
    pub bytes: Vec<u8>,
    pub save_as: bool,
}

/// The 106 full editor (user ruling 2026-12-01: 106 replicates
/// DeckCraft's editing page wholesale): a guest `SlideApp` in the
/// fork's embedded-full mode (`SlideApp::embedded_full_ui`) —
/// title bar, ribbon, status bar, task pane, thumbnail pane,
/// canvas, notes pane, dialogs and command palette, with the app
/// shell fenced fork-side (no window drag / Present / File tab /
/// Backstage / shows / document management).
///
/// The hosting discipline is the embedded editor's (rules 1–4 in
/// the module doc): one fresh guest per opening, memory-only
/// document (the open's parse product is adopted with
/// `file.adopt`'s `memoryOnly`, so no path is bound — the
/// discipline `file.openBytes` always had, kept across the
/// async move), no recovery dir, no guest prefs or update
/// checks. The one deliberate difference
/// from the show shell: saves. The guest's save commands are
/// rerouted fork-side to `Services::host_save`, which this shell
/// wires to a queue the owning overlay drains every frame; the
/// overlay lands the bytes through qimu's version governance
/// (overwrite / save-as) and re-bases the session on what landed.
/// Nothing else leaves the session except
/// [`EmbeddedFullEditor::export_bytes`], which the bottom bar's
/// save buttons call for the same two landings.
pub struct EmbeddedFullEditor {
    app: SlideApp,
    pub damage: DamageNote,
    saves: std::rc::Rc<std::cell::RefCell<Vec<HostSaveRequest>>>,
    /// The interface language captured when the editor was opened.
    /// The post-save re-base rebuilds the guest through the same
    /// `build`, and it must not re-read the client's current
    /// language there: a session keeps the language it opened
    /// with, even if the tray flips mid-edit.
    ui_locale: UiLocale,
}

impl EmbeddedFullEditor {
    /// The editor open's start (editor async phase 2,
    /// takeover completed in the async-boundary fix,
    /// 2026-12-02): the finisher. The open worker did
    /// everything document-heavy on its own thread — claim,
    /// load, parse, and the takeover itself: it built a
    /// fresh engine Session there, staged its parse and ran
    /// `file.adopt` (memoryOnly) into it, so what crosses
    /// back is a session whose document is already open,
    /// plus the adopt's result JSON. Here — on the thread
    /// that will own the editor, the only thread the !Send
    /// shell may be built on — the save queue is wired and
    /// the guest constructed around that session. The
    /// notes pane starts open: in 106 the editor's
    /// notes area is the one script surface (the old page
    /// editor's right-pane script box is gone).
    pub fn start_adopted(
        session: Session,
        opened: Value,
        from: usize,
    ) -> Result<Self, String> {
        let saves: std::rc::Rc<std::cell::RefCell<Vec<HostSaveRequest>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let ui_locale = deckcraft_ui_locale();
        let (app, damage) = Self::build_adopted(session, opened, &saves, ui_locale)?;
        Self::finish(app, damage, saves, ui_locale, from)
    }

    /// The start's tail: embedded-full mode's view defaults
    /// (normal view, notes pane open) and the opening slide
    /// jump, then the shell around the guest.
    fn finish(
        mut app: SlideApp,
        damage: DamageNote,
        saves: std::rc::Rc<std::cell::RefCell<Vec<HostSaveRequest>>>,
        ui_locale: UiLocale,
        from: usize,
    ) -> Result<Self, String> {
        app.ui.view = ViewMode::Normal;
        app.ui.presenter_view = false;
        app.ui.notes = true;
        let slides = app.session.active().map_or(0, |doc| doc.doc.slides.len());
        if slides > 0 && from > 0 {
            let t_go = std::time::Instant::now();
            app.session
                .execute("slide.go", &json!({ "index": from.min(slides - 1) }))
                .map_err(|e| e.to_string())?;
            crate::perf_log(&format!(
                "editor.start slide_go_ms={} slides={}",
                t_go.elapsed().as_millis(),
                slides
            ));
        }
        Ok(Self {
            app,
            damage,
            saves,
            ui_locale,
        })
    }

    /// The guest construction for reload (the post-save
    /// re-base): same services as the show shell (audio out
    /// unless `QIMU_NO_AUDIO`, no display-count wiring) plus
    /// the save queue, embedded-full mode on, and the
    /// memory-only byte load. The open road builds its guest
    /// through build_adopted instead — same services, a
    /// session the worker already adopted the parse into,
    /// in place of the byte load.
    fn build(
        name: &str,
        bytes: &[u8],
        saves: &std::rc::Rc<std::cell::RefCell<Vec<HostSaveRequest>>>,
        ui_locale: UiLocale,
    ) -> Result<(SlideApp, DamageNote), String> {
        let queue = saves.clone();
        let mut services = Services::default();
        services.ui_locale = ui_locale;
        services.audio_out = std::env::var_os("QIMU_NO_AUDIO")
            .is_none()
            .then(|| Box::new(crate::hosted_audio::CpalOut::default()) as Box<dyn deckcraft_media::AudioOut>);
        services.host_save = Some(Box::new(
            move |name: &str, bytes: &[u8], save_as: bool| {
                queue.borrow_mut().push(HostSaveRequest {
                    name: name.to_string(),
                    bytes: bytes.to_vec(),
                    save_as,
                });
                Ok(())
            },
        ));
        let t_b64 = std::time::Instant::now();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let base64_ms = t_b64.elapsed().as_millis();
        Self::build_open(name, data, bytes.len(), base64_ms, services)
    }

    /// The open's build: the services assembly is build's
    /// own; what differs is the tail — the guest is
    /// constructed around the worker's already-adopted
    /// session, not loaded from bytes on this thread.
    fn build_adopted(
        session: Session,
        opened: Value,
        saves: &std::rc::Rc<std::cell::RefCell<Vec<HostSaveRequest>>>,
        ui_locale: UiLocale,
    ) -> Result<(SlideApp, DamageNote), String> {
        let queue = saves.clone();
        let mut services = Services::default();
        services.ui_locale = ui_locale;
        services.audio_out = std::env::var_os("QIMU_NO_AUDIO")
            .is_none()
            .then(|| Box::new(crate::hosted_audio::CpalOut::default()) as Box<dyn deckcraft_media::AudioOut>);
        services.host_save = Some(Box::new(
            move |name: &str, bytes: &[u8], save_as: bool| {
                queue.borrow_mut().push(HostSaveRequest {
                    name: name.to_string(),
                    bytes: bytes.to_vec(),
                    save_as,
                });
                Ok(())
            },
        ));
        Self::build_finish(session, opened, services)
    }

    /// The finisher's tail: construct the guest around the
    /// session the open worker already adopted the document
    /// into (async-boundary fix, 2026-12-02). The takeover
    /// used to run here — Session::new + stage_loaded +
    /// `file.adopt` on this thread, beyond the open job's
    /// 15s abandonment line, its embedded-font install and
    /// missing-fonts scan able to wedge the frame loop with
    /// the «正在打开» face up and no watchdog left. It runs
    /// inside the job now (the job's editor.adopt segment);
    /// what remains here is SlideApp::new — a pure
    /// struct-literal construction that never reads the
    /// session, so it costs the same around an empty
    /// session as around an adopted one — plus the damage
    /// note read off the adopt's result JSON. The segment
    /// still gets begin/ok perf marks, so even this
    /// bounded tail is pinpointed if it ever wedges: an
    /// `editor.app_new begin` with no matching ok.
    fn build_finish(
        session: Session,
        opened: Value,
        services: Services,
    ) -> Result<(SlideApp, DamageNote), String> {
        crate::perf_log("editor.app_new begin");
        let t_new = std::time::Instant::now();
        let mut app = SlideApp::new(session, services);
        let app_new_ms = t_new.elapsed().as_millis();
        app.embedded_full = true;
        crate::perf_log(&format!("editor.app_new ok ms={}", app_new_ms));
        Ok((app, DamageNote::from_open_result(&opened)))
    }

    /// build's tail (the reload road): construct the guest
    /// and run the memory-only byte load over the encoded
    /// payload. Segment timings (106 open diagnosis,
    /// 2026-12-02): the re-base splits into app construction
    /// / base64 / the guest's own parse, one perf-log line at
    /// the end (and one on the parse's failure), so
    /// client-perf.log shows which segment a slow re-base
    /// spent itself in. The OPEN road no longer runs this:
    /// its worker adopts the parse into a session before
    /// the guest exists (build_finish only constructs the
    /// guest around it) — reload keeps the byte road by
    /// design (phase 3's subject, design §8).
    fn build_open(
        name: &str,
        data: String,
        bytes_len: usize,
        base64_ms: u128,
        services: Services,
    ) -> Result<(SlideApp, DamageNote), String> {
        let t_new = std::time::Instant::now();
        let mut app = SlideApp::new(Session::new(), services);
        let app_new_ms = t_new.elapsed().as_millis();
        app.embedded_full = true;
        let t_open = std::time::Instant::now();
        let opened = match app
            .session
            .execute("file.openBytes", &json!({ "name": name, "data": data }))
        {
            Ok(o) => o,
            Err(e) => {
                crate::perf_log(&format!(
                    "editor.build bytes={} app_new_ms={} base64_ms={} open_bytes FAILED after {}ms: {}",
                    bytes_len,
                    app_new_ms,
                    base64_ms,
                    t_open.elapsed().as_millis(),
                    e
                ));
                return Err(e.to_string());
            }
        };
        crate::perf_log(&format!(
            "editor.build bytes={} app_new_ms={} base64_ms={} open_bytes_ms={}",
            bytes_len,
            app_new_ms,
            base64_ms,
            t_open.elapsed().as_millis()
        ));
        Ok((app, DamageNote::from_open_result(&opened)))
    }

    /// Rebuild the session from bytes that were just saved (the
    /// post-save re-base, NormalEditCore::reload's shape): the
    /// document the user sees afterwards is exactly the document
    /// that landed, and the dirty flag clears with the fresh load.
    /// The whole guest UI state (tab, view, pane, zoom, notes)
    /// survives; the reading position is the caller's.
    pub fn reload(&mut self, name: &str, bytes: &[u8], at: usize) -> Result<(), String> {
        let ui_state = self.app.ui.clone();
        let (mut app, damage) = Self::build(name, bytes, &self.saves, self.ui_locale)?;
        app.ui = ui_state;
        let slides = app.session.active().map_or(0, |doc| doc.doc.slides.len());
        let current = if slides > 0 {
            at.min(slides - 1)
        } else {
            0
        };
        if slides > 0 && current > 0 {
            app.session
                .execute("slide.go", &json!({ "index": current }))
                .map_err(|e| e.to_string())?;
        }
        self.app = app;
        self.damage = damage;
        Ok(())
    }

    pub fn logic(&mut self, ctx: &egui::Context) {
        self.app.logic(ctx);
    }

    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
    }

    /// Draw one frame of the full editor into the host region,
    /// with the embedded editor's style discipline: the guest
    /// installs its own fonts/theme for its region, the host's
    /// global style is put back afterwards.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let host_style = ctx.global_style();
        self.app.embedded_full_ui(ui);
        ctx.set_global_style(host_style);
    }

    /// The slide the guest is currently showing (its selection),
    /// for the post-save re-base position.
    pub fn current_slide(&self) -> usize {
        self.app
            .session
            .active()
            .map_or(0, |doc| doc.selection.slide)
    }

    pub fn slide_count(&self) -> usize {
        self.app.session.active().map_or(0, |doc| doc.doc.slides.len())
    }

    pub fn is_dirty(&self) -> bool {
        self.app.session.active().is_some_and(|doc| doc.is_dirty())
    }

    /// Drain the saves the guest handed over since the last
    /// frame. The owning overlay lands each one through version
    /// governance in order.
    pub fn take_saves(&mut self) -> Vec<HostSaveRequest> {
        std::mem::take(&mut self.saves.borrow_mut())
    }

    /// The edited document as PPTX bytes — the bottom bar save
    /// buttons' export, the same bytes a guest save would hand
    /// over.
    pub fn export_bytes(&self) -> Result<Vec<u8>, String> {
        let doc = self
            .app
            .session
            .active()
            .ok_or_else(|| "编辑器没有活动文档".to_string())?;
        deckcraft_engine::cmd::file::save_bytes(&doc.doc, "pptx")
            .map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------------
// #106 black box gate (markers only).
//
// The deckcraft fork reports editor stage markers through a
// host-installed trace hook (`deckcraft_ui_egui::set_trace_hook`),
// and the egui fork's epaint reports its per-face font installs
// through the same gate (`egui::epaint::set_trace_hook`).
// The hook must stay silent except while the editor's first frames
// are being traced: the same guest code also draws the hosted show
// and other views, and the perf log is not a firehose. `App::logic`
// opens this gate for one of the editor's first three frames and
// `page_edit_ui` closes it at that frame's end. With the perf log
// off the hook is never installed at all, so the fork's trace calls
// stay bare `OnceLock` reads and nothing here runs.
static BB_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn bb_set(active: bool) {
    BB_ACTIVE.store(active, std::sync::atomic::Ordering::Relaxed);
}

fn bb_trace(msg: &str) {
    if BB_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        crate::perf_log(msg);
    }
}

/// Install the fork trace hook. Called once from `main`, only when
/// the perf log is enabled.
pub(crate) fn install_bb_trace() {
    deckcraft_ui_egui::set_trace_hook(bb_trace);
    // The same gate also feeds epaint's per-face install markers
    // (`Family::new`): the first layout under the guest's font
    // definitions happens on this UI thread, inside the same
    // gate window the stage markers use, and its per-face stream
    // is what names a pathological system face.
    egui::epaint::set_trace_hook(bb_trace);
    // #106 probe round 2: prove in the log itself that both
    // hooks were installed at startup. Written directly, not
    // through the gate, so its absence from a perf log means
    // the hooks were never installed at all.
    crate::perf_log("editor.trace hook live");
}
