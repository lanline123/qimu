//! Prototype SVG glyphs shared by navigation, toolbars and presentation controls.
use super::*;
use craft_ui::icons::{SvgIconSet, SvgStyle};

#[derive(Clone, Copy)]
pub(super) enum ChromeIcon {
    Active,
    History,
    All,
    Directory,
    Lineage,
    Push,
    Publish,
    Fix,
    Tag,
    Merge,
    More,
    Bell,
    Theme,
    Home,
    Showroom,
    Product,
    Index,
    Content,
    Trash,
    Settings,
    NewIndex,
    Import,
    Reading,
    Presenter,
    Play,
    Export,
    Download,
    Back,
    Refresh,
    Swap,
    Folder,
    FolderOpen,
    FolderPlus,
    Plus,
    Star,
    Split,
    Clipboard,
    Doc,
    Globe,
    ChevronRight,
    ChevronLeft,
    ChevronDown,
    ChevronUp,
    Link,
    Share,
    Cache,
    Thumbs,
    Notes,
    Eye,
    Search,
    Pdf,
    PasteSplit,
    PasteGroup,
    CopyPpt,
    Cut,
    Combine,
    BlockSave,
    BlockPublish,
    Info,
    ExtPowerPoint,
    ExtWps,
    ExtDeckCraft,
}

static SVG_ICONS: &[(&str, &[u8])] = &[
    (
        "idx-active",
        include_bytes!("../assets/icons/idx-active.svg"),
    ),
    (
        "idx-history",
        include_bytes!("../assets/icons/idx-history.svg"),
    ),
    ("idx-all", include_bytes!("../assets/icons/idx-all.svg")),
    (
        "idx-directory",
        include_bytes!("../assets/icons/idx-directory.svg"),
    ),
    (
        "idx-lineage",
        include_bytes!("../assets/icons/idx-lineage.svg"),
    ),
    ("idx-push", include_bytes!("../assets/icons/idx-push.svg")),
    (
        "idx-publish",
        include_bytes!("../assets/icons/idx-publish.svg"),
    ),
    ("idx-fix", include_bytes!("../assets/icons/idx-fix.svg")),
    ("idx-tag", include_bytes!("../assets/icons/idx-tag.svg")),
    ("idx-merge", include_bytes!("../assets/icons/idx-merge.svg")),
    ("idx-more", include_bytes!("../assets/icons/idx-more.svg")),
    ("bell", include_bytes!("../assets/icons/bell.svg")),
    ("theme", include_bytes!("../assets/icons/theme.svg")),
    ("nav-home", include_bytes!("../assets/icons/nav-home.svg")),
    (
        "nav-product",
        include_bytes!("../assets/icons/nav-product.svg"),
    ),
    ("nav-show", include_bytes!("../assets/icons/nav-show.svg")),
    ("nav-index", include_bytes!("../assets/icons/nav-index.svg")),
    (
        "nav-content",
        include_bytes!("../assets/icons/nav-content.svg"),
    ),
    ("nav-trash", include_bytes!("../assets/icons/nav-trash.svg")),
    (
        "all-application",
        include_bytes!("../assets/icons/all-application.svg"),
    ),
    ("doc-add", include_bytes!("../assets/icons/doc-add.svg")),
    ("upload", include_bytes!("../assets/icons/upload.svg")),
    (
        "deck-reading",
        include_bytes!("../assets/icons/deck-reading.svg"),
    ),
    (
        "deck-presenter",
        include_bytes!("../assets/icons/deck-presenter.svg"),
    ),
    ("play", include_bytes!("../assets/icons/play.svg")),
    ("export", include_bytes!("../assets/icons/export.svg")),
    ("download", include_bytes!("../assets/icons/download.svg")),
    ("back", include_bytes!("../assets/icons/back.svg")),
    ("refresh", include_bytes!("../assets/icons/refresh.svg")),
    ("swap", include_bytes!("../assets/icons/swap.svg")),
    (
        "folder-close",
        include_bytes!("../assets/icons/folder-close.svg"),
    ),
    (
        "folder-open",
        include_bytes!("../assets/icons/folder-open.svg"),
    ),
    (
        "folder-plus",
        include_bytes!("../assets/icons/folder-plus.svg"),
    ),
    ("plus", include_bytes!("../assets/icons/plus.svg")),
    ("star", include_bytes!("../assets/icons/star.svg")),
    ("split", include_bytes!("../assets/icons/split.svg")),
    ("clipboard", include_bytes!("../assets/icons/clipboard.svg")),
    ("doc", include_bytes!("../assets/icons/doc.svg")),
    ("globe", include_bytes!("../assets/icons/globe.svg")),
    (
        "chevron-right",
        include_bytes!("../assets/icons/chevron-right.svg"),
    ),
    (
        "chevron-left",
        include_bytes!("../assets/icons/chevron-left.svg"),
    ),
    (
        "chevron-down",
        include_bytes!("../assets/icons/chevron-down.svg"),
    ),
    (
        "chevron-up",
        include_bytes!("../assets/icons/chevron-up.svg"),
    ),
    ("link", include_bytes!("../assets/icons/link.svg")),
    ("share", include_bytes!("../assets/icons/share.svg")),
    ("cache", include_bytes!("../assets/icons/cache.svg")),
    (
        "deck-thumbs",
        include_bytes!("../assets/icons/deck-thumbs.svg"),
    ),
    (
        "deck-notes",
        include_bytes!("../assets/icons/deck-notes.svg"),
    ),
    ("eye", include_bytes!("../assets/icons/eye.svg")),
    ("search", include_bytes!("../assets/icons/search.svg")),
    ("pdf", include_bytes!("../assets/icons/pdf.svg")),
    (
        "paste-split",
        include_bytes!("../assets/icons/paste-split.svg"),
    ),
    (
        "paste-group",
        include_bytes!("../assets/icons/paste-group.svg"),
    ),
    ("copy-ppt", include_bytes!("../assets/icons/copy-ppt.svg")),
    ("cut", include_bytes!("../assets/icons/cut.svg")),
    ("combine", include_bytes!("../assets/icons/combine.svg")),
    (
        "block-save",
        include_bytes!("../assets/icons/block-save.svg"),
    ),
    (
        "block-publish",
        include_bytes!("../assets/icons/block-publish.svg"),
    ),
    ("info", include_bytes!("../assets/icons/info.svg")),
    (
        "ext-powerpoint",
        include_bytes!("../assets/icons/ext-powerpoint.svg"),
    ),
    ("ext-wps", include_bytes!("../assets/icons/ext-wps.svg")),
    (
        "ext-deckcraft",
        include_bytes!("../assets/icons/ext-deckcraft.svg"),
    ),
];
static ICONS: std::sync::LazyLock<SvgIconSet> = std::sync::LazyLock::new(|| {
    SvgIconSet::new(
        SVG_ICONS,
        SvgStyle {
            current_color: "#ffffff",
            stroke_width: None,
        },
        "bytes://qimu/chrome/",
        "nav-home",
    )
});

impl ChromeIcon {
    pub(super) fn image(self, size: f32, tint: egui::Color32) -> egui::Image<'static> {
        let name = match self {
            Self::Active => "idx-active",
            Self::History => "idx-history",
            Self::All => "idx-all",
            Self::Directory => "idx-directory",
            Self::Lineage => "idx-lineage",
            Self::Push => "idx-push",
            Self::Publish => "idx-publish",
            Self::Fix => "idx-fix",
            Self::Tag => "idx-tag",
            Self::Merge => "idx-merge",
            Self::More => "idx-more",
            Self::Bell => "bell",
            Self::Theme => "theme",
            Self::Home => "nav-home",
            Self::Showroom => "nav-show",
            Self::Product => "nav-product",
            Self::Index => "nav-index",
            Self::Content => "nav-content",
            Self::Trash => "nav-trash",
            Self::Settings => "all-application",
            Self::NewIndex => "doc-add",
            Self::Import => "upload",
            Self::Reading => "deck-reading",
            Self::Presenter => "deck-presenter",
            Self::Play => "play",
            Self::Export => "export",
            Self::Download => "download",
            Self::Back => "back",
            Self::Refresh => "refresh",
            Self::Swap => "swap",
            Self::Folder => "folder-close",
            Self::FolderOpen => "folder-open",
            Self::FolderPlus => "folder-plus",
            Self::Plus => "plus",
            Self::Star => "star",
            Self::Split => "split",
            Self::Clipboard => "clipboard",
            Self::Doc => "doc",
            Self::Globe => "globe",
            Self::ChevronRight => "chevron-right",
            Self::ChevronLeft => "chevron-left",
            Self::ChevronDown => "chevron-down",
            Self::ChevronUp => "chevron-up",
            Self::Link => "link",
            Self::Share => "share",
            Self::Cache => "cache",
            Self::Thumbs => "deck-thumbs",
            Self::Notes => "deck-notes",
            Self::Eye => "eye",
            Self::Search => "search",
            Self::Pdf => "pdf",
            Self::PasteSplit => "paste-split",
            Self::PasteGroup => "paste-group",
            Self::CopyPpt => "copy-ppt",
            Self::Cut => "cut",
            Self::Combine => "combine",
            Self::BlockSave => "block-save",
            Self::BlockPublish => "block-publish",
            Self::Info => "info",
            Self::ExtPowerPoint => "ext-powerpoint",
            Self::ExtWps => "ext-wps",
            Self::ExtDeckCraft => "ext-deckcraft",
        };
        egui::Image::new(ICONS.source(name))
            .fit_to_exact_size(egui::Vec2::splat(size))
            .tint(tint)
    }
}

/// Three-state colours of the two fixed bars' icon buttons
/// (user ruling 2026-11-30): a button that cannot be clicked
/// is grey, a clickable one is an accent outline (accent
/// glyph, accent 1px border, no fill), and a triggered one is
/// accent-filled with a white glyph. The deck bar
/// (`ChromeIcons::tool`) and the tool row
/// (`App::tool_slot_sized`) both build their IconButtonStyle
/// here so the two bars can never drift apart again. Hover is
/// a wash of SEL_BG — the prototype's --accent-soft — under
/// the resting outline, never a fourth state. `icon_tint`
/// keeps a caller's named glyph exception (the deck bar's
/// back arrow, ruling 2026-11-26) for the enabled states;
/// the disabled form ignores it (grey is grey) and the
/// selected form's glyph is always white.
pub(super) fn bar_button_style(
    enabled: bool,
    icon_tint: Option<egui::Color32>,
) -> craft_ui::buttons::IconButtonStyle {
    use craft_ui::buttons::{ButtonVisuals, IconButtonStyle};
    // The client's standing disabled grey: the tool-slot /
    // placeholder glyph colour (TEXT_WEAK at half strength),
    // with the bars' neutral border grey.
    let disabled = ButtonVisuals {
        fill: egui::Color32::TRANSPARENT,
        stroke: egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
        icon: palette_color(TEXT_WEAK).gamma_multiply(0.5),
    };
    let rest = ButtonVisuals {
        fill: egui::Color32::TRANSPARENT,
        stroke: egui::Stroke::new(1.0, ACCENT),
        icon: icon_tint.unwrap_or(ACCENT),
    };
    let (normal, hovered) = if enabled {
        (
            rest,
            ButtonVisuals {
                fill: palette_color(SEL_BG),
                ..rest
            },
        )
    } else {
        (disabled, disabled)
    };
    IconButtonStyle {
        normal,
        hovered,
        pressed: None,
        selected: ButtonVisuals {
            fill: ACCENT,
            stroke: egui::Stroke::NONE,
            icon: egui::Color32::WHITE,
        },
        // Micro radius 4 on the standing 0/2/4/6 scale (user
        // ruling 2026-11-30, square-buttons follow-up: the bar
        // buttons take the "slightly rounded" tier, down from 6).
        corner_radius: egui::CornerRadius::same(4),
        focus_stroke: egui::Stroke::new(1.0, ACCENT),
    }
}

#[derive(Clone, Copy)]
pub(super) struct ChromeIcons;

impl ChromeIcons {
    pub(super) fn paint(
        self,
        ui: &egui::Ui,
        icon: ChromeIcon,
        center: egui::Pos2,
        size: f32,
        tint: egui::Color32,
    ) {
        icon.image(size, tint).paint_at(
            ui,
            egui::Rect::from_center_size(center, egui::Vec2::splat(size)),
        );
    }

    pub(super) fn tool(
        self,
        ui: &mut egui::Ui,
        icon: ChromeIcon,
        label: &str,
        enabled: bool,
        selected: bool,
        editor: bool,
    ) -> egui::Response {
        self.tool_tinted(ui, icon, label, enabled, selected, editor, None, None, 14.0)
    }

    /// `tool` with the icon in the theme accent — used ONLY by
    /// the deckbar's sdClose back button (user ruling
    /// 2026-11-26: the back glyph was redrawn and its colour is
    /// the theme colour, a named single-button exception like
    /// the selected folder's accent dye). Since the three-state
    /// unification (ruling 2026-11-30, `bar_button_style`) the
    /// standard enabled glyph IS the accent, so the override
    /// now coincides with the plain `tool` form; the entry
    /// point stays so the back button keeps its named seat,
    /// and its disabled form greys like every other slot.
    pub(super) fn tool_accent(
        self,
        ui: &mut egui::Ui,
        icon: ChromeIcon,
        label: &str,
        enabled: bool,
        selected: bool,
        editor: bool,
    ) -> egui::Response {
        self.tool_tinted(ui, icon, label, enabled, selected, editor, Some(ACCENT), None, 14.0)
    }

    /// `tool` with a hover text longer than the button's
    /// name: the toolbar's module tabs carry their
    /// double-click semantics next to the name (user ruling
    /// 2026-12-01), while the button itself keeps the plain
    /// label as its name. The tip replaces the label in BOTH
    /// hover states, like the label does in `tool`.
    pub(super) fn tool_with_tip(
        self,
        ui: &mut egui::Ui,
        icon: ChromeIcon,
        label: &str,
        tip: &str,
        enabled: bool,
        selected: bool,
        editor: bool,
    ) -> egui::Response {
        self.tool_tinted(ui, icon, label, enabled, selected, editor, None, Some(tip), 14.0)
    }

    /// `tool` with a compensated glyph paint size, for one
    /// named seat: the #105 language rail's header pair
    /// (user ruling 2026-12-03). The box stays the shared
    /// 24x24 and only the glyph paint grows (14.0 -> the
    /// caller's size), because the header glyphs' artwork
    /// carries more internal padding than the language
    /// rows' icons: measured ink extents in the 48-grid
    /// are plus 32x32 and chevron-right 20x36, against
    /// the rows' split 42x41 and swap 36x38 — at the
    /// shared 14.0 paint the header pair's visible ink
    /// (plus ~9.3px, chevron ~5.8px wide) reads a full
    /// size smaller than the rows' (~10.5-12.3px). The
    /// caller paints at 16.0, landing the header ink at
    /// plus ~10.7px / chevron ~12.0px tall, inside the
    /// rows' band. Every other seat keeps the 14.0 form.
    pub(super) fn tool_glyph(
        self,
        ui: &mut egui::Ui,
        icon: ChromeIcon,
        label: &str,
        enabled: bool,
        selected: bool,
        editor: bool,
        glyph: f32,
    ) -> egui::Response {
        self.tool_tinted(ui, icon, label, enabled, selected, editor, None, None, glyph)
    }

    fn tool_tinted(
        self,
        ui: &mut egui::Ui,
        icon: ChromeIcon,
        label: &str,
        enabled: bool,
        selected: bool,
        // Was the width switch (editor form wider); the square
        // ruling retired the distinction, the parameter stays
        // so call sites keep their named form.
        _editor: bool,
        icon_tint: Option<egui::Color32>,
        tip: Option<&str>,
        glyph: f32,
    ) -> egui::Response {
        use craft_ui::buttons::IconButton;
        let style = bar_button_style(enabled, icon_tint);
        let label = tr(label);
        let hover = tip.map(tr).unwrap_or(label);
        ui.add_enabled_ui(enabled, |ui| {
            // Shared fixed-bar geometry (user rulings 2026-11-30:
            // the bars' icons read as filling the whole row, so
            // both bars step down together — box height 28 -> 24,
            // glyph 16 -> 14; in the 36px bars that leaves 6px
            // of air above and below, the same breathing room
            // the menu row's language pills got. Follow-up the
            // same evening: height alone left the box a
            // rectangle (28 wide here, 30 in the editor form) —
            // the box is a 24x24 square in both bars now.
            // The glyph paint is 14.0 at every seat except
            // the one compensated seat `tool_glyph` names.)
            IconButton::new(label, egui::vec2(24.0, 24.0), &style)
                .selected(enabled && selected)
                .show(ui, |ui, rect, tint| {
                    self.paint(ui, icon, rect.center(), glyph, tint)
                })
        })
        .inner
        // Hover name in BOTH states (user ruling 2026-11-27:
        // the fixed bars' buttons show their name on hover even
        // when they cannot be clicked). The enabled-state
        // tooltip alone leaves greyed buttons nameless — a
        // disabled scope swallows hover — so the fork's
        // disabled-hover twin carries the same label whenever
        // `enabled` greys this button out.
        .on_hover_text(hover)
        .on_disabled_hover_text(hover)
    }
}
