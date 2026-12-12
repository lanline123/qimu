//! 导出组装：墙 / 索引 / 单元三路导出的字节生成与批量导出步进。

use crate::*;
use super::*;

impl App {
    /// Display-ordered deck items for the showroom walls'
    /// effective selection (user rulings 2026-12-02: #10
    /// first, the sibling zones the same day): the wall's
    /// own display order first (sr_wall_order — zone-aware
    /// for all / plaza / inbox / groups; the library zone
    /// keeps per-group orders at its click sites by design
    /// and has no single wall order, so its selection runs
    /// in selection order), selected ids the wall no
    /// longer renders keep their selection order at the tail
    /// (the sequencing bar_view_target's wall arms use).
    pub(crate) fn wall_export_decks(&self) -> Vec<Value> {
        let targets = self.showroom.targets();
        if targets.is_empty() {
            return Vec::new();
        }
        let mut ordered: Vec<String> = Vec::new();
        for id in self.sr_wall_order() {
            if targets.contains(&id) && !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        for id in &targets {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        ordered
            .iter()
            .filter_map(|id| self.wall_export_deck_item(id))
            .collect()
    }

    /// Resolve one showroom wall selection id to the deck item
    /// the export chains consume: a real deck item when one
    /// carries the id; otherwise the merged wall's winning
    /// record is a share (inbox / groups), whose
    /// corresponding deck is its item_id — the export then
    /// addresses that deck (the local assembly misses, the
    /// server path serves it, or the file fails honestly in
    /// the batch summary).
    fn wall_export_deck_item(&self, sel_id: &str) -> Option<Value> {
        if let Some(item) = self.find_showroom_item(sel_id) {
            return Some(item);
        }
        let rec = self.sr_resolve_item(sel_id)?;
        let item_id = s(&rec, "item_id");
        if item_id.is_empty() {
            return None;
        }
        let mut item = rec;
        item["id"] = json!(item_id);
        Some(item)
    }

    /// The wall-selection export behind the bar's two
    /// export buttons (user ruling 2026-12-02): one target
    /// runs the standing single-export flow (its own save
    /// dialog); several first pick ONE directory, then
    /// every target lands there under its own name —
    /// same-named files (already on disk, or earlier in
    /// this batch) take the dedupe suffix （2）, （3）, …
    /// the library's own reimport naming.
    pub(crate) fn wall_export(&mut self, items: Vec<WallExportItem>, kind: &'static str) {
        if self.export_batch.is_some() {
            return;
        }
        if items.len() == 1 {
            match (items.into_iter().next().unwrap(), kind) {
                (WallExportItem::Deck(item), "pptx") => self.export_showroom_pptx(&item),
                (WallExportItem::Deck(item), _) => {
                    self.export_showroom_pdf(&item, "slides", None)
                }
            }
            return;
        }
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let ext = if kind == "pptx" { "pptx" } else { "pdf" };
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut queue: std::collections::VecDeque<(WallExportItem, std::path::PathBuf)> =
            std::collections::VecDeque::new();
        for item in items {
            let stem = sanitize_export_stem(&item.label());
            let mut file_name = format!("{stem}.{ext}");
            let mut n = 2;
            while used.contains(&file_name) || dir.join(&file_name).exists() {
                file_name = format!("{stem}（{n}）.{ext}");
                n += 1;
            }
            used.insert(file_name.clone());
            queue.push_back((item, dir.join(file_name)));
        }
        let total = queue.len();
        self.export_batch = Some(ExportBatch {
            kind,
            dir,
            queue,
            total,
            done: 0,
            failed: Vec::new(),
        });
    }

    /// One step of a running wall batch export: submit the
    /// next queued file's production as a TM flight (async
    /// P3); its landing writes the file and reports progress
    /// in the bar's message (`finish_batch_step` in
    /// produce.rs — the summary discipline is unchanged:
    /// one file's failure never stops the rest, user ruling
    /// 2026-12-02). Runs at the head of deckbar_actions; a
    /// step whose predecessor is still in flight waits.
    pub(crate) fn export_batch_step(&mut self) {
        if self
            .produce_ctx
            .values()
            .any(|c| matches!(c, ProduceCtx::BatchStep { .. }))
        {
            return;
        }
        let (kind, next) = match &mut self.export_batch {
            Some(batch) => (batch.kind, batch.queue.pop_front()),
            None => return,
        };
        let Some((item, dest)) = next else {
            return;
        };
        let label = item.label();
        let job = match (&item, kind) {
            (WallExportItem::Deck(deck), "pptx") => ProduceJob::DeckPptx {
                item_id: s(deck, "id"),
            },
            (WallExportItem::Deck(deck), _) => ProduceJob::DeckPdf {
                item_id: s(deck, "id"),
            },
        };
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceBatchStep,
            "batch-step",
            job,
            ProduceCtx::BatchStep { item, dest },
        ) {
            self.finish_batch_step(label, Err(f.into_string()));
        }
    }

    /// One canonical version's deck bytes through the
    /// local material channel (line WC): the same
    /// assembly the canonical show seat feeds the hosted
    /// views — the export seats on #31, the #30 wall and
    /// the #105 canonical light spend it for the whole
    /// version they present.
    pub(crate) fn canon_version_deck_bytes(
        &self,
        version_id: &str,
    ) -> Result<Vec<u8>, String> {
        match self.local.as_ref().and_then(|l| {
            l.assemble_product_material_deck("module_version", version_id)
        }) {
            Some(Ok((bytes, _))) => Ok(bytes),
            Some(Err(e)) => Err(e),
            None => Err(tr("本地库未打开").to_string()),
        }
    }

    /// Several canonical versions concatenated into one
    /// deck (line WC): the #30 wall's multi-module export
    /// keeps the wall export's one-file caliber (the
    /// legacy wall30 path concatenated its units the same
    /// way) — each version's material deck is split to
    /// single-page packages and the sequence reassembled,
    /// the craft the share seat's page picking spends.
    pub(crate) fn canon_versions_deck_bytes(
        &self,
        version_ids: &[String],
    ) -> Result<Vec<u8>, String> {
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for version_id in version_ids {
            let bytes = self.canon_version_deck_bytes(version_id)?;
            let package = qimu_core::pptx::Package::load(&bytes)
                .map_err(|e| format!("读取演示失败：{e}"))?;
            let count = qimu_core::pptx::slides(&package)
                .map_err(|e| format!("读取演示失败：{e}"))?
                .len();
            for slot in 0..count {
                singles.push(
                    qimu_core::pptx::split_one(&package, slot)
                        .map_err(|e| format!("拆分页面失败：{e}"))?,
                );
            }
        }
        if singles.is_empty() {
            return Err(tr("没有可导出的页面").to_string());
        }
        let assembled = qimu_core::assemble::assemble(&singles)
            .map_err(|e| format!("组装演示失败：{e}"))?;
        assembled.to_bytes().map_err(|e| format!("{e}"))
    }

    /// Picked pages of one canonical version (line XT-4,
    /// the G8 subset assembly): the version's material deck
    /// split at the picked slots — the presented language
    /// group's page order — and reassembled, the
    /// canon_versions_deck_bytes craft narrowed to a slot
    /// list. Speaker notes ride the material deck's own
    /// slides, so nothing is written back. The share seat's
    /// ModulePages subject spends this (line XT-4); the
    /// #31 export seat's picked-refs branch (gap G8)
    /// spends the same helper.
    pub(crate) fn canon_version_subset_bytes(
        &self,
        version_id: &str,
        slots: &[usize],
    ) -> Result<Vec<u8>, String> {
        if slots.is_empty() {
            return Err(tr("没有可导出的页面").to_string());
        }
        let bytes = self.canon_version_deck_bytes(version_id)?;
        let package = qimu_core::pptx::Package::load(&bytes)
            .map_err(|e| format!("读取演示失败：{e}"))?;
        let count = qimu_core::pptx::slides(&package)
            .map_err(|e| format!("读取演示失败：{e}"))?
            .len();
        let mut singles = Vec::with_capacity(slots.len());
        for &slot in slots {
            if slot >= count {
                return Err(format!("无法提取第 {} 页", slot + 1));
            }
            singles.push(
                qimu_core::pptx::split_one(&package, slot)
                    .map_err(|e| format!("拆分页面失败：{e}"))?,
            );
        }
        let assembled = qimu_core::assemble::assemble(&singles)
            .map_err(|e| format!("组装演示失败：{e}"))?;
        assembled.to_bytes().map_err(|e| format!("{e}"))
    }

    /// Write already-acquired deck bytes out as a PPTX
    /// (line WC): the save dialog and write the in-process
    /// landing of the bar's PDF seat performs after its
    /// render (produce.rs) — the canonical export seats
    /// hold their bytes synchronously, so the dialog and
    /// the write are the whole flight.
    /// Returns true only when the file was actually
    /// written (line YQ: the canonical export ledger's
    /// trace keys on this — a cancelled dialog or a failed
    /// write leaves no record).
    pub(crate) fn export_canon_bytes_pptx(&mut self, bytes: &[u8], stem: &str) -> bool {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&format!("{stem}.pptx"))
            .add_filter("PowerPoint", &["pptx"])
            .save_file()
        else {
            return false;
        };
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                self.msg = format!("{} {}", tr("已保存"), path.display());
                true
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("保存文件失败"));
                false
            }
        }
    }

    /// Write one landed index export into the canonical
    /// export ledger (line YQ, timing line YZ): call only
    /// after the file is actually on disk — the PPTX seat
    /// after its synchronous write, the PDF landing after
    /// its write, the raster fallback after its write. A
    /// merely accepted render job or a cancelled save dialog
    /// never reaches here, so a cancelled export leaves no
    /// record.
    pub(crate) fn record_canon_export(
        &mut self,
        index_id: &str,
        kind: &str,
        stem: &str,
        byte_count: i64,
    ) {
        if let Some(body) = Self::canon_export_ledger_body(kind, stem, byte_count, true) {
            let _ = self.call_work(
                "POST",
                &format!("/v1/module-indexes/{index_id}/exports"),
                Some(body),
            );
        }
    }

    /// Line YZ: the export ledger's write gate, as a pure
    /// decision — a record exists only for a file that
    /// actually landed on disk. `landed` is true for the
    /// PPTX seat's synchronous write and for the PDF
    /// landing's write; a merely accepted PDF render job
    /// and a cancelled save dialog both pass false and
    /// write nothing.
    pub(crate) fn canon_export_ledger_body(
        kind: &str,
        stem: &str,
        byte_count: i64,
        landed: bool,
    ) -> Option<Value> {
        if !landed {
            return None;
        }
        Some(json!({
            "kind": kind,
            "file_name": format!("{stem}.{kind}"),
            "byte_count": byte_count,
        }))
    }

    /// Render already-acquired deck bytes out as a PDF
    /// (line WC): the showroom PDF seat's flight verbatim
    /// — the local render job whose landing runs the save
    /// dialog and the text-layer honesty (a text-loss
    /// report raises the raster-fallback confirm there).
    /// Returns true when the render job was accepted.
    /// The export ledger does NOT record here (line YZ):
    /// `ledger` rides the production ctx to the landing,
    /// which records only after the file is actually
    /// written — a cancelled save dialog leaves no record,
    /// the PPTX seat's caliber. A rejected job leaves no
    /// record either.
    pub(crate) fn export_canon_bytes_pdf(
        &mut self,
        bytes: Vec<u8>,
        stem: &str,
        ledger: Option<(String, i64)>,
    ) -> bool {
        match self.submit_produce(
            RemoteKind::ProduceShowroomPdf,
            &format!("canon-pdf:{stem}"),
            ProduceJob::ShowroomPdfRender {
                deck: bytes,
                form: "slides".to_string(),
                page: None,
                text_layer: true,
            },
            ProduceCtx::ShowroomPdfRender {
                stem: stem.to_string(),
                text_layer: true,
                form: "slides".to_string(),
                page: None,
                ledger,
            },
        ) {
            Ok(_) => true,
            Err(f) => {
                self.msg = format!("{}：{}", tr("导出 PDF 失败"), f.into_string());
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_ledger_records_only_a_landed_file() {
        // Line YZ: the PDF record used to be written when
        // the render job was accepted — a cancelled save
        // dialog still left a record for a file that never
        // existed. The gate is the file actually landing:
        // acceptance and cancellation write nothing.
        assert!(App::canon_export_ledger_body("pdf", "索引", 123, false).is_none());
        assert!(App::canon_export_ledger_body("pptx", "索引", 123, false).is_none());
        // A landed write records, with the landed kind,
        // file name and source byte count.
        assert_eq!(
            App::canon_export_ledger_body("pdf", "索引", 123, true).unwrap(),
            json!({ "kind": "pdf", "file_name": "索引.pdf", "byte_count": 123 })
        );
        assert_eq!(
            App::canon_export_ledger_body("pptx", "索引", 456, true).unwrap(),
            json!({ "kind": "pptx", "file_name": "索引.pptx", "byte_count": 456 })
        );
    }
}
