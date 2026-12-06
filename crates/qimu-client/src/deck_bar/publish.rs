//! 提交：提交索引到本地演示厅。

use crate::*;
use super::*;

impl App {
    /// 提交到演示 (user ruling 2026-11-27): the shared LOCAL
    /// submit action — the top index toolbar's Push button runs
    /// it for its target set.
    /// Each target is pinned into this library's own showroom
    /// list （本地演示） through LocalStore; no network, no
    /// login. Failures name their index and do not stop the
    /// rest; the summary reports the split. An empty target
    /// set prompts — the buttons stay clickable throughout
    /// (button-state standard).
    pub(crate) fn submit_indexes_to_local_showroom(
        &mut self,
        targets: &[(String, String)],
    ) {
        if targets.is_empty() {
            self.msg = "请先选择要提交的索引".into();
            return;
        }
        let mut ok = 0usize;
        let mut failed: Vec<String> = Vec::new();
        {
            let Some(local) = &self.local else {
                self.msg = "本地库未打开，无法提交到演示".into();
                return;
            };
            for (id, name) in targets {
                match local.submit_index_to_local_showroom(id) {
                    Ok(_) => ok += 1,
                    Err(e) => failed.push(format!("「{name}」{e}")),
                }
            }
        }
        if ok > 0 {
            self.refresh_local();
        }
        if failed.is_empty() {
            if targets.len() == 1 {
                self.msg = format!("已提交到演示：{}（本地演示）", targets[0].1);
            } else {
                self.msg = format!("已提交 {ok} 个索引到演示（本地演示）");
            }
        } else if ok == 0 {
            self.msg = format!("提交到演示失败：{}", failed.join("；"));
        } else {
            self.msg = format!(
                "已提交 {ok}/{} 个索引到演示；失败：{}",
                targets.len(),
                failed.join("；")
            );
        }
    }

}
