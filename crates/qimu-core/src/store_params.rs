//! 产品参数库（我方新增，2026-12-19 B/C 批 C 线第一切片）：
//! 参数实体与绑定记录的存储面。
//!
//! 参数实体：一行一个可维护的产品参数——名称 / 值 / 单位 /
//! 所属产品（NULL = 全局参数）/ 维护人 / 创建与更新时间。
//! 绑定记录：参数与「它出现在哪里」的登记，分两类：
//! - `page`：页面文本位置——页实体 ID + 文本片段锚点
//!   （anchor_text 是绑定时页面上含该参数值的原文片段，
//!   人工确认后才登记；自动发现与变更影响报告是后续切片，
//!   不在本模块）。
//! - `material`：产品材料引用——材料 ID + 材料类别
//!   （word / excel / other，由材料文件名/类别归一）+
//!   定位说明（locator，如「第 3 页规格表」/「Sheet1!B5」）。
//!   Word/Excel 材料只登记引用关系，本软件不自动改写
//!   Office 文件——参数变更后由人按绑定清单去改原件，
//!   UI 必须明示这一点。
//!
//! 表以增量迁移方式加入（store.rs SCHEMA 的
//! CREATE TABLE IF NOT EXISTS）：旧库打开即补表，不删数据。

use crate::auth::{new_id, now_ms};
use crate::store::{db_err, SResult, Store};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// 一行参数实体。`product_id` 为 None = 全局参数。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamRec {
    pub id: String,
    pub name: String,
    pub value: String,
    pub unit: String,
    pub product_id: Option<String>,
    /// 所属产品名（列表面回填；全局参数为空串）。
    #[serde(default)]
    pub product_name: String,
    pub maintainer: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// 已登记绑定数（列表面回填）。
    #[serde(default)]
    pub binding_count: i64,
}

/// 一行绑定记录。`kind` = "page" | "material"；page 类用
/// page_id + anchor_text，material 类用 material_id +
/// material_kind + locator，其余字段为空串。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamBindingRec {
    pub id: String,
    pub param_id: String,
    pub kind: String,
    pub page_id: String,
    /// 页标题（列表面回填；页已不存在时为空串）。
    #[serde(default)]
    pub page_title: String,
    pub anchor_text: String,
    pub material_id: String,
    /// 材料标题（列表面回填；材料已不存在时为空串）。
    #[serde(default)]
    pub material_title: String,
    /// "word" | "excel" | "other"（登记时归一，见
    /// `material_kind_of`）。
    pub material_kind: String,
    pub locator: String,
    pub note: String,
    pub created_by: String,
    pub created_ms: i64,
}

/// 材料类别归一：按材料 kind 与标题/路径的扩展名判定
/// Word / Excel / 其他。只用于绑定登记的分类展示，不
/// 打开 Office 文件本身。
pub fn material_kind_of(kind: &str, title: &str, path: &str) -> &'static str {
    let lower = format!("{kind} {title} {path}").to_lowercase();
    if lower.contains(".docx")
        || lower.contains(".doc")
        || lower.contains("word")
        || kind == "doc"
    {
        "word"
    } else if lower.contains(".xlsx")
        || lower.contains(".xls")
        || lower.contains("excel")
        || kind == "sheet"
    {
        "excel"
    } else {
        "other"
    }
}

const PARAM_COLS: &str = "p.id, p.name, p.value, p.unit, p.product_id, \
    COALESCE(pr.name, ''), p.maintainer, p.created_ms, p.updated_ms, \
    (SELECT COUNT(*) FROM param_bindings b WHERE b.param_id = p.id)";

fn row_to_param(row: &rusqlite::Row<'_>) -> rusqlite::Result<ParamRec> {
    Ok(ParamRec {
        id: row.get(0)?,
        name: row.get(1)?,
        value: row.get(2)?,
        unit: row.get(3)?,
        product_id: row.get(4)?,
        product_name: row.get(5)?,
        maintainer: row.get(6)?,
        created_ms: row.get(7)?,
        updated_ms: row.get(8)?,
        binding_count: row.get(9)?,
    })
}

const BINDING_COLS: &str = "b.id, b.param_id, b.kind, b.page_id, \
    COALESCE(pg.title, ''), b.anchor_text, b.material_id, \
    COALESCE(m.title, ''), b.material_kind, b.locator, b.note, \
    b.created_by, b.created_ms";

fn row_to_binding(row: &rusqlite::Row<'_>) -> rusqlite::Result<ParamBindingRec> {
    Ok(ParamBindingRec {
        id: row.get(0)?,
        param_id: row.get(1)?,
        kind: row.get(2)?,
        page_id: row.get(3)?,
        page_title: row.get(4)?,
        anchor_text: row.get(5)?,
        material_id: row.get(6)?,
        material_title: row.get(7)?,
        material_kind: row.get(8)?,
        locator: row.get(9)?,
        note: row.get(10)?,
        created_by: row.get(11)?,
        created_ms: row.get(12)?,
    })
}

impl Store {
    fn param_exists(&self, id: &str) -> SResult<bool> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM product_params WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    fn validate_param_fields(
        &self,
        name: &str,
        value: &str,
        product_id: Option<&str>,
    ) -> SResult<()> {
        if name.trim().is_empty() {
            return Err("参数名称不能为空".into());
        }
        if value.trim().is_empty() {
            return Err("参数值不能为空".into());
        }
        if let Some(pid) = product_id {
            let n: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM products WHERE id=?1",
                    params![pid],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if n == 0 {
                return Err("所属产品不存在".into());
            }
        }
        Ok(())
    }

    /// 新建参数。`product_id` 为 None = 全局参数。
    pub fn create_param(
        &self,
        name: &str,
        value: &str,
        unit: &str,
        product_id: Option<&str>,
        maintainer: &str,
    ) -> SResult<ParamRec> {
        self.validate_param_fields(name, value, product_id)?;
        let id = new_id("prm");
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO product_params(id, name, value, unit, product_id, maintainer, created_ms, updated_ms) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![
                    id,
                    name.trim(),
                    value.trim(),
                    unit.trim(),
                    product_id,
                    maintainer.trim(),
                    now
                ],
            )
            .map_err(db_err)?;
        self.get_param(&id)?
            .ok_or_else(|| "参数创建后读不回".to_string())
    }

    pub fn get_param(&self, id: &str) -> SResult<Option<ParamRec>> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {PARAM_COLS} FROM product_params p \
                     LEFT JOIN products pr ON pr.id = p.product_id WHERE p.id=?1"
                ),
                params![id],
                row_to_param,
            )
            .optional()
            .map_err(db_err)
    }

    /// 全部参数：全局在前，其后按产品名、参数名排序。
    pub fn list_params(&self) -> SResult<Vec<ParamRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {PARAM_COLS} FROM product_params p \
                 LEFT JOIN products pr ON pr.id = p.product_id \
                 ORDER BY (p.product_id IS NOT NULL), COALESCE(pr.name, ''), p.name, p.created_ms"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], row_to_param)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// 改参数（含改值）。本切片只落新值并刷新维护人/更新
    /// 时间；变更影响报告是后续切片，不在此处计算。
    pub fn update_param(
        &self,
        id: &str,
        name: &str,
        value: &str,
        unit: &str,
        product_id: Option<&str>,
        maintainer: &str,
    ) -> SResult<ParamRec> {
        self.validate_param_fields(name, value, product_id)?;
        let n = self
            .conn
            .execute(
                "UPDATE product_params SET name=?2, value=?3, unit=?4, product_id=?5, \
                 maintainer=?6, updated_ms=?7 WHERE id=?1",
                params![
                    id,
                    name.trim(),
                    value.trim(),
                    unit.trim(),
                    product_id,
                    maintainer.trim(),
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("参数不存在".into());
        }
        self.get_param(id)?
            .ok_or_else(|| "参数更新后读不回".to_string())
    }

    /// 删参数，其绑定记录一并删除（同一事务语义：先删
    /// 绑定再删参数，任一失败整体报错由调用方重试）。
    pub fn delete_param(&self, id: &str) -> SResult<bool> {
        if !self.param_exists(id)? {
            return Ok(false);
        }
        self.conn
            .execute("DELETE FROM param_bindings WHERE param_id=?1", params![id])
            .map_err(db_err)?;
        let n = self
            .conn
            .execute("DELETE FROM product_params WHERE id=?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }

    /// 登记一条页面文本绑定：页实体 ID + 原文片段锚点。
    /// 锚点不能为空——没有原文片段的绑定无法定位，拒绝
    /// 登记而不是存一条指不到位置的记录。
    pub fn create_param_page_binding(
        &self,
        param_id: &str,
        page_id: &str,
        anchor_text: &str,
        note: &str,
        created_by: &str,
    ) -> SResult<ParamBindingRec> {
        if !self.param_exists(param_id)? {
            return Err("参数不存在".into());
        }
        if anchor_text.trim().is_empty() {
            return Err("文本片段锚点不能为空".into());
        }
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM module_pages WHERE id=?1",
                params![page_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("页面不存在".into());
        }
        // 同参数同页同锚点重复登记视为同一条，直接返回既有。
        if let Some(existing) = self.find_binding(param_id, "page", page_id, anchor_text.trim())? {
            return Ok(existing);
        }
        let id = new_id("pmb");
        self.conn
            .execute(
                "INSERT INTO param_bindings(id, param_id, kind, page_id, anchor_text, note, created_by, created_ms) \
                 VALUES(?1, ?2, 'page', ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    param_id,
                    page_id,
                    anchor_text.trim(),
                    note.trim(),
                    created_by.trim(),
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        self.get_binding(&id)?
            .ok_or_else(|| "绑定创建后读不回".to_string())
    }

    /// 登记一条材料引用绑定（Word/Excel/其他材料）。
    /// 只登记引用与定位说明，不打开、不改写 Office 文件。
    pub fn create_param_material_binding(
        &self,
        param_id: &str,
        material_id: &str,
        locator: &str,
        note: &str,
        created_by: &str,
    ) -> SResult<ParamBindingRec> {
        if !self.param_exists(param_id)? {
            return Err("参数不存在".into());
        }
        let mat: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT kind, title, path FROM product_materials WHERE id=?1",
                params![material_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((kind, title, path)) = mat else {
            return Err("材料不存在".into());
        };
        if let Some(existing) =
            self.find_binding(param_id, "material", material_id, locator.trim())?
        {
            return Ok(existing);
        }
        let id = new_id("pmb");
        self.conn
            .execute(
                "INSERT INTO param_bindings(id, param_id, kind, material_id, material_kind, locator, note, created_by, created_ms) \
                 VALUES(?1, ?2, 'material', ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    param_id,
                    material_id,
                    material_kind_of(&kind, &title, &path),
                    locator.trim(),
                    note.trim(),
                    created_by.trim(),
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        self.get_binding(&id)?
            .ok_or_else(|| "绑定创建后读不回".to_string())
    }

    fn find_binding(
        &self,
        param_id: &str,
        kind: &str,
        target_id: &str,
        anchor_or_locator: &str,
    ) -> SResult<Option<ParamBindingRec>> {
        let (target_col, anchor_col) = if kind == "page" {
            ("page_id", "anchor_text")
        } else {
            ("material_id", "locator")
        };
        self.conn
            .query_row(
                &format!(
                    "SELECT {BINDING_COLS} FROM param_bindings b \
                     LEFT JOIN module_pages pg ON pg.id = b.page_id \
                     LEFT JOIN product_materials m ON m.id = b.material_id \
                     WHERE b.param_id=?1 AND b.kind=?2 AND b.{target_col}=?3 AND b.{anchor_col}=?4"
                ),
                params![param_id, kind, target_id, anchor_or_locator],
                row_to_binding,
            )
            .optional()
            .map_err(db_err)
    }

    pub fn get_binding(&self, id: &str) -> SResult<Option<ParamBindingRec>> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {BINDING_COLS} FROM param_bindings b \
                     LEFT JOIN module_pages pg ON pg.id = b.page_id \
                     LEFT JOIN product_materials m ON m.id = b.material_id \
                     WHERE b.id=?1"
                ),
                params![id],
                row_to_binding,
            )
            .optional()
            .map_err(db_err)
    }

    /// 一个参数的全部绑定：页面绑定在前，材料绑定在后，
    /// 各按登记时间排序。
    pub fn list_param_bindings(&self, param_id: &str) -> SResult<Vec<ParamBindingRec>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {BINDING_COLS} FROM param_bindings b \
                 LEFT JOIN module_pages pg ON pg.id = b.page_id \
                 LEFT JOIN product_materials m ON m.id = b.material_id \
                 WHERE b.param_id=?1 \
                 ORDER BY (b.kind != 'page'), b.created_ms, b.id"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![param_id], row_to_binding)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// 页面绑定表单的页候选：按标题/描述/讲稿子串匹配
    /// （空查询 = 最近更新的页），上限 50。只回 ID 与
    /// 标题供人工挑选登记，不做参数值自动发现（后续切片）。
    pub fn list_param_page_candidates(
        &self,
        query: &str,
    ) -> SResult<Vec<(String, String)>> {
        let needle = query.trim().to_lowercase();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT p.id, p.title, p.description, COALESCE(c.notes_text, '') \
                 FROM module_pages p \
                 LEFT JOIN module_page_contents c ON c.page_id = p.id \
                 ORDER BY p.updated_ms DESC, p.id LIMIT 2000",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .filter(|(_, title, desc, notes)| {
                needle.is_empty()
                    || title.to_lowercase().contains(&needle)
                    || desc.to_lowercase().contains(&needle)
                    || notes.to_lowercase().contains(&needle)
            })
            .take(50)
            .map(|(id, title, _, _)| (id, title))
            .collect())
    }

    pub fn delete_param_binding(&self, id: &str) -> SResult<bool> {
        let n = self
            .conn
            .execute("DELETE FROM param_bindings WHERE id=?1", params![id])
            .map_err(db_err)?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn store() -> (Store, std::path::PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-params-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (store, root)
    }

    fn seed_page(store: &Store, id: &str, title: &str) {
        store
            .conn
            .execute(
                "INSERT INTO module_pages(id, title) VALUES(?1, ?2)",
                params![id, title],
            )
            .unwrap();
    }

    #[test]
    fn param_crud_global_and_product_scoped() {
        let (store, root) = store();
        let product = store
            .create_product("储能柜", "", "personal", "owner", None)
            .unwrap();
        let global = store
            .create_param("额定电压", "400", "V", None, "代广富")
            .unwrap();
        assert!(global.product_id.is_none());
        assert_eq!(global.binding_count, 0);
        let scoped = store
            .create_param("容量", "215", "kWh", Some(&product.id), "代广富")
            .unwrap();
        assert_eq!(scoped.product_name, "储能柜");

        // 全局在前。
        let list = store.list_params().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, global.id);
        assert_eq!(list[1].id, scoped.id);

        let updated = store
            .update_param(&scoped.id, "容量", "232", "kWh", Some(&product.id), "李工")
            .unwrap();
        assert_eq!(updated.value, "232");
        assert_eq!(updated.maintainer, "李工");
        assert!(updated.updated_ms >= scoped.updated_ms);

        // 校验：空名/空值/不存在的产品都拒绝。
        assert!(store.create_param(" ", "1", "", None, "x").is_err());
        assert!(store.create_param("x", " ", "", None, "x").is_err());
        assert!(store
            .create_param("x", "1", "", Some("prd-missing"), "x")
            .is_err());
        assert!(store
            .update_param("prm-missing", "x", "1", "", None, "x")
            .is_err());

        assert!(store.delete_param(&global.id).unwrap());
        assert!(!store.delete_param(&global.id).unwrap());
        assert_eq!(store.list_params().unwrap().len(), 1);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bindings_page_and_material_with_dedup_and_cascade() {
        let (store, root) = store();
        let product = store
            .create_product("储能柜", "", "personal", "owner", None)
            .unwrap();
        let param = store
            .create_param("容量", "215", "kWh", Some(&product.id), "代广富")
            .unwrap();
        seed_page(&store, "page-1", "规格页");
        store
            .conn
            .execute(
                "INSERT INTO product_materials(id, product_id, kind, title, path) \
                 VALUES('mat-1', ?1, 'file', '规格书.docx', ''), \
                        ('mat-2', ?1, 'file', '报价表.xlsx', '')",
                params![product.id],
            )
            .unwrap();

        let page_b = store
            .create_param_page_binding(&param.id, "page-1", "容量 215 kWh", "", "代广富")
            .unwrap();
        assert_eq!(page_b.kind, "page");
        assert_eq!(page_b.page_title, "规格页");
        // 重复登记返回同一条，不新增。
        let again = store
            .create_param_page_binding(&param.id, "page-1", "容量 215 kWh", "", "代广富")
            .unwrap();
        assert_eq!(again.id, page_b.id);

        let word_b = store
            .create_param_material_binding(&param.id, "mat-1", "第 3 页规格表", "", "代广富")
            .unwrap();
        assert_eq!(word_b.material_kind, "word");
        assert_eq!(word_b.material_title, "规格书.docx");
        let excel_b = store
            .create_param_material_binding(&param.id, "mat-2", "Sheet1!B5", "", "代广富")
            .unwrap();
        assert_eq!(excel_b.material_kind, "excel");

        let list = store.list_param_bindings(&param.id).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].kind, "page");
        assert_eq!(store.get_param(&param.id).unwrap().unwrap().binding_count, 3);

        // 校验：空锚点、不存在的页/材料/参数都拒绝。
        assert!(store
            .create_param_page_binding(&param.id, "page-1", " ", "", "x")
            .is_err());
        assert!(store
            .create_param_page_binding(&param.id, "page-x", "215 kWh", "", "x")
            .is_err());
        assert!(store
            .create_param_material_binding(&param.id, "mat-x", "", "", "x")
            .is_err());
        assert!(store
            .create_param_page_binding("prm-x", "page-1", "215 kWh", "", "x")
            .is_err());

        assert!(store.delete_param_binding(&excel_b.id).unwrap());
        assert_eq!(store.list_param_bindings(&param.id).unwrap().len(), 2);

        // 删参数连带删绑定。
        assert!(store.delete_param(&param.id).unwrap());
        assert!(store.list_param_bindings(&param.id).unwrap().is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn material_kind_classification() {
        assert_eq!(material_kind_of("file", "a.DOCX", ""), "word");
        assert_eq!(material_kind_of("file", "b", "x/y.xls"), "excel");
        assert_eq!(material_kind_of("sheet", "报价", ""), "excel");
        assert_eq!(material_kind_of("image", "外观.png", ""), "other");
    }
}
