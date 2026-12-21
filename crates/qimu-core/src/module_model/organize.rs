//! Smart-organize report over canonical page entities
//! (line C, first slice; provenance: 我方新增 — no original
//! counterpart).
//!
//! After a bulk import of historical decks the library holds
//! many page entities that are really the same page, near
//! copies of one page, yearly variants of one page, or pages
//! that keep travelling together and probably belong to one
//! module. This module derives a READ-ONLY grouping report
//! in four categories from signals the model already stores
//! — it invents no new fingerprint and writes nothing:
//!
//! 1. `Exact` — the same content fingerprint
//!    (`module_page_contents.fingerprint`): byte-level the
//!    same slide landed as distinct entities.
//! 2. `NumbersOnly` — the same text skeleton with different
//!    digits: title + description + speaker notes with every
//!    digit run masked out are identical, while the digit
//!    runs themselves differ (the 2023/2024 yearly variant).
//!    The stored text surface is title/description/notes —
//!    the full slide text is not persisted — so this signal
//!    reads exactly that surface and says so in its reason.
//! 3. `Similar` — different fingerprints sharing a loose
//!    signal (the same normalized-text fingerprint or the
//!    same loose content fingerprint): the existing
//!    suspected-duplicate derivation
//!    (`suspected_module_page_pairs`), lifted from pairs to
//!    groups.
//! 4. `SameModuleCandidate` — distinct pages that look like
//!    one module's page set: they co-occur in two or more
//!    versions across different modules, or share a chapter
//!    title prefix / title skeleton while living in
//!    different modules.
//!
//! Precedence is exact > numbers-only > similar >
//! same-module: a page claimed by a stronger category never
//! reappears in a weaker one, so the report never asks the
//! same question twice. The report is a hint list only —
//! confirming a group (page merge, building a module from
//! references) is a separate, human-driven flow; nothing
//! here merges, repoints or creates anything.

use super::*;
use std::collections::{HashMap, HashSet};

/// The four organize-report categories, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizeCategory {
    /// Same content fingerprint.
    Exact,
    /// Same text skeleton, different digits.
    NumbersOnly,
    /// Shared loose signal (text / loose fingerprint).
    Similar,
    /// Pages that probably form one module's page set.
    SameModuleCandidate,
}

impl OrganizeCategory {
    fn rank(self) -> usize {
        match self {
            OrganizeCategory::Exact => 0,
            OrganizeCategory::NumbersOnly => 1,
            OrganizeCategory::Similar => 2,
            OrganizeCategory::SameModuleCandidate => 3,
        }
    }
}

/// One page entity as the grouping derivation reads it: the
/// stored signals plus its live placements. The database
/// loader (`organize_report`) builds these; the grouping
/// itself (`group_organize_pages`) is pure over them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizePageInput {
    pub page_id: String,
    pub title: String,
    pub description: String,
    pub notes_text: String,
    pub fingerprint: String,
    pub text_fp: String,
    pub loose_fp: String,
    /// The anchor reference (first live placement in
    /// version-id order, `module_page_anchor`'s seat): the
    /// thumbnail address and the reference a later confirm
    /// flow would act on.
    pub reference_id: String,
    pub thumb_version_id: String,
    pub thumb_pos: usize,
    pub module_id: String,
    pub module_name: String,
    /// Every live module referencing the page.
    pub module_ids: Vec<String>,
    /// Every live version referencing the page (the
    /// co-occurrence signal's raw material).
    pub version_ids: Vec<String>,
}

/// One page in a report group, as the client renders it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizePage {
    pub page_id: String,
    pub title: String,
    pub reference_id: String,
    pub thumb_version_id: String,
    pub thumb_pos: usize,
    pub module_id: String,
    pub module_name: String,
}

/// One group of the report: a category, the human-readable
/// reason the pages were grouped, and the pages. For a
/// same-module candidate, `suggested_name` carries the
/// shared chapter prefix when one named the group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizeGroup {
    pub category: OrganizeCategory,
    pub reason: String,
    pub suggested_name: String,
    pub pages: Vec<OrganizePage>,
}

/// The whole report: groups in category order plus the
/// scanned-page count, so the surface can state its
/// denominator instead of implying a whole-library verdict
/// it did not compute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizeReport {
    pub groups: Vec<OrganizeGroup>,
    pub scanned_pages: usize,
}

/// Groups kept per category; a bulk import can produce
/// hundreds of exact groups and the report is a work list,
/// not a dump. The cap is per category so a flood of exact
/// duplicates cannot crowd out the weaker categories.
const MAX_GROUPS_PER_CATEGORY: usize = 50;
/// Pages listed per group (the rest still exist; the group
/// reason states the full count when truncated).
const MAX_PAGES_PER_GROUP: usize = 12;
/// A version with more pages than this contributes no
/// co-occurrence pairs: pair counting inside a giant deck
/// is quadratic noise — everything in one huge deck
/// "co-occurs" with everything else.
const MAX_COOCCURRENCE_VERSION_PAGES: usize = 200;
/// Shortest text skeleton (masked, alphanumeric chars) the
/// numbers-only signal trusts. Below this, titles like
/// 目录1 / 目录2 would group on nothing.
const MIN_SKELETON_CHARS: usize = 8;
/// Shortest chapter prefix / title skeleton the
/// same-module signal trusts.
const MIN_CHAPTER_CHARS: usize = 4;

/// Mask every digit run in `text` to a single `#`, keeping
/// alphanumeric characters lower-cased and dropping the
/// rest; also return the digit runs themselves, in order.
/// Two pages whose masked forms match but whose digit runs
/// differ are the numbers-only shape.
fn text_skeleton(text: &str) -> (String, Vec<String>) {
    let mut skeleton = String::new();
    let mut digits: Vec<String> = Vec::new();
    let mut run = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() || ('０'..='９').contains(&c) {
            // Fold full-width digits to ASCII so ２０２４ and
            // 2024 are the same number, not a "difference".
            let d = if c.is_ascii_digit() {
                c
            } else {
                char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c)
            };
            run.push(d);
            continue;
        }
        if !run.is_empty() {
            skeleton.push('#');
            digits.push(std::mem::take(&mut run));
        }
        if c.is_alphanumeric() {
            skeleton.extend(c.to_lowercase());
        }
    }
    if !run.is_empty() {
        skeleton.push('#');
        digits.push(run);
    }
    (skeleton, digits)
}

/// The chapter prefix of a title: the segment before the
/// first chapter separator (产品介绍：动力电池 → 产品介绍),
/// normalized for matching, with the original segment kept
/// for display. `None` when the title carries no separator
/// or the prefix is too short to mean anything.
fn chapter_prefix(title: &str) -> Option<(String, String)> {
    let cut = title
        .char_indices()
        .find(|(_, c)| matches!(c, '：' | ':' | '—' | '–' | '-' | '·' | '|' | '/'))
        .map(|(i, _)| i)?;
    let head = title[..cut].trim();
    let (normalized, _) = text_skeleton(head);
    if normalized.chars().count() < MIN_CHAPTER_CHARS {
        return None;
    }
    Some((normalized, head.to_string()))
}

/// Union-find over page indexes, for the signal-join
/// categories (similar, same-module).
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        UnionFind {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
    fn components(&mut self) -> Vec<Vec<usize>> {
        let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
        for i in 0..self.parent.len() {
            let root = self.find(i);
            by_root.entry(root).or_default().push(i);
        }
        by_root.into_values().filter(|c| c.len() >= 2).collect()
    }
}

fn page_view(input: &OrganizePageInput) -> OrganizePage {
    OrganizePage {
        page_id: input.page_id.clone(),
        title: input.title.clone(),
        reference_id: input.reference_id.clone(),
        thumb_version_id: input.thumb_version_id.clone(),
        thumb_pos: input.thumb_pos,
        module_id: input.module_id.clone(),
        module_name: input.module_name.clone(),
    }
}

/// Build one report group from member indexes: pages sorted
/// by (module name, title, page id) for a stable list,
/// truncated to the per-group cap with the full count named
/// in the reason when truncation bites.
fn make_group(
    inputs: &[OrganizePageInput],
    category: OrganizeCategory,
    reason: String,
    suggested_name: String,
    mut members: Vec<usize>,
) -> OrganizeGroup {
    members.sort_by(|&a, &b| {
        (&inputs[a].module_name, &inputs[a].title, &inputs[a].page_id).cmp(&(
            &inputs[b].module_name,
            &inputs[b].title,
            &inputs[b].page_id,
        ))
    });
    let total = members.len();
    let pages: Vec<OrganizePage> = members
        .into_iter()
        .take(MAX_PAGES_PER_GROUP)
        .map(|i| page_view(&inputs[i]))
        .collect();
    let reason = if total > pages.len() {
        format!("{reason}（共 {total} 页，仅列前 {} 页）", pages.len())
    } else {
        reason
    };
    OrganizeGroup {
        category,
        reason,
        suggested_name,
        pages,
    }
}

/// The pure grouping derivation: four categories over the
/// stored signals, strongest first, a claimed page never
/// reappearing in a weaker category. Reads only `inputs`;
/// writes nothing anywhere.
pub fn group_organize_pages(inputs: &[OrganizePageInput]) -> Vec<OrganizeGroup> {
    let mut claimed: HashSet<usize> = HashSet::new();
    let mut groups: Vec<OrganizeGroup> = Vec::new();

    // 1. Exact: one content fingerprint, several entities.
    {
        let mut by_fp: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, p) in inputs.iter().enumerate() {
            if !p.fingerprint.is_empty() {
                by_fp.entry(p.fingerprint.as_str()).or_default().push(i);
            }
        }
        let mut found: Vec<Vec<usize>> = by_fp.into_values().filter(|g| g.len() >= 2).collect();
        found.sort_by_key(|g| g[0]);
        for members in found {
            for &i in &members {
                claimed.insert(i);
            }
            groups.push(make_group(
                inputs,
                OrganizeCategory::Exact,
                "内容指纹完全相同，是同一页的不同实体".into(),
                String::new(),
                members,
            ));
        }
    }

    // 2. Numbers-only: same masked skeleton over the stored
    // text surface, different digit runs.
    {
        let mut by_skeleton: HashMap<String, Vec<(usize, Vec<String>)>> = HashMap::new();
        for (i, p) in inputs.iter().enumerate() {
            if claimed.contains(&i) {
                continue;
            }
            let surface = format!("{}\n{}\n{}", p.title, p.description, p.notes_text);
            let (skeleton, digits) = text_skeleton(&surface);
            if digits.is_empty() || skeleton.chars().count() < MIN_SKELETON_CHARS {
                continue;
            }
            by_skeleton.entry(skeleton).or_default().push((i, digits));
        }
        let mut found: Vec<Vec<usize>> = Vec::new();
        for members in by_skeleton.into_values() {
            if members.len() < 2 {
                continue;
            }
            let distinct: HashSet<&Vec<String>> = members.iter().map(|(_, d)| d).collect();
            if distinct.len() < 2 {
                continue;
            }
            found.push(members.into_iter().map(|(i, _)| i).collect());
        }
        found.sort_by_key(|g| g[0]);
        for members in found {
            for &i in &members {
                claimed.insert(i);
            }
            groups.push(make_group(
                inputs,
                OrganizeCategory::NumbersOnly,
                "标题/摘要/讲稿的文字骨架相同，仅数字不同（多为年度或数值版本）".into(),
                String::new(),
                members,
            ));
        }
    }

    // 3. Similar: shared loose signal, different exact
    // fingerprints (exact twins are already claimed above;
    // the fingerprint inequality mirrors the suspected-pair
    // derivation this category lifts to groups).
    {
        let mut uf = UnionFind::new(inputs.len());
        {
            let mut by_signal: HashMap<&str, Vec<usize>> = HashMap::new();
            for (i, p) in inputs.iter().enumerate() {
                if claimed.contains(&i) {
                    continue;
                }
                // A shared heading or sparse template text alone is not a
                // visual match. Never link unrelated slides transitively by text.
                let key = &p.loose_fp;
                if !key.is_empty() {
                    by_signal.entry(key.as_str()).or_default().push(i);
                }
            }
            for members in by_signal.into_values() {
                for w in members.windows(2) {
                    if inputs[w[0]].fingerprint != inputs[w[1]].fingerprint {
                        uf.union(w[0], w[1]);
                    }
                }
            }
        }
        let mut found: Vec<Vec<usize>> = uf
            .components()
            .into_iter()
            .map(|c| c.into_iter().filter(|i| !claimed.contains(i)).collect())
            .filter(|c: &Vec<usize>| c.len() >= 2)
            .collect();
        found.sort_by_key(|g| g[0]);
        for members in found {
            let shares_text = {
                let mut seen: HashSet<&str> = HashSet::new();
                members.iter().any(|&i| {
                    !inputs[i].text_fp.is_empty() && !seen.insert(inputs[i].text_fp.as_str())
                })
            };
            let reason = if shares_text {
                "页面文字完全相同，但内容指纹不同（版式或画面有别）"
            } else {
                "版式和内容相似，仅供人工核对，没有自动合并"
            };
            for &i in &members {
                claimed.insert(i);
            }
            groups.push(make_group(
                inputs,
                OrganizeCategory::Similar,
                reason.into(),
                String::new(),
                members,
            ));
        }
    }

    // 4. Same-module candidates: co-occurrence across
    // versions, shared chapter prefix, or shared title
    // skeleton — always spanning at least two anchor
    // modules (pages already in one module need no hint).
    {
        let free: Vec<usize> = (0..inputs.len()).filter(|i| !claimed.contains(i)).collect();
        let mut uf = UnionFind::new(inputs.len());
        // Edge reasons per root are collected loosely: the
        // first signal that linked a component names it.
        let mut edge_reason: HashMap<usize, &'static str> = HashMap::new();
        let mut suggested: HashMap<usize, String> = HashMap::new();
        let mut link =
            |uf: &mut UnionFind, a: usize, b: usize, reason: &'static str, name: Option<String>| {
                if inputs[a].module_id == inputs[b].module_id {
                    return;
                }
                uf.union(a, b);
                // Recorded per member, not per root: later unions
                // move the root, the members stay findable.
                edge_reason.entry(a).or_insert(reason);
                edge_reason.entry(b).or_insert(reason);
                if let Some(name) = name {
                    suggested.entry(a).or_insert_with(|| name.clone());
                    suggested.entry(b).or_insert(name);
                }
            };

        // Co-occurrence: pairs sharing >= 2 versions.
        {
            let mut by_version: HashMap<&str, Vec<usize>> = HashMap::new();
            for &i in &free {
                for v in &inputs[i].version_ids {
                    by_version.entry(v.as_str()).or_default().push(i);
                }
            }
            let mut pair_count: HashMap<(usize, usize), usize> = HashMap::new();
            for members in by_version.into_values() {
                if members.len() < 2 || members.len() > MAX_COOCCURRENCE_VERSION_PAGES {
                    continue;
                }
                for x in 0..members.len() {
                    for y in (x + 1)..members.len() {
                        let (a, b) = if members[x] < members[y] {
                            (members[x], members[y])
                        } else {
                            (members[y], members[x])
                        };
                        if a != b {
                            *pair_count.entry((a, b)).or_default() += 1;
                        }
                    }
                }
            }
            let mut pairs: Vec<(usize, usize)> = pair_count
                .into_iter()
                .filter(|(_, n)| *n >= 2)
                .map(|(pair, _)| pair)
                .collect();
            pairs.sort();
            for (a, b) in pairs {
                link(&mut uf, a, b, "多次在同一版本中共同出现", None);
            }
        }

        // Chapter prefix and title skeleton.
        {
            let mut by_prefix: HashMap<String, (String, Vec<usize>)> = HashMap::new();
            let mut by_title_skeleton: HashMap<String, Vec<usize>> = HashMap::new();
            for &i in &free {
                if let Some((normalized, head)) = chapter_prefix(&inputs[i].title) {
                    by_prefix
                        .entry(normalized)
                        .or_insert_with(|| (head, Vec::new()))
                        .1
                        .push(i);
                }
                let (skeleton, _) = text_skeleton(&inputs[i].title);
                if skeleton.chars().count() >= MIN_CHAPTER_CHARS {
                    by_title_skeleton.entry(skeleton).or_default().push(i);
                }
            }
            let mut prefixes: Vec<(String, Vec<usize>)> = by_prefix
                .into_values()
                .filter(|(_, g)| g.len() >= 2)
                .collect();
            prefixes.sort_by_key(|(_, g)| g[0]);
            for (head, members) in prefixes {
                for w in members.windows(2) {
                    link(&mut uf, w[0], w[1], "标题同属一个章节", Some(head.clone()));
                }
            }
            let mut skeletons: Vec<Vec<usize>> = by_title_skeleton
                .into_values()
                .filter(|g| g.len() >= 2)
                .collect();
            skeletons.sort_by_key(|g| g[0]);
            for members in skeletons {
                for w in members.windows(2) {
                    link(&mut uf, w[0], w[1], "标题骨架相同", None);
                }
            }
        }

        let mut found: Vec<Vec<usize>> = uf
            .components()
            .into_iter()
            .map(|c| c.into_iter().filter(|i| !claimed.contains(i)).collect())
            .filter(|c: &Vec<usize>| {
                c.len() >= 2
                    && c.iter()
                        .map(|&i| inputs[i].module_id.as_str())
                        .collect::<HashSet<_>>()
                        .len()
                        >= 2
            })
            .collect();
        found.sort_by_key(|g| g[0]);
        for members in found {
            // The component's root may have moved since its
            // first edge was recorded; fall back to any
            // member's recorded reason, then the generic one.
            let reason = members
                .iter()
                .find_map(|&i| edge_reason.get(&i).copied())
                .unwrap_or("疑似同一模块的页面集合");
            let name = members
                .iter()
                .find_map(|&i| suggested.get(&i).cloned())
                .unwrap_or_default();
            groups.push(make_group(
                inputs,
                OrganizeCategory::SameModuleCandidate,
                format!("{reason}，疑似同一模块的页面集合"),
                name,
                members,
            ));
        }
    }

    // Category order, per-category cap, stable within a
    // category by first page title.
    groups.sort_by(|a, b| {
        a.category.rank().cmp(&b.category.rank()).then_with(|| {
            a.pages
                .first()
                .map(|p| p.title.as_str())
                .cmp(&b.pages.first().map(|p| p.title.as_str()))
        })
    });
    let mut kept: Vec<OrganizeGroup> = Vec::new();
    let mut per_category: HashMap<usize, usize> = HashMap::new();
    for group in groups {
        let n = per_category.entry(group.category.rank()).or_default();
        if *n >= MAX_GROUPS_PER_CATEGORY {
            continue;
        }
        *n += 1;
        kept.push(group);
    }
    kept
}

/// Load every live, referenced, unconsumed page entity with
/// its stored signals and live placements, derive the
/// four-category report, and — when `scope_module_ids` is
/// non-empty — keep only groups touching the scope (the
/// after-import seat passes the modules the import landed
/// into; grouping itself always reads the whole library so
/// an imported page can group with a pre-existing one).
/// Read-only: no row is written on any path.
pub fn organize_report(
    conn: &Connection,
    scope_module_ids: &[String],
) -> rusqlite::Result<OrganizeReport> {
    // Live placements per page, anchor first (version-id
    // order, then position — `module_page_anchor`'s seat).
    // Trashed modules/versions are not placements: a page
    // only reachable through the recycle bin is not part of
    // the working library this report organizes.
    let mut placements: HashMap<String, Vec<(String, String, i64, String, String)>> =
        HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT r.page_id, r.id, l.version_id, r.position, v.module_id, m.name
             FROM module_page_references r
             JOIN module_page_groups g ON g.id=r.group_id
             JOIN module_language_contents l ON l.id=g.language_content_id
             JOIN module_versions v ON v.id=l.version_id
             JOIN modules m ON m.id=v.module_id
             WHERE NOT EXISTS (SELECT 1 FROM module_trash t WHERE t.module_id=v.module_id)
               AND NOT EXISTS (SELECT 1 FROM module_version_trash t WHERE t.version_id=v.id)
             ORDER BY r.page_id, l.version_id, r.position, r.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        for row in rows {
            let (page_id, reference_id, version_id, position, module_id, module_name) = row?;
            placements.entry(page_id).or_default().push((
                reference_id,
                version_id,
                position,
                module_id,
                module_name,
            ));
        }
    }

    let mut inputs: Vec<OrganizePageInput> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT p.id, p.title, p.description,
                    COALESCE(c.fingerprint,''), COALESCE(c.text_fp,''),
                    COALESCE(c.loose_fp,''), COALESCE(c.notes_text,'')
             FROM module_pages p
             LEFT JOIN module_page_contents c ON c.page_id=p.id
             WHERE NOT EXISTS (SELECT 1 FROM module_page_merges mg WHERE mg.loser_id=p.id)
             ORDER BY p.created_ms, p.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        for row in rows {
            let (page_id, title, description, fingerprint, text_fp, loose_fp, notes_text) = row?;
            let Some(places) = placements.get(&page_id) else {
                continue;
            };
            let (reference_id, thumb_version_id, position, module_id, module_name) =
                places[0].clone();
            let mut module_ids: Vec<String> = Vec::new();
            let mut version_ids: Vec<String> = Vec::new();
            for (_, version_id, _, mid, _) in places {
                if !module_ids.contains(mid) {
                    module_ids.push(mid.clone());
                }
                if !version_ids.contains(version_id) {
                    version_ids.push(version_id.clone());
                }
            }
            inputs.push(OrganizePageInput {
                page_id,
                title,
                description,
                notes_text,
                fingerprint,
                text_fp,
                loose_fp,
                reference_id,
                thumb_version_id,
                thumb_pos: position.max(0) as usize,
                module_id,
                module_name,
                module_ids,
                version_ids,
            });
        }
    }

    let scanned_pages = inputs.len();
    let mut groups = group_organize_pages(&inputs);
    if !scope_module_ids.is_empty() {
        let scope: HashSet<&str> = scope_module_ids.iter().map(String::as_str).collect();
        let by_id: HashMap<&str, &OrganizePageInput> =
            inputs.iter().map(|p| (p.page_id.as_str(), p)).collect();
        groups.retain(|group| {
            group.pages.iter().any(|page| {
                by_id.get(page.page_id.as_str()).is_some_and(|input| {
                    input.module_ids.iter().any(|m| scope.contains(m.as_str()))
                })
            })
        });
    }
    Ok(OrganizeReport {
        groups,
        scanned_pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(
        page_id: &str,
        title: &str,
        module_id: &str,
        version_ids: &[&str],
    ) -> OrganizePageInput {
        OrganizePageInput {
            page_id: page_id.into(),
            title: title.into(),
            description: String::new(),
            notes_text: String::new(),
            fingerprint: format!("fp-{page_id}"),
            text_fp: format!("text-{page_id}"),
            loose_fp: format!("loose-{page_id}"),
            reference_id: format!("ref-{page_id}"),
            thumb_version_id: version_ids.first().copied().unwrap_or_default().into(),
            thumb_pos: 0,
            module_id: module_id.into(),
            module_name: format!("模块{module_id}"),
            module_ids: vec![module_id.into()],
            version_ids: version_ids.iter().map(|v| v.to_string()).collect(),
        }
    }

    fn categories(groups: &[OrganizeGroup]) -> Vec<OrganizeCategory> {
        groups.iter().map(|g| g.category).collect()
    }

    fn member_ids(group: &OrganizeGroup) -> Vec<&str> {
        let mut ids: Vec<&str> = group.pages.iter().map(|p| p.page_id.as_str()).collect();
        ids.sort();
        ids
    }

    #[test]
    fn exact_fingerprint_twins_group_first_and_claim_their_pages() {
        let mut a = input("a", "公司介绍", "m1", &["v1"]);
        let mut b = input("b", "公司介绍", "m2", &["v2"]);
        a.fingerprint = "fp-same".into();
        b.fingerprint = "fp-same".into();
        // The twins also share a loose signal and a title:
        // precedence keeps them out of every weaker category.
        a.loose_fp = "loose-same".into();
        b.loose_fp = "loose-same".into();
        let c = input("c", "完全无关的页面标题", "m3", &["v3"]);
        let groups = group_organize_pages(&[a, b, c]);
        assert_eq!(categories(&groups), vec![OrganizeCategory::Exact]);
        assert_eq!(member_ids(&groups[0]), vec!["a", "b"]);
    }

    #[test]
    fn numbers_only_variants_group_by_skeleton_not_by_digits() {
        let mut a = input("a", "年度经营数据 2023", "m1", &["v1"]);
        let mut b = input("b", "年度经营数据 2024", "m2", &["v2"]);
        a.description = "营收 120 亿元".into();
        b.description = "营收 150 亿元".into();
        // Same skeleton AND same digits is not numbers-only
        // (it is either exact or similar, decided elsewhere).
        let mut c = input("c", "年度经营数据 2023", "m3", &["v3"]);
        c.description = "营收 120 亿元".into();
        // A short skeleton never groups, digits or not.
        let d = input("d", "目录 1", "m4", &["v4"]);
        let e = input("e", "目录 2", "m5", &["v5"]);
        let groups = group_organize_pages(&[a, b, c, d, e]);
        let numbers: Vec<&OrganizeGroup> = groups
            .iter()
            .filter(|g| g.category == OrganizeCategory::NumbersOnly)
            .collect();
        assert_eq!(numbers.len(), 1);
        assert_eq!(member_ids(numbers[0]), vec!["a", "b", "c"]);
        assert!(groups
            .iter()
            .all(|g| !member_ids(g).contains(&"d") && !member_ids(g).contains(&"e")));
    }

    #[test]
    fn shared_text_does_not_bridge_distinct_pages() {
        let mut a = input("a", "甲页", "m1", &["v1"]);
        let mut b = input("b", "乙页", "m2", &["v2"]);
        let mut c = input("c", "丙页", "m3", &["v3"]);
        // a-b share the text fingerprint, b-c the loose one:
        // only b-c have enough evidence to show as visually similar.
        a.text_fp = "text-shared".into();
        b.text_fp = "text-shared".into();
        b.loose_fp = "loose-shared".into();
        c.loose_fp = "loose-shared".into();
        let d = input("d", "丁页", "m4", &["v4"]);
        let groups = group_organize_pages(&[a, b, c, d]);
        assert_eq!(categories(&groups), vec![OrganizeCategory::Similar]);
        assert_eq!(member_ids(&groups[0]), vec!["b", "c"]);
        assert!(groups[0].reason.contains("人工核对"));
    }

    #[test]
    fn same_module_candidates_need_cross_module_signals() {
        // Co-occurrence: a and b travel together in two
        // versions of different modules.
        let a = input("a", "动力电池概览", "m1", &["v1", "v2"]);
        let b = input("b", "储能系统概览", "m2", &["v1", "v2"]);
        // Chapter prefix across modules, with a suggested
        // name from the shared head.
        let c = input("c", "产品介绍：动力电池", "m3", &["v3"]);
        let d = input("d", "产品介绍：储能系统", "m4", &["v4"]);
        // Same chapter, same module: no hint needed.
        let e = input("e", "售后服务：保修政策", "m5", &["v5"]);
        let f = input("f", "售后服务：维修网点", "m5", &["v5"]);
        // One shared version is not co-occurrence.
        let g = input("g", "孤页甲", "m6", &["v6"]);
        let h = input("h", "孤页乙", "m7", &["v6"]);
        let groups = group_organize_pages(&[a, b, c, d, e, f, g, h]);
        assert_eq!(
            categories(&groups),
            vec![
                OrganizeCategory::SameModuleCandidate,
                OrganizeCategory::SameModuleCandidate
            ]
        );
        let co = groups
            .iter()
            .find(|g| member_ids(g) == vec!["a", "b"])
            .expect("co-occurrence group");
        assert!(co.reason.contains("共同出现"));
        let chapter = groups
            .iter()
            .find(|g| member_ids(g) == vec!["c", "d"])
            .expect("chapter group");
        assert_eq!(chapter.suggested_name, "产品介绍");
        assert!(groups.iter().all(|g| {
            let ids = member_ids(g);
            !ids.contains(&"e") && !ids.contains(&"g")
        }));
    }

    #[test]
    fn report_over_the_database_is_scoped_and_writes_nothing() {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let m1 = create_module(&conn, "历史稿一", "").unwrap();
        let m2 = create_module(&conn, "历史稿二", "").unwrap();
        let m3 = create_module(&conn, "无关模块", "").unwrap();
        let v1 = create_version(&conn, &m1.id, VersionKind::Draft, None).unwrap();
        let v2 = create_version(&conn, &m2.id, VersionKind::Draft, None).unwrap();
        let v3 = create_version(&conn, &m3.id, VersionKind::Draft, None).unwrap();
        // Exact twins across m1/m2; an unrelated page in m3.
        let a = append_page_with_content_full(
            &mut conn,
            &v1.id,
            "zh",
            "hash-a",
            "fp-same",
            "text-a",
            "loose-a",
            "公司介绍",
            "",
            "",
        )
        .unwrap();
        let b = append_page_with_content_full(
            &mut conn,
            &v2.id,
            "zh",
            "hash-b",
            "fp-same",
            "text-b",
            "loose-b",
            "公司介绍",
            "",
            "",
        )
        .unwrap();
        let _c = append_page_with_content_full(
            &mut conn,
            &v3.id,
            "zh",
            "hash-c",
            "fp-c",
            "text-c",
            "loose-c",
            "毫不相干的另一页",
            "",
            "",
        )
        .unwrap();

        let merges_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM module_page_merges", [], |r| r.get(0))
            .unwrap();
        let refs_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM module_page_references", [], |r| {
                r.get(0)
            })
            .unwrap();

        // Scoped to the import's landing module, the group
        // still reaches the pre-existing twin in m2.
        let report = organize_report(&conn, std::slice::from_ref(&m1.id)).unwrap();
        assert_eq!(report.scanned_pages, 3);
        assert_eq!(categories(&report.groups), vec![OrganizeCategory::Exact]);
        let mut expected = vec![a.id.as_str(), b.id.as_str()];
        expected.sort();
        assert_eq!(member_ids(&report.groups[0]), expected);

        // Scoped elsewhere, the group is out of the report.
        let report = organize_report(&conn, std::slice::from_ref(&m3.id)).unwrap();
        assert!(report.groups.is_empty());

        // The report wrote nothing: no merge record, no
        // reference moved — confirmation is another flow.
        let merges_after: i64 = conn
            .query_row("SELECT COUNT(*) FROM module_page_merges", [], |r| r.get(0))
            .unwrap();
        let refs_after: i64 = conn
            .query_row("SELECT COUNT(*) FROM module_page_references", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(merges_before, merges_after);
        assert_eq!(refs_before, refs_after);
    }
}
