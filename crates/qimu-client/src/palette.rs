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
/// the only page-count expression — no 单页/内容块 type tag,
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
pub const CHIP_GRAY_FG: egui::Color32 = TEXT_WEAK;
pub const CHIP_GRAY_BG: egui::Color32 = egui::Color32::from_rgb(0x1D, 0x1D, 0x23);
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
