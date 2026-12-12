use super::*;

// UnitState：详情页打开期间的全部会话状态。

pub(crate) struct UnitState {
    pub(crate) unit_id: String,
    pub(crate) detail: Value,
    /// Canonical face (phase-4 line D): when the opened unit
    /// is a canonical module, this snapshot is the body's
    /// whole data source and every #31 read/write goes
    /// through the canonical routes; `detail` then only
    /// carries the synthesized header payload. None on
    /// old-model frames.
    pub(crate) canonical: Option<CanonicalUnit>,
    /// The entry policy carried in by the opening path (see
    /// EntryPolicyView); survives detail reloads, which mutate
    /// this state in place.
    pub(crate) entry_policy: Option<EntryPolicyView>,
    /// Header meta inline edit: (field, draft text) while the
    /// title or the intro is being edited in place.
    pub(crate) meta_edit: Option<(MetaField, String)>,
    pub(crate) meta_edit_focus: bool,
    /// Set by the frame's own close actions （返回 / 删除模块）;
    /// the dispatcher pops instead of putting the frame back.
    pub(crate) closed: bool,
}

impl UnitState {
    pub(crate) fn new(unit_id: &str, detail: Value) -> Self {
        Self {
            unit_id: unit_id.to_string(),
            detail,
            canonical: None,
            entry_policy: None,
            meta_edit: None,
            meta_edit_focus: false,
            closed: false,
        }
    }

}

