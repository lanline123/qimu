//! Four upload intents (line B3b, 我方新增): when a local
//! module or one of its versions is submitted to the
//! organization, the submitter says what the landing should
//! mean for the enterprise module library — mint a new
//! enterprise module, update an existing one, land an
//! independent copy that tracks nothing, or reference the
//! standing standard module instead of duplicating it.
//!
//! This module is the shared seat: the intent vocabulary,
//! its wire spellings, the existing-module selector and the
//! adapter parameters the submission body carries. The
//! server-side discrimination (which landing each intent
//! produces) is line B3's source-mapping work; until it
//! lands, the parameters pass through the submission door
//! verbatim (`upload_intent`, plus `target_module_id` for
//! the two intents that name an existing module) and the
//! landing keeps today's behaviour — a new enterprise
//! module per package module, reused by source identity
//! once B3's mapping is in. Nothing here invents a second
//! submission road: the choice rides the one dialog, the
//! one package and the one review chain.

use serde_json::{json, Value};

/// What a module/version submission means for the
/// enterprise module library. The wire spellings are the
/// adapter contract with the server's submission door;
/// they are frozen here so the dialog, the body builder
/// and the server validator read one table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum UploadIntent {
    /// 新建企业模块: the package becomes a new enterprise
    /// module of its own.
    NewEnterpriseModule,
    /// 更新已有: the package is a new revision of the
    /// named existing enterprise module.
    UpdateExistingModule,
    /// 独立副本: the package lands as a standalone copy —
    /// no source tracking, later submissions of the same
    /// local module do not update it.
    IndependentCopy,
    /// 引用标准模块: do not duplicate content — point at
    /// the named standing standard module.
    ReferenceStandardModule,
}

impl UploadIntent {
    pub(crate) const ALL: [UploadIntent; 4] = [
        UploadIntent::NewEnterpriseModule,
        UploadIntent::UpdateExistingModule,
        UploadIntent::IndependentCopy,
        UploadIntent::ReferenceStandardModule,
    ];

    pub(crate) fn wire(self) -> &'static str {
        match self {
            UploadIntent::NewEnterpriseModule => "new_enterprise_module",
            UploadIntent::UpdateExistingModule => "update_existing_module",
            UploadIntent::IndependentCopy => "independent_copy",
            UploadIntent::ReferenceStandardModule => "reference_standard_module",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            UploadIntent::NewEnterpriseModule => "新建企业模块",
            UploadIntent::UpdateExistingModule => "更新已有模块",
            UploadIntent::IndependentCopy => "独立副本",
            UploadIntent::ReferenceStandardModule => "引用标准模块",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            UploadIntent::NewEnterpriseModule => "作为一个新的企业模块落地",
            UploadIntent::UpdateExistingModule => "作为所选企业模块的新版本落地",
            UploadIntent::IndependentCopy => "落地为独立副本，不与来源保持更新关系",
            UploadIntent::ReferenceStandardModule => "不复制内容，直接引用所选标准模块",
        }
    }

    /// The two intents that name an existing enterprise
    /// module through the selector.
    pub(crate) fn needs_existing_module(self) -> bool {
        matches!(
            self,
            UploadIntent::UpdateExistingModule
                | UploadIntent::ReferenceStandardModule
        )
    }
}

/// One dialog's upload-intent draft: the picked intent,
/// the existing module it names (id + the name the
/// selector showed, kept so a reopened dialog still reads
/// honestly), the selector's candidates as read when the
/// dialog armed, and the selector's search draft.
/// Candidates are a snapshot — the server re-validates the
/// target at landing; a stale pick surfaces as the
/// server's refusal, never a silent re-target.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct UploadIntentChoice {
    pub(crate) intent: UploadIntent,
    pub(crate) existing_module_id: String,
    pub(crate) existing_module_name: String,
    pub(crate) candidates: Vec<(String, String)>,
    /// False when the candidate read failed (offline / not
    /// signed in): the selector then says so instead of
    /// claiming the organization has no modules.
    pub(crate) candidates_loaded: bool,
    pub(crate) search: String,
}

impl UploadIntentChoice {
    pub(crate) fn new(candidates: Vec<(String, String)>, candidates_loaded: bool) -> Self {
        UploadIntentChoice {
            intent: UploadIntent::NewEnterpriseModule,
            existing_module_id: String::new(),
            existing_module_name: String::new(),
            candidates,
            candidates_loaded,
            search: String::new(),
        }
    }

    /// Why this choice cannot be submitted yet, in the
    /// words the dialog shows. `None` = submittable.
    pub(crate) fn block_reason(&self) -> Option<&'static str> {
        if self.intent.needs_existing_module() && self.existing_module_id.is_empty() {
            Some("请先选择已有的企业模块")
        } else {
            None
        }
    }

    /// The adapter parameters for the submission body:
    /// the intent always rides; the target module rides
    /// only for the intents that name one (a stale pick
    /// left over from another intent never leaks onto the
    /// wire).
    pub(crate) fn adapter_params(&self) -> Vec<(&'static str, Value)> {
        let mut params = vec![("upload_intent", json!(self.intent.wire()))];
        if self.intent.needs_existing_module() && !self.existing_module_id.is_empty() {
            params.push(("target_module_id", json!(self.existing_module_id)));
        }
        params
    }
}

/// The shared four-choice picker plus existing-module
/// selector, in the submission panel's own idiom
/// (selectable rows, title · hint). Every face that arms
/// a module/version submission renders this one seat; the
/// search draft filters candidates by name substring.
pub(crate) fn upload_intent_picker(ui: &mut egui::Ui, choice: &mut UploadIntentChoice) {
    ui.label("上传方式");
    for intent in UploadIntent::ALL {
        if ui
            .selectable_label(
                choice.intent == intent,
                format!("{} · {}", intent.label(), intent.hint()),
            )
            .clicked()
        {
            choice.intent = intent;
        }
    }
    if !choice.intent.needs_existing_module() {
        return;
    }
    ui.add_space(4.0);
    ui.label("选择已有的企业模块");
    if !choice.candidates_loaded {
        ui.label("未能读取组织模块列表（离线或未登录），此方式暂不可选。");
        return;
    }
    if choice.candidates.is_empty() {
        ui.label("组织里还没有可选择的企业模块。");
        return;
    }
    ui.add(
        egui::TextEdit::singleline(&mut choice.search)
            .hint_text("按名称筛选")
            .desired_width(320.0),
    );
    let needle = choice.search.trim().to_lowercase();
    let mut shown = 0usize;
    for (id, name) in &choice.candidates {
        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
            continue;
        }
        shown += 1;
        if ui
            .selectable_label(choice.existing_module_id == *id, name.as_str())
            .clicked()
        {
            choice.existing_module_id = id.clone();
            choice.existing_module_name = name.clone();
        }
    }
    if shown == 0 {
        ui.label("没有名称匹配的企业模块。");
    }
    if let Some(reason) = choice.block_reason() {
        ui.label(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates() -> Vec<(String, String)> {
        vec![
            ("mod-1".to_string(), "标准封面".to_string()),
            ("mod-2".to_string(), "标准目录".to_string()),
        ]
    }

    #[test]
    fn four_intents_have_stable_wire_spellings() {
        let wires: Vec<&str> = UploadIntent::ALL.iter().map(|i| i.wire()).collect();
        assert_eq!(
            wires,
            [
                "new_enterprise_module",
                "update_existing_module",
                "independent_copy",
                "reference_standard_module",
            ]
        );
        assert!(!UploadIntent::NewEnterpriseModule.needs_existing_module());
        assert!(UploadIntent::UpdateExistingModule.needs_existing_module());
        assert!(!UploadIntent::IndependentCopy.needs_existing_module());
        assert!(UploadIntent::ReferenceStandardModule.needs_existing_module());
    }

    #[test]
    fn adapter_params_carry_intent_and_only_a_named_target() {
        let mut choice = UploadIntentChoice::new(candidates(), true);
        // Default: new enterprise module, no target.
        assert_eq!(
            choice.adapter_params(),
            vec![("upload_intent", json!("new_enterprise_module"))]
        );
        assert_eq!(choice.block_reason(), None);

        // Update without a pick is blocked and targetless.
        choice.intent = UploadIntent::UpdateExistingModule;
        assert_eq!(choice.block_reason(), Some("请先选择已有的企业模块"));
        assert_eq!(
            choice.adapter_params(),
            vec![("upload_intent", json!("update_existing_module"))]
        );

        // Picked: the target rides.
        choice.existing_module_id = "mod-2".to_string();
        choice.existing_module_name = "标准目录".to_string();
        assert_eq!(choice.block_reason(), None);
        assert_eq!(
            choice.adapter_params(),
            vec![
                ("upload_intent", json!("update_existing_module")),
                ("target_module_id", json!("mod-2")),
            ]
        );

        // Switching to independent copy drops the stale
        // target from the wire instead of leaking it.
        choice.intent = UploadIntent::IndependentCopy;
        assert_eq!(
            choice.adapter_params(),
            vec![("upload_intent", json!("independent_copy"))]
        );

        // Reference names its standard module the same way.
        choice.intent = UploadIntent::ReferenceStandardModule;
        assert_eq!(
            choice.adapter_params(),
            vec![
                ("upload_intent", json!("reference_standard_module")),
                ("target_module_id", json!("mod-2")),
            ]
        );
    }
}
