use super::*;
use qimu_core::module_model::ModuleReferences;
use std::sync::Arc;

impl App {
    /// Drop the reference snapshot; the next reader re-queries.
    /// Called from `changed()` and from every mutating
    /// `call_work`, which together cover the client-initiated
    /// reference changes (module/index/show writes all ride
    /// one of those two seats).
    pub(crate) fn invalidate_refs_cache(&self) {
        *self.content.refs_cache.borrow_mut() = None;
    }

    // A single snapshot for the whole wall, including all visible
    // cards. No TTL: invalidation (above) is the only expiry, so
    // per-card per-frame chip reads are a borrow + Arc clone.
    pub(crate) fn reference_snapshot(&mut self) -> Result<Arc<ModuleReferences>, String> {
        if let Some(refs) = self.content.refs_cache.borrow().as_ref() {
            return Ok(refs.clone());
        }
        let local = self.local.as_ref().ok_or_else(|| tr("本地库未打开").to_string())?;
        let refs = Arc::new(local.lock_timed("module_references").module_references()?);
        *self.content.refs_cache.borrow_mut() = Some(refs.clone());
        Ok(refs)
    }

    /// The missing module names for one index/show, or None
    /// when the verdict is UNKNOWN: the snapshot read failed,
    /// or a show stands outside the local reference map (an
    /// organization show, or a frozen-with-manifest show the
    /// map excludes) and its live row carries no
    /// `missing_modules` verdict. Unknown is never "none
    /// missing" — callers that gate on this must fail closed.
    /// A frozen show WITHOUT a manifest stays in the map
    /// (kind-2 rows are only excluded once a manifest owns
    /// the bytes), so its missing set is read here directly.
    pub(crate) fn missing_names_known(&mut self, id: &str, show: bool) -> Option<Vec<String>> {
        let refs = self.reference_snapshot().ok()?;
        let rows = if show { &refs.shows } else { &refs.indexes };
        if show && !rows.contains_key(id) {
            let item = self.showroom_live.iter().find(|item| s(item, "id") == id)?;
            let names = item["missing_modules"].as_array()?;
            return Some(names.iter()
                .filter_map(|name| name.as_str().map(str::to_owned)).collect());
        }
        Some(rows.get(id).into_iter().flat_map(|(_, ids)| ids.iter())
            .filter_map(|mid| refs.missing.get(mid).cloned()).collect())
    }

    /// Display form: an unknown verdict paints no chip (the
    /// gate below is where unknown must not pass).
    pub(crate) fn missing_names(&mut self, id: &str, show: bool) -> Vec<String> {
        self.missing_names_known(id, show).unwrap_or_default()
    }

    pub(crate) fn missing_chip(&mut self, ui: &mut egui::Ui, id: &str, show: bool) {
        let names = self.missing_names(id, show);
        if !names.is_empty() {
            ui.label(egui::RichText::new(craft_i18n::fmt(
                    tr("缺失 {n} 个模块"), &[("n", &names.len().to_string())]))
                .size(11.5).strong().color(egui::Color32::from_rgb(223, 123, 25)))
                .on_hover_text(names.join("、"));
        }
    }

    pub(crate) fn showroom_skip_allowed(&mut self, id: &str) -> bool {
        // Known-empty is the only fast path. A known-missing
        // or UNKNOWN verdict (snapshot failure, no live-row
        // verdict) reads the presentation itself — its
        // `missing_modules` is the ground truth for the
        // language selection and effective published board —
        // and an unreadable presentation fails closed instead
        // of letting an empty name list pass as "none missing".
        let known = self.missing_names_known(id, true);
        match &known {
            Some(names) if names.is_empty() => return true,
            None if self.showroom_item_is_legacy(id) => {
                // A legacy (non-canonical) deck is self-contained
                // bytes with no module references to be missing.
                return true;
            }
            _ => {}
        }
        let lang = self.presentation_language(id);
        let path = crate::canon_present::presentation_path(id, &lang);
        let presentation = self.call_work("GET", &path, None)
            .and_then(|v| crate::canon_present::presentation_from_detail(&v).map(|(_, p)| p));
        match presentation {
            Ok(p) => self.confirm_skip(&p.missing_modules, p.page_count()),
            Err(e) => {
                self.say(if known.is_some() {
                    craft_i18n::fmt(tr("无法读取演示：{e}"), &[("e", &e)])
                } else {
                    craft_i18n::fmt(tr("无法确认缺失模块，已取消放映：{e}"), &[("e", &e)])
                });
                false
            }
        }
    }

    /// Whether a showroom row this client holds is a legacy
    /// deck (no canonical anchor, hence no module references).
    fn showroom_item_is_legacy(&self, id: &str) -> bool {
        self.local_showroom.iter().chain(self.showroom_live.iter())
            .find(|item| s(item, "id") == id)
            .is_some_and(|item| !showroom_is_canon(item))
    }

    pub(crate) fn confirm_skip(&mut self, names: &[String], pages: usize) -> bool {
        if pages==0 {self.say(tr("没有可放映的页面，请恢复或替换缺失模块").to_string());return false}
        if !names.is_empty(){self.msg=craft_i18n::fmt(tr("放映已跳过 {n} 个不可用模块"),&[("n",&names.len().to_string())])}
        true
    }

    pub(crate) fn confirm_partial_export(&mut self,id:&str,show:bool)->bool{
        let names=if show && id.contains('@'){
            let Some(row)=self.find_showroom_item(id) else{
                self.msg=tr("无法确认该历史版本的缺失模块，已取消导出").into();return false};
            let Some(pres)=self.canon_item_presentation(&row) else{
                self.msg=tr("无法确认该历史版本的缺失模块，已取消导出").into();return false};
            pres.missing_modules
        }else{self.missing_names(id,show)};
        if names.is_empty(){return true}
        if show{
            if let Some(item)=self.find_showroom_item(id){
                if self.canon_item_presentation(&item).is_some_and(|p|p.page_count()==0){
                    self.msg=tr("没有可导出的页面").into();return false
                }
            }
        }
        rfd::MessageDialog::new().set_title(tr("导出前检查"))
            .set_description(craft_i18n::fmt(tr("以下模块不可用：{names}。跳过并导出其余内容？"),&[("names",&names.join("、"))]))
            .set_buttons(rfd::MessageButtons::OkCancel).show()==rfd::MessageDialogResult::Ok
    }

    pub(crate) fn restore_missing_module(&mut self, id: &str) {
        match self.call_work("POST", &format!("/v1/modules/{id}/restore"), None) {
            Ok(_) => {
                self.trash.loaded = false;
                self.changed(Change::Trash);
                self.changed(Change::LocalWork);
                self.say(tr("已恢复模块及其引用").to_string());
            }
            Err(e) => self.say(craft_i18n::fmt(tr("恢复失败：{e}"), &[("e", &e)])),
        }
    }
}
