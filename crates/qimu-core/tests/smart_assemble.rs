//! C 线: AI 快速组装降级路径。

mod common;
use common::temp_root;
use qimu_core::module_model::VersionKind;
use qimu_core::Increment;
use qimu_core::smart_assemble::*;
use qimu_core::store::Store;
use qimu_core::translate::AiSettings;

fn seed_module(store: &mut Store, name: &str, desc: &str, titles: &[&str]) -> String {
    let module = store.create_module_record(name, desc).unwrap();
    let version = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    for (i, t) in titles.iter().enumerate() {
        store
            .append_module_page(&version.id, "zh", &format!("hash-{name}-{i}"), t, "")
            .unwrap();
    }
    store.formalize_module_version(&version.id, Increment::Patch).unwrap();
    module.id
}

fn brief() -> VisitBrief {
    VisitBrief {
        customer: "某电池厂".into(),
        industry: "锂电池".into(),
        focus: "PACK 产线安全".into(),
        minutes: 20,
        language: "zh".into(),
    }
}

#[test]
fn keyword_degrade_picks_only_candidates_with_reasons() {
    let root = temp_root("smart-kw");
    let mut store = Store::open(&root).unwrap();
    seed_module(&mut store, "锂电池 PACK 产线", "动力电池产线方案", &["产线布局", "安全防护"]);
    seed_module(&mut store, "公司介绍", "企业概况", &["发展历程"]);
    // 草稿模块不进候选
    let draft = store.create_module_record("锂电池草稿", "").unwrap();
    let dv = store.create_module_version(&draft.id, VersionKind::Draft, None).unwrap();
    store.append_module_page(&dv.id, "zh", "h", "锂电池页", "").unwrap();

    let candidates = collect_candidates(&store, "zh").unwrap();
    assert_eq!(candidates.len(), 2, "草稿不进候选: {candidates:?}");

    // 未登录 (allow_ai=false) -> 降级且明示
    let plan = assemble_plan(&AiSettings::default(), &candidates, &brief(), false);
    assert!(plan.degraded);
    assert!(plan.notice.contains("降级"), "{}", plan.notice);
    assert_eq!(plan.picks.len(), 1);
    assert_eq!(plan.picks[0].module_name, "锂电池 PACK 产线");
    assert!(plan.picks[0].reason.contains("命中"), "{}", plan.picks[0].reason);
    assert_eq!(plan.total_pages, 2);

    // 已登录但未配置渠道 -> 同样降级
    let plan2 = assemble_plan(&AiSettings::default(), &candidates, &brief(), true);
    assert!(plan2.degraded && plan2.notice.contains("未配置 AI 渠道"));

    // 落地为普通索引, 条目保持最新
    let index_id = create_index_from_plan(&mut store, "拜访演示", &plan).unwrap();
    let indexes = store.list_module_indexes().unwrap();
    assert!(indexes.iter().any(|i| i.id == index_id && i.name == "拜访演示"));
}

#[test]
fn ai_plan_drops_fabricated_ids() {
    let root = temp_root("smart-ai");
    let mut store = Store::open(&root).unwrap();
    let mid = seed_module(&mut store, "储能方案", "家庭储能", &["系统架构"]);
    let candidates = collect_candidates(&store, "zh").unwrap();
    let text = format!(
        "好的: [{{\"module_id\":\"编造的id\",\"reason\":\"x\"}},\
                  {{\"module_id\":\"{mid}\",\"reason\":\"对口储能\"}},\
                  {{\"module_id\":\"{mid}\",\"reason\":\"重复\"}}]"
    );
    let plan = parse_ai_plan(&text, &candidates, &brief()).unwrap();
    assert!(!plan.degraded);
    assert_eq!(plan.picks.len(), 1);
    assert_eq!(plan.picks[0].reason, "对口储能");
    assert!(parse_ai_plan("没有数组", &candidates, &brief()).is_err());
}
