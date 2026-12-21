use super::*;
use qimu_core::module_model::ModuleReferences;
use std::sync::Arc;

impl App {
    // A single snapshot for the whole wall, including all visible cards.
    pub(crate) fn reference_snapshot(&mut self) -> Result<Arc<ModuleReferences>, String> {
        if let Some((at, refs)) = &self.content.refs_cache {
            if at.elapsed().as_secs() < 3 { return Ok(refs.clone()); }
        }
        let local = self.local.as_ref().ok_or("本地库未打开")?;
        let refs = Arc::new(local.lock_timed("module_references").module_references()?);
        self.content.refs_cache = Some((std::time::Instant::now(), refs.clone()));
        Ok(refs)
    }

    pub(crate) fn missing_names(&mut self, id: &str, show: bool) -> Vec<String> {
        let Ok(refs) = self.reference_snapshot() else { return Vec::new() };
        let rows = if show { &refs.shows } else { &refs.indexes };
        if show && !rows.contains_key(id) {
            return self.showroom_live.iter().find(|item| s(item, "id") == id)
                .and_then(|item| item["missing_modules"].as_array()).into_iter()
                .flatten().filter_map(|name| name.as_str().map(str::to_owned)).collect();
        }
        rows.get(id).into_iter().flat_map(|(_, ids)| ids.iter())
            .filter_map(|mid| refs.missing.get(mid).cloned()).collect()
    }

    pub(crate) fn missing_chip(&mut self, ui: &mut egui::Ui, id: &str, show: bool) {
        let names = self.missing_names(id, show);
        if !names.is_empty() {
            ui.label(egui::RichText::new(format!("缺失 {} 个模块", names.len()))
                .size(11.5).strong().color(egui::Color32::from_rgb(223, 123, 25)))
                .on_hover_text(names.join("、"));
        }
    }

    pub(crate) fn showroom_skip_allowed(&mut self, id: &str) -> bool {
        // Use the actual language selection and effective published board.
        // Do not fall through to the network if the local deck is entirely missing.
        let names = self.missing_names(id, true);
        if names.is_empty() { return true; }
        let lang = self.presentation_language(id);
        let path = crate::canon_present::presentation_path(id, &lang);
        let presentation = self.call_work("GET", &path, None)
            .and_then(|v| crate::canon_present::presentation_from_detail(&v).map(|(_, p)| p));
        match presentation {
            Ok(p) => self.confirm_skip(&p.missing_modules, p.page_count() as usize),
            Err(e) => {
                self.say(format!("无法读取演示：{e}"));
                false
            }
        }
    }

    pub(crate) fn confirm_skip(&mut self, names: &[String], pages: usize) -> bool {
        if names.is_empty() { return true; }
        if pages == 0 {
            self.say("没有可放映的页面，请恢复或替换缺失模块".to_string());
            return false;
        }
        let result = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("放映前检查")
            .set_description(format!("缺失 {} 个模块\n{}\n\n跳过这些模块，继续放映其余 {pages} 页？\n取消后可在索引中恢复、替换或移除引用。",
                names.len(), names.join("、")))
            .set_buttons(rfd::MessageButtons::OkCancelCustom("跳过并放映".into(), "取消".into()))
            .show();
        matches!(result, rfd::MessageDialogResult::Ok)
            || matches!(result, rfd::MessageDialogResult::Custom(ref label) if label == "跳过并放映")
    }

    pub(crate) fn restore_missing_module(&mut self, id: &str) {
        match self.call_work("POST", &format!("/v1/modules/{id}/restore"), None) {
            Ok(_) => {
                self.trash.loaded = false;
                self.changed(Change::Trash);
                self.changed(Change::LocalWork);
                self.say("已恢复模块及其引用".to_string());
            }
            Err(e) => self.say(format!("恢复失败：{e}")),
        }
    }
}
