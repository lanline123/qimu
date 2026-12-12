//! 对象存储分区（服务端对象存储 D 线，设计
//! ~/workspace/qimu-objstorage/DESIGN.md §4 与用户
//! 2026-12-04 08:52–08:55 多桶裁定）：组织服务器的内容
//! 文件存放后端——本地存储，或由多家云厂商
//! （阿里云 OSS / 腾讯云 COS / 七牛云 KODO / AWS S3）
//! 的多个桶组成的桶池。super 专属，是部署级基础设施
//! 设置，不受企业订阅门控（设计待裁点 5）。
//!
//! 口径要点（与服务端 C 线契约）：
//! - 存储类型总开关 local / cloud；云模式下桶池写路由
//!   两态——设了主桶则新文件全进主桶，取消主桶则池内
//!   按内容哈希自动均衡；移出池的桶转只读兜底。
//! - 读取路径可设置（08:51 改定）：默认经服务器转发，
//!   管理员可切签名直链；读缓存上限即设计 §2.4 的
//!   `storage_cache_max_mb`（0 = 关）。
//! - 密钥纪律照 AI 设置成例：GET 只回 has_*，明文永不
//!   回显；表单留空 = 不更换，显式勾选清除才下发空串。
//!   密钥输入只活在各桶工作副本的缓冲字段里，保存落地
//!   后随服务端回带的工作副本整体替换而清零，客户端
//!   本地设置从不落任何密钥明文。
//! - 保存启用云存储时服务端先跑连通性探针、不过则拒
//!   （设计待裁点 7）；拒绝原因在本分区醒目回显，并留
//!   「仍要强制保存」的显式越过口（force）。
//! - 全量迁移（F 线）：按钮起服务端后台任务，把本地
//!   旧仓中云端尚缺的存量对象一次性搬进当前桶池；
//!   进度轮询服务端真实计数回显，本地原件保留不删。

use crate::*;
use super::*;

/// 一个桶配置在设置表单里的工作副本。`id` 为服务端
/// 分配的配置 id（未保存过的新桶为空串）；密钥两字段
/// 是纯输入缓冲（见文件头纪律），`clear_*` 是管理员
/// 显式勾选「清除已存密钥」的标记——保存时下发空串，
/// 与「留空 = 不更换」区分。
#[derive(Clone, Default)]
pub(super) struct ObjBucketForm {
    pub(super) id: String,
    pub(super) provider: String,
    pub(super) bucket: String,
    pub(super) region: String,
    pub(super) endpoint: String,
    pub(super) prefix: String,
    pub(super) is_primary: bool,
    pub(super) in_pool: bool,
    pub(super) has_access_key: bool,
    pub(super) has_secret_key: bool,
    pub(super) access_key: String,
    pub(super) secret_key: String,
    pub(super) clear_access_key: bool,
    pub(super) clear_secret_key: bool,
}

pub(super) fn obj_provider_label(provider: &str) -> &'static str {
    match provider {
        "oss" => "阿里云 OSS",
        "cos" => "腾讯云 COS",
        "kodo" => "七牛云 KODO",
        _ => "AWS S3",
    }
}

fn obj_provider_region_hint(provider: &str) -> &'static str {
    match provider {
        "oss" => "如 cn-hangzhou",
        "cos" => "如 ap-guangzhou",
        "kodo" => "如 cn-east-1",
        _ => "如 us-east-1",
    }
}

impl ObjBucketForm {
    /// 行/报告标题：厂商 · bucket（空 bucket 时退回厂商名）。
    fn label(&self) -> String {
        if self.bucket.trim().is_empty() {
            tr(obj_provider_label(&self.provider)).to_string()
        } else {
            format!("{} · {}", tr(obj_provider_label(&self.provider)), self.bucket)
        }
    }
}

impl App {
    /// 对象存储工作副本的规范串（首读回填的快照比对用，
    /// 与 AI 分区的 ai_snap 同理）：只含可编辑的工作态，
    /// 服务端回带的生效状态不入串。
    pub(crate) fn obj_state_digest(&self) -> String {
        let mut out = format!(
            "{}|{}|{}",
            self.settings.obj_type, self.settings.obj_read_mode, self.settings.obj_cache_max_mb
        );
        for b in &self.settings.obj_buckets {
            out.push_str(&format!(
                "|{};{};{};{};{};{};{};{};{};{};{};{};{};{}",
                b.id,
                b.provider,
                b.bucket,
                b.region,
                b.endpoint,
                b.prefix,
                b.is_primary,
                b.in_pool,
                b.has_access_key,
                b.has_secret_key,
                b.access_key,
                b.secret_key,
                b.clear_access_key,
                b.clear_secret_key
            ));
        }
        out
    }

    /// 把 GET / 保存回带的服务端现行配置套进工作副本
    /// （首读回填与保存落地共用）：密钥缓冲一律清零，
    /// has_* 与生效状态以服务端回带为准。
    pub(crate) fn apply_obj_storage_payload(&mut self, v: &Value) {
        let ty = s(v, "type");
        self.settings.obj_type = if ty.is_empty() { "local".into() } else { ty };
        let rm = s(v, "read_mode");
        self.settings.obj_read_mode = if rm.is_empty() { "proxy".into() } else { rm };
        self.settings.obj_cache_max_mb = v
            .get("cache_max_mb")
            .and_then(|x| x.as_i64())
            .unwrap_or(2048);
        self.settings.obj_active_backend = s(v, "active_backend");
        self.settings.obj_cloud_effective = v
            .get("cloud_effective")
            .and_then(|x| x.as_bool())
            .unwrap_or(self.settings.obj_type == "local");
        self.settings.obj_ineffective_reason = s(v, "ineffective_reason");
        self.settings.obj_env_managed = v
            .get("env_managed")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.settings.obj_buckets = v
            .get("buckets")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|b| ObjBucketForm {
                        id: s(b, "id"),
                        provider: {
                            let p = s(b, "provider");
                            if p.is_empty() { "s3".into() } else { p }
                        },
                        bucket: s(b, "bucket"),
                        region: s(b, "region"),
                        endpoint: s(b, "endpoint"),
                        prefix: s(b, "prefix"),
                        is_primary: b
                            .get("is_primary")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                        in_pool: b
                            .get("in_pool")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                        has_access_key: b
                            .get("has_access_key")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                        has_secret_key: b
                            .get("has_secret_key")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false),
                        ..Default::default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.settings.obj_save_error = String::new();
        self.settings.obj_snap = Some(self.obj_state_digest());
    }

    /// 保存对象存储设置的落地（org_write 的 StorageSave
    /// 形）：成功以服务端回带的现行配置整体替换工作
    /// 副本（密钥缓冲随之清零、has_* 刷新）。
    pub(crate) fn storage_save_landed(&mut self, v: &Value) {
        self.apply_obj_storage_payload(v);
    }

    /// 保存被拒的落地：原因存进分区内的醒目回显位
    /// （强制保存口子据此出现），不只靠一闪而过的状态行。
    pub(crate) fn storage_save_failed(&mut self, text: &str) {
        self.settings.obj_save_error = text.to_string();
    }

    fn obj_storage_body_json(&self, force: bool) -> Value {
        let buckets: Vec<Value> = self
            .settings
            .obj_buckets
            .iter()
            .map(|b| {
                let mut j = json!({
                    "id": b.id,
                    "provider": b.provider,
                    "bucket": b.bucket,
                    "region": b.region,
                    "endpoint": b.endpoint,
                    "prefix": b.prefix,
                    "is_primary": b.is_primary,
                    "in_pool": b.in_pool,
                });
                if !b.access_key.is_empty() {
                    j["access_key"] = json!(b.access_key);
                } else if b.clear_access_key {
                    j["access_key"] = json!("");
                }
                if !b.secret_key.is_empty() {
                    j["secret_key"] = json!(b.secret_key);
                } else if b.clear_secret_key {
                    j["secret_key"] = json!("");
                }
                j
            })
            .collect();
        json!({
            "type": self.settings.obj_type,
            "read_mode": self.settings.obj_read_mode,
            "cache_max_mb": self.settings.obj_cache_max_mb,
            "force": force,
            "buckets": buckets,
        })
    }

    fn obj_submit_save(&mut self, force: bool) {
        let body = self.obj_storage_body_json(force);
        self.org_write_submit(
            OrgChannel::Rest,
            "PUT",
            "/v1/settings/storage".to_string(),
            Some(body),
            OrgWriteCtx::new("settings:storage")
                .say("对象存储设置已保存")
                .shape(OrgShape::StorageSave),
        );
    }

    /// 连通性探针提交（C 线 POST /v1/settings/storage/test）：
    /// 入参是待测桶的表单当前值；密钥留空时带 bucket_id，
    /// 由服务端用已存密钥补齐。报告经 SettingsStorageTest
    /// 回填进分区（见 mod.rs 的 on_settings_read_landed）。
    fn obj_test_submit(&mut self, form: &ObjBucketForm) {
        let mut body = json!({
            "provider": form.provider,
            "bucket": form.bucket,
            "region": form.region,
            "endpoint": form.endpoint,
            "prefix": form.prefix,
        });
        if !form.id.is_empty() {
            body["bucket_id"] = json!(form.id);
        }
        if !form.access_key.is_empty() {
            body["access_key"] = json!(form.access_key);
        }
        if !form.secret_key.is_empty() {
            body["secret_key"] = json!(form.secret_key);
        }
        self.settings.obj_test_label = form.label();
        self.settings.obj_test_report = None;
        self.settings.obj_test_pending = true;
        let submitted = self.remote_submit_rest(
            RemoteKind::SettingsStorageTest,
            "settings",
            "POST",
            "/v1/settings/storage/test".to_string(),
            Some(body),
            None,
        );
        if let SubmitResult::Gated(f) | SubmitResult::Refused(f) = submitted {
            self.on_settings_read_landed(RemoteEvent {
                token: 0,
                kind: RemoteKind::SettingsStorageTest,
                res_key: "settings".to_string(),
                session_gen: self.session_gen,
                knocked: false,
                outcome: Err(f),
            });
        }
    }

    /// 全量迁移状态载荷的回填（开始回带、首读与轮询
    /// 共用）：整份存下供分区渲染；运行中则排下一次
    /// 轮询点。计数全部来自服务端，本分区不估算。
    pub(crate) fn apply_obj_migration_payload(&mut self, v: &Value) {
        let running = s(v, "state") == "running";
        self.settings.obj_migration = Some(v.clone());
        self.settings.obj_migration_poll_after = if running {
            Some(std::time::Instant::now() + std::time::Duration::from_secs(2))
        } else {
            None
        };
    }

    /// 全量迁移开始（F 线 POST /v1/settings/storage/migration）：
    /// 服务端起后台任务并回带首份状态；被拒（如当前
    /// 生效后端仍是本地存储）的原因经落地臂进分区回显。
    fn obj_migration_start(&mut self) {
        self.settings.obj_migration_pending = true;
        let submitted = self.remote_submit_rest(
            RemoteKind::SettingsStorageMigrationStart,
            "settings",
            "POST",
            "/v1/settings/storage/migration".to_string(),
            None,
            None,
        );
        if let SubmitResult::Gated(f) | SubmitResult::Refused(f) = submitted {
            self.on_settings_read_landed(RemoteEvent {
                token: 0,
                kind: RemoteKind::SettingsStorageMigrationStart,
                res_key: "settings".to_string(),
                session_gen: self.session_gen,
                knocked: false,
                outcome: Err(f),
            });
        }
    }

    /// 全量迁移状态轮询（GET 同端点）：只由分区渲染在
    /// 到期时调用一班，结果经 SettingsStorageMigration
    /// 落地臂回填。
    fn obj_migration_poll(&mut self) {
        self.settings.obj_migration_pending = true;
        let submitted = self.remote_submit_get(
            RemoteKind::SettingsStorageMigration,
            "settings",
            "/v1/settings/storage/migration".to_string(),
        );
        if let SubmitResult::Gated(f) | SubmitResult::Refused(f) = submitted {
            self.on_settings_read_landed(RemoteEvent {
                token: 0,
                kind: RemoteKind::SettingsStorageMigration,
                res_key: "settings".to_string(),
                session_gen: self.session_gen,
                knocked: false,
                outcome: Err(f),
            });
        }
    }
}

impl App {
    pub(crate) fn settings_objstore(&mut self, ui: &mut egui::Ui) {
        let is_super = self.role() == "super";
        if !self.settings.obj_loaded {
            self.settings.obj_loaded = true;
            // Async P1-B 同理：首读骑 TM，回填走提交前
            // 快照——在途期间改过的卡不被迟到的读覆盖。
            self.settings.obj_snap = Some(self.obj_state_digest());
            if is_super {
                let _ = self.remote_submit_get(
                    RemoteKind::SettingsStorage,
                    "settings",
                    "/v1/settings/storage".to_string(),
                );
                // 全量迁移的最近状态一并首读：在别处开始
                // 的任务、或上次会话留下的结果，进分区
                // 即可见（服务端按实时/存档口径合成）。
                let _ = self.remote_submit_get(
                    RemoteKind::SettingsStorageMigration,
                    "settings",
                    "/v1/settings/storage/migration".to_string(),
                );
            }
        }
        let env_managed = self.settings.obj_env_managed;
        let read_only = env_managed || !is_super;

        // ---- 卡一：总开关与全局项 ----
        settings_card(ui, |ui| {
            section_title(
                ui,
                "对象存储",
                "组织服务器的内容文件存放位置：本地磁盘，或云厂商的对象存储桶池。",
            );
            if !is_super {
                readonly_admin_notice(ui);
            }
            // 实际生效状态行：配置与生效是两回事（云配置
            // 写错时服务端保持本地后端启动，设计 §2.3），
            // 必须明示，不能只看表单值。
            ui.horizontal(|ui| {
                ui.label(tr("实际生效后端"));
                let active = if self.settings.obj_active_backend.is_empty() {
                    tr("本地存储").to_string()
                } else {
                    self.settings.obj_active_backend.clone()
                };
                badge(ui, &active, BadgeTone::Info);
                if self.settings.obj_type == "cloud" && !self.settings.obj_cloud_effective {
                    badge(ui, tr("云配置未生效"), BadgeTone::Warn);
                }
            });
            if self.settings.obj_type == "cloud" && !self.settings.obj_cloud_effective {
                if !self.settings.obj_ineffective_reason.is_empty() {
                    ui.label(note_rt(
                        format!("{}：{}", tr("未生效原因"), self.settings.obj_ineffective_reason),
                        12.0,
                    ));
                }
            }
            if env_managed {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    badge(ui, tr("由环境变量接管"), BadgeTone::Warn);
                    ui.label(note_rt(
                        tr("服务器设置了 QIMU_STORAGE_* 环境变量，本页设置只读展示，修改不会生效。"),
                        12.0,
                    ));
                });
            }
            ui.add_space(10.0);
            ui.add_enabled_ui(!read_only, |ui| {
                egui::Grid::new("objstore_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(tr("存储类型"));
                        let type_idx = usize::from(self.settings.obj_type == "cloud");
                        if let Some(sel) = segmented(
                            ui,
                            &["本地存储", "云存储"],
                            type_idx,
                        ) {
                            self.settings.obj_type =
                                if sel == 1 { "cloud" } else { "local" }.into();
                        }
                        ui.end_row();
                        ui.label(tr("读取路径"));
                        let rm_idx = usize::from(self.settings.obj_read_mode == "direct");
                        if let Some(sel) = segmented(
                            ui,
                            &["经服务器转发", "签名直链"],
                            rm_idx,
                        ) {
                            self.settings.obj_read_mode =
                                if sel == 1 { "direct" } else { "proxy" }.into();
                        }
                        ui.end_row();
                        ui.label(tr("云端读缓存上限"));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut self.settings.obj_cache_max_mb)
                                    .range(0..=102_400),
                            );
                            ui.label("MB");
                        });
                        ui.end_row();
                    });
                ui.label(note_rt(
                    tr("读取路径默认经服务器转发：内网客户端没有外网时直链不可达，且直链会把桶地址暴露给客户端；仅公网部署再考虑签名直链。"),
                    12.0,
                ));
                ui.label(note_rt(
                    tr("读缓存：云模式下读过的文件在服务器本地留一份，命中后不再走云端往返；上限 0 表示关闭缓存。"),
                    12.0,
                ));
            });
        });

        ui.add_space(12.0);

        // ---- 卡二：桶池 ----
        settings_card(ui, |ui| {
            section_title(
                ui,
                "存储桶",
                "可绑定多家云厂商的多个桶组成桶池：设了主桶，新文件全进主桶；取消主桶，池内自动均衡。移出池的桶转只读兜底，老文件读时自动回填。",
            );
            if self.settings.obj_buckets.is_empty() {
                ui.label(note_rt(tr("尚未配置任何云存储桶。"), 12.0));
            }
            let mut act: Option<(usize, ObjRowAct)> = None;
            for (idx, b) in self.settings.obj_buckets.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(b.label())
                            .strong()
                            .size(13.0)
                            .color(palette_color(TEXT_MAIN)),
                    );
                    if b.is_primary {
                        badge(ui, tr("主桶"), BadgeTone::Ok);
                    }
                    if b.in_pool {
                        badge(ui, tr("在池中"), BadgeTone::Info);
                    } else {
                        badge(ui, tr("只读兜底"), BadgeTone::Neutral);
                    }
                    if b.has_access_key && b.has_secret_key {
                        badge(ui, tr("密钥已设置"), BadgeTone::Ok);
                    } else {
                        badge(ui, tr("密钥未设置"), BadgeTone::Warn);
                    }
                });
                let mut meta = String::new();
                if !b.region.is_empty() {
                    meta.push_str(&b.region);
                }
                if !b.prefix.is_empty() {
                    if !meta.is_empty() {
                        meta.push_str(" · ");
                    }
                    meta.push_str(&format!("{}：{}", tr("前缀"), b.prefix));
                }
                if !b.endpoint.is_empty() {
                    if !meta.is_empty() {
                        meta.push_str(" · ");
                    }
                    meta.push_str(&b.endpoint);
                }
                if !meta.is_empty() {
                    ui.label(note_rt(meta, 11.5));
                }
                if !read_only {
                    ui.horizontal(|ui| {
                        if btn_default(ui, tr("编辑")).clicked() {
                            act = Some((idx, ObjRowAct::Edit));
                        }
                        if b.is_primary {
                            if btn_default(ui, tr("取消主桶")).clicked() {
                                act = Some((idx, ObjRowAct::UnsetPrimary));
                            }
                        } else if btn_default(ui, tr("设为主桶")).clicked() {
                            act = Some((idx, ObjRowAct::SetPrimary));
                        }
                        if b.in_pool {
                            if btn_default(ui, tr("移出桶池")).clicked() {
                                act = Some((idx, ObjRowAct::LeavePool));
                            }
                        } else if btn_default(ui, tr("加入桶池")).clicked() {
                            act = Some((idx, ObjRowAct::JoinPool));
                        }
                        if btn_default(ui, tr("测试连通")).clicked() {
                            act = Some((idx, ObjRowAct::Test));
                        }
                        // Converge batch 3 (user ruling
                        // 2026-12-12): the row button only
                        // arms the standard confirm modal
                        // below; the inline two-step
                        // confirm/cancel pair is gone.
                        if btn_default(ui, tr("删除")).clicked() {
                            act = Some((idx, ObjRowAct::AskDelete));
                        }
                    });
                }
                ui.add_space(8.0);
            }
            // The armed bucket delete's standard
            // confirmation (converge batch 3): cancel /
            // close mark / backdrop / Esc disarm, the
            // confirm runs the same row delete the
            // second click used to.
            if !read_only {
                if let Some(idx) = self.settings.obj_confirm_delete {
                    if let Some(bucket) = self.settings.obj_buckets.get(idx) {
                        let title = format!("{}「{}」？", tr("删除存储桶"), bucket.label());
                        match crate::modal_kit::confirm(
                            ui.ctx(),
                            egui::Id::new("obj-bucket-delete"),
                            crate::modal_kit::ConfirmSpec::danger(
                                &title,
                                tr("该桶将从列表移除，保存对象存储设置后生效；桶内已有文件不会被删除。"),
                                tr("删除"),
                            ),
                        ) {
                            crate::modal_kit::ConfirmOutcome::Confirmed => {
                                act = Some((idx, ObjRowAct::Delete));
                            }
                            crate::modal_kit::ConfirmOutcome::Cancelled => {
                                act = Some((idx, ObjRowAct::CancelDelete));
                            }
                            _ => {}
                        }
                    }
                }
            }
            if let Some((idx, a)) = act {
                self.obj_row_act(idx, a);
            }
            if !read_only {
                if btn_default(ui, tr("＋ 新增存储桶")).clicked() {
                    self.settings.obj_draft = Some(ObjBucketForm {
                        provider: "oss".into(),
                        prefix: "qimu/".into(),
                        in_pool: true,
                        ..Default::default()
                    });
                    self.settings.obj_draft_index = None;
                    self.settings.obj_confirm_delete = None;
                }
            }

            // 保存行：保存被拒（多为连通性探针未过）时
            // 原因在本卡醒目回显，并给出强制保存口子。
            if !self.settings.obj_save_error.is_empty() {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    badge(ui, tr("保存被拒绝"), BadgeTone::Bad);
                    ui.label(note_rt(self.settings.obj_save_error.clone(), 12.0));
                });
            }
            ui.add_space(10.0);
            ui.add_enabled_ui(!read_only, |ui| {
                ui.horizontal(|ui| {
                    if q_primary_button(ui, tr("保存对象存储设置")).clicked()
                        && self.require_org_online("保存对象存储设置")
                    {
                        self.obj_submit_save(false);
                    }
                    if !self.settings.obj_save_error.is_empty()
                        && self.settings.obj_type == "cloud"
                    {
                        if btn_danger(ui, tr("仍要强制保存")).clicked()
                            && self.require_org_online("保存对象存储设置")
                        {
                            self.obj_submit_save(true);
                        }
                    }
                });
            });
            if !self.settings.obj_save_error.is_empty() && self.settings.obj_type == "cloud" {
                ui.label(note_rt(
                    tr("强制保存将跳过连通性探针：若桶不可达，云模式可能无法生效，请确认后再继续。"),
                    12.0,
                ));
            }
            ui.add_space(12.0);
            // 全量迁移（F 线）：服务端后台任务把本地旧仓
            // 里云端尚缺的存量对象一次性搬进当前桶池，
            // 本地原件保留不删；进度以轮询到的服务端
            // 真实计数为准，本分区不做任何本地估算。
            let mig = self.settings.obj_migration.clone();
            let mig_state = mig.as_ref().map(|v| s(v, "state")).unwrap_or_default();
            let mig_running = mig_state == "running";
            if mig_running {
                // 运行中保持帧推进，轮询才有节奏；到期
                // 且无在途时提交下一班状态读。
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(1000));
                let due = !self.settings.obj_migration_pending
                    && self
                        .settings
                        .obj_migration_poll_after
                        .map_or(true, |t| std::time::Instant::now() >= t);
                if due && is_super {
                    self.obj_migration_poll();
                }
            }
            ui.horizontal(|ui| {
                if mig_running {
                    let _ = btn_default_enabled(ui, false, tr("迁移中…"));
                } else if read_only {
                    let _ = btn_default_enabled(ui, false, tr("全量迁移"));
                } else if btn_default(ui, tr("全量迁移")).clicked()
                    && self.require_org_online("全量迁移")
                {
                    self.obj_migration_start();
                }
                ui.label(note_rt(
                    tr("把本地旧仓中云端尚缺的存量文件一次性搬进当前桶池；本地原件保留不删。迁移期间读到老文件仍会自动回填。"),
                    12.0,
                ));
            });
            if let Some(mig) = &mig {
                let num = |k: &str| mig.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
                let (total, migrated, skipped, failed) =
                    (num("total"), num("migrated"), num("skipped"), num("failed"));
                let counts = format!(
                    "{} {} · {} {} · {} {}",
                    tr("已迁移"),
                    migrated,
                    tr("跳过"),
                    skipped,
                    tr("失败"),
                    failed
                );
                match mig_state.as_str() {
                    "running" => {
                        ui.label(note_rt(
                            format!(
                                "{}：{} / {}（{}）",
                                tr("迁移进度"),
                                migrated + skipped + failed,
                                total,
                                counts
                            ),
                            12.0,
                        ));
                    }
                    "done" => {
                        ui.horizontal(|ui| {
                            badge(ui, tr("迁移完成"), BadgeTone::Ok);
                            ui.label(note_rt(counts.clone(), 12.0));
                        });
                    }
                    "failed" => {
                        ui.horizontal(|ui| {
                            badge(ui, tr("迁移失败"), BadgeTone::Bad);
                            ui.label(note_rt(counts.clone(), 12.0));
                        });
                    }
                    "interrupted" => {
                        ui.label(note_rt(tr("迁移已中断（服务器重启），可重新开始"), 12.0));
                    }
                    _ => {}
                }
                let job_err = s(mig, "error");
                if !job_err.is_empty() {
                    ui.label(note_rt(job_err, 12.0));
                }
                if let Some(failures) = mig.get("failures").and_then(|x| x.as_array()) {
                    if !failures.is_empty() {
                        ui.label(note_rt(tr("失败清单"), 12.0));
                        for f in failures.iter().take(5) {
                            let h = s(f, "hash");
                            let short = if h.len() > 12 { &h[..12] } else { &h };
                            ui.label(note_rt(format!("{short}…：{}", s(f, "error")), 11.5));
                        }
                        let unlisted = failed - failures.len().min(5) as i64;
                        if unlisted > 0 {
                            ui.label(note_rt(
                                format!("{} {} {}", tr("另有"), unlisted, tr("条失败未列出")),
                                11.5,
                            ));
                        }
                    }
                }
            }
        });

        // ---- 探针报告卡 ----
        if self.settings.obj_test_pending || self.settings.obj_test_report.is_some() {
            ui.add_space(12.0);
            settings_card(ui, |ui| {
                section_title(ui, "连通性测试", &self.settings.obj_test_label.clone());
                if self.settings.obj_test_pending {
                    ui.label(note_rt(tr("正在测试…"), 12.0));
                }
                if let Some(rep) = &self.settings.obj_test_report {
                    let ok = rep.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                    ui.horizontal(|ui| {
                        if ok {
                            badge(ui, tr("全部通过"), BadgeTone::Ok);
                        } else {
                            badge(ui, tr("未通过"), BadgeTone::Bad);
                        }
                    });
                    if let Some(steps) = rep.get("steps").and_then(|x| x.as_array()) {
                        for st in steps {
                            let step_ok =
                                st.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                            let ms = st.get("ms").and_then(|x| x.as_i64()).unwrap_or(0);
                            let err = s(st, "error");
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(s(st, "step"))
                                        .size(12.0)
                                        .color(palette_color(TEXT_MAIN)),
                                );
                                ui.label(note_rt(
                                    if step_ok {
                                        format!("{} · {ms} ms", tr("通过"))
                                    } else if err.is_empty() {
                                        tr("失败").to_string()
                                    } else {
                                        format!("{}：{}", tr("失败"), err)
                                    },
                                    12.0,
                                ));
                            });
                        }
                    }
                    let top_err = s(rep, "error");
                    if !ok && !top_err.is_empty() {
                        ui.label(note_rt(top_err, 12.0));
                    }
                }
            });
        }

        // ---- 编辑卡 ----
        if self.settings.obj_draft.is_some() {
            ui.add_space(12.0);
            let mut draft = self.settings.obj_draft.take().unwrap_or_default();
            let mut consumed = false;
            settings_card(ui, |ui| {
                section_title(
                    ui,
                    if self.settings.obj_draft_index.is_some() {
                        "编辑存储桶"
                    } else {
                        "新增存储桶"
                    },
                    "Endpoint 留空按厂商自动派生；密钥留空保存则不更换。",
                );
                egui::Grid::new("objstore_bucket_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(tr("厂商"));
                        egui::ComboBox::from_id_salt("obj_provider")
                            .selected_text(tr(obj_provider_label(&draft.provider)))
                            .show_ui(ui, |ui| {
                                for p in ["oss", "cos", "kodo", "s3"] {
                                    ui.selectable_value(
                                        &mut draft.provider,
                                        p.into(),
                                        tr(obj_provider_label(p)),
                                    );
                                }
                            });
                        ui.end_row();
                        ui.label("Bucket");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut draft.bucket).hint_text(
                                if draft.provider == "cos" {
                                    "如 qimu-1250000000（须带 -APPID 后缀）"
                                } else {
                                    "bucket 名称"
                                },
                            ),
                        );
                        ui.end_row();
                        ui.label("Region");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut draft.region)
                                .hint_text(obj_provider_region_hint(&draft.provider)),
                        );
                        ui.end_row();
                        ui.label("Endpoint");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut draft.endpoint)
                                .hint_text("留空按厂商自动派生"),
                        );
                        ui.end_row();
                        ui.label(tr("对象键前缀"));
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut draft.prefix).hint_text("qimu/"),
                        );
                        ui.end_row();
                        ui.label("Access Key");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut draft.access_key),
                        );
                        ui.end_row();
                        ui.label("Secret Key");
                        ui.add_sized(
                            [340.0, 26.0],
                            egui::TextEdit::singleline(&mut draft.secret_key).password(true),
                        );
                        ui.end_row();
                    });
                ui.label(note_rt(
                    tr(if draft.has_access_key {
                        "Access Key：已设置（留空保存则不更换）"
                    } else {
                        "Access Key：未设置"
                    }),
                    12.0,
                ));
                ui.label(note_rt(
                    tr(if draft.has_secret_key {
                        "Secret Key：已设置（留空保存则不更换）"
                    } else {
                        "Secret Key：未设置"
                    }),
                    12.0,
                ));
                if draft.has_access_key || draft.has_secret_key {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.clear_access_key, tr("清除已存 Access Key"));
                        ui.checkbox(&mut draft.clear_secret_key, tr("清除已存 Secret Key"));
                    });
                }
                if draft.provider == "cos" {
                    ui.label(note_rt(
                        tr("腾讯云 COS 的 Bucket 名必须带 -APPID 后缀（如 qimu-1250000000）。"),
                        12.0,
                    ));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if btn_default(ui, tr("测试连通")).clicked()
                        && self.require_org_online("测试连通")
                    {
                        self.obj_test_submit(&draft);
                    }
                    if q_primary_button(ui, tr("保存到列表")).clicked() {
                        if draft.bucket.trim().is_empty() || draft.region.trim().is_empty() {
                            self.msg = tr("Bucket 与 Region 必填").to_string();
                        } else {
                            if draft.clear_access_key {
                                draft.has_access_key = false;
                            }
                            if draft.clear_secret_key {
                                draft.has_secret_key = false;
                            }
                            match self.settings.obj_draft_index {
                                Some(i) if i < self.settings.obj_buckets.len() => {
                                    self.settings.obj_buckets[i] = draft.clone();
                                }
                                _ => self.settings.obj_buckets.push(draft.clone()),
                            }
                            consumed = true;
                        }
                    }
                    if btn_weak(ui, tr("取消")).clicked() {
                        consumed = true;
                    }
                });
            });
            if consumed {
                self.settings.obj_draft_index = None;
            } else {
                self.settings.obj_draft = Some(draft);
            }
        }
    }

    fn obj_row_act(&mut self, idx: usize, act: ObjRowAct) {
        match act {
            ObjRowAct::Edit => {
                if let Some(b) = self.settings.obj_buckets.get(idx) {
                    self.settings.obj_draft = Some(b.clone());
                    self.settings.obj_draft_index = Some(idx);
                    self.settings.obj_confirm_delete = None;
                }
            }
            ObjRowAct::SetPrimary => {
                for (i, b) in self.settings.obj_buckets.iter_mut().enumerate() {
                    b.is_primary = i == idx;
                    if i == idx {
                        b.in_pool = true;
                    }
                }
            }
            ObjRowAct::UnsetPrimary => {
                if let Some(b) = self.settings.obj_buckets.get_mut(idx) {
                    b.is_primary = false;
                }
            }
            ObjRowAct::JoinPool => {
                if let Some(b) = self.settings.obj_buckets.get_mut(idx) {
                    b.in_pool = true;
                }
            }
            ObjRowAct::LeavePool => {
                if let Some(b) = self.settings.obj_buckets.get_mut(idx) {
                    b.in_pool = false;
                    b.is_primary = false;
                }
            }
            ObjRowAct::Test => {
                if let Some(b) = self.settings.obj_buckets.get(idx).cloned() {
                    if self.require_org_online("测试连通") {
                        self.obj_test_submit(&b);
                    }
                }
            }
            ObjRowAct::AskDelete => {
                self.settings.obj_confirm_delete = Some(idx);
            }
            ObjRowAct::CancelDelete => {
                self.settings.obj_confirm_delete = None;
            }
            ObjRowAct::Delete => {
                if idx < self.settings.obj_buckets.len() {
                    self.settings.obj_buckets.remove(idx);
                }
                self.settings.obj_confirm_delete = None;
                if self.settings.obj_draft_index == Some(idx) {
                    self.settings.obj_draft = None;
                    self.settings.obj_draft_index = None;
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum ObjRowAct {
    Edit,
    SetPrimary,
    UnsetPrimary,
    JoinPool,
    LeavePool,
    Test,
    AskDelete,
    CancelDelete,
    Delete,
}
