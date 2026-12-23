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
//!    memory-only file adoption or direct model adoption
//!    (`add_opened(name, None, doc)`), so no save command could ever
//!    write back over a real file. The shell sends no command other
//!    than that one load (guard K5: show-in, nothing out).
//! 4. `SlideApp::ui` owns the egui context's fonts/visuals while it
//!    runs (`ui_setup` installs DeckCraft's interface fonts and
//!    theme). On show end the caller restores qimu's own setup via
//!    `restore_host_ui` (qimu's existing startup functions).

mod stage;
pub(crate) use stage::FALLBACK as SHOW_MATTE;
/// The thumbnail blur shared with the pending wait
/// (prepare.rs): the pending wait presents it opaque on
/// the top layer, the stage crossfades it out blur-to-clear.
pub(crate) use stage::{blurred_preview, contain_rect};

use base64::Engine as _;
use deckcraft_engine::Session;
use deckcraft_ui_egui::{PresenterPlacement, Services, SlideApp, UiLocale, ViewMode};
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

}

/// The audience show window: a separate fullscreen
/// viewport, opened for the show and closed by not
/// drawing it. The main window never switches fullscreen
/// and never restyles (user ruling 2026-12-23).
pub(crate) fn audience_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("qimu_audience_show")
}

/// The audience window's builder, rebuilt identically every
/// frame: born borderless-fullscreen on the target display,
/// named by its `available_monitors()` index.
///
/// Deliberately NO `with_position`: that was the 2026-12-23
/// "放映未在正确位置全屏" defect. egui-winit turns
/// `with_fullscreen(true)` into `Fullscreen::Borderless(None)`
/// (the display is left to the platform) and then, after
/// creating the window, unconditionally applies the builder
/// position with `set_outer_position(ppp * pos)`
/// (`apply_viewport_builder_to_window`) — shifting the
/// fullscreen window by the position's +40 inset (and, when
/// the displays' scale factors differ, by the ratio of the
/// created window's ppp to the target display's scale, since
/// the position had been computed in the target's points).
/// `with_monitor` is the fork's mechanism for exactly this:
/// creation requests `Fullscreen::Borderless(Some(monitor))`,
/// so the window is born covering that display at any scale,
/// and with no position there is nothing to shift it
/// afterwards. `None` (no display could be named) keeps
/// plain fullscreen on the platform's choice.
pub(crate) fn audience_builder(monitor: Option<usize>) -> egui::ViewportBuilder {
    let mut builder = egui::ViewportBuilder::default()
        .with_title("启幕放映")
        .with_fullscreen(true)
        .with_decorations(false)
        .with_active(true);
    if let Some(monitor) = monitor {
        builder = builder.with_monitor(monitor);
    }
    builder
}

/// The guest shell itself: services (audio out unless
/// `QIMU_NO_AUDIO`, the caller's display-count wiring) and
/// a fresh `SlideApp` over a fresh session. Shared by the
/// byte road (`load_slide_app`) and the direct road
/// (`HostedShow::start_direct`) so both guests run under
/// exactly the same hosting rules (module doc, rules 1–4).
fn slide_app_shell(
    displays: Option<Box<dyn FnMut() -> Option<usize>>>,
    presenter_pos: Option<PresenterPlacement>,
) -> SlideApp {
    let mut services = Services::default();
    services.ui_locale = deckcraft_ui_locale();
    services.displays = displays;
    // The show runs in its own new fullscreen window; the
    // main window is completely untouched (user ruling
    // 2026-12-23, superseding same-window fullscreen). The
    // guest sends no fullscreen commands (the window is
    // born fullscreen, closing it ends the show) and
    // installs no fonts/theme/zoom into the shared context.
    services.host_owns_fullscreen = true;
    services.host_show_viewport = Some(audience_viewport_id());
    // Presenter dual-screen arrangement (user ruling 2026-12-01):
    // the caller computed the Presenter View window's target corner
    // on the second display (present/hosted.rs
    // `presenter_arrange_screens`), in physical pixels plus a
    // points approximation; the guest asks the service once when
    // the show starts and places its presenter window there
    // exactly, whatever the displays' scale factors. `None` keeps
    // the platform's default placement — the single-display case
    // (D1) and every non-show guest.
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
    presenter_pos: Option<PresenterPlacement>,
) -> Result<(SlideApp, DamageNote), String> {
    let mut app = slide_app_shell(displays, presenter_pos);
    // Same checked importer and damage reporting as file.openBytes,
    // without constructing and decoding a second copy as base64 JSON.
    let file = deckcraft_engine::cmd::file::loaded_file(name, bytes).map_err(|e| e.to_string())?;
    let token = app.session.stage_loaded(file);
    let opened = app
        .session
        .execute("file.adopt", &json!({ "path": name, "token": token, "memoryOnly": true }))
        .map_err(|e| e.to_string())?;
    Ok((app, DamageNote::from_open_result(&opened)))
}

/// One hosted show: a guest `SlideApp` plus the damage reported
/// when its deck copy was loaded.
pub struct HostedShow {
    app: SlideApp,
    stage: stage::AudienceStage,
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
    /// Which display the audience window covers, by
    /// `available_monitors()` index (presenter mode: the
    /// primary screen, the presenter window takes screen 2;
    /// play: the display the main window is on). `None`
    /// lets the platform place the fullscreen window.
    audience_monitor: Option<usize>,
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
    /// (user ruling 2026-12-01): the corner on the second display
    /// the guest places its Presenter View window at, computed by
    /// the caller (`presenter_arrange_screens`) when a second
    /// display is connected; `None` on a single display and for
    /// Play starts.
    pub fn start(
        name: &str,
        bytes: &[u8],
        mode: crate::DcMode,
        from: usize,
        displays: Option<Box<dyn FnMut() -> Option<usize>>>,
        presenter_pos: Option<PresenterPlacement>,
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
            stage: stage::AudienceStage::default(),
            damage,
            presenter: matches!(mode, crate::DcMode::Presenter),
            audience_monitor: None,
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
        presenter_pos: Option<PresenterPlacement>,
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
            damaged_media: build_damage.damaged_media,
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
            stage: stage::AudienceStage::default(),
            damage,
            presenter: matches!(mode, crate::DcMode::Presenter),
            audience_monitor: None,
        })
    }

    /// Hand the stage its start thumbnail. `presented`
    /// says the pending wait already presented it opaque
    /// on the top layer, so the reveal crossfade continues
    /// from exactly that picture; otherwise it arms opaque
    /// in the click frame. A picture that already presented
    /// is kept even if the guest's start slide disagrees —
    /// it is on screen either way, and dropping it would
    /// flash its replacement; an unpresented picture for
    /// the wrong slide is dropped.
    pub fn set_start_preview(
        &mut self,
        from: usize,
        preview: Option<egui::ColorImage>,
        presented: bool,
    ) {
        if presented || self.app.show_slide() == Some(from) {
            self.stage.preview = preview;
            self.stage.presented = presented;
        }
    }

    /// Which display the audience window covers (see
    /// `audience_monitor`).
    pub fn set_audience_monitor(&mut self, monitor: Option<usize>) {
        self.audience_monitor = monitor;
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
        // Stretch-to-fill pointer mapping is the audience
        // window's alone; the presenter window's pointers
        // reach the guest unmapped.
        if ctx.viewport_id() == audience_viewport_id() {
            self.stage.map_input(&self.app, raw);
        }
        self.app.raw_input_hook(ctx, raw);
    }

    /// Draw one hosted frame in the audience window: a new
    /// fullscreen viewport, opened by drawing it and closed
    /// by not drawing it. The main window is untouched.
    /// Returns `false` once the show has ended (Esc in the
    /// guest, or the window's own close request); the
    /// caller then drops this instance and the window
    /// closes on the next frame.
    pub fn ui_in_window(&mut self, ctx: &egui::Context) -> bool {
        let mut close_requested = false;
        ctx.show_viewport_immediate(
            audience_viewport_id(),
            audience_builder(self.audience_monitor),
            |ui, _| {
                close_requested =
                    ui.input(|i| i.viewport().close_requested());
                self.stage.draw(&mut self.app, ui);
            },
        );
        self.app.show.is_some() && !close_requested
    }

    /// Re-apply qimu's own context setup after the guest replaced
    /// the fonts and visuals: qimu's startup functions, unchanged.
    pub fn restore_host_ui(ctx: &egui::Context) {
        crate::install_system_fonts(ctx);
        crate::apply_modern_style(ctx);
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
    /// post-save re-base): the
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

// ---------------------------------------------------------------------------
// Hosted-show start tests (real-PPT roundtrip line): the
// in-process DeckCraft show's start contract — editor modes
// refused before any load, unreadable bytes refused, a
// clean deck starting in Play and in Presenter with the
// presenter flag flipping in place on the one live show.
// What CI cannot see, stated plainly: the rendered show
// itself (dual-screen placement, page visuals, flipping
// inside the guest) is real-device territory; the guest's
// current slide is not exposed through this shell, so
// 选中页起播 is pinned at the clamp (present::clamp_start_page
// tests) and at start success from a non-zero page here.

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const REL_NS: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const P_NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
    const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
    const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn rels_xml(items: &[(&str, &str, &str)]) -> String {
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{REL_NS}\">"
        );
        for (id, ty, target) in items {
            out += &format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_NS}/{ty}\" Target=\"{target}\"/>"
            );
        }
        out += "</Relationships>";
        out
    }

    /// A small well-formed deck (3 slides, speaker notes on
    /// the first), generated programmatically — the same
    /// part layout the core roundtrip suite builds, trimmed
    /// to what a show start needs. No external sample file.
    fn clean_deck() -> Vec<u8> {
        let titles = ["放映第一页", "放映第二页", "放映第三页"];
        let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut put = |parts: &mut BTreeMap<String, Vec<u8>>, name: &str, text: String| {
            parts.insert(name.to_string(), text.into_bytes());
        };
        let mut ct = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#,
        );
        for part in [
            "ppt/presentation.xml",
            "ppt/slides/slide1.xml",
            "ppt/slides/slide2.xml",
            "ppt/slides/slide3.xml",
            "ppt/notesSlides/notesSlide1.xml",
            "ppt/notesMasters/notesMaster1.xml",
            "ppt/slideMasters/slideMaster1.xml",
            "ppt/slideLayouts/slideLayout1.xml",
            "ppt/theme/theme1.xml",
        ] {
            let ty = if part.ends_with("theme1.xml") {
                "theme+xml"
            } else if part.ends_with("presentation.xml") {
                "presentationml.presentation.main+xml"
            } else if part.contains("notesSlides") {
                "presentationml.notesSlide+xml"
            } else if part.contains("notesMasters") {
                "presentationml.notesMaster+xml"
            } else if part.contains("slideMasters") {
                "presentationml.slideMaster+xml"
            } else if part.contains("slideLayouts") {
                "presentationml.slideLayout+xml"
            } else {
                "presentationml.slide+xml"
            };
            ct += &format!(
                "<Override PartName=\"/{part}\" ContentType=\"application/vnd.openxmlformats-officedocument.{ty}\"/>"
            );
        }
        ct += "</Types>";
        put(&mut parts, "[Content_Types].xml", ct);
        put(
            &mut parts,
            "_rels/.rels",
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]),
        );
        put(
            &mut parts,
            "ppt/presentation.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="{P_NS}" xmlns:r="{R_NS}"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id="rId2"/></p:notesMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId10"/><p:sldId id="257" r:id="rId11"/><p:sldId id="258" r:id="rId12"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000" type="screen16x9"/></p:presentation>"#
            ),
        );
        put(
            &mut parts,
            "ppt/_rels/presentation.xml.rels",
            rels_xml(&[
                ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
                ("rId2", "notesMaster", "notesMasters/notesMaster1.xml"),
                ("rId10", "slide", "slides/slide1.xml"),
                ("rId11", "slide", "slides/slide2.xml"),
                ("rId12", "slide", "slides/slide3.xml"),
            ]),
        );
        for (i, title) in titles.iter().enumerate() {
            let idx = i + 1;
            put(
                &mut parts,
                &format!("ppt/slides/slide{idx}.xml"),
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="{P_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="500000" y="500000"/><a:ext cx="10000000" cy="1000000"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="3200"/><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
                ),
            );
            let mut items = vec![("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")];
            if idx == 1 {
                items.push(("rId3", "notesSlide", "../notesSlides/notesSlide1.xml"));
            }
            put(
                &mut parts,
                &format!("ppt/slides/_rels/slide{idx}.xml.rels"),
                rels_xml(&items),
            );
        }
        put(
            &mut parts,
            "ppt/notesSlides/notesSlide1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:p="{P_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>第一页讲稿</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#
            ),
        );
        put(
            &mut parts,
            "ppt/notesSlides/_rels/notesSlide1.xml.rels",
            rels_xml(&[
                ("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"),
                ("rId2", "slide", "../slides/slide1.xml"),
            ]),
        );
        put(
            &mut parts,
            "ppt/notesMasters/notesMaster1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notesMaster xmlns:p="{P_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree/></p:cSld></p:notesMaster>"#
            ),
        );
        put(
            &mut parts,
            "ppt/notesMasters/_rels/notesMaster1.xml.rels",
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]),
        );
        put(
            &mut parts,
            "ppt/slideLayouts/slideLayout1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:p="{P_NS}" xmlns:r="{R_NS}" type="blank"><p:cSld name="Blank"><p:spTree/></p:cSld></p:sldLayout>"#
            ),
        );
        put(
            &mut parts,
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
        );
        put(
            &mut parts,
            "ppt/slideMasters/slideMaster1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:p="{P_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree/></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
            ),
        );
        put(
            &mut parts,
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            rels_xml(&[
                ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                ("rId2", "theme", "../theme/theme1.xml"),
            ]),
        );
        put(
            &mut parts,
            "ppt/theme/theme1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="{A_NS}" name="Office Theme"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office Fonts"><a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme><a:fmtScheme name="Office Fmt"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle/></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
            ),
        );
        qimu_core::pptx::Package { parts }.to_bytes().unwrap()
    }

    #[test]
    fn editor_modes_are_refused_before_any_load() {
        // Garbage bytes on purpose: the refusal must come
        // from the mode fence, not from a parse failure —
        // 普通/缩略/备注 never enter the show shell.
        for mode in [crate::DcMode::Normal, crate::DcMode::Thumbnails, crate::DcMode::Notes] {
            let err = HostedShow::start("演示", b"not a pptx", mode, 0, None, None)
                .err()
                .expect("editor modes must not start a hosted show");
            assert!(err.contains("普通视图"), "mode fence wording: {err}");
        }
    }

    #[test]
    fn garbage_bytes_do_not_start_a_show() {
        std::env::set_var("QIMU_NO_AUDIO", "1");
        for mode in [crate::DcMode::Play, crate::DcMode::Presenter] {
            assert!(
                HostedShow::start("演示", b"not a pptx at all", mode, 0, None, None).is_err(),
                "unreadable bytes must refuse, never present an empty show"
            );
        }
    }

    #[test]
    fn clean_deck_starts_and_presenter_flips_in_place() {
        std::env::set_var("QIMU_NO_AUDIO", "1");
        let bytes = clean_deck();
        // Play from the second page （选中页起播的托管面）.
        let mut show =
            HostedShow::start("演示", &bytes, crate::DcMode::Play, 1, None, None)
                .expect("clean deck starts a Play show");
        assert_eq!(show.damage.lost_slides, 0);
        assert_eq!(show.damage.damaged_media, 0);
        assert!(!show.presenter(), "Play is not presenter mode");
        // 演示者双屏同步的开关面： flipping presenter on the
        // live show reports the new state and keeps the
        // same show running (nothing restarts).
        assert!(show.set_presenter(true));
        assert!(show.presenter());
        assert!(!show.set_presenter(false));
        assert!(!show.presenter());
        drop(show);

        // Presenter start from the last page.
        let show =
            HostedShow::start("演示", &bytes, crate::DcMode::Presenter, 2, None, None)
                .expect("clean deck starts a Presenter show");
        assert!(show.presenter(), "Presenter start reads as presenter");
        assert_eq!(show.damage.lost_slides, 0);
    }

    #[test]
    fn audience_builder_names_the_monitor_and_never_a_position() {
        // The fullscreen-offset regression (2026-12-23): a builder
        // position is applied to the created window with
        // set_outer_position, shifting it off the display it was
        // born covering. The target display is named by monitor
        // index only.
        let builder = audience_builder(Some(1));
        assert_eq!(builder.monitor, Some(1));
        assert_eq!(builder.position, None);
        assert_eq!(builder.fullscreen, Some(true));
        let unnamed = audience_builder(None);
        assert_eq!(unnamed.monitor, None);
        assert_eq!(unnamed.position, None);
        assert_eq!(unnamed.fullscreen, Some(true));
    }

    #[test]
    fn damage_note_reads_arrays_numbers_and_absences() {
        let note = DamageNote::from_open_result(&json!({
            "lostSlides": [1, 2],
            "damagedMedia": 3,
            "missingFonts": ["A"],
        }));
        assert_eq!(note.lost_slides, 2);
        assert_eq!(note.damaged_media, 3);
        assert_eq!(note.missing_fonts, 1);
        assert_eq!(note.import_warnings, 0, "absent fields count as zero");
        let empty = DamageNote::from_open_result(&json!({}));
        assert_eq!(empty.lost_slides, 0);
        assert_eq!(empty.damaged_media, 0);
    }
}
