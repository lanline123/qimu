//! System-font installation for the client shell.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

pub(super) fn install_system_fonts(ctx: &egui::Context) {
    use egui::epaint::text::{FallbackRequest, FontProvider};
    use egui::{FontDefinitions, FontFamily};
    use std::sync::Arc;

    let provider = Arc::new(egui_system_font_provider::SystemFontProvider::new());
    // Perf P1 stage marks: provider construction vs the
    // per-family face queries below (each may enumerate
    // the system font database) vs the install itself.
    crate::startup_mark("fonts_provider");
    let mut fonts = FontDefinitions::default();
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let face = if family == FontFamily::Proportional {
            system_ui_font()
        } else {
            None
        }
        .or_else(|| {
            let font = provider.font_for(&FallbackRequest {
                cluster: "A",
                family: &family,
            })?;
            Some((font.name, font.data))
        });
        let Some((name, data)) = face else {
            // Keep this family's framework defaults if the system has no usable font.
            continue;
        };
        fonts.font_data.insert(name.clone(), Arc::new(data));
        // Resolve Chinese before the first layout so the initial frame
        // does not depend on a later fallback request and repaint.
        let mut chain = vec![name];
        if let Some(cjk) = provider.font_for(&FallbackRequest { cluster: "幕", family: &family }) {
            if !chain.contains(&cjk.name) {
                chain.push(cjk.name.clone());
                fonts.font_data.entry(cjk.name).or_insert_with(|| Arc::new(cjk.data));
            }
        }
        chain.push("egui-icons".into());
        fonts.families.insert(family, chain);
    }
    crate::startup_mark("fonts_faces");
    fonts
        .font_data
        .retain(|name, _| fonts.families.values().any(|chain| chain.contains(name)));
    ctx.set_fonts(fonts);
    ctx.add_font_provider(provider);
}

pub(super) fn system_ui_font() -> Option<(String, egui::FontData)> {
    use fontique::{
        Collection, CollectionOptions, GenericFamily, QueryFamily, QueryStatus, SourceCache,
    };

    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let mut sources = SourceCache::default();
    let mut query = collection.query(&mut sources);
    query.set_families([QueryFamily::Generic(GenericFamily::SystemUi)]);
    let mut face = None;
    query.matches_with(|font| {
        if font.charmap().and_then(|map| map.map('A')).is_none() {
            return QueryStatus::Continue;
        }
        let (bytes, _) = font.blob.clone().into_raw_parts();
        face = Some((
            "system-ui".into(),
            egui::FontData::from_blob(bytes, font.index),
        ));
        QueryStatus::Stop
    });
    face
}
