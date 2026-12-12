use super::*;

// 块只读助手：新建/粘贴建块/字节发布已随 R0 抽到 crate 根
// unit_create.rs（中性安家）；旧墙的两个只读助手随退役批2
// 删除（读的是将被删的旧缓存），此处只剩
// version_fragment_bytes。

impl App {
    // ---------------- PPT clipboard (PPT 剪贴板) ----------------
    //
    // The clipboard holds ONE fragment .pptx on disk plus a JSON
    // sidecar. Host interop goes through the bridge both ways:
    // capture (already shipped) reads slides the running host
    // (PowerPoint or WPS) put on the system clipboard; publish
    // (qimu-bridge) lets the host itself render the fragment onto
    // the system clipboard, because its slide format is a private
    // serialization. Copy/cut always fill the in-app clipboard;
    // the host leg is best-effort and the status message says
    // honestly whether it happened.

    pub(crate) fn version_fragment_bytes(&mut self, vid: &str) -> Result<Vec<u8>, String> {
        let resp = self
            .call_work("GET", &format!("/v1/versions/{vid}/fragment"), None)
            .map_err(|e| format!("{e}"))?;
        let data = resp
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or("服务器未返回片段数据")?;
        b64d(data).map_err(|_| "片段数据损坏".to_string())
    }

}
