use super::*;

/// The server's 404 message, verbatim — the local face surfaces
/// the same string the REST path puts in the `error` field.
pub(super) const NOT_FOUND: &str = "不存在";

/// Sentinel for "the local face does not own this call" inside
/// the dispatcher closure — a control-character prefix makes a
/// collision with a real core error message impossible. Raised
/// only from inside a matched arm whose target object this
/// library does not hold (DispatchOutcome::NotHeld — the REST
/// fallthrough for organization/server objects, line E).
/// Shared by dispatch.rs and module_model.rs: one sentinel,
/// one conversion seat in dispatch_impl.
pub(super) const UNHANDLED: &str = "\u{0}qimu-local-unhandled";

/// A string field of a request body (`None` when absent or not a
/// string).
pub(super) fn str_field(body: &Value, key: &str) -> Option<String> {
    body.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

/// A nullable string field: JSON null and absence both read as
/// `None`, a string as `Some`.
pub(super) fn opt_str_field<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key).and_then(|v| v.as_str())
}

/// A boolean field of a request body (`false` when absent or
/// not a boolean) — the import arms' `per_page` plan flag
/// reads through this, so a body that never names it keeps
/// the standing import behavior.
pub(super) fn bool_field(body: &Value, key: &str) -> bool {
    body.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Decode a base64 body field, with the server handler's error
/// wording.
pub(super) fn b64_field(body: &Value, key: &str) -> Result<Vec<u8>, String> {
    let s = str_field(body, key).unwrap_or_default();
    crate::b64d(&s).map_err(|e| format!("base64 解码失败: {e}"))
}
