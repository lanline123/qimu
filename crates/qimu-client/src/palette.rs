//! The shared palette: prototype surfaces and accent, the
//! semantic chip colors, and the folder-color helpers.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// The shared palette uses the prototype's surfaces and accent. Text and
/// icon colors provide higher contrast in both themes.
///
/// Contrast step (user report 2026-11-30: card / background / border
/// layers read as one wash): the neutral ladder was widened one step
/// in BOTH themes — the canvas family (CHROME / APP_BG / HEADER_BG,
/// one value, matched as one by palette_color) and PANEL_BG sank,
/// CARD_BG rose, and the light theme's border tiers darkened (see
/// palette_color). Accent, selection washes and status colors were
/// deliberately left alone; card stroke width stays 1.5px.
pub const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x2F, 0x6B, 0xF5);
/// Secondary blue — the prototype's --blue (info text, version meta).
pub const ACCENT_DEEP: egui::Color32 = egui::Color32::from_rgb(0x5B, 0x8C, 0xFF);
/// Canvas / panel fill — the prototype's --bg: side panels and page
/// canvases sit directly on it (the prototype's bars and aside are
/// transparent over --bg).
pub const CHROME: egui::Color32 = egui::Color32::from_rgb(0x07, 0x07, 0x09);
pub const APP_BG: egui::Color32 = egui::Color32::from_rgb(0x07, 0x07, 0x09);
pub const CARD_BG: egui::Color32 = egui::Color32::from_rgb(0x1E, 0x1E, 0x25);
pub const CARD_BORDER: egui::Color32 = egui::Color32::from_rgb(0x38, 0x38, 0x42);
/// 「我维护」 card fill (prototype --mine-bg): the panel bg mixed
/// 10% toward the accent — #181E2F on the dark theme, mapped to
/// #EAF0FE on the light theme by palette_color.
pub const MINE_BG: egui::Color32 = egui::Color32::from_rgb(0x18, 0x1E, 0x2F);
pub const SEPARATOR: egui::Color32 = egui::Color32::from_rgb(0x28, 0x28, 0x30);
pub const TEXT_MAIN: egui::Color32 = egui::Color32::WHITE;
pub const TEXT_WEAK: egui::Color32 = egui::Color32::from_rgb(0xC4, 0xC4, 0xCC);
/// Metadata, placeholders and lower-emphasis labels.
pub const TEXT_FAINT: egui::Color32 = egui::Color32::from_rgb(0xAA, 0xAA, 0xB4);
/// Row/ghost hover fill — the prototype's --panel2 (.tree button:hover).
pub const HOVER_BG: egui::Color32 = egui::Color32::from_rgb(0x1D, 0x1D, 0x23);
/// Button hover / pressed / open fill — the prototype's --panel3
/// (.btn:hover; segmented .on).
pub const PRESSED_BG: egui::Color32 = egui::Color32::from_rgb(0x26, 0x26, 0x2E);
/// Menu/tool row fill — the prototype's bars sit on --bg.
pub const HEADER_BG: egui::Color32 = egui::Color32::from_rgb(0x07, 0x07, 0x09);
/// Dock panel fill — the prototype's --panel: tab strips and panel
/// bodies share it.
pub const PANEL_BG: egui::Color32 = egui::Color32::from_rgb(0x11, 0x11, 0x16);
/// Dock tab text: inactive --muted / active --ink (color-only
/// difference — no fill, no underline on panel tabs).
pub const TAB_TEXT: egui::Color32 = TEXT_WEAK;
pub const TAB_TEXT_ACTIVE: egui::Color32 = TEXT_MAIN;
/// Workspace-tab active blue — EffectCraft hot_text #3D8FF5; used
/// ONLY on the tool row's workspace tabs (text + 2px underline).
/// Aligned to the prototype accent #2f6bf5 in phase 1 (was
/// EffectCraft's #3D8FF5) so tabs and accents speak one blue.
pub const HOT: egui::Color32 = egui::Color32::from_rgb(0x2F, 0x6B, 0xF5);
/// Strong border — the prototype's --line2 (toast outline, hover
/// outlines).
pub const FIELD_BORDER: egui::Color32 = egui::Color32::from_rgb(0x3A, 0x3A, 0x44);
/// Tool-row vertical separator — the prototype's --line.
pub const LINE_34: egui::Color32 = egui::Color32::from_rgb(0x28, 0x28, 0x30);
/// Foreground for monochrome controls on neutral surfaces.
pub const ICON_TINT: egui::Color32 = TEXT_MAIN;
/// Icon-slot hover fill — the prototype's --panel3 (.icon-btn:hover).
pub const ICON_HOVER: egui::Color32 = egui::Color32::from_rgb(0x26, 0x26, 0x2E);
/// Text-field fill — the prototype's --panel2 (skin layer §5:
/// inputs sit on --panel2 with a 1px --line2 border).
pub const FIELD_BG: egui::Color32 = egui::Color32::from_rgb(0x1D, 0x1D, 0x23);
/// Secondary button fill — the prototype's --panel2 (skin layer
/// §5: .btn rests on --panel2 with a 1px --line2 border, hover
/// steps to --panel3).
pub const BTN_BG: egui::Color32 = egui::Color32::from_rgb(0x1D, 0x1D, 0x23);
/// Selected list-row fill — the prototype's --accent-soft
/// (rgba(47,107,245,.16); .tree button.active pairs it with accent
/// text).
pub const SEL_BG: egui::Color32 = egui::Color32::from_rgba_unmultiplied_const(0x2F, 0x6B, 0xF5, 41);
/// Preset folder colors (user ruling 2026-11-24): picked from the
/// client's context menu, stored on the folder as the hex string,
/// and used to dye the folder's icon (the name keeps its normal
/// color). The values sit with the accent and the standard
/// card's scope-edge colors (company blue / ancestor purple /
/// dept-sub green / dept orange). No entry = the default tint.
pub const FOLDER_COLORS: [(&str, &str); 7] = [
    ("红", "#D95F5F"),
    ("橙", "#D08A3E"),
    ("黄", "#D9B23A"),
    ("绿", "#4DA674"),
    ("青", "#3AA6A0"),
    ("蓝", "#3B82C4"),
    ("紫", "#8B7CC9"),
];

/// A folder's stored color, parsed. Anything unparseable (no
/// color set, a hand-edited database) falls back to the default
/// tint.
pub(super) fn folder_color_of(f: &Value) -> Option<egui::Color32> {
    parse_folder_hex(&s(f, "color"))
}

/// Parse a "#RRGGBB" hex string (the FOLDER_COLORS storage form).
pub(super) fn parse_folder_hex(hex: &str) -> Option<egui::Color32> {
    let hex = hex.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(hex.get(0..2)?, 16).ok()?;
    let g = u8::from_str_radix(hex.get(2..4)?, 16).ok()?;
    let b = u8::from_str_radix(hex.get(4..6)?, 16).ok()?;
    Some(egui::Color32::from_rgb(r, g, b))
}

/// Card tag rows (user ruling 2026-11-30, withdrawing the
/// 2026-11-25 unit_kind_tag presentation rule): #6 cards and
/// the insert-order overlay show the page count 「{n} 页」 as
/// the only page-count expression — no 单页/模块 type tag,
/// no folder name, no maintainer on the card (the folder name
/// already heads the wall section; the maintainer field itself
/// is unchanged and still drives the Mine-card check).

/// Status chips: the prototype's semantic pairs (fg over its *-soft
/// bg; gray = --muted on --panel2).
pub const CHIP_GREEN_FG: egui::Color32 = egui::Color32::from_rgb(0x3F, 0xAE, 0x74);
pub const CHIP_GREEN_BG: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0x3F, 0xAE, 0x74, 38);
pub const CHIP_ORANGE_FG: egui::Color32 = egui::Color32::from_rgb(0xE0, 0x91, 0x3A);
pub const CHIP_ORANGE_BG: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0xE0, 0x91, 0x3A, 36);
pub const CHIP_BLUE_BG: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0x5B, 0x8C, 0xFF, 41);
/// Review-mark chips (user ruling 2026-12-04): the 机翻 /
/// 需复核 pair — a violet deliberately apart from the
/// language chips (blue), the missing-translation family
/// (orange / red) and the governance states (green / gray),
/// so a review reminder never reads as any of those. Like
/// CHIP_RED_BG below it is not routed through palette_color
/// (no arm matches it): the pair passes through in both
/// themes.
pub const CHIP_VIOLET_FG: egui::Color32 = egui::Color32::from_rgb(0x8B, 0x7C, 0xE8);
pub const CHIP_VIOLET_BG: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0x8B, 0x7C, 0xE8, 41);
pub const CHIP_GRAY_FG: egui::Color32 = TEXT_WEAK;
pub const CHIP_GRAY_BG: egui::Color32 = egui::Color32::from_rgb(0x1D, 0x1D, 0x23);
/// Missing-translation chip fill (user ruling 2026-12-03): a
/// solid bright red, deliberately outside the soft-tint chip
/// family — the 缺译 family on #20.1.1 entry cards must catch
/// the eye at a glance, paired with white text. Not routed
/// through palette_color's light-theme table (no arm matches
/// this value): the same red serves both themes.
pub const CHIP_RED_BG: egui::Color32 = egui::Color32::from_rgb(0xDC, 0x26, 0x26);
/// Danger pair — the prototype's --rose / --rose-soft.
pub const ROSE: egui::Color32 = egui::Color32::from_rgb(0xFF, 0x72, 0x76);
pub const ROSE_SOFT_BG: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0xF2, 0x55, 0x5A, 36);
/// Accent-soft fill (prototype --accent-soft — the same value as
/// SEL_BG): the .show-seg selected state and accent-tinted fills.
pub const ACCENT_SOFT: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0x2F, 0x6B, 0xF5, 41);
/// Badge Bad tone: the prototype's --rose over its soft pair
/// (identical values to ROSE / ROSE_SOFT_BG above).
pub const BADGE_BAD_FG: egui::Color32 = ROSE;
pub const BADGE_BAD_BG: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(0xF2, 0x55, 0x5A, 36);
/// Solid danger button fill with white text.
pub const DANGER_BG: egui::Color32 = egui::Color32::from_rgb(0xB9, 0x1C, 0x1C);


pub(super) fn apply_modern_style(ctx: &egui::Context) {
    let light = LIGHT_THEME.get();
    ctx.set_theme(if light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    let mut style = (*ctx.global_style()).clone();
    let mut v = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    v.panel_fill = palette_color(CHROME);
    v.window_fill = palette_color(CARD_BG);
    // egui's default window stroke is gray-60 (#3C3C3C) — brighter
    // than anything the framework draws; windows, popups and menus
    // all take it. Press it to the separator tier (#26262B).
    v.window_stroke = egui::Stroke::new(1.0, palette_color(SEPARATOR));
    // extreme_bg serves as the text-field fill: inset #1A1A1A, darker
    // than panels and cards alike, no stroke (spec §1).
    v.extreme_bg_color = palette_color(FIELD_BG);
    v.faint_bg_color = palette_color(CHROME);
    // Text selection: the prototype accent's hue (the prototype sets
    // no ::selection rule, so the framework's alpha 90 is kept); the
    // selection stroke doubles as the focused text field's outline,
    // so it carries the accent.
    v.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(0x2F, 0x6B, 0xF5, 90);
    v.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    v.hyperlink_color = palette_color(ACCENT_DEEP);
    v.warn_fg_color = palette_color(CHIP_ORANGE_FG);
    v.error_fg_color = palette_color(ROSE);
    let foreground = palette_color(TEXT_MAIN);
    v.override_text_color = Some(foreground);
    v.weak_text_color = Some(palette_color(TEXT_FAINT));
    // Windows/dialogs: the prototype's dialog cascade resolves to
    // 10px (18px → 14px → 10px rules of equal specificity, last wins).
    v.window_corner_radius = egui::CornerRadius::same(10);
    // Leave a narrow gutter around the inset menu rows.
    v.menu_corner_radius = egui::CornerRadius::same(8);
    style.spacing.menu_margin = egui::Margin::same(6);
    // Shadows live only on windows/popups: the prototype's single
    // --shadow token (0 14px 34px rgba(0,0,0,.5)); cards and chrome
    // layer by brightness + border alone.
    let shadow = if light {
        egui::Color32::from_rgba_unmultiplied(20, 25, 40, 26)
    } else {
        egui::Color32::from_black_alpha(128)
    };
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 14],
        blur: 34,
        spread: 0,
        color: shadow,
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: shadow,
    };
    // Widget-level corner radius 6 across the board: the prototype's
    // final tightening layer puts every control (.btn, inputs, .tree
    // button, seg containers, chips) at 6px. egui has a single widget
    // radius, so the remaining tiers (dialog 10, toast 8, badge 4,
    // slide 4, pills 999) live at call sites.
    let r = egui::CornerRadius::same(6);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
        w.fg_stroke.color = foreground;
    }
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, palette_color(SEPARATOR));
    // State ladder (prototype, skin layer §5): buttons/fields rest
    // on --panel2 with a 1px --line2 border; button hover steps to
    // --panel3 (.btn:hover), weak/ghost hover to --panel2 (.tree
    // button:hover); pressed/open sit on --panel3. State colors
    // apply instantly — no color tweening anywhere.
    v.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = palette_color(BTN_BG);
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, palette_color(FIELD_BORDER));
    v.widgets.hovered.weak_bg_fill = palette_color(HOVER_BG);
    v.widgets.hovered.bg_fill = palette_color(PRESSED_BG);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, palette_color(FIELD_BORDER));
    v.widgets.active.weak_bg_fill = palette_color(PRESSED_BG);
    v.widgets.active.bg_fill = palette_color(PRESSED_BG);
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0, palette_color(FIELD_BORDER));
    v.widgets.open.weak_bg_fill = palette_color(HOVER_BG);
    v.widgets.open.bg_fill = palette_color(PRESSED_BG);
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0, palette_color(FIELD_BORDER));
    style.visuals = v;
    use egui::{FontFamily, FontId, TextStyle};
    // Type ladder (prototype): body copy 13.5px (the skin layer's
    // body rule), controls 12.5 (.btn), small 11, page titles
    // 17–19 (crumb 18).
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(12.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0, FontFamily::Monospace),
    );
    style.spacing.item_spacing = egui::vec2(8.0, 5.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    // Product floor (§8): desktop hit targets stay ≈28–30 high.
    style.spacing.interact_size.y = 28.0;
    // Motion (spec §4): the family's whole character is 0.2s linear for
    // structural animation and instant state-color changes; set the
    // duration explicitly (the fork default is already 0.2/linear) and
    // take figcraft's 0.4s tooltip delay.
    style.animation_time = 0.2;
    style.interaction.tooltip_delay = 0.4;
    // Scroll bars float thin and quiet instead of egui's solid gray rail;
    // the boards show no visible bar at rest.
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 10.0,
        // The prototype's scrollbar: 10px bar, --panel3 thumb with a
        // 3px transparent border — a ≈4px visible core, 99px radius.
        floating_width: 4.0,
        foreground_color: false,
        dormant_background_opacity: 0.0,
        dormant_handle_opacity: 0.5,
        active_handle_opacity: 0.8,
        // No scroll fade (user ruling 2026-11-30): the fork's
        // default fade veils scrolled content under a 20px band
        // of the canvas' own color at the viewport edge, which
        // reads as a same-color cover layer swallowing the
        // content; the prototype has no such veil — content
        // clips cleanly at the viewport edge instead. strength
        // 0 disables it for every ScrollArea (the fork reads
        // only this global spacing value; there is no
        // per-area switch).
        fade: egui::style::ScrollFadeStyle {
            strength: 0.0,
            ..Default::default()
        },
        ..Default::default()
    };
    style.spacing.indent = 10.0;
    // Dialog bodies take the prototype's .modal-body padding (20px).
    style.spacing.window_margin = egui::Margin::same(20);
    ctx.set_global_style(style);
    // Wheel amplitude (user report 2026-12-24: content pages scroll
    // unsmoothly, amplitude wants adjusting). The fork default is
    // 40 pt per line; Windows reports one wheel notch as 3 lines
    // (system setting), so a notch jumped 120 pt — half a card —
    // with the smoothing tail quantised by the idle frame cadence
    // (see the repaint pump in main.rs `ui`). 32 pt/line makes a
    // notch ≈96 pt, in line with desktop browsers, and applies to
    // every ScrollArea at once (card walls, lists, trees) because
    // it lives in the global input options, not per area.
    ctx.options_mut(|o| o.input_options.line_scroll_speed = 32.0);
}
