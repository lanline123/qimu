//! Products: product, product-folder and material CRUD
//! (product module phase 1).

use crate::auth::{new_id, now_ms};
use crate::store::*;
use rusqlite::params;

/// The canonical product material reference kinds for
/// ppt materials (line SR2-a): `module_index` (ref_id =
/// a canonical module index id) and `module_version`
/// (ref_id = a canonical module version id), beside the
/// legacy forms `deck` (ref_id = a showroom entry id)
/// and `index` (ref_id = a legacy index id). The
/// materials table is an open (ref_kind, ref_id) shape,
/// so the canonical forms need no schema change; legacy
/// rows are never rewritten or migrated, and every
/// reader keeps recognizing all four forms.
pub const PRODUCT_REF_MODULE_INDEX: &str = "module_index";
pub const PRODUCT_REF_MODULE_VERSION: &str = "module_version";
/// A published showroom item referenced directly as a
/// product material (line C-demo, 我方新增): ref_id is
/// the showroom entry id, the row copies nothing of the
/// deck — presentation re-reads the item's canonical
/// anchor on every read, so a re-published / re-pinned
/// demo is followed, and a demo that leaves `live`
/// (down / rejected / trashed / deleted) resolves to
/// an empty sequence wearing the invalid-reference
/// status instead of silently presenting stale pages.
pub const PRODUCT_REF_SHOWROOM: &str = "showroom";

/// File materials (video / PDF / Word / Excel / 3D / photo)
/// travel by blob, not by machine path (product snapshot
/// line, 2026-12-15): the `path` column carries
/// `blob:<sha256>:<file_name>` once the file's bytes
/// stand in the content-addressed store — the same
/// posture the cover image's `img:<hash>` already
/// takes. A plain filesystem path is the legacy form:
/// it still opens on the machine that wrote it, and a
/// snapshot assembly that can read it ingests it into
/// the blob store and rewrites the row. Link materials
/// keep their URL verbatim and intro materials their
/// body; neither ever becomes a blob.
pub fn product_material_is_file_kind(kind: &str) -> bool {
    matches!(
        kind,
        "pdf" | "video" | "word" | "excel" | "model3d" | "photo"
    )
}

/// A photo material's standard-card cover reference
/// (line C, product photo album): one photo material
/// is one row whose `path` carries the blob form, and
/// its card cover is that same blob named in the
/// cover image's `img:<hash>` form — the standard
/// card's cover slot already paints that form, so a
/// photo card needs no second thumbnail channel. The
/// product's own cover stays the single 16:9
/// `cover_ref`; photo materials never write it. None
/// for the legacy filesystem-path form (its card
/// keeps the glyph, its open still works).
pub fn product_photo_cover_ref(path: &str) -> Option<String> {
    product_material_blob_ref(path).map(|(hash, _)| format!("img:{hash}"))
}

/// Parse the blob form of a file material's path:
/// (content hash, original file name). None for the
/// legacy filesystem-path form.
pub fn product_material_blob_ref(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("blob:")?;
    let (hash, name) = rest.split_once(':')?;
    if hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Some((
            hash.to_string(),
            if name.is_empty() {
                "material.bin".to_string()
            } else {
                name.to_string()
            },
        ))
    } else {
        None
    }
}

/// The blob form for one stored file. The name is the
/// original file name only (never a directory): it is
/// what the receiving side materializes and opens.
pub fn product_material_blob_path(hash: &str, file_name: &str) -> String {
    let name = std::path::Path::new(file_name)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "material.bin".to_string());
    format!("blob:{hash}:{name}")
}

/// The confined form of a legacy path-form material path:
/// the canonicalized path when it stays inside the
/// canonicalized store root, else None. The one seat both
/// the server's material-file endpoint and the server
/// snapshot assembly read (Q1 audit fix-forward: confining
/// only the file endpoint left the snapshot manifest
/// ingesting any server-readable path a material row
/// named, and handing the bytes to share recipients).
pub fn confined_legacy_material_path(
    root: &std::path::Path,
    path: &str,
) -> Option<std::path::PathBuf> {
    let root = root.canonicalize().ok()?;
    let candidate = std::path::Path::new(path).canonicalize().ok()?;
    candidate.starts_with(&root).then_some(candidate)
}

/// What a file material's card shows as its standing
/// name: the original file name for the blob form,
/// the path itself for the legacy form.
pub fn product_material_display_path(path: &str) -> String {
    match product_material_blob_ref(path) {
        Some((_, name)) => name,
        None => path.to_string(),
    }
}

/// The blob hash a product cover image names
/// (`img:<hash>`, user ruling 2026-12-13), or None for
/// the version form / no cover. Line T4 (server material
/// tree): the one parse the server cover channel, the
/// snapshot assembly and the client's cover landing all
/// read, so a dispatched product's image distributes by
/// the same content hash the local form already names.
pub fn product_cover_image_hash(cover_ref: &str) -> Option<&str> {
    let hash = cover_ref.strip_prefix("img:")?;
    if hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Some(hash)
    } else {
        None
    }
}

/// One page of a canonical product material's presentation
/// sequence (see `Store::product_material_pages`): the
/// shared page entity the resolution landed on, the
/// reference that carries it, and the version + language
/// the resolution landed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductMaterialPage {
    pub version_id: String,
    pub language: String,
    pub reference_id: String,
    pub page_id: String,
}

/// One canonical material's presentation facts at one
/// requested language (line SR2-b): the cover version —
/// the first page's version in the resolved sequence,
/// the "解析首项" every upper face presents by — the
/// language that first page actually landed in, whether
/// EVERY page landed in the requested language (a false
/// here is the fallback case the faces mark 缺译), the
/// review mark standing on the cover version (the mark
/// lives on the version alone; this face only borrows
/// its display, user ruling 2026-12-04 22:38), and the
/// languages the material can present at all (the set
/// the product face's language probe unions in).
/// One broken material reference found by
/// `Store::product_material_issues` (cross-library
/// snapshot line, 2026-12-19): the material row stands
/// in the list but what it points at does not open in
/// THIS library — the classic cross-computer landing,
/// where a PPT row kept the source library's index /
/// version id and the deck imported beside it under
/// fresh local ids nothing pointed at. `repairable`
/// says the row still carries its deck blob (the
/// `path` blob form), so `repair_product_materials`
/// can rebuild a local reference from it; without the
/// blob the issue is report-only until the product is
/// re-claimed / re-cached from its source.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProductMaterialIssue {
    pub material_id: String,
    pub title: String,
    pub kind: String,
    pub ref_kind: String,
    pub ref_id: String,
    pub reason: String,
    pub repairable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductMaterialPresentation {
    pub cover_version_id: String,
    pub landed_language: String,
    pub page_count: usize,
    pub all_in_language: bool,
    pub mark_source: Option<String>,
    pub languages: Vec<String>,
    /// For a showroom-reference material (line C-demo):
    /// the referenced demo's standing status — "live"
    /// while it presents, otherwise the reason it does
    /// not ("down" / "pending_dept" / "pending_admin" /
    /// "rejected" / "missing" / "legacy_anchor"). Empty
    /// for the other canonical forms. The faces wear
    /// any non-live value as the 引用已失效 hint.
    pub ref_status: String,
    /// The referenced demo's CURRENT title (showroom
    /// form only; empty otherwise): the reference
    /// follows the demo's rename / re-publish retitle,
    /// the material row's own title stays the add-time
    /// snapshot the other forms present by.
    pub ref_title: String,
}

impl Store {
    // ---------------- products (product module phase 1) ----------------

    fn row_to_product(r: &rusqlite::Row) -> rusqlite::Result<ProductRec> {
        Ok(ProductRec {
            id: r.get(0)?,
            name: r.get(1)?,
            intro: r.get(2)?,
            cover_ref: r.get(3)?,
            origin: r.get(4)?,
            owner_id: r.get(5)?,
            folder_id: r.get(6)?,
            created_ms: r.get(7)?,
            updated_ms: r.get(8)?,
            sort: r.get(9)?,
            status: r.get(10)?,
        })
    }

    pub fn create_product(
        &self,
        name: &str,
        intro: &str,
        origin: &str,
        owner_id: &str,
        folder_id: Option<&str>,
    ) -> SResult<ProductRec> {
        let id = new_id("prd");
        let sort: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(sort),0)+1 FROM products", [], |r| {
                r.get(0)
            })
            .map_err(db_err)?;
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO products(id, name, intro, cover_ref, origin, owner_id, folder_id, created_ms, updated_ms, sort) VALUES(?1,?2,?3,'',?4,?5,?6,?7,?7,?8)",
                params![id, name, intro, origin, owner_id, folder_id, now, sort],
            )
            .map_err(db_err)?;
        self.get_product(&id)
    }

    pub fn get_product(&self, id: &str) -> SResult<ProductRec> {
        self.conn
            .query_row(
                "SELECT id, name, intro, cover_ref, origin, owner_id, folder_id, created_ms, updated_ms, sort, status FROM products WHERE id=?1",
                params![id],
                Self::row_to_product,
            )
            .map_err(db_err)
    }

    /// Every product row in the store, wall order. Visibility
    /// is the caller's business (owner / origin / share funnel
    /// — see product_access); this is the raw list both faces
    /// filter from.
    pub fn list_products(&self) -> SResult<Vec<ProductRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, intro, cover_ref, origin, owner_id, folder_id, created_ms, updated_ms, sort, status FROM products ORDER BY sort, created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_product)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        // A product in the trash (a deleted local/cached
        // copy) hides from every list until restored.
        let trashed = self.trashed_ids("product")?;
        Ok(rows
            .into_iter()
            .filter(|p| !trashed.contains(&p.id))
            .collect())
    }

    /// Field patch for a product header: absent fields keep
    /// their values; folder_id keeps the double-option
    /// semantics (absent = keep, null = clear, string = set).
    pub fn update_product(
        &self,
        id: &str,
        name: Option<&str>,
        intro: Option<&str>,
        cover_ref: Option<&str>,
        folder_id: Option<Option<&str>>,
    ) -> SResult<ProductRec> {
        let cur = self.get_product(id)?;
        self.conn
            .execute(
                "UPDATE products SET name=?2, intro=?3, cover_ref=?4, folder_id=?5, updated_ms=?6 WHERE id=?1",
                params![
                    id,
                    name.unwrap_or(&cur.name),
                    intro.unwrap_or(&cur.intro),
                    cover_ref.unwrap_or(&cur.cover_ref),
                    folder_id.unwrap_or(cur.folder_id.as_deref()),
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        self.get_product(id)
    }

    /// May `actor` take an admin-dispatched product down
    /// (user ruling 2026-12-15, admin-product arm of the
    /// organization model): the dispatched catalog belongs
    /// to the administrator level that dispatched it — a
    /// super — and an admin delete is a takedown (shelf
    /// off for the whole organization; already-cached
    /// copies stand). A dept_admin / member delete is
    /// never this door: their client removes the entry
    /// from their own list (or trashes their cached copy).
    /// A personal product is nobody's takedown target.
    pub fn can_takedown_admin_product(
        &self,
        actor: &UserRec,
        product_id: &str,
    ) -> SResult<bool> {
        if actor.role != "super" {
            return Ok(false);
        }
        Ok(matches!(self.get_product(product_id), Ok(p) if p.origin == "admin"))
    }

    /// Set a product's shelf state ('on' | 'off', product
    /// module phase 2): withdrawing a dispatched product
    /// removes it from the dispatch catalog without deleting
    /// the row or its materials, so re-shelving restores the
    /// exact same catalog entry.
    pub fn set_product_status(&self, id: &str, status: &str) -> SResult<ProductRec> {
        self.conn
            .execute(
                "UPDATE products SET status=?2, updated_ms=?3 WHERE id=?1",
                params![id, status, now_ms()],
            )
            .map_err(db_err)?;
        self.get_product(id)
    }

    /// Land a full product snapshot under its existing id
    /// (the dispatch-pull / cache landing): the row and its
    /// materials are written verbatim — id, origin and owner
    /// preserved — replacing any snapshot this store already
    /// holds of the same product. This is how a server-side
    /// product (a dispatched catalog entry) becomes a local
    /// copy the library can serve offline; the server's own
    /// row is untouched, and deleting the local copy
    /// (delete_product) returns the product to reference-only.
    pub fn import_product_snapshot(
        &self,
        product: &ProductRec,
        materials: &[ProductMaterialRec],
    ) -> SResult<ProductRec> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO products(id, name, intro, cover_ref, origin, owner_id, folder_id, created_ms, updated_ms, sort, status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    product.id,
                    product.name,
                    product.intro,
                    product.cover_ref,
                    product.origin,
                    product.owner_id,
                    product.folder_id,
                    product.created_ms,
                    product.updated_ms,
                    product.sort,
                    product.status
                ],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM product_materials WHERE product_id=?1",
                params![product.id],
            )
            .map_err(db_err)?;
        for m in materials {
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO product_materials(id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                    params![
                        m.id,
                        product.id,
                        m.kind,
                        m.title,
                        m.ref_kind,
                        m.ref_id,
                        m.path,
                        m.url,
                        m.body,
                        m.folder_id,
                        m.sort,
                        m.created_ms
                    ],
                )
                .map_err(db_err)?;
        }
        self.get_product(&product.id)
    }

    /// import_product_snapshot with the material file
    /// tree and the file blobs beside it (product
    /// snapshot line): the dispatched-product cache
    /// landing carries every material kind — file
    /// materials by blob (bytes verified against their
    /// content hash before they land), link and intro
    /// rows verbatim — so the cached copy opens offline
    /// whole, not just its PPT spine. PPT rows arrive
    /// pointing at the SERVER library's index / version
    /// ids, which name nothing in this library
    /// (cross-library snapshot line, 2026-12-19):
    /// `material_decks` carries each PPT material's own
    /// deck package keyed by material id, and a row
    /// whose reference does not resolve here is rebuilt
    /// onto a fresh local module version imported from
    /// that deck (the deck blob also lands in the row's
    /// `path`, the repair source). A row that already
    /// resolves here keeps its reference; a row with no
    /// deck keeps its foreign reference and stands in
    /// `product_material_issues` instead of silently
    /// presenting an empty material.
    pub fn import_product_snapshot_full(
        &mut self,
        product: &ProductRec,
        materials: &[ProductMaterialRec],
        folders: &[ProductMaterialFolderRec],
        blobs: &[(String, Vec<u8>)],
        material_decks: &[(String, Vec<u8>)],
    ) -> SResult<ProductRec> {
        for (hash, bytes) in blobs {
            if &self.file_put(bytes)? != hash {
                return Err("产品快照文件校验失败".into());
            }
        }
        let landed = self.import_product_snapshot(product, materials)?;
        self.conn
            .execute(
                "DELETE FROM product_material_folders WHERE product_id=?1",
                params![product.id],
            )
            .map_err(db_err)?;
        for f in folders {
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO product_material_folders(id, product_id, parent_id, name, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![f.id, product.id, f.parent_id, f.name, f.sort, f.created_ms],
                )
                .map_err(db_err)?;
        }
        let mut decks: std::collections::HashMap<
            String,
            (String, Vec<u8>, Option<String>),
        > = std::collections::HashMap::new();
        for (material_id, bytes) in material_decks {
            if bytes.is_empty() {
                continue;
            }
            let hash = self.file_put(bytes)?;
            decks.insert(material_id.clone(), (hash, bytes.clone(), None));
        }
        self.rebuild_unresolved_ppt_materials(&product.id, &decks)?;
        Ok(landed)
    }

    /// Delete a product and its materials (the materials are
    /// the product's own rows — references they pointed at are
    /// untouched).
    pub fn delete_product(&self, id: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM product_materials WHERE product_id=?1",
                params![id],
            )
            .map_err(db_err)?;
        self.conn
            .execute("DELETE FROM products WHERE id=?1", params![id])
            .map_err(db_err)?;
        Ok(())
    }

    /// Product folders live in the shared folders table
    /// under the "products" scope (left-sidebar convergence,
    /// user ruling 2026-12-05; the migration in Store::open
    /// carried the legacy product_folders rows over with
    /// their ids, owners and origins intact). The four
    /// functions below keep the product domain's own record
    /// shape for its faces; the tree, the ordering and the
    /// delete machinery are the shared ones now. The shared
    /// table carries no created_ms for folders, so the
    /// record's created_ms reads 0 — no surface ever showed
    /// it.
    pub fn create_product_folder(
        &self,
        name: &str,
        owner_id: &str,
        origin: &str,
    ) -> SResult<ProductFolderRec> {
        let id = new_id("prf");
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM folders WHERE scope='products'",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO folders(id, name, parent_id, sort, scope, origin, owner_id) VALUES(?1,?2,NULL,?3,'products',?4,?5)",
                params![id, name, sort, origin, owner_id],
            )
            .map_err(db_err)?;
        self.get_product_folder(&id)
    }

    pub fn get_product_folder(&self, id: &str) -> SResult<ProductFolderRec> {
        self.conn
            .query_row(
                "SELECT id, name, COALESCE(owner_id,''), origin, sort FROM folders WHERE id=?1 AND scope='products'",
                params![id],
                |r| {
                    Ok(ProductFolderRec {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        owner_id: r.get(2)?,
                        origin: r.get(3)?,
                        sort: r.get(4)?,
                        created_ms: 0,
                    })
                },
            )
            .map_err(db_err)
    }

    pub fn list_product_folders(&self) -> SResult<Vec<ProductFolderRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, COALESCE(owner_id,''), origin, sort FROM folders WHERE scope='products' ORDER BY sort, name")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ProductFolderRec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    owner_id: r.get(2)?,
                    origin: r.get(3)?,
                    sort: r.get(4)?,
                    created_ms: 0,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// The product faces' folder list in the shared
    /// FolderRec shape (what the client's shared folder
    /// tree consumes), under the product domain's standing
    /// visibility rule: the caller's own folders plus the
    /// admin catalog (origin 'admin') — the exact filter
    /// the retired product_folders faces applied.
    pub fn list_product_folder_recs(&self, owner_id: &str) -> SResult<Vec<FolderRec>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name, parent_id, sort, main_index_id, scope, color, note, origin, dept_id FROM folders \
                 WHERE scope='products' AND (owner_id=?1 OR origin='admin') ORDER BY sort, name",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![owner_id], |r| {
                Ok(FolderRec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get(2)?,
                    sort: r.get(3)?,
                    main_index_id: r.get(4)?,
                    scope: r.get(5)?,
                    color: r.get(6)?,
                    note: r.get(7)?,
                    origin: r.get(8)?,
                    dept_id: r.get(9)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Delete a product folder: the shared folder delete in
    /// its Lift form — child folders and member products
    /// move up to the deleted folder's parent (folder-less
    /// at the root: the retired delete's unfile), and
    /// products are never deleted with it.
    pub fn delete_product_folder(&self, id: &str) -> SResult<()> {
        self.delete_folder(id, FolderDeleteMode::Lift, "")
    }

    pub fn add_product_material(
        &self,
        product_id: &str,
        kind: &str,
        title: &str,
        ref_kind: &str,
        ref_id: &str,
        path: &str,
        url: &str,
    ) -> SResult<ProductMaterialRec> {
        self.add_product_material_body(product_id, kind, title, ref_kind, ref_id, path, url, "")
    }

    /// add_product_material with the intro body text
    /// (kind=intro, user ruling 2026-12-13).
    #[allow(clippy::too_many_arguments)]
    pub fn add_product_material_body(
        &self,
        product_id: &str,
        kind: &str,
        title: &str,
        ref_kind: &str,
        ref_id: &str,
        path: &str,
        url: &str,
        body: &str,
    ) -> SResult<ProductMaterialRec> {
        let id = new_id("prm");
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM product_materials WHERE product_id=?1",
                params![product_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO product_materials(id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![id, product_id, kind, title, ref_kind, ref_id, path, url, body, "", sort, now_ms()],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE products SET updated_ms=?2 WHERE id=?1",
                params![product_id, now_ms()],
            )
            .map_err(db_err)?;
        self.get_product_material(&id)
    }

    /// The standing status of a showroom entry as a
    /// product-material reference target (line C-demo):
    /// "live" only for a published, untrashed,
    /// canon-anchored item — the one shape the selector
    /// lists and the add gates accept. A trashed or
    /// absent row is "missing" (list_showroom's trash
    /// overlay is the read, so a trashed demo never
    /// presents); a live row without a canonical anchor
    /// is "legacy_anchor" (its presentation chain was
    /// retired, it cannot be referenced anew); any
    /// other state stands verbatim ("down" /
    /// "pending_dept" / "pending_admin" / "rejected").
    pub fn showroom_material_ref_status(&self, showroom_id: &str) -> SResult<&'static str> {
        let Some(item) = self.get_showroom(showroom_id)? else {
            return Ok("missing");
        };
        Ok(match item.state.as_str() {
            "live" if item.canon_index_id.is_some() => "live",
            "live" => "legacy_anchor",
            "down" => "down",
            "pending_dept" => "pending_dept",
            "pending_admin" => "pending_admin",
            "rejected" => "rejected",
            _ => "missing",
        })
    }

    /// The add gate for a showroom-reference material
    /// (line C-demo), shared by the local dispatch and
    /// the server handlers: only a currently published
    /// demo may be referenced anew. Stock rows are
    /// never re-gated — a demo that later leaves `live`
    /// keeps its material row and wears the invalid
    /// hint (see `showroom_material_ref_status`).
    pub fn validate_showroom_material_ref(&self, showroom_id: &str) -> SResult<()> {
        match self.showroom_material_ref_status(showroom_id)? {
            "live" => Ok(()),
            "missing" => Err("所选演示不存在或已删除".into()),
            "legacy_anchor" => Err("所选演示不是新版索引发布，不能作为产品材料".into()),
            _ => Err("只能添加已发布的演示".into()),
        }
    }

    /// The selector's source list (line C-demo): exactly
    /// the published demos a material may reference —
    /// `live`, untrashed, canon-anchored. Pending /
    /// rejected / down / legacy rows never list.
    pub fn list_published_showroom_for_material(&self) -> SResult<Vec<ShowroomRec>> {
        Ok(self
            .list_showroom(Some("live"))?
            .into_iter()
            .filter(|item| item.canon_index_id.is_some())
            .collect())
    }

    /// The presentation page sequence of a canonical ppt
    /// material, taken through the unified resolution chain
    /// — the same chain the canonical index face reads
    /// (line SR2-a):
    /// - `module_index`: the index's main-branch head
    ///   entries, resolved for `language` (per-language
    ///   follow-latest; fixed entries through the
    ///   consumption / recycle-bin chain), each resolved
    ///   version's page group in the language that entry's
    ///   resolution landed in, flattened in entry order;
    /// - `module_version`: the version itself, resolved
    ///   through the same chain `get_resolved_version`
    ///   applies (consumption following; a chain ending on
    ///   a trashed version lands on the module's latest
    ///   active formal version), its page group in the
    ///   language the unified language resolution lands in.
    /// Returns None for the legacy forms (`deck` / `index`)
    /// and the language-neutral kinds: those presentations
    /// keep their standing paths, untouched. A canonical
    /// target that no longer resolves (deleted index,
    /// version with no surviving landing) yields an empty
    /// sequence rather than an error — a material row
    /// outlives its target the way a deck material outlives
    /// its deck.
    pub fn product_material_pages(
        &self,
        material: &ProductMaterialRec,
        language: Option<&str>,
    ) -> SResult<Option<Vec<ProductMaterialPage>>> {
        match material.ref_kind.as_str() {
            PRODUCT_REF_MODULE_INDEX | PRODUCT_REF_SHOWROOM => {
                // Complete freeze (lines B2/B2b): a frozen
                // index presents its captured page sequence,
                // not the live pages behind the pinned
                // versions.
                let frozen_index_id = match material.ref_kind.as_str() {
                    PRODUCT_REF_MODULE_INDEX => Some(material.ref_id.clone()),
                    _ => self
                        .get_showroom(&material.ref_id)?
                        .and_then(|item| item.canon_index_id),
                };
                if let Some(index_id) = frozen_index_id {
                    if self.index_is_frozen_with_manifest(&index_id)? {
                        if let Some(presentation) =
                            self.read_frozen_presentation(&index_id)?
                        {
                            let mut pages = Vec::new();
                            for entry in &presentation.entries {
                                for page in &entry.pages {
                                    pages.push(ProductMaterialPage {
                                        version_id: entry.version_id.clone(),
                                        language: entry.language.clone(),
                                        reference_id: page.reference_id.clone(),
                                        page_id: page.page_id.clone(),
                                    });
                                }
                            }
                            return Ok(Some(pages));
                        }
                    }
                }
                // A showroom reference flattens exactly the
                // entries its published face presents
                // (canon_entries below re-reads the anchor
                // per read — updates are followed, an
                // invalid reference flattens to nothing).
                let Some(entries) = self.product_material_canon_entries(material, language)?
                else {
                    return Ok(Some(Vec::new()));
                };
                let mut pages = Vec::new();
                for entry in &entries {
                    let group_pages =
                        crate::module_model::list_pages(&self.conn, &entry.version_id, &entry.language)
                            .map_err(db_err)?;
                    for page in group_pages {
                        pages.push(ProductMaterialPage {
                            version_id: entry.version_id.clone(),
                            language: entry.language.clone(),
                            reference_id: page.reference_id,
                            page_id: page.id,
                        });
                    }
                }
                Ok(Some(pages))
            }
            PRODUCT_REF_MODULE_VERSION => {
                let Some(version) = self.get_resolved_module_version(&material.ref_id)? else {
                    return Ok(Some(Vec::new()));
                };
                let Some(content) = self.resolve_module_language_with_fallback(
                    &version.id,
                    language.unwrap_or(""),
                    None,
                )?
                else {
                    return Ok(Some(Vec::new()));
                };
                let group_pages =
                    crate::module_model::list_pages(&self.conn, &version.id, &content.language)
                        .map_err(db_err)?;
                Ok(Some(
                    group_pages
                        .into_iter()
                        .map(|page| ProductMaterialPage {
                            version_id: version.id.clone(),
                            language: content.language.clone(),
                            reference_id: page.reference_id,
                            page_id: page.id,
                        })
                        .collect(),
                ))
            }
            _ => Ok(None),
        }
    }

    /// The resolved entries a canonical ppt material
    /// presents and exports by (line SR2-b): exactly the
    /// entries whose flattening `product_material_pages`
    /// returns, in the same order — a module_index
    /// material's are its index head's resolved entries;
    /// a module_version material's are the one entry its
    /// pinned version forms (the pinned id rides along
    /// and the export materialization re-resolves it
    /// through the same consumption / recycle-bin chain,
    /// in the language the resolved version landed in).
    /// None for the legacy forms, as with the page read.
    pub fn product_material_canon_entries(
        &self,
        material: &ProductMaterialRec,
        language: Option<&str>,
    ) -> SResult<Option<Vec<crate::module_model::ModuleIndexEntry>>> {
        match material.ref_kind.as_str() {
            PRODUCT_REF_MODULE_INDEX => {
                let Some(head) =
                    self.get_module_index_branch_head(&material.ref_id, "main")?
                else {
                    return Ok(Some(Vec::new()));
                };
                // Line B2c: 产品引用 honours the publish strategy.
                let entries = self.read_module_index_entries_resolved_for_surface(
                    &material.ref_id,
                    &head,
                    crate::module_model::StrategySurface::ProductRef,
                    language,
                )?;
                Ok(Some(entries))
            }
            PRODUCT_REF_SHOWROOM => {
                // Reference, never a copy (line C-demo):
                // the demo row is re-read on every
                // presentation, so a re-publish (anchor
                // commit + pin board re-frozen) and the
                // unified chain's follow-latest are both
                // followed; a demo no longer live yields
                // the empty sequence and the presentation
                // status names the invalid reference.
                if self.showroom_material_ref_status(&material.ref_id)? != "live" {
                    return Ok(Some(Vec::new()));
                }
                let Some(item) = self.get_showroom(&material.ref_id)? else {
                    return Ok(Some(Vec::new()));
                };
                let Some(index_id) = item.canon_index_id.as_deref() else {
                    return Ok(Some(Vec::new()));
                };
                let entries = self.read_showroom_canon_entries(
                    index_id,
                    item.canon_commit_id.as_deref(),
                    language,
                )?;
                Ok(Some(entries))
            }
            PRODUCT_REF_MODULE_VERSION => {
                let Some(version) = self.get_resolved_module_version(&material.ref_id)? else {
                    return Ok(Some(Vec::new()));
                };
                let Some(content) = self.resolve_module_language_with_fallback(
                    &version.id,
                    language.unwrap_or(""),
                    None,
                )?
                else {
                    return Ok(Some(Vec::new()));
                };
                Ok(Some(vec![crate::module_model::ModuleIndexEntry {
                    version_id: material.ref_id.clone(),
                    language: content.language,
                    policy_json: String::new(),
                    entry_json: String::new(),
                }]))
            }
            _ => Ok(None),
        }
    }

    /// The export material of a canonical ppt material
    /// (line SR2-b): the very snapshot the canonical
    /// showroom export assembles from — this line's
    /// `canon_export_material` over the material's
    /// resolved entries — so a product assembly and a
    /// showroom export of the same content take their
    /// page bytes from one source and cannot disagree.
    /// None for the legacy forms: their bytes keep their
    /// standing acquisition paths.
    pub fn product_material_export(
        &self,
        material: &ProductMaterialRec,
        language: Option<&str>,
    ) -> SResult<
        Option<(
            Vec<crate::pptx::Package>,
            Vec<crate::manifest::Binding>,
            Vec<Vec<String>>,
        )>,
    > {
        let Some(entries) = self.product_material_canon_entries(material, language)? else {
            return Ok(None);
        };
        // Complete freeze (lines B2/B2b): frozen exports
        // come from the captured manifest alone.
        let frozen_index_id = match material.ref_kind.as_str() {
            PRODUCT_REF_MODULE_INDEX => Some(material.ref_id.clone()),
            PRODUCT_REF_SHOWROOM => self
                .get_showroom(&material.ref_id)?
                .and_then(|item| item.canon_index_id),
            _ => None,
        };
        let materialized = match frozen_index_id {
            Some(index_id) => self.strategy_export_material(&index_id, &entries)?,
            None => self.canon_export_material(&entries)?,
        };
        Ok(Some(materialized))
    }

    /// One canonical material's presentation facts at
    /// `language` (line SR2-b), built on the resolved
    /// page sequence: the cover is the sequence's first
    /// page and the review mark is that page's version's
    /// own — read from the one mark table, never copied
    /// onto the material or the product. None for the
    /// legacy forms.
    pub fn product_material_presentation(
        &self,
        material: &ProductMaterialRec,
        language: Option<&str>,
    ) -> SResult<Option<ProductMaterialPresentation>> {
        let Some(pages) = self.product_material_pages(material, language)? else {
            return Ok(None);
        };
        let requested = language
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty());
        let cover = pages.first();
        let mark_source = match cover {
            Some(first) => self
                .get_review_mark(&first.version_id)?
                .map(|m| m.source),
            None => None,
        };
        Ok(Some(ProductMaterialPresentation {
            cover_version_id: cover.map(|p| p.version_id.clone()).unwrap_or_default(),
            landed_language: cover.map(|p| p.language.clone()).unwrap_or_default(),
            page_count: pages.len(),
            all_in_language: requested.is_some()
                && !pages.is_empty()
                && pages
                    .iter()
                    .all(|p| p.language.eq_ignore_ascii_case(requested.as_deref().unwrap_or(""))),
            mark_source,
            languages: self.product_material_presentable_languages(material)?,
            ref_status: if material.ref_kind == PRODUCT_REF_SHOWROOM {
                self.showroom_material_ref_status(&material.ref_id)?
                    .to_string()
            } else {
                String::new()
            },
            ref_title: if material.ref_kind == PRODUCT_REF_SHOWROOM {
                self.get_showroom(&material.ref_id)?
                    .map(|item| item.title)
                    .unwrap_or_default()
            } else {
                String::new()
            },
        }))
    }

    /// The languages a canonical material can present
    /// (the probe set of `ProductMaterialPresentation`):
    /// a module_version material presents its resolved
    /// version's own group languages; a module_index
    /// material presents, per resolved entry, every
    /// language its module holds an active formal
    /// version in — a follow-latest entry lands per
    /// language, and a fixed entry whose module holds
    /// the language elsewhere still presents (by
    /// fallback, wearing the 缺译 mark), so the set is
    /// the module's, not the pinned version's alone.
    fn product_material_presentable_languages(
        &self,
        material: &ProductMaterialRec,
    ) -> SResult<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        let mut push = |out: &mut Vec<String>, raw: &str| {
            let code = raw.trim().to_ascii_lowercase();
            if !code.is_empty() && !out.contains(&code) {
                out.push(code);
            }
        };
        match material.ref_kind.as_str() {
            PRODUCT_REF_MODULE_VERSION => {
                if let Some(version) = self.get_resolved_module_version(&material.ref_id)? {
                    for content in self.list_module_languages(&version.id)? {
                        push(&mut out, &content.language);
                    }
                }
            }
            PRODUCT_REF_MODULE_INDEX | PRODUCT_REF_SHOWROOM => {
                let entries = self
                    .product_material_canon_entries(material, None)?
                    .unwrap_or_default();
                {
                    for entry in &entries {
                        let Some(version) = self.get_module_version(&entry.version_id)? else {
                            continue;
                        };
                        for candidate in self.list_module_versions(&version.module_id)? {
                            if candidate.kind != crate::module_model::VersionKind::Formal
                                || candidate.trashed_ms.is_some()
                            {
                                continue;
                            }
                            for content in self.list_module_languages(&candidate.id)? {
                                push(&mut out, &content.language);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(out)
    }

    pub fn get_product_material(&self, id: &str) -> SResult<ProductMaterialRec> {
        self.conn
            .query_row(
                "SELECT id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms FROM product_materials WHERE id=?1",
                params![id],
                Self::row_to_product_material,
            )
            .map_err(db_err)
    }

    fn row_to_product_material(r: &rusqlite::Row) -> rusqlite::Result<ProductMaterialRec> {
        Ok(ProductMaterialRec {
            id: r.get(0)?,
            product_id: r.get(1)?,
            kind: r.get(2)?,
            title: r.get(3)?,
            ref_kind: r.get(4)?,
            ref_id: r.get(5)?,
            path: r.get(6)?,
            url: r.get(7)?,
            body: r.get(8)?,
            folder_id: r.get(9)?,
            sort: r.get(10)?,
            created_ms: r.get(11)?,
        })
    }

    pub fn list_product_materials(&self, product_id: &str) -> SResult<Vec<ProductMaterialRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms FROM product_materials WHERE product_id=?1 ORDER BY sort, created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![product_id], Self::row_to_product_material)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Edit one material's title / intro body (the intro
    /// material's in-detail editing, 2026-12-13).
    pub fn update_product_material(
        &self,
        id: &str,
        title: Option<&str>,
        body: Option<&str>,
    ) -> SResult<ProductMaterialRec> {
        let cur = self.get_product_material(id)?;
        self.conn
            .execute(
                "UPDATE product_materials SET title=?2, body=?3 WHERE id=?1",
                params![id, title.unwrap_or(&cur.title), body.unwrap_or(&cur.body)],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE products SET updated_ms=?2 WHERE id=?1",
                params![cur.product_id, now_ms()],
            )
            .map_err(db_err)?;
        self.get_product_material(id)
    }

    // ---- product material file tree (2026-12-13) ----

    pub fn list_product_material_folders(
        &self,
        product_id: &str,
    ) -> SResult<Vec<ProductMaterialFolderRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, product_id, parent_id, name, sort, created_ms FROM product_material_folders WHERE product_id=?1 ORDER BY sort, created_ms")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![product_id], |r| {
                Ok(ProductMaterialFolderRec {
                    id: r.get(0)?,
                    product_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    name: r.get(3)?,
                    sort: r.get(4)?,
                    created_ms: r.get(5)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn create_product_material_folder(
        &self,
        product_id: &str,
        parent_id: &str,
        name: &str,
    ) -> SResult<ProductMaterialFolderRec> {
        // Line T4: the tree is per-product on every seat
        // (local, own-on-server, admin-dispatched) — a
        // parent from another product's tree never files
        // here, and an empty name never lands.
        if name.trim().is_empty() {
            return Err("文件夹名称不能为空".to_string());
        }
        if !parent_id.is_empty() {
            let parent = self.get_product_material_folder(parent_id)?;
            if parent.product_id != product_id {
                return Err("父文件夹不属于该产品".to_string());
            }
        }
        let id = new_id("pmf");
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM product_material_folders WHERE product_id=?1 AND parent_id=?2",
                params![product_id, parent_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO product_material_folders(id, product_id, parent_id, name, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, product_id, parent_id, name, sort, now_ms()],
            )
            .map_err(db_err)?;
        self.list_product_material_folders(product_id)?
            .into_iter()
            .find(|f| f.id == id)
            .ok_or_else(|| "folder vanished".to_string())
    }

    pub fn get_product_material_folder(
        &self,
        id: &str,
    ) -> SResult<ProductMaterialFolderRec> {
        self.conn
            .query_row(
                "SELECT id, product_id, parent_id, name, sort, created_ms FROM product_material_folders WHERE id=?1",
                params![id],
                |r| {
                    Ok(ProductMaterialFolderRec {
                        id: r.get(0)?,
                        product_id: r.get(1)?,
                        parent_id: r.get(2)?,
                        name: r.get(3)?,
                        sort: r.get(4)?,
                        created_ms: r.get(5)?,
                    })
                },
            )
            .map_err(|_| "材料文件夹不存在".to_string())
    }

    /// Reparent one material folder (line T4, the server
    /// material tree's folder move): '' lifts to the
    /// product root. The new parent must stand in the
    /// same product's tree and outside the moved folder's
    /// own subtree — a cycle would orphan the whole
    /// branch from every tree walk.
    pub fn move_product_material_folder(
        &self,
        id: &str,
        parent_id: &str,
    ) -> SResult<ProductMaterialFolderRec> {
        let folder = self.get_product_material_folder(id)?;
        if parent_id == id {
            return Err("文件夹不能移动到自身之下".to_string());
        }
        if !parent_id.is_empty() {
            let parent = self.get_product_material_folder(parent_id)?;
            if parent.product_id != folder.product_id {
                return Err("父文件夹不属于该产品".to_string());
            }
            // Walk the new parent's ancestry: meeting the
            // moved folder means the target stands inside
            // its subtree.
            let all = self.list_product_material_folders(&folder.product_id)?;
            let mut cur = parent_id.to_string();
            let mut guard = 0usize;
            while !cur.is_empty() {
                if cur == id {
                    return Err("文件夹不能移动到自身子文件夹之下".to_string());
                }
                guard += 1;
                if guard > all.len() + 1 {
                    return Err("材料文件夹树已损坏（存在环）".to_string());
                }
                cur = all
                    .iter()
                    .find(|f| f.id == cur)
                    .map(|f| f.parent_id.clone())
                    .unwrap_or_default();
            }
        }
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM product_material_folders WHERE product_id=?1 AND parent_id=?2",
                params![folder.product_id, parent_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE product_material_folders SET parent_id=?2, sort=?3 WHERE id=?1",
                params![id, parent_id, sort],
            )
            .map_err(db_err)?;
        self.get_product_material_folder(id)
    }

    pub fn rename_product_material_folder(
        &self,
        id: &str,
        name: &str,
    ) -> SResult<()> {
        if name.trim().is_empty() {
            return Err("文件夹名称不能为空".to_string());
        }
        self.get_product_material_folder(id)?;
        self.conn
            .execute(
                "UPDATE product_material_folders SET name=?2 WHERE id=?1",
                params![id, name],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Delete one material folder in the everyday file
    /// manager posture: child folders and filed materials
    /// lift to the deleted folder's parent, nothing is
    /// deleted with it.
    pub fn delete_product_material_folder(&self, id: &str) -> SResult<()> {
        let parent = self.get_product_material_folder(id)?.parent_id;
        self.conn
            .execute(
                "UPDATE product_material_folders SET parent_id=?2 WHERE parent_id=?1",
                params![id, parent],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE product_materials SET folder_id=?2 WHERE folder_id=?1",
                params![id, parent],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM product_material_folders WHERE id=?1",
                params![id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// File one material under a folder ('' = unfiled).
    /// Line T4: the folder must stand in the material's
    /// own product tree — filing across products would
    /// strand the row under a tree its detail never
    /// renders.
    pub fn move_product_material(
        &self,
        id: &str,
        folder_id: &str,
    ) -> SResult<ProductMaterialRec> {
        if !folder_id.is_empty() {
            let material = self.get_product_material(id)?;
            let folder = self.get_product_material_folder(folder_id)?;
            if folder.product_id != material.product_id {
                return Err("文件夹不属于该产品".to_string());
            }
        }
        self.conn
            .execute(
                "UPDATE product_materials SET folder_id=?2 WHERE id=?1",
                params![id, folder_id],
            )
            .map_err(db_err)?;
        self.get_product_material(id)
    }

    /// Assemble the product snapshot manifest (product
    /// snapshot line, 2026-12-15): the whole product as
    /// one portable package — header, material file
    /// tree, and EVERY material kind. Canonical PPT
    /// materials keep their references and additionally
    /// contribute the concatenated deck package (the
    /// standing snapshot deck, unchanged) as a blob, so
    /// the PPT content stands even when the source is
    /// gone. File materials (video / PDF / Word / Excel / 3D)
    /// ride as blobs: a blob-form row contributes its
    /// hash when the bytes stand in this store, and a
    /// legacy path-form row whose file this machine can
    /// read is ingested on the spot (the row itself is
    /// rewritten to the blob form, so the next snapshot
    /// is already portable); a legacy file this machine
    /// cannot read keeps its path in the manifest and
    /// simply has no blob — the receiving side shows
    /// the material and its open fails honestly rather
    /// than the material vanishing. Link URLs and intro
    /// bodies ride verbatim. The cover image blob rides
    /// too when it stands here. Returns the manifest
    /// and the blob hashes it references (deck first).
    pub fn product_snapshot_manifest(
        &self,
        product_id: &str,
    ) -> SResult<Option<(serde_json::Value, Vec<String>)>> {
        self.product_snapshot_manifest_inner(product_id, false)
    }

    /// The server-side snapshot assembly: a legacy
    /// path-form file material is ingested only when its
    /// path stays inside this store's root, and a path
    /// outside the root neither travels as bytes nor as a
    /// path string (the manifest row's path is blanked).
    /// On the owner's own machine the plain form above
    /// ingests the user's own file, as designed; on the
    /// organization server the row's path is adder-typed
    /// text and must never name a server file (Q1).
    pub fn product_snapshot_manifest_confined(
        &self,
        product_id: &str,
    ) -> SResult<Option<(serde_json::Value, Vec<String>)>> {
        self.product_snapshot_manifest_inner(product_id, true)
    }

    fn product_snapshot_manifest_inner(
        &self,
        product_id: &str,
        confine_legacy_paths: bool,
    ) -> SResult<Option<(serde_json::Value, Vec<String>)>> {
        let Ok(product) = self.get_product(product_id) else {
            return Ok(None);
        };
        let materials = self.list_product_materials(product_id)?;
        let folders = self.list_product_material_folders(product_id)?;
        let mut blobs: Vec<String> = Vec::new();
        let mut push_blob = |blobs: &mut Vec<String>, hash: &str| {
            if !hash.is_empty() && !blobs.iter().any(|h| h == hash) {
                blobs.push(hash.to_string());
            }
        };
        // The canonical PPT deck, assembled exactly as
        // the standing share snapshot assembled it.
        // The deck leg is soft: a canonical target that
        // no longer resolves (or an assembly refusal)
        // empties the deck blob, never the whole
        // snapshot — the non-PPT materials still travel.
        let deck_hash = match self
            .product_snapshot_deck_bytes(product_id)
            .ok()
            .flatten()
        {
            Some(bytes) => {
                let hash = self.file_put(&bytes)?;
                push_blob(&mut blobs, &hash);
                hash
            }
            None => String::new(),
        };
        let mut material_rows = Vec::new();
        for m in &materials {
            let mut path = m.path.clone();
            // Each PPT material's OWN deck package rides
            // beside its reference (cross-library snapshot
            // line, 2026-12-19): the reference names an
            // index / version in THIS library, so a
            // receiver on another computer cannot resolve
            // it — the per-material deck is what the
            // landing rebuilds a local reference from,
            // material by material. The concatenated
            // top-level deck above stays for receivers
            // that still import the whole product deck
            // beside the product. A material whose target
            // no longer resolves contributes no deck; its
            // row still travels and the receiver's
            // integrity check names it.
            let mut mat_deck_hash = String::new();
            let mut mat_deck_language = String::new();
            let mut mat_deck_pages = 0usize;
            if m.kind == "ppt" {
                if let Ok(Some(bytes)) =
                    self.product_material_deck_bytes(m)
                {
                    mat_deck_hash = self.file_put(&bytes)?;
                    push_blob(&mut blobs, &mat_deck_hash);
                    path = product_material_blob_path(
                        &mat_deck_hash,
                        &format!("{}.pptx", m.title),
                    );
                }
                if let Ok(Some(pres)) =
                    self.product_material_presentation(m, None)
                {
                    mat_deck_language = pres.landed_language;
                    mat_deck_pages = pres.page_count;
                }
            }
            if product_material_is_file_kind(&m.kind) {
                match product_material_blob_ref(&m.path) {
                    Some((hash, _)) => {
                        if self.file_get(&hash).is_ok() {
                            push_blob(&mut blobs, &hash);
                        }
                    }
                    None if !m.path.is_empty() => {
                        // Q1: on the server seat a legacy
                        // path outside the store root is
                        // not read at all, and its string
                        // does not ride the manifest either.
                        let readable = if confine_legacy_paths {
                            confined_legacy_material_path(
                                &self.root,
                                &m.path,
                            )
                        } else {
                            Some(std::path::PathBuf::from(&m.path))
                        };
                        match readable {
                            None => path = String::new(),
                            Some(legacy) => {
                        if let Ok(bytes) = std::fs::read(&legacy) {
                            let hash = self.file_put(&bytes)?;
                            path = product_material_blob_path(&hash, &m.path);
                            let _ = self.conn.execute(
                                "UPDATE product_materials SET path=?2 WHERE id=?1",
                                params![m.id, path],
                            );
                            push_blob(&mut blobs, &hash);
                        }
                            }
                        }
                    }
                    None => {}
                }
            }
            material_rows.push(serde_json::json!({
                "kind": m.kind,
                "title": m.title,
                "ref_kind": m.ref_kind,
                "ref_id": m.ref_id,
                "path": path,
                "url": m.url,
                "body": m.body,
                "folder_id": m.folder_id,
                "sort": m.sort,
                "deck_hash": mat_deck_hash,
                "deck_language": mat_deck_language,
                "deck_pages": mat_deck_pages,
            }));
        }
        if let Some(hash) = product.cover_ref.strip_prefix("img:") {
            if self.file_get(hash).is_ok() {
                push_blob(&mut blobs, hash);
            }
        }
        let manifest = serde_json::json!({
            "format": "qimu-product-snapshot",
            "version": 1,
            "product": {
                "name": product.name,
                "intro": product.intro,
                "cover_ref": product.cover_ref,
            },
            "materials": material_rows,
            "material_folders": folders.iter().map(|f| serde_json::json!({
                "id": f.id,
                "parent_id": f.parent_id,
                "name": f.name,
                "sort": f.sort,
            })).collect::<Vec<_>>(),
            "deck_hash": deck_hash,
            "blobs": blobs,
        });
        Ok(Some((manifest, blobs)))
    }

    /// The concatenated canonical-PPT deck of one
    /// product (the standing share-snapshot assembly):
    /// every ppt material's canonical export pages in
    /// material order, scripts written back. None when
    /// the product presents no PPT pages.
    pub fn product_snapshot_deck_bytes(
        &self,
        product_id: &str,
    ) -> SResult<Option<Vec<u8>>> {
        let mut singles: Vec<crate::pptx::Package> = Vec::new();
        let mut scripts_all: Vec<Vec<String>> = Vec::new();
        for m in self.list_product_materials(product_id)? {
            if m.kind != "ppt" {
                continue;
            }
            if let Some((pkgs, _b, scripts)) =
                self.product_material_export(&m, None)?
            {
                singles.extend(pkgs);
                scripts_all.extend(scripts);
            }
        }
        if singles.is_empty() {
            return Ok(None);
        }
        let mut assembled = crate::assemble::assemble(&singles)?;
        let mut cursor = 0usize;
        for scripts in &scripts_all {
            for script in scripts {
                if !script.is_empty() {
                    crate::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
        Ok(Some(assembled.to_bytes()?))
    }

    /// One PPT material's own deck package: its
    /// canonical export pages assembled with scripts
    /// written back — the per-material form of
    /// `product_snapshot_deck_bytes`. None when the
    /// material presents no pages (foreign / deleted /
    /// legacy target).
    pub fn product_material_deck_bytes(
        &self,
        material: &ProductMaterialRec,
    ) -> SResult<Option<Vec<u8>>> {
        let Some((pkgs, _bindings, scripts_all)) =
            self.product_material_export(material, None)?
        else {
            return Ok(None);
        };
        if pkgs.is_empty() {
            return Ok(None);
        }
        let mut assembled = crate::assemble::assemble(&pkgs)?;
        let mut cursor = 0usize;
        for scripts in &scripts_all {
            for script in scripts {
                if !script.is_empty() {
                    crate::pptx::set_notes_text(
                        &mut assembled,
                        cursor,
                        script,
                    );
                }
                cursor += 1;
            }
        }
        Ok(Some(assembled.to_bytes()?))
    }

    /// Does this PPT material open in THIS library: a
    /// canonical reference whose resolved sequence has
    /// pages. Legacy deck / index rows never open (line
    /// R7b retired their read arms), so they count as
    /// unresolved — a snapshot deck can still rebuild
    /// them onto a canonical local version.
    fn ppt_material_resolves_here(
        &self,
        material: &ProductMaterialRec,
    ) -> bool {
        matches!(
            self.product_material_pages(material, None),
            Ok(Some(pages)) if !pages.is_empty()
        )
    }

    /// Rebuild every PPT material of one product whose
    /// reference does not resolve in this library onto
    /// a fresh local module version imported from its
    /// deck package (cross-library snapshot line,
    /// 2026-12-19). `decks` is keyed by material id and
    /// carries (content hash, deck bytes, language).
    /// Materials sharing one deck hash share the rebuilt
    /// version. A material that already resolves keeps
    /// its reference — only its `path` gains the deck
    /// blob form, the standing repair source if the
    /// referenced object later goes. A deck that fails
    /// to import leaves the row untouched for the
    /// integrity check to name. Returns how many
    /// references were rebuilt.
    /// The local version an earlier rebuild of this
    /// exact deck already landed, if one stands: a ppt
    /// material row carrying the deck blob in its path
    /// whose reference resolves here. Re-landing the
    /// same snapshot (cache refresh, re-claim) then
    /// repoints at the standing version instead of
    /// accumulating a duplicate module per landing.
    fn rebuilt_version_for_deck(&self, hash: &str) -> Option<String> {
        let pattern = format!("blob:{hash}:%");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, product_id, kind, title, ref_kind,
                        ref_id, path, url, body, folder_id, sort,
                        created_ms
                 FROM product_materials
                 WHERE kind='ppt' AND path LIKE ?1",
            )
            .ok()?;
        let rows = stmt
            .query_map(params![pattern], |r| {
                Ok(ProductMaterialRec {
                    id: r.get(0)?,
                    product_id: r.get(1)?,
                    kind: r.get(2)?,
                    title: r.get(3)?,
                    ref_kind: r.get(4)?,
                    ref_id: r.get(5)?,
                    path: r.get(6)?,
                    url: r.get(7)?,
                    body: r.get(8)?,
                    folder_id: r.get(9)?,
                    sort: r.get(10)?,
                    created_ms: r.get(11)?,
                })
            })
            .ok()?
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        rows.into_iter()
            .find(|m| {
                m.ref_kind == PRODUCT_REF_MODULE_VERSION
                    && self.ppt_material_resolves_here(m)
            })
            .map(|m| m.ref_id)
    }

    fn rebuild_unresolved_ppt_materials(
        &mut self,
        product_id: &str,
        decks: &std::collections::HashMap<
            String,
            (String, Vec<u8>, Option<String>),
        >,
    ) -> SResult<usize> {
        let mut rebuilt = 0usize;
        let mut by_hash: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for m in self.list_product_materials(product_id)? {
            if m.kind != "ppt" {
                continue;
            }
            let Some((hash, bytes, language)) = decks.get(&m.id)
            else {
                continue;
            };
            let blob_path = product_material_blob_path(
                hash,
                &format!("{}.pptx", m.title),
            );
            if self.ppt_material_resolves_here(&m) {
                if m.path != blob_path {
                    let _ = self.conn.execute(
                        "UPDATE product_materials SET path=?2 WHERE id=?1",
                        params![m.id, blob_path],
                    );
                }
                continue;
            }
            // A deck this library already rebuilt once
            // (an earlier claim / cache refresh of the
            // same product, or another product citing
            // the same deck) reuses that version instead
            // of minting a duplicate module on every
            // re-landing: the standing row carries the
            // deck blob in its path beside the rebuilt
            // reference, and the hash is the identity.
            if !by_hash.contains_key(hash) {
                if let Some(existing) =
                    self.rebuilt_version_for_deck(hash)
                {
                    by_hash.insert(hash.clone(), existing);
                }
            }
            let version_id = match by_hash.get(hash) {
                Some(v) => v.clone(),
                None => {
                    let name = if m.title.trim().is_empty() {
                        "演示"
                    } else {
                        m.title.trim()
                    };
                    match self.land_paste_fragment(
                        "",
                        name,
                        bytes,
                        language.as_deref(),
                    ) {
                        Ok(landing) => {
                            by_hash.insert(
                                hash.clone(),
                                landing.version_id.clone(),
                            );
                            landing.version_id
                        }
                        Err(_) => continue,
                    }
                }
            };
            self.conn
                .execute(
                    "UPDATE product_materials SET ref_kind=?2, ref_id=?3, path=?4 WHERE id=?1",
                    params![
                        m.id,
                        PRODUCT_REF_MODULE_VERSION,
                        version_id,
                        blob_path
                    ],
                )
                .map_err(db_err)?;
            rebuilt += 1;
        }
        Ok(rebuilt)
    }

    /// The integrity check (cross-library snapshot
    /// line, 2026-12-19): every material of this
    /// product that stands in the list but does not
    /// open in THIS library, plus a cover image whose
    /// blob is missing. An empty answer means the whole
    /// product opens here. This is the detector for the
    /// cross-computer landing defect — list complete,
    /// PPT rows pointing at another library's ids —
    /// and for its file / link / intro counterparts.
    pub fn product_material_issues(
        &self,
        product_id: &str,
    ) -> SResult<Vec<ProductMaterialIssue>> {
        let product = self.get_product(product_id)?;
        let mut issues = Vec::new();
        if let Some(hash) = product.cover_ref.strip_prefix("img:") {
            if self.file_get(hash).is_err() {
                issues.push(ProductMaterialIssue {
                    material_id: String::new(),
                    title: product.name.clone(),
                    kind: "cover".to_string(),
                    ref_kind: String::new(),
                    ref_id: product.cover_ref.clone(),
                    reason: "产品图片文件不在本机库中".to_string(),
                    repairable: false,
                });
            }
        }
        for m in self.list_product_materials(product_id)? {
            let deck_blob_here = product_material_blob_ref(&m.path)
                .map(|(hash, _)| self.file_get(&hash).is_ok())
                .unwrap_or(false);
            let issue = |reason: &str, repairable: bool| {
                ProductMaterialIssue {
                    material_id: m.id.clone(),
                    title: m.title.clone(),
                    kind: m.kind.clone(),
                    ref_kind: m.ref_kind.clone(),
                    ref_id: m.ref_id.clone(),
                    reason: reason.to_string(),
                    repairable,
                }
            };
            match m.kind.as_str() {
                "ppt" => {
                    if !self.ppt_material_resolves_here(&m) {
                        let reason = match m.ref_kind.as_str() {
                            PRODUCT_REF_MODULE_INDEX
                            | PRODUCT_REF_MODULE_VERSION => {
                                "演示引用在本机库中不存在或没有页面（可能来自其他电脑的库）"
                            }
                            PRODUCT_REF_SHOWROOM => {
                                "引用的演示在本机库中不存在、未发布或没有页面"
                            }
                            _ => "演示引用形式已退役，无法打开",
                        };
                        issues.push(issue(reason, deck_blob_here));
                    }
                }
                kind if product_material_is_file_kind(kind) => {
                    match product_material_blob_ref(&m.path) {
                        Some((hash, _)) => {
                            if self.file_get(&hash).is_err() {
                                issues.push(issue(
                                    "材料文件不在本机库中",
                                    false,
                                ));
                            }
                        }
                        None => {
                            if m.path.is_empty()
                                || !std::path::Path::new(&m.path)
                                    .exists()
                            {
                                issues.push(issue(
                                    "材料文件路径在本机不存在",
                                    false,
                                ));
                            }
                        }
                    }
                }
                "link" => {
                    if m.url.trim().is_empty() {
                        issues.push(issue("链接材料没有网址", false));
                    }
                }
                "intro" => {
                    if m.title.trim().is_empty()
                        && m.body.trim().is_empty()
                    {
                        issues.push(issue(
                            "介绍材料没有标题和正文",
                            false,
                        ));
                    }
                }
                _ => {
                    issues.push(issue("未知材料类型，无法打开", false));
                }
            }
        }
        Ok(issues)
    }

    /// Repair what `product_material_issues` can
    /// repair: PPT rows whose reference is foreign /
    /// dead but whose deck blob stands in this library
    /// (the `path` blob form the snapshot landing
    /// persists) are rebuilt onto fresh local module
    /// versions. Returns (rebuilt count, remaining
    /// issues) — a row with no deck blob stays named in
    /// the remainder until the product is re-claimed /
    /// re-cached from its source.
    pub fn repair_product_materials(
        &mut self,
        product_id: &str,
    ) -> SResult<(usize, Vec<ProductMaterialIssue>)> {
        let mut decks: std::collections::HashMap<
            String,
            (String, Vec<u8>, Option<String>),
        > = std::collections::HashMap::new();
        for m in self.list_product_materials(product_id)? {
            if m.kind != "ppt" {
                continue;
            }
            if let Some((hash, _)) =
                product_material_blob_ref(&m.path)
            {
                if let Ok(bytes) = self.file_get(&hash) {
                    decks.insert(m.id.clone(), (hash, bytes, None));
                }
            }
        }
        let rebuilt =
            self.rebuild_unresolved_ppt_materials(product_id, &decks)?;
        let remaining = self.product_material_issues(product_id)?;
        Ok((rebuilt, remaining))
    }

    /// Land a product snapshot manifest as the
    /// receiver's own personal product (the 保存快照
    /// landing): a fresh product identity under
    /// `owner_id`, the material tree re-minted, every
    /// material row carried — file materials by blob
    /// (bytes hash-verified into this store before any
    /// row lands), links and intros verbatim. PPT
    /// references name objects in the SOURCE library
    /// (cross-library snapshot line, 2026-12-19): a
    /// reference that resolves here (same library, or
    /// the canonical object already cached) stands
    /// verbatim; one that does not is rebuilt onto a
    /// fresh local module version imported from the
    /// material's own deck blob — never left pointing
    /// at a foreign id while a merged deck imports
    /// beside the product under ids nothing references.
    /// Manifests from before the per-material deck
    /// carry only the concatenated deck: it rebuilds a
    /// lone PPT material, and a multi-PPT product from
    /// such a manifest keeps its rows for the integrity
    /// check to name (the merged deck's material
    /// boundaries are unknowable). A file blob that did
    /// not arrive keeps its manifest path, so the
    /// material still shows and fails honestly on open.
    pub fn land_product_snapshot_manifest(
        &mut self,
        manifest: &serde_json::Value,
        blobs: &[(String, Vec<u8>)],
        owner_id: &str,
    ) -> SResult<ProductRec> {
        if manifest["format"].as_str() != Some("qimu-product-snapshot") {
            return Err("产品快照数据损坏".into());
        }
        let mut landed_blobs: Vec<String> = Vec::new();
        for (hash, bytes) in blobs {
            if &self.file_put(bytes)? != hash {
                return Err("产品快照文件校验失败".into());
            }
            landed_blobs.push(hash.clone());
        }
        let head = &manifest["product"];
        let name = head["name"].as_str().unwrap_or("产品").to_string();
        let intro = head["intro"].as_str().unwrap_or("").to_string();
        let mut cover_ref = head["cover_ref"].as_str().unwrap_or("").to_string();
        if let Some(hash) = cover_ref.strip_prefix("img:") {
            if !landed_blobs.iter().any(|h| h == hash) {
                cover_ref.clear();
            }
        }
        let product = self.create_product(&name, &intro, "personal", owner_id, None)?;
        if !cover_ref.is_empty() {
            let _ = self.update_product(&product.id, None, None, Some(&cover_ref), None);
        }
        let mut folder_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let folders = manifest["material_folders"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for f in &folders {
            if let Some(old) = f["id"].as_str() {
                folder_map.insert(old.to_string(), new_id("pmf"));
            }
        }
        let now = now_ms();
        for f in &folders {
            let Some(old) = f["id"].as_str() else { continue };
            let parent_old = f["parent_id"].as_str().unwrap_or("");
            let parent = if parent_old.is_empty() {
                String::new()
            } else {
                folder_map.get(parent_old).cloned().unwrap_or_default()
            };
            self.conn
                .execute(
                    "INSERT INTO product_material_folders(id, product_id, parent_id, name, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        folder_map[old],
                        product.id,
                        parent,
                        f["name"].as_str().unwrap_or(""),
                        f["sort"].as_i64().unwrap_or(0),
                        now
                    ],
                )
                .map_err(db_err)?;
        }
        let materials = manifest["materials"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ppt_count = materials
            .iter()
            .filter(|m| m["kind"].as_str() == Some("ppt"))
            .count();
        let mut decks: std::collections::HashMap<
            String,
            (String, Vec<u8>, Option<String>),
        > = std::collections::HashMap::new();
        for m in &materials {
            let folder_old = m["folder_id"].as_str().unwrap_or("");
            let folder = if folder_old.is_empty() {
                String::new()
            } else {
                folder_map.get(folder_old).cloned().unwrap_or_default()
            };
            let material_id = new_id("prm");
            self.conn
                .execute(
                    "INSERT INTO product_materials(id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                    params![
                        material_id,
                        product.id,
                        m["kind"].as_str().unwrap_or(""),
                        m["title"].as_str().unwrap_or(""),
                        m["ref_kind"].as_str().unwrap_or(""),
                        m["ref_id"].as_str().unwrap_or(""),
                        m["path"].as_str().unwrap_or(""),
                        m["url"].as_str().unwrap_or(""),
                        m["body"].as_str().unwrap_or(""),
                        folder,
                        m["sort"].as_i64().unwrap_or(0),
                        now
                    ],
                )
                .map_err(db_err)?;
            if m["kind"].as_str() == Some("ppt") {
                // The material's own deck first; the
                // manifest path's blob form next (a
                // re-snapshot of an already-landed
                // product); the concatenated deck last,
                // and only for a lone PPT material.
                let mut deck_hash = m["deck_hash"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                if deck_hash.is_empty() {
                    if let Some((hash, _)) =
                        product_material_blob_ref(
                            m["path"].as_str().unwrap_or(""),
                        )
                    {
                        deck_hash = hash;
                    }
                }
                if deck_hash.is_empty() && ppt_count == 1 {
                    deck_hash = manifest["deck_hash"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                }
                if !deck_hash.is_empty()
                    && landed_blobs.iter().any(|h| h == &deck_hash)
                {
                    if let Ok(bytes) = self.file_get(&deck_hash) {
                        let language = m["deck_language"]
                            .as_str()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(str::to_string);
                        decks.insert(
                            material_id,
                            (deck_hash, bytes, language),
                        );
                    }
                }
            }
        }
        self.rebuild_unresolved_ppt_materials(&product.id, &decks)?;
        self.get_product(&product.id)
    }

    /// Deep-copy a product (line S3, user ruling 2026-12-15:
    /// 产品复制＝深复制，材料行复制、被引不复制）: a fresh
    /// product identity carrying the header (name with the
    /// standing 副本 suffix, intro, cover reference), the
    /// whole material file tree (folders re-minted, parents
    /// remapped) and every material row with all its fields —
    /// the rows copy, what they reference (indexes, versions,
    /// files, links) never does. The copy is the copier's own
    /// personal product even when the source was a dispatched
    /// (admin) catalog entry: origin lands 'personal', shelf
    /// state 'on', and the copy belongs to the copier
    /// (`owner_id` — tail line C: carrying the source owner
    /// left a dispatched/shared product's copy owned by
    /// nobody the copier's wall lists). Files under
    /// `folder_id` (None = the source's own folder;
    /// Some("") = unfiled), sort appended at the wall's end.
    pub fn duplicate_product(
        &self,
        id: &str,
        folder_id: Option<Option<&str>>,
        owner_id: &str,
    ) -> SResult<ProductRec> {
        let source = self.get_product(id)?;
        let materials = self.list_product_materials(id)?;
        let folders = self.list_product_material_folders(id)?;
        let copy_id = new_id("prd");
        let sort: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(sort),0)+1 FROM products", [], |r| {
                r.get(0)
            })
            .map_err(db_err)?;
        let now = now_ms();
        let folder = match folder_id {
            None => source.folder_id.clone(),
            Some(None) => None,
            Some(Some(f)) if f.is_empty() => None,
            Some(Some(f)) => Some(f.to_string()),
        };
        self.conn
            .execute(
                "INSERT INTO products(id, name, intro, cover_ref, origin, owner_id, folder_id, created_ms, updated_ms, sort, status) VALUES(?1,?2,?3,?4,'personal',?5,?6,?7,?7,?8,'on')",
                params![
                    copy_id,
                    format!("{} 副本", source.name),
                    source.intro,
                    source.cover_ref,
                    owner_id,
                    folder,
                    now,
                    sort
                ],
            )
            .map_err(db_err)?;
        let mut folder_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for f in &folders {
            folder_map.insert(f.id.clone(), new_id("pmf"));
        }
        for f in &folders {
            let parent = if f.parent_id.is_empty() {
                String::new()
            } else {
                folder_map.get(&f.parent_id).cloned().unwrap_or_default()
            };
            self.conn
                .execute(
                    "INSERT INTO product_material_folders(id, product_id, parent_id, name, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![folder_map[&f.id], copy_id, parent, f.name, f.sort, now],
                )
                .map_err(db_err)?;
        }
        for m in &materials {
            let folder = if m.folder_id.is_empty() {
                String::new()
            } else {
                folder_map.get(&m.folder_id).cloned().unwrap_or_default()
            };
            self.conn
                .execute(
                    "INSERT INTO product_materials(id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                    params![
                        new_id("prm"),
                        copy_id,
                        m.kind,
                        m.title,
                        m.ref_kind,
                        m.ref_id,
                        m.path,
                        m.url,
                        m.body,
                        folder,
                        m.sort,
                        now
                    ],
                )
                .map_err(db_err)?;
        }
        self.get_product(&copy_id)
    }

    /// Copy one material row with all its fields (line S3,
    /// user ruling 2026-12-15: 材料复制＝材料行全字段） into
    /// `target_product_id` (the same product for an in-place
    /// duplicate): kind, title, reference, path, url and intro
    /// body verbatim — what the row references is never
    /// copied. The file-tree folder carries only within the
    /// same product (a foreign folder id names nothing in the
    /// target's tree, so a cross-product copy lands unfiled);
    /// sort appends at the target's end.
    pub fn duplicate_product_material(
        &self,
        id: &str,
        target_product_id: &str,
    ) -> SResult<ProductMaterialRec> {
        let source = self.get_product_material(id)?;
        // The target must exist; a copy into nothing is refused.
        self.get_product(target_product_id)?;
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM product_materials WHERE product_id=?1",
                params![target_product_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let folder = if source.product_id == target_product_id {
            source.folder_id.clone()
        } else {
            String::new()
        };
        let new_id = new_id("prm");
        self.conn
            .execute(
                "INSERT INTO product_materials(id, product_id, kind, title, ref_kind, ref_id, path, url, body, folder_id, sort, created_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    new_id,
                    target_product_id,
                    source.kind,
                    source.title,
                    source.ref_kind,
                    source.ref_id,
                    source.path,
                    source.url,
                    source.body,
                    folder,
                    sort,
                    now_ms()
                ],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE products SET updated_ms=?2 WHERE id=?1",
                params![target_product_id, now_ms()],
            )
            .map_err(db_err)?;
        self.get_product_material(&new_id)
    }

    /// Move one material row to another product (line S3: the
    /// material cut's true move — identity survives, all
    /// fields verbatim). The file-tree folder clears across
    /// products (it names the source product's tree); within
    /// the same product the move is a re-seat at the end and
    /// the folder stands.
    pub fn transfer_product_material(
        &self,
        id: &str,
        target_product_id: &str,
    ) -> SResult<ProductMaterialRec> {
        let source = self.get_product_material(id)?;
        self.get_product(target_product_id)?;
        let sort: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(sort),0)+1 FROM product_materials WHERE product_id=?1",
                params![target_product_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let folder = if source.product_id == target_product_id {
            source.folder_id.clone()
        } else {
            String::new()
        };
        self.conn
            .execute(
                "UPDATE product_materials SET product_id=?2, folder_id=?3, sort=?4 WHERE id=?1",
                params![id, target_product_id, folder, sort],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "UPDATE products SET updated_ms=?2 WHERE id IN (?1,?3)",
                params![source.product_id, now_ms(), target_product_id],
            )
            .map_err(db_err)?;
        self.get_product_material(id)
    }

    pub fn delete_product_material(&self, id: &str) -> SResult<()> {
        self.conn
            .execute("DELETE FROM product_materials WHERE id=?1", params![id])
            .map_err(db_err)?;
        Ok(())
    }

    /// Rewrite the products' sort column to `ids` order
    /// (line S8: the column stood ready, this is its
    /// write channel — the reorder landing for own
    /// data). Every id must name a held product and the
    /// list must not repeat one: a partial or stale
    /// order fails whole rather than half-seating the
    /// wall. Rows the list does not name keep their
    /// sort behind the named ones (their sort is
    /// rewritten past the named block, relative order
    /// kept), so a filtered wall's drop never scrambles
    /// the hidden rows.
    pub fn reorder_products(&self, ids: &[String]) -> SResult<()> {
        let held: Vec<String> = self
            .list_products()?
            .into_iter()
            .map(|p| p.id)
            .collect();
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !held.contains(id) || !seen.insert(id.clone()) {
                return Err(format!("调序的产品不存在或重复：{id}"));
            }
        }
        let mut sort = 0i64;
        for id in ids.iter().chain(held.iter().filter(|id| !seen.contains(*id))) {
            sort += 1;
            self.conn
                .execute(
                    "UPDATE products SET sort=?2 WHERE id=?1",
                    params![id, sort],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Rewrite one product's materials' sort column to
    /// `ids` order (line S8, reorder_products' twin on
    /// the material list): every id must name a material
    /// of THIS product, no repeats, unnamed rows keep
    /// their relative order behind the named block.
    pub fn reorder_product_materials(
        &self,
        product_id: &str,
        ids: &[String],
    ) -> SResult<()> {
        let held: Vec<String> = self
            .list_product_materials(product_id)?
            .into_iter()
            .map(|m| m.id)
            .collect();
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !held.contains(id) || !seen.insert(id.clone()) {
                return Err(format!("调序的材料不存在或重复：{id}"));
            }
        }
        let mut sort = 0i64;
        for id in ids.iter().chain(held.iter().filter(|id| !seen.contains(*id))) {
            sort += 1;
            self.conn
                .execute(
                    "UPDATE product_materials SET sort=?2 WHERE id=?1",
                    params![id, sort],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Can this user access a product: they own it, it is a
    /// server-dispatched (admin) catalog product, or a product
    /// share reaches them (the share itself is the grant — the
    /// shareext posture for unit/index). A library reference
    /// never grants access.
    pub fn product_access(&self, user: &UserRec, product: &ProductRec) -> SResult<bool> {
        if user.role == "super" || product.owner_id == user.id {
            return Ok(true);
        }
        if product.origin == "admin" {
            return Ok(product.status != "off");
        }
        self.share_reaches_user(user, "product", &product.id)
    }
}
