//! 删除结算：底栏删除目标的计算与执行。

use crate::*;
use super::*;

impl App {
    /// sdDel's targets for the current context (user ruling
    /// 2026-11-25: clickable whenever anything is selected, on
    /// any page). Resolution per page:
    /// - Content, block detail open: the clicked history
    ///   version when one is selected (deleting it deletes THAT
    ///   version), else the open block itself. (A page
    ///   selection never reaches this list: both callers route
    ///   it to the page delete first, user ruling 2026-12-01.)
    /// - Content, wall: the canonical wall's own selection
    ///   (ContentState) names whole-module targets, kind
    ///   "module" — execution arms the face's standard
    ///   confirm, and the confirmed answer moves each
    ///   module into the module bin whole (line XT-6, gap
    ///   G5). The legacy resolution below it (the
    ///   multi-selection, else the anchor card — 单页 and
    ///   模块 are both "unit" targets) stands for the
    ///   frames that still write the legacy wall fields.
    ///   Unsplit lazy wrappers never appear (their cards take
    ///   no selection; filtered again here so a stale selection
    ///   can never name one).
    /// - Content, canonical detail (line WC): the ACTIVE
    ///   version — its landing is the canonical bin (the
    ///   in-face version delete's route), never the legacy
    ///   trash batch.
    /// - Index: the open index, else the wall's selected
    ///   card — the landing is the face's own delete
    ///   confirm, armed at execution (line WC).
    /// - Products, detail open: the open product — execution
    ///   arms the face's own two-step delete confirm (line
    ///   WC). Products, wall: the wall selection — kind
    ///   "product_wall", execution arms the wall's own
    ///   standard confirm; the bar never deletes a product
    ///   directly (line XT-6, gap G10).
    /// - Trash: the sections' selections — kinds
    ///   "trash_purge" / "trash_module" / "trash_index" /
    ///   "trash_item", execution arms each section's own
    ///   purge confirm; the bar never purges directly
    ///   (line XT-6, gap G10).
    /// - Showroom: the open deck's entry, else the plaza wall's
    ///   selected card.
    /// Everywhere else (home, trash, settings, messages):
    /// nothing — the button greys.
    pub(crate) fn deckbar_delete_targets(&self) -> Vec<DelTarget> {
        // The ONE delete resolver (S7): menu, Delete key
        // and bottom bar all name their targets here and
        // execute through deckbar_delete_selection. Kinds:
        // page (page references, #31/#105), module,
        // module_version, module_index, index_entry,
        // showroom (presentation; takedown vs local list
        // removal decided at execution by permission),
        // library (un-bookmark), share (delete the share
        // record, updates stop), product / product_wall /
        // admin_product (admin: takedown vs own-list
        // removal), product_material, message,
        // trash_purge / trash_module / trash_index /
        // trash_item.
        //
        // A page-reference selection claims the delete
        // first on its faces (the precedence both callers
        // always had, now named as kind "page" here so
        // the resolver is the whole story): the #105 rail
        // when a Light tops the stack, else the #31
        // face's selected references.
        if let Some((_, ids)) = self.light_rail_delete_ctx() {
            return ids
                .into_iter()
                .map(|id| DelTarget {
                    kind: "page",
                    id,
                    label: "页面引用".to_string(),
                })
                .collect();
        }
        if matches!(self.overlays.last(), Some(Overlay::Light(_))) {
            return Vec::new();
        }
        if self.page == Page::Content {
            if let Some((_, _, ids)) = self.canonical_delete_ctx() {
                return ids
                    .into_iter()
                    .map(|id| DelTarget {
                        kind: "page",
                        id,
                        label: "页面引用".to_string(),
                    })
                    .collect();
            }
        }
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    // Canonical frame (line WC): the target is
                    // the ACTIVE version, kind "module_version"
                    // — execution moves it to the canonical
                    // bin through the in-face delete's route.
                    // The legacy resolution below must never
                    // see a canonical frame: its unit id is a
                    // module id the legacy trash route does
                    // not know. (A page-ref selection never
                    // reaches this list: both callers route it
                    // to the page-ref delete first.)
                    if let Some(cu) = &st.canonical {
                        if !cu.found {
                            return Vec::new();
                        }
                        return match cu.selected() {
                            Some(version) => vec![DelTarget {
                                kind: "module_version",
                                id: version.id.clone(),
                                label: format!(
                                    "{} · {}",
                                    s(&cu.module, "name"),
                                    version.label()
                                ),
                            }],
                            None => Vec::new(),
                        };
                    }
                    Vec::new()
                }
                ContentFrame::Wall(_w) => {
                    // Canonical wall first (line XT-6, gap G5):
                    // the #30 wall's live selection is the
                    // ContentState pair, and it names MODULE
                    // targets — the legacy WallState fields
                    // below are never written by the canonical
                    // wall, which is why this seat had no
                    // landing. During a build-an-index session
                    // the wall is a picking face and the bar
                    // stands down (the session's own bar
                    // governs).
                    if self.build_index.is_none() {
                        let canon_ids: Vec<String> = effective_selection(
                            &self.content.module_selected_id,
                            &self.content.module_multi,
                        );
                        if !canon_ids.is_empty() {
                            let modules = self
                                .call_work("GET", "/v1/modules", None)
                                .ok()
                                .and_then(|v| {
                                    v.get("modules").and_then(Value::as_array).cloned()
                                })
                                .unwrap_or_default();
                            return canon_ids
                                .into_iter()
                                .map(|id| {
                                    let label = modules
                                        .iter()
                                        .find(|m| s(m, "id") == id)
                                        .map(|m| s(m, "name"))
                                        .filter(|n| !n.is_empty())
                                        .unwrap_or_else(|| id.clone());
                                    DelTarget { kind: "module", id, label }
                                })
                                .collect();
                        }
                    }
                    Vec::new()
                }
            },
            Page::Index => {
                if self.index.canonical_selected_id.is_some() && !self.canonical_entry_wall_active() {
                    return Vec::new();
                }
                // An active entry card deletes the ENTRY
                // (it leaves the index; the module stays),
                // ahead of the index itself — the menu's
                // entry delete, named here for key/bar.
                if let Some(entry_id) = self.canonical_active_entry_id() {
                    return vec![DelTarget {
                        kind: "index_entry",
                        id: entry_id,
                        label: "条目".to_string(),
                    }];
                }
                // The canonical face's index (line WC): the
                // open index, else the wall's selected card.
                // Kind "module_index" routes at execution to
                // the face's own delete landing (the standard
                // confirm armed on the manage state), never
                // to the trash batch. The label comes from
                // the same list read the share seat spends on
                // this face.
                // An open index is its own object; on the
                // wall the effective selection names every
                // picked index (S2).
                let ids = match &self.index.canonical_selected_id {
                    Some(id) => vec![id.clone()],
                    None => effective_selection(
                        &self.index.canonical_wall_selected_id,
                        &self.index.canonical_wall_multi,
                    ),
                };
                if ids.is_empty() {
                    return Vec::new();
                }
                let indexes = self
                    .call_work("GET", "/v1/module-indexes", None)
                    .ok()
                    .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                ids.into_iter()
                    .filter_map(|id| {
                        indexes.iter().find(|ix| s(ix, "id") == id).map(
                            |record| DelTarget {
                                kind: "module_index",
                                id,
                                label: s(record, "name"),
                            },
                        )
                    })
                    .collect()
            }
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(st) => {
                    // 整份语言切换 (lang-switch line C): the
                    // switched view is read-only — the deck's
                    // delete target retires while it lasts
                    // (the bar button and the Delete key read
                    // these same targets).
                    if st.view_lang.is_some() {
                        return Vec::new();
                    }
                    // A picked page deletes the PAGE (it
                    // leaves the working order; 另存为我的
                    // 演示 materializes it), never the
                    // whole deck under it — the #31 page
                    // selection's precedence, one face over.
                    if let Some(at) = st.selected_page {
                        if at < deck_display_pages(st).len() {
                            return vec![DelTarget {
                                kind: "deck_page",
                                id: at.to_string(),
                                label: format!("第 {} 页", at + 1),
                            }];
                        }
                    }
                    let id = s(&st.item, "id");
                    if id.is_empty() {
                        Vec::new()
                    } else if id.contains('@') {
                        // A deck opened from a history row
                        // deletes nothing here (the history
                        // face owns version removal); a deck
                        // opened from its wall shortcut
                        // deletes the shortcut, by kind.
                        if st.item["release_shortcut"].as_bool() == Some(true) {
                            vec![DelTarget {
                                kind: "shortcut",
                                id,
                                label: s(&st.item, "title"),
                            }]
                        } else {
                            Vec::new()
                        }
                    } else {
                        vec![DelTarget {
                            kind: "showroom",
                            id,
                            label: s(&st.item, "title"),
                        }]
                    }
                }
                SrFrame::History(page) => page.selection().map(|row| DelTarget {
                    kind: "release",
                    id: s(row, "id"),
                    label: s(row, "release_tag"),
                }).into_iter().collect(),
                SrFrame::Wall => {
                    // The effective set (the shared selection
                    // model): every picked card resolves its
                    // own target by provenance. The 「我的」
                    // zone split (user ruling 2026-11-27)
                    // holds per card — a library bookmark is
                    // a LIBRARY target, not a showroom one:
                    // the bottom-bar delete un-bookmarks it
                    // (deckbar_delete_selection POSTs
                    // /v1/library/{lid}/delete), it does NOT
                    // trash the deck itself; the target id is
                    // the item id (the selection value), the
                    // library row id is resolved from
                    // library_refs at execution time. My own
                    // decks and public decks trash as
                    // showroom targets. Received shares
                    // name share-record targets in their
                    // own arm below.
                    let mut out = Vec::new();
                    let zone = self.showroom.zone.clone();
                    // The merged walls' entries carry each
                    // card's provenance in `_zone`: the org
                    // wall reads its visible set, the
                    // restored 全部 wall its four-source
                    // merge — the resolution below is the
                    // one arm for both.
                    let all_entries = if zone == "org" {
                        self.all_zone_entries()
                    } else if zone == "all" {
                        self.uni_entries()
                    } else {
                        Vec::new()
                    };
                    for id in self.showroom.targets() {
                        match zone.as_str() {
                            "inbox" => {
                                // A received share deletes
                                // its RECORD (2026-12-15):
                                // updates stop, saved/cached
                                // copies stand. Target id is
                                // the share record's own id.
                                // The one exception mirrors
                                // the card menu: a SINGLE
                                // selection the actor may
                                // withdraw (sender / group
                                // owner / covering admin /
                                // super — the shared
                                // verdict) withdraws the
                                // share itself, so menu,
                                // Delete key and bar can
                                // never disagree; a
                                // multi-selection dismisses
                                // records, never a mixed
                                // withdraw.
                                let single =
                                    self.showroom.targets().len() == 1;
                                for e in self
                                    .inbox
                                    .iter()
                                    .filter(|e| s(e, "item_id") == id)
                                {
                                    out.push(DelTarget {
                                        kind: if single
                                            && self
                                                .can_withdraw_share_item(e)
                                        {
                                            "share_withdraw"
                                        } else {
                                            "share"
                                        },
                                        id: s(e, "id"),
                                        label: s(e, "title"),
                                    });
                                }
                            }
                            "library" => {
                                if let Some(e) = self
                                    .library_refs
                                    .iter()
                                    .find(|e| s(e, "item_id") == id)
                                {
                                    out.push(DelTarget {
                                        kind: "library",
                                        id: id.clone(),
                                        label: s(e, "title"),
                                    });
                                } else if let Some(it) = self
                                    .local_showroom
                                    .iter()
                                    .find(|it| s(it, "id") == id)
                                {
                                    out.push(DelTarget {
                                        kind: if it["release_shortcut"].as_bool()
                                            == Some(true)
                                        {
                                            "shortcut"
                                        } else {
                                            "showroom"
                                        },
                                        id: id.clone(),
                                        label: s(it, "title"),
                                    });
                                }
                            }
                            "org" | "all" => {
                                let src = all_entries
                                    .iter()
                                    .find(|e| Self::sr_entry_sel_id(e) == id)
                                    .map(|e| s(e, "_zone"))
                                    .unwrap_or_default();
                                match src.as_str() {
                                    "library" => {
                                        // The same split as the
                                        // 「我的」 zone arm above
                                        // (user ruling 2026-11-30):
                                        // a library bookmark
                                        // un-bookmarks — it never
                                        // trashes the deck itself;
                                        // only a local deck that is
                                        // not bookmarked trashes as
                                        // a showroom target.
                                        if let Some(e) = self
                                            .library_refs
                                            .iter()
                                            .find(|e| s(e, "item_id") == id)
                                        {
                                            out.push(DelTarget {
                                                kind: "library",
                                                id: id.clone(),
                                                label: s(e, "title"),
                                            });
                                        } else if let Some(it) = self
                                            .local_showroom
                                            .iter()
                                            .find(|it| s(it, "id") == id)
                                        {
                                            out.push(DelTarget {
                                                kind: if it["release_shortcut"]
                                                    .as_bool()
                                                    == Some(true)
                                                {
                                                    "shortcut"
                                                } else {
                                                    "showroom"
                                                },
                                                id: id.clone(),
                                                label: s(it, "title"),
                                            });
                                        }
                                    }
                                    "plaza" => {
                                        let label = self
                                            .showroom_live
                                            .iter()
                                            .find(|it| s(it, "id") == id)
                                            .map(|it| s(it, "title"))
                                            .unwrap_or_default();
                                        out.push(DelTarget {
                                            kind: "showroom",
                                            id: id.clone(),
                                            label,
                                        });
                                    }
                                    // A group-published deck
                                    // deletes like any server
                                    // deck (local removal; the
                                    // group original stays) —
                                    // it used to resolve to no
                                    // target at all on the
                                    // merged walls.
                                    "groups" => {
                                        let label = all_entries
                                            .iter()
                                            .find(|e| {
                                                Self::sr_entry_sel_id(e) == id
                                            })
                                            .map(|e| s(e, "title"))
                                            .unwrap_or_default();
                                        out.push(DelTarget {
                                            kind: "showroom",
                                            id: id.clone(),
                                            label,
                                        });
                                    }
                                    "inbox" => {
                                        for e in self
                                            .inbox
                                            .iter()
                                            .filter(|e| s(e, "item_id") == id)
                                        {
                                            out.push(DelTarget {
                                                kind: "share",
                                                id: s(e, "id"),
                                                label: s(e, "title"),
                                            });
                                        }
                                    }
                                    _ => {
                                        // The org tree's group
                                        // node renders group
                                        // publications on the
                                        // org zone, outside the
                                        // merged visible set:
                                        // they resolve as the
                                        // server decks they are
                                        // (takedown / local
                                        // removal in the
                                        // funnel), never as no
                                        // target at all.
                                        if let Some(it) = self
                                            .group_spaces
                                            .iter()
                                            .filter_map(|space| {
                                                space["items"].as_array()
                                            })
                                            .flatten()
                                            .find(|it| {
                                                s(it, "item_id") == id
                                            })
                                        {
                                            out.push(DelTarget {
                                                kind: "showroom",
                                                id: id.clone(),
                                                label: s(it, "title"),
                                            });
                                        }
                                    }
                                }
                            }
                            "groups" => {
                                // The group zone's cards are
                                // group-published decks: the
                                // server-deck delete (local
                                // removal), titled from the
                                // group spaces that feed the
                                // wall — the live list never
                                // held them, so the label (and
                                // the shadow filter) missed.
                                let label = self
                                    .group_spaces
                                    .iter()
                                    .filter_map(|space| {
                                        space["items"].as_array()
                                    })
                                    .flatten()
                                    .find(|it| s(it, "item_id") == id)
                                    .map(|it| s(it, "title"))
                                    .unwrap_or_default();
                                out.push(DelTarget {
                                    kind: "showroom",
                                    id: id.clone(),
                                    label,
                                });
                            }
                            _ => {
                                let label = self
                                    .showroom_live
                                    .iter()
                                    .find(|it| s(it, "id") == id)
                                    .map(|it| s(it, "title"))
                                    .unwrap_or_default();
                                let label = if label.is_empty() {
                                    // Locally submitted rows
                                    // never enter showroom_live
                                    // — the 本地演示 cards feed
                                    // the selection too, and
                                    // their titles live in
                                    // local_showroom.
                                    self.local_showroom
                                        .iter()
                                        .find(|it| s(it, "id") == id)
                                        .map(|it| s(it, "title"))
                                        .unwrap_or_default()
                                } else {
                                    label
                                };
                                let shortcut = self.local_showroom.iter().any(|it| {
                                    s(it, "id") == id
                                        && it["release_shortcut"].as_bool()
                                            == Some(true)
                                });
                                out.push(DelTarget {
                                    kind: if shortcut {
                                        "shortcut"
                                    } else {
                                        "showroom"
                                    },
                                    id: id.clone(),
                                    label,
                                });
                            }
                        }
                    }
                    out
                }
            },
            Page::Products => match self.products.stack.top() {
                // The open product (line WC): kind "product"
                // arms the detail face's own two-step delete
                // confirm at execution — the bar spends the
                // in-face landing, it does not delete
                // directly. The wall selection (line XT-6,
                // gap G10) names kind "product_wall" and arms
                // the wall's own standard confirm the same
                // way; the bar deletes nothing itself.
                ProductsFrame::Detail(st) => {
                    // A picked material card deletes the
                    // MATERIAL (the face's own two-step
                    // confirm, armed at execution), never
                    // the whole product under it.
                    if st.detail_edit && st.view_lang.is_none() {
                        let mids = effective_selection(
                            &st.mat_selected,
                            &st.mat_multi,
                        );
                        if !mids.is_empty() && self.pd_detail_editable(st) {
                            let materials = st.detail["materials"]
                                .as_array()
                                .cloned()
                                .unwrap_or_default();
                            let targets: Vec<DelTarget> = mids
                                .into_iter()
                                .filter_map(|mid| {
                                    let m = materials
                                        .iter()
                                        .find(|m| s(m, "id") == mid)?;
                                    let label = {
                                        let t = s(m, "title");
                                        if !t.is_empty() {
                                            t
                                        } else {
                                            let p = s(m, "path");
                                            if !p.is_empty() {
                                                p
                                            } else {
                                                s(m, "url")
                                            }
                                        }
                                    };
                                    Some(DelTarget {
                                        kind: "product_material",
                                        id: mid,
                                        label,
                                    })
                                })
                                .collect();
                            if !targets.is_empty() {
                                return targets;
                            }
                        }
                    }
                    if st.product_id.is_empty() {
                        Vec::new()
                    } else {
                        let name = st
                            .detail
                            .get("product")
                            .map(|p| s(p, "name"))
                            .unwrap_or_default();
                        // An admin-dispatched product follows
                        // the organization model: admin
                        // delete = takedown, employee delete
                        // = own list only (a cached copy
                        // deletes into the trash instead —
                        // the wall arm names that split; in
                        // detail the local flag decides).
                        let origin = st
                            .detail
                            .get("product")
                            .map(|p| s(p, "origin"))
                            .unwrap_or_default();
                        vec![DelTarget {
                            // An admin product is the
                            // organization-model kind cached
                            // or not: the wall confirm's
                            // execution splits takedown
                            // (super) / own-list / cached
                            // copy. (The detail face's own
                            // confirm renders only for
                            // editable products, so a cached
                            // admin copy armed as "product"
                            // deleted nothing at all.)
                            kind: if origin == "admin" {
                                "admin_product"
                            } else {
                                "product"
                            },
                            id: st.product_id.clone(),
                            label: name,
                        }]
                    }
                }
                ProductsFrame::Wall => {
                    let ids = effective_selection(
                        &self.products.selected,
                        &self.products.multi,
                    );
                    ids.into_iter()
                        .map(|id| {
                            let item = self
                                .products
                                .items
                                .iter()
                                .find(|p| s(p, "id") == id);
                            let label = item
                                .map(|p| s(p, "name"))
                                .filter(|n| !n.is_empty())
                                .unwrap_or_else(|| id.clone());
                            // Admin-dispatched, cached or
                            // not: the organization model
                            // kind — the confirm's execution
                            // splits takedown (super, cached
                            // copy stands) / own-list
                            // removal / cached-copy trash by
                            // the shared verdict. Every
                            // personal product is the wall
                            // delete into the trash.
                            let kind = match item {
                                Some(p) if s(p, "origin") == "admin" => {
                                    "admin_product"
                                }
                                _ => "product_wall",
                            };
                            DelTarget { kind, id, label }
                        })
                        .collect()
                }
                _ => Vec::new(),
            },
            Page::Trash => {
                // The bin's selections, section by section:
                // versions (trash_purge), whole modules
                // (trash_module), deleted indexes
                // (trash_index), deleted decks/products
                // (trash_item) — execution arms each
                // section's own purge confirm; the bar
                // never purges directly. A folder switch
                // drops hidden sections' selections
                // (TrashState::set_folder), so the targets
                // here are always on screen.
                let mut out: Vec<DelTarget> = Vec::new();
                let vids = self.trash.selected_ids();
                out.extend(
                    self.trash
                        .rows
                        .iter()
                        .filter(|r| vids.contains(&r.version_id))
                        .map(|r| DelTarget {
                            kind: "trash_purge",
                            id: r.version_id.clone(),
                            label: format!(
                                "{} · {}",
                                r.module_name,
                                r.version_label()
                            ),
                        }),
                );
                let mids = self.trash.module_selected_ids();
                out.extend(
                    self.trash
                        .module_rows
                        .iter()
                        .filter(|r| mids.contains(&r.module_id))
                        .map(|r| DelTarget {
                            kind: "trash_module",
                            id: r.module_id.clone(),
                            label: r.name.clone(),
                        }),
                );
                let xids = self.trash.index_selected_ids();
                out.extend(
                    self.trash
                        .index_rows
                        .iter()
                        .filter(|r| xids.contains(&r.index_id))
                        .map(|r| DelTarget {
                            kind: "trash_index",
                            id: r.index_id.clone(),
                            label: r.name.clone(),
                        }),
                );
                let iids = self.trash.item_selected_ids();
                out.extend(
                    self.trash
                        .item_rows
                        .iter()
                        .filter(|r| iids.contains(&s(r, "id")))
                        .map(|r| DelTarget {
                            kind: "trash_item",
                            id: s(r, "id"),
                            label: s(r, "title"),
                        }),
                );
                out
            }
            Page::Messages => {
                let ids = effective_selection(
                    &self.workspace_controls.msg_anchor,
                    &self.workspace_controls.msg_multi,
                );
                ids.into_iter()
                    .map(|id| {
                        let label = self
                            .messages
                            .iter()
                            .find(|m| s(m, "id") == id)
                            .map(|m| s(m, "title"))
                            .unwrap_or_else(|| id.clone());
                        DelTarget { kind: "message", id, label }
                    })
                    .collect()
            }
            Page::Search => {
                // Search page hits (tail line B page hits;
                // old-tail T2 module/index hits): the whole
                // effective selection deletes as one kind —
                // page hits as their anchor references (kind
                // "page"), module hits as whole modules (kind
                // "module", the #30 wall's bin confirm),
                // index hits as indexes (kind "module_index",
                // the #20 face's delete confirm). Hits come
                // from the local canonical library only, so
                // these are the local objects' own deletes;
                // no org/other-owner hit exists in this
                // search to list-remove. A mixed selection
                // names nothing (the clipboard's one-kind
                // caliber), so the bar greys instead of
                // deleting a subset.
                search_delete_targets(&self.clip_search_selection())
            }
            _ => Vec::new(),
        }
    }

    /// sdDel: run the batch (App::trash_add_many), then apply
    /// the context cleanup for what actually went away — open
    /// frames whose object was deleted close, selections shed
    /// the dead ids, an open detail whose history version was
    /// deleted reloads without it — refresh once, scoped to the
    /// deleted kinds, and report: one line for the successes,
    /// every failure named with its reason (a pin-guarded
    /// version refuses, the rest still delete).
    ///
    /// Library targets (kind "library", user ruling
    /// 2026-11-27) split off BEFORE the trash batch:
    /// un-bookmarking is a server bookmark delete, not a trash
    /// move — it never reaches trash_add_many (no /v1/trash
    /// row, nothing lands in the recycle bin, the deck itself
    /// is untouched and stays on the plaza wall). Each one
    /// resolves its library row id from library_refs by item
    /// id and replays the exact call the card's removed
    /// 「移除」 button used to make. A bookmark removal has
    /// no local trash row to snapshot (re-adding is the pull
    /// dialog's job).
    /// A card menu's delete seat (S7 three entrances, one
    /// source): a card outside the effective selection is
    /// selected alone first, then the ONE resolver names
    /// the targets and the ONE execution runs them — the
    /// menu can never disagree with Delete key / bar.
    pub(crate) fn delete_showroom_card(&mut self, id: &str) {
        if !self.showroom.targets().iter().any(|t| t == id) {
            self.showroom.selected_card = Some(id.to_string());
            self.showroom.multi.clear();
        }
        let targets = self.deckbar_delete_targets();
        self.deckbar_delete_selection(targets);
    }

    /// The product wall card's delete seat, same posture.
    pub(crate) fn delete_product_card(&mut self, id: &str) {
        let effective =
            effective_selection(&self.products.selected, &self.products.multi);
        if !effective.iter().any(|t| t == id) {
            self.products.selected = Some(id.to_string());
            self.products.multi.clear();
        }
        let targets = self.deckbar_delete_targets();
        self.deckbar_delete_selection(targets);
    }

    /// Withdraw the shares I issued of one deck (share
    /// model 2026-12-15): uncached recipients can no
    /// longer receive it, cached copies stand, updates
    /// stop. Separate from deleting the deck itself and
    /// from an approved publication's admin takedown.
    pub(crate) fn withdraw_my_deck_shares(&mut self, id: &str) {
        match self.call(
            "POST",
            "/v1/shares/withdraw-item",
            Some(json!({ "item_kind": "showroom", "item_id": id })),
        ) {
            Ok(v) => {
                let n = v["withdrawn"].as_u64().unwrap_or(0);
                if n == 0 {
                    self.say("没有可撤回的分享");
                } else {
                    self.say(format!(
                        "已撤回 {n} 条分享（未缓存收不到，已缓存副本不受影响，更新停推）"
                    ));
                }
            }
            Err(e) => self.say(format!("撤回分享失败：{e}")),
        }
    }

    /// Withdraw one share record (the group owner / super
    /// seat on a group share's card).
    pub(crate) fn withdraw_share_record(&mut self, share_id: &str) {
        match self.call(
            "POST",
            &format!("/v1/shares/{share_id}/withdraw"),
            Some(json!({})),
        ) {
            Ok(_) => {
                self.inbox.retain(|e| s(e, "id") != share_id);
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
                self.say(
                    "已撤回分享（未缓存收不到，已缓存副本不受影响，更新停推）",
                );
            }
            Err(e) => self.say(format!("撤回分享失败：{e}")),
        }
    }

    pub(crate) fn deckbar_delete_selection(&mut self, targets: Vec<DelTarget>) {
        if let Some(target) = targets.iter().find(|t| t.kind == "release") {
            if let SrFrame::History(page) = self.showroom.stack.top_mut() {
                page.request_delete(&target.id);
            }
            return;
        }
        // Organization decks refuse batch deletion whole
        // (user ruling 2026-12-20, keeping the Codex guard):
        // a batch naming any non-local showroom deck deletes
        // NOTHING — the refusal returns before any target
        // executes, so the batch is never half-deleted. The
        // message names the blocking decks so the user can
        // deselect them and retry, or delete them one by
        // one (takedown affects other members; local list
        // removal is likewise a per-deck decision). A
        // single organization deck is unaffected.
        if targets.len() > 1 {
            let blockers: Vec<String> = targets
                .iter()
                .filter(|t| {
                    t.kind == "showroom" && !self.showroom_is_local(&t.id)
                })
                .map(|t| {
                    if t.label.trim().is_empty() {
                        t.id.clone()
                    } else {
                        t.label.clone()
                    }
                })
                .collect();
            if !blockers.is_empty() {
                self.msg = org_batch_delete_refusal(&blockers, targets.len());
                return;
            }
        }
        if targets.is_empty() {
            return;
        }
        // Page-reference targets: the unified page-ref
        // delete (its own wording/history), claimed whole.
        let (page_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "page");
        if !page_targets.is_empty() {
            if self.page == Page::Search {
                // Search page hits: delete the named anchor
                // references through the unified service
                // (the face ctx the canonical road reads
                // does not stand here), then drop the dead
                // hits and clear the selection.
                let ids: Vec<String> =
                    page_targets.iter().map(|t| t.id.clone()).collect();
                match self.page_ref_delete(&[], &ids) {
                    Ok(count) => {
                        self.workspace_controls.search_hits.retain(|hit| {
                            !matches!(
                                &hit.target,
                                crate::workspace_controls::SearchTarget::Page {
                                    reference_id,
                                    ..
                                } if ids.contains(reference_id)
                            )
                        });
                        self.workspace_controls.search_anchor = None;
                        self.workspace_controls.search_multi.clear();
                        self.say(format!("已删除 {count} 条页面引用"));
                    }
                    Err(e) => self.say(format!("操作失败：{e}")),
                }
            } else {
                self.deckbar_delete_canonical_refs();
            }
        }
        // Index-entry targets: the face's entry delete.
        let (entry_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "index_entry");
        for _ in &entry_targets {
            self.canonical_delete_active_entry();
        }
        // Share-withdraw targets (single selection, the
        // shared verdict): the sender / group owner /
        // covering admin withdraws the share itself —
        // the card menu's seat, now the bar's and the
        // Delete key's too, through this one execution.
        let (withdraw_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "share_withdraw");
        for t in &withdraw_targets {
            self.withdraw_share_record(&t.id);
        }
        if !withdraw_targets.is_empty() && targets.is_empty() {
            return;
        }
        // Share-record targets: the recipient deletes
        // their record — per-user dismissal, updates
        // stop, cached copies stand.
        let (share_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "share");
        let mut share_lines: Vec<String> = Vec::new();
        if !share_targets.is_empty() {
            let mut ok = 0usize;
            let mut failures: Vec<String> = Vec::new();
            for t in &share_targets {
                match self.call(
                    "POST",
                    &format!("/v1/shares/{}/dismiss", t.id),
                    Some(json!({})),
                ) {
                    Ok(_) => {
                        ok += 1;
                        self.inbox.retain(|e| s(e, "id") != t.id);
                    }
                    Err(e) => failures.push(format!("「{}」：{e}", t.label)),
                }
            }
            if ok > 0 {
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
                share_lines.push(if ok == 1 {
                    "已删除分享记录，不再接收更新（已缓存副本不受影响）".to_string()
                } else {
                    format!("已删除 {ok} 条分享记录，不再接收更新")
                });
            }
            if !failures.is_empty() {
                share_lines.push(format!("未能删除：{}", failures.join("；")));
            }
        }
        // Message targets: the local mirror delete.
        let (message_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "message");
        if !message_targets.is_empty() {
            let ids: Vec<String> =
                message_targets.iter().map(|t| t.id.clone()).collect();
            for id in &ids {
                self.msg_delete(id);
            }
            selection_remove(
                &mut self.workspace_controls.msg_anchor,
                &mut self.workspace_controls.msg_multi,
                &ids,
            );
            share_lines.push(if ids.len() == 1 {
                "已删除消息".to_string()
            } else {
                format!("已删除 {} 条消息", ids.len())
            });
        }
        if !share_lines.is_empty()
            && targets.is_empty()
        {
            self.say(share_lines.join("；"));
            return;
        }
        let (library_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "library");
        let mut library_succeeded: Vec<DelTarget> = Vec::new();
        let mut library_failures: Vec<(DelTarget, String)> = Vec::new();
        for t in &library_targets {
            let lid = self
                .library_refs
                .iter()
                .find(|e| s(e, "item_id") == t.id)
                .map(|e| s(e, "id"))
                .unwrap_or_default();
            if lid.is_empty() {
                library_failures.push((t.clone(), "条目已不在我的库中".to_string()));
                continue;
            }
            // P4 sync-registered: this library-delete batch
            // composes its verdict with the local trash flow
            // below in one synchronous pass; registered in
            // the P4 report.
            match self.call(
                "POST",
                &format!("/v1/library/{lid}/delete"),
                Some(json!({})),
            ) {
                Ok(_) => {
                    if self.showroom.selected_card.as_deref() == Some(t.id.as_str()) {
                        self.showroom.selected_card = None;
                    }
                    self.showroom.multi.retain(|id| id != &t.id);
                    library_succeeded.push(t.clone());
                }
                Err(e) => library_failures.push((t.clone(), e)),
            }
        }
        if !library_succeeded.is_empty() {
            self.reread_library();
        }
        // Canonical index targets (line WC) split off here:
        // the bar arms the index face's own delete confirm
        // (the manage state the face's panel renders as the
        // standard modal) and nothing is deleted yet — the
        // dialog speaks, so this family contributes only an
        // arming failure line.
        let (index_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "module_index");
        let mut index_failures: Vec<(DelTarget, String)> = Vec::new();
        if !index_targets.is_empty() {
            let ids: Vec<String> =
                index_targets.iter().map(|t| t.id.clone()).collect();
            for missing in self.canonical_arm_delete_indexes(&ids) {
                if let Some(t) = index_targets.iter().find(|t| t.id == missing) {
                    index_failures.push((t.clone(), "索引已不存在".to_string()));
                }
            }
        }
        // Canonical version targets (line WC): the in-face
        // version delete's route, verbatim — the version
        // moves to the canonical bin and the bin's memo
        // drops so the trash page re-reads. The frame whose
        // version went away reloads its snapshot.
        let (version_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "module_version");
        let mut version_succeeded: Vec<DelTarget> = Vec::new();
        let mut version_failures: Vec<(DelTarget, String)> = Vec::new();
        for t in &version_targets {
            match self.call_work(
                "DELETE",
                &format!("/v1/module-versions/{}", t.id),
                None,
            ) {
                Ok(_) => {
                    self.trash.loaded = false;
                    version_succeeded.push(t.clone());
                }
                Err(e) => version_failures.push((t.clone(), e.to_string())),
            }
        }
        if !version_succeeded.is_empty() {
            // Line YS: the batch joins the application
            // history as one record — its undo restores every
            // version the batch binned.
            self.hist_record_local(
                crate::page_history::RefOpRecord::VersionsTrashed {
                    version_ids: version_succeeded
                        .iter()
                        .map(|t| t.id.clone())
                        .collect(),
                },
            );
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                let uid = st.unit_id.clone();
                let hit = st.canonical.as_ref().is_some_and(|cu| {
                    cu.versions
                        .iter()
                        .any(|v| version_succeeded.iter().any(|t| t.id == v.id))
                });
                if hit {
                    self.reload_canonical_frame(&uid);
                }
            }
        }
        // Product targets (line WC): arm the detail face's
        // delete confirm — the face renders the standard
        // confirm modal over its danger zone (converge
        // batch 3), and its confirm runs the delete.
        // Nothing is deleted from the bar itself.
        let (product_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "product");
        for t in &product_targets {
            if let ProductsFrame::Detail(st) = self.products.stack.top_mut() {
                if st.product_id == t.id {
                    st.confirm_delete_product = true;
                }
            }
        }
        // Whole-module targets (line XT-6, gap G5): the
        // execution only ARMS the content face's standard
        // confirm — the confirmed answer runs the module-bin
        // route from the face (module_delete_confirm_ui in
        // content/wall.rs), so this family never reaches the
        // trash batch either.
        let (module_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "module");
        if !module_targets.is_empty() {
            self.arm_module_delete_confirm(&module_targets);
        }
        // Bin-page targets (line XT-6, gap G10): arm the bin
        // face's own purge confirm over the selected rows —
        // the bar never purges directly.
        let (purge_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "trash_purge");
        if !purge_targets.is_empty() {
            let rows: Vec<CanonTrashRow> = self
                .trash
                .rows
                .iter()
                .filter(|r| purge_targets.iter().any(|t| t.id == r.version_id))
                .cloned()
                .collect();
            if !rows.is_empty() {
                self.trash.confirm = Some(CanonTrashConfirm { purge: true, rows });
            }
        }
        // Bin module / item targets: arm their sections'
        // purge confirms, the version arm's posture.
        let (trash_module_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "trash_module");
        if !trash_module_targets.is_empty() {
            let rows: Vec<CanonTrashModuleRow> = self
                .trash
                .module_rows
                .iter()
                .filter(|r| {
                    trash_module_targets.iter().any(|t| t.id == r.module_id)
                })
                .cloned()
                .collect();
            if !rows.is_empty() {
                self.trash.module_confirm =
                    Some(CanonTrashModuleConfirm { purge: true, rows });
            }
        }
        let (trash_index_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "trash_index");
        if !trash_index_targets.is_empty() {
            let rows: Vec<CanonTrashIndexRow> = self
                .trash
                .index_rows
                .iter()
                .filter(|r| {
                    trash_index_targets.iter().any(|t| t.id == r.index_id)
                })
                .cloned()
                .collect();
            if !rows.is_empty() {
                self.trash.index_confirm =
                    Some(CanonTrashIndexConfirm { purge: true, rows });
            }
        }
        let (trash_item_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "trash_item");
        if !trash_item_targets.is_empty() {
            let rows: Vec<Value> = self
                .trash
                .item_rows
                .iter()
                .filter(|r| trash_item_targets.iter().any(|t| t.id == s(r, "id")))
                .cloned()
                .collect();
            if !rows.is_empty() {
                self.trash.item_confirm = Some((true, rows));
            }
        }
        // Product-wall + admin-product targets: arm the
        // wall's own standard confirm — the bar never
        // deletes a product directly; the confirm's
        // execution splits takedown / own-list / trash.
        let (product_wall_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| {
                t.kind == "product_wall" || t.kind == "admin_product"
            });
        if !product_wall_targets.is_empty() {
            self.products.wall_delete_confirm = Some(
                product_wall_targets.into_iter().map(|t| (t.id, t.label)).collect(),
            );
        }
        // Deck-page targets: the page leaves the open
        // deck's working order (deck_remove_page) — no
        // trash row, the pinned deck untouched; 另存为我
        // 的演示 materializes the shortened sequence.
        let (deck_page_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "deck_page");
        for t in &deck_page_targets {
            let at: usize = t.id.parse().unwrap_or(usize::MAX);
            let removed = match self.showroom.stack.top_mut() {
                SrFrame::Deck(st) => deck_remove_page(st, at),
                _ => false,
            };
            if removed {
                self.say(format!(
                    "已从演示中移除{}，另存为我的演示后保存（恢复排序可还原）",
                    t.label
                ));
            }
        }
        // Product-material targets: arm the material
        // card's own two-step delete confirm — the bar
        // deletes nothing itself, as with the product.
        let (material_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets
                .into_iter()
                .partition(|t| t.kind == "product_material");
        if !material_targets.is_empty() {
            if let ProductsFrame::Detail(st) = self.products.stack.top_mut() {
                st.confirm_delete_material =
                    material_targets.iter().map(|t| t.id.clone()).collect();
            }
        }
        let (failures, removed_org, published_down) =
            self.trash_add_many(&targets);
        let failed: std::collections::HashSet<&str> =
            failures.iter().map(|(t, _)| t.id.as_str()).collect();
        let succeeded: Vec<&DelTarget> = targets
            .iter()
            .filter(|t| !failed.contains(t.id.as_str()))
            .collect();
        let mut version_gone = false;
        for t in &succeeded {
            match t.kind {
                "version" => {
                    version_gone = true;
                }
                "unit" => {
                    // Same #406 class as the "index" arm below:
                    // deleting the open block while its light is
                    // up — take the light down with the frame so
                    // the closed flag is consumed next frame, not
                    // after the light eventually closes.
                    if matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == t.id)
                    {
                        self.overlays
                            .retain(|o| !matches!(o, Overlay::Light(_)));
                    }
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.unit_id == t.id {
                            st.closed = true;
                        }
                    }
                    if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
                        w.multi.retain(|id| id != &t.id);
                        if w.selected.as_deref() == Some(t.id.as_str()) {
                            w.selected = None;
                        }
                    }
                }
                "index" => {
                    // Deleting the open detail's own index while
                    // its #406 light is up: the light renders
                    // INSTEAD of the detail body, so a closed
                    // flag set under it would stall unfired and
                    // land late (the deckbar_back defect class).
                    // The index is going away — take its light
                    // down with it so closed is consumed on the
                    // next frame.
                }
                "showroom" => {
                    // The notes view is a slot now, not a
                    // sheet on the stack: a deck-hosted opening
                    // of the deck being trashed settles (its
                    // open editor commits) and drops here, so
                    // no view of the trashed deck survives the
                    // cleanup below.
                    if self.view_slots.notes.as_ref().is_some_and(|st| {
                        st.host == NotesHost::Deck && s(&st.item, "id") == t.id
                    }) {
                        self.drop_notes_slot();
                    }
                    // The 普通视图 is a slot too (phase 4):
                    // if the slot's deck is the deleted one,
                    // the slot drops with it in the cleanup
                    // below (no close-out - its host is gone
                    // by this very delete). The deck frame
                    // itself, when it is the deleted one,
                    // collapses the stack to the wall - it
                    // must not resurface rendering a trashed
                    // entry.
                    // (NavStack exposes no below-top access;
                    // pop_to is the close. The match reads the
                    // item id out first, same borrow dance as
                    // deckbar_back.)
                    let sheet_is_target = match self.showroom.stack.top() {
                        SrFrame::Deck(pv) => s(&pv.item, "id") == t.id,
                        _ => false,
                    };
                    if sheet_is_target {
                        self.showroom.stack.pop_to(0);
                    }
                    if self
                        .view_slots
                        .normal
                        .as_ref()
                        .is_some_and(|nv| s(&nv.item, "id") == t.id)
                    {
                        self.view_slots.normal = None;
                    }
                    // The deck's #406 light is an overlay, not
                    // a sheet: if it belongs to the deleted
                    // deck, it goes with it — it must not
                    // resurface floating over the wall.
                    self.overlays.retain(|o| match o {
                        Overlay::Light(l) => match &l.ctx {
                            LightCtx::Deck { item } => s(item, "id") != t.id,
                            _ => true,
                        },
                        _ => true,
                    });
                    if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                        if s(&st.item, "id") == t.id {
                            st.closed = true;
                        }
                    }
                    if self.showroom.selected_card.as_deref() == Some(t.id.as_str()) {
                        self.showroom.selected_card = None;
                    }
                    self.showroom.multi.retain(|id| id != &t.id);
                    // The history browser of a just-trashed
                    // show must not resurface over the wall
                    // with rows whose every action now fails.
                    if self.showroom.release_page().is_some_and(|page| page.show == t.id) {
                        self.showroom.stack.pop_to(0);
                    }
                }
                "shortcut" => {
                    if self.showroom.selected_card.as_deref() == Some(t.id.as_str()) {
                        self.showroom.selected_card = None;
                    }
                    self.showroom.multi.retain(|id| id != &t.id);
                }
                _ => {}
            }
        }
        if !succeeded.is_empty() {
            let kinds: Vec<&str> = succeeded.iter().map(|t| t.kind).collect();
            self.refresh_after_trash_delete(&kinds);
            if version_gone {
                if let ContentFrame::Unit(st) = self.content.stack.top() {
                    let uid = st.unit_id.clone();
                    self.reload_unit_detail(&uid);
                }
            }
        }
        // Result lines: the trash family's wording is the
        // long-standing one below, kept verbatim for the
        // targets that actually went to the recycle bin; the
        // library family and the locally removed server decks
        // each get their own line (nothing went to the
        // recycle bin for them, so they must not claim so).
        // Batches from deckbar_delete_targets are homogeneous
        // in practice — the lines simply join if one ever
        // mixes.
        let removed_org_set: std::collections::HashSet<&str> =
            removed_org.iter().map(|id| id.as_str()).collect();
        let org_succeeded: Vec<&DelTarget> = succeeded
            .iter()
            .filter(|t| removed_org_set.contains(t.id.as_str()))
            .copied()
            .collect();
        // One's own published decks taken down on the server
        // (line VZ, VG item 14) word separately from both
        // families above: they DID go to a recycle bin — the
        // server's — and they are gone for everyone, not
        // just removed from this machine.
        let published_down_set: std::collections::HashSet<&str> =
            published_down.iter().map(|id| id.as_str()).collect();
        let down_succeeded: Vec<&DelTarget> = succeeded
            .iter()
            .filter(|t| published_down_set.contains(t.id.as_str()))
            .copied()
            .collect();
        let shortcuts = succeeded.iter()
            .filter(|t| t.kind == "shortcut").count();
        let trash_succeeded =
            succeeded.len() - org_succeeded.len() - down_succeeded.len() - shortcuts;
        let mut lines: Vec<String> = Vec::new();
        if shortcuts > 0 {
            lines.push(tr("已删除快捷方式，历史版本已保留").to_owned());
        }
        if trash_succeeded == 1 && failures.is_empty() {
            lines.push("已移入回收站，可随时恢复".to_string());
        } else if trash_succeeded > 0 && failures.is_empty() {
            lines.push(format!("已移入回收站 {trash_succeeded} 项，可随时恢复"));
        } else if trash_succeeded > 0 {
            lines.push(format!("已移入回收站 {trash_succeeded} 项"));
        }
        match org_succeeded.len() {
            0 => {}
            1 => lines.push(format!("已从本地移除「{}」", org_succeeded[0].label)),
            n => lines.push(format!("已从本地移除 {n} 项")),
        }
        match down_succeeded.len() {
            0 => {}
            1 => lines.push(format!(
                "已下架「{}」（全组织不可见，本地已缓存副本不受影响）",
                down_succeeded[0].label
            )),
            n => lines.push(format!("已下架 {n} 项（全组织不可见，本地已缓存副本不受影响）")),
        }
        if !failures.is_empty() {
            let list = failures
                .iter()
                .map(|(t, e)| format!("「{}」：{e}", t.label))
                .collect::<Vec<_>>()
                .join("；");
            if succeeded.is_empty() {
                lines.push(format!("删除失败：{list}"));
            } else {
                lines.push(format!("未能删除：{list}"));
            }
        }
        // The canonical version family (line WC): its bin
        // is the canonical recycle bin the trash page
        // lists, so the wording names the version and the
        // bin plainly; its failures name their reasons.
        match version_succeeded.len() {
            0 => {}
            1 => lines.push(format!(
                "「{}」已移入回收站",
                version_succeeded[0].label
            )),
            n => lines.push(format!("已移入回收站 {n} 个版本")),
        }
        if !version_failures.is_empty() {
            let list = version_failures
                .iter()
                .map(|(t, e)| format!("「{}」：{e}", t.label))
                .collect::<Vec<_>>()
                .join("；");
            lines.push(format!("未能删除：{list}"));
        }
        if !index_failures.is_empty() {
            let list = index_failures
                .iter()
                .map(|(t, e)| format!("「{}」：{e}", t.label))
                .collect::<Vec<_>>()
                .join("；");
            lines.push(format!("删除失败：{list}"));
        }
        match (library_succeeded.len(), library_failures.len()) {
            (0, 0) => {}
            (1, 0) => lines.push(format!("已移出我的库「{}」", library_succeeded[0].label)),
            (n, 0) => lines.push(format!("已移出我的库 {n} 项")),
            (0, _) => {
                let list = library_failures
                    .iter()
                    .map(|(t, e)| format!("「{}」：{e}", t.label))
                    .collect::<Vec<_>>()
                    .join("；");
                lines.push(format!("移出我的库失败：{list}"));
            }
            (n, _) => {
                let list = library_failures
                    .iter()
                    .map(|(t, e)| format!("「{}」：{e}", t.label))
                    .collect::<Vec<_>>()
                    .join("；");
                lines.push(format!("已移出我的库 {n} 项；未能移出：{list}"));
            }
        }
        lines.extend(share_lines);
        if !lines.is_empty() {
            self.say(lines.join("；"));
        }
    }

    /// Arm the content face's whole-module delete confirm
    /// (line XT-6, gap G5): each target's active version
    /// count is read now, so the standard confirm the face
    /// renders can name the module and its version count
    /// (the XT plan's wording contract). A module whose
    /// detail read fails keeps a zero count — the confirm
    /// still names it and speaks of its versions as a whole.
    fn arm_module_delete_confirm(&mut self, targets: &[DelTarget]) {
        let armed: Vec<(String, String, usize)> = targets
            .iter()
            .map(|t| {
                let count = self
                    .call_work("GET", &format!("/v1/modules/{}", t.id), None)
                    .ok()
                    .and_then(|v| {
                        v.get("versions")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                    })
                    .unwrap_or(0);
                (t.id.clone(), t.label.clone(), count)
            })
            .collect();
        self.invalidate_refs_cache();
        self.content.replacement = None;
        self.content.replacement_choices = None;
        self.content.module_delete_confirm = Some(armed);
    }
}

/// The whole-batch refusal for a batch naming organization
/// decks (user ruling 2026-12-20): names the blocking decks
/// (title, or id when untitled), their count and the reason,
/// and states that nothing in the batch was deleted — so
/// the user can deselect the named decks and retry, or
/// delete them one by one. Long blocker lists name the
/// first few and count the rest.
pub(crate) fn org_batch_delete_refusal(
    blockers: &[String],
    batch_len: usize,
) -> String {
    const NAMED: usize = 5;
    let named = blockers
        .iter()
        .take(NAMED)
        .map(|title| format!("「{title}」"))
        .collect::<Vec<_>>()
        .join("、");
    let rest = if blockers.len() > NAMED {
        format!("等 {} 个组织演示", blockers.len())
    } else {
        format!("共 {} 个组织演示", blockers.len())
    };
    format!(
        "本批 {batch_len} 项未删除任何一项：{named}{rest}不能随批量删除一并处理\
         （下架会影响其他成员，本地移除也须逐条决定）。\
         请取消选中上述组织演示后重试，或逐条删除。"
    )
}

/// Search hits → delete targets (old-tail T2): one kind
/// per batch, the clipboard payload's caliber — a mixed
/// selection, an empty selection, or any hit without the
/// identity its delete spends (module/index id, page
/// reference id) names nothing, never a subset. Kinds are
/// the standing families the execution above already
/// routes: "module" arms the whole-module bin confirm,
/// "module_index" arms the index delete confirm, "page"
/// runs the unified page-ref delete.
pub(crate) fn search_delete_targets(
    hits: &[crate::workspace_controls::SearchHit],
) -> Vec<DelTarget> {
    use crate::workspace_controls::SearchTarget as T;
    if hits.is_empty() {
        return Vec::new();
    }
    let kind_of = |hit: &crate::workspace_controls::SearchHit| match hit.target {
        T::Module(_) => "module",
        T::Index(_) => "module_index",
        T::Page { .. } => "page",
    };
    let kind = kind_of(&hits[0]);
    if hits.iter().any(|hit| kind_of(hit) != kind) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(hits.len());
    for hit in hits {
        let id = match &hit.target {
            T::Module(id) | T::Index(id) => id.clone(),
            T::Page { reference_id, .. } => reference_id.clone(),
        };
        if id.is_empty() {
            return Vec::new();
        }
        out.push(DelTarget {
            kind,
            id,
            label: hit.title.clone(),
        });
    }
    out
}

#[cfg(test)]
mod search_delete_tests {
    use super::search_delete_targets;
    use crate::workspace_controls::{SearchHit, SearchTarget};

    fn hit(title: &str, target: SearchTarget) -> SearchHit {
        SearchHit {
            title: title.to_string(),
            detail: String::new(),
            cover_version_id: String::new(),
            language: String::new(),
            target,
        }
    }

    fn kinds_ids(
        hits: &[SearchHit],
    ) -> Vec<(&'static str, String, String)> {
        search_delete_targets(hits)
            .into_iter()
            .map(|t| (t.kind, t.id, t.label))
            .collect()
    }

    #[test]
    fn module_hits_delete_as_whole_modules() {
        let hits = vec![
            hit("甲", SearchTarget::Module("m1".into())),
            hit("乙", SearchTarget::Module("m2".into())),
        ];
        assert_eq!(
            kinds_ids(&hits),
            vec![
                ("module", "m1".to_string(), "甲".to_string()),
                ("module", "m2".to_string(), "乙".to_string()),
            ]
        );
    }

    #[test]
    fn index_hits_delete_as_indexes() {
        let hits = vec![hit("索引甲", SearchTarget::Index("i1".into()))];
        assert_eq!(
            kinds_ids(&hits),
            vec![("module_index", "i1".to_string(), "索引甲".to_string())]
        );
    }

    #[test]
    fn page_hits_delete_as_anchor_references() {
        let hits = vec![hit(
            "页甲",
            SearchTarget::Page {
                module_id: "m1".into(),
                version_id: "v1".into(),
                page_id: "p1".into(),
                reference_id: "r1".into(),
            },
        )];
        assert_eq!(
            kinds_ids(&hits),
            vec![("page", "r1".to_string(), "页甲".to_string())]
        );
    }

    #[test]
    fn mixed_or_identity_less_selection_names_nothing() {
        let mixed = vec![
            hit("甲", SearchTarget::Module("m1".into())),
            hit("索引甲", SearchTarget::Index("i1".into())),
        ];
        assert!(search_delete_targets(&mixed).is_empty());
        let mixed_page = vec![
            hit("索引甲", SearchTarget::Index("i1".into())),
            hit(
                "页甲",
                SearchTarget::Page {
                    module_id: "m1".into(),
                    version_id: "v1".into(),
                    page_id: "p1".into(),
                    reference_id: "r1".into(),
                },
            ),
        ];
        assert!(search_delete_targets(&mixed_page).is_empty());
        assert!(search_delete_targets(&[]).is_empty());
        let no_identity = vec![
            hit("甲", SearchTarget::Module("m1".into())),
            hit("乙", SearchTarget::Module(String::new())),
        ];
        assert!(search_delete_targets(&no_identity).is_empty());
        let no_reference = vec![hit(
            "页甲",
            SearchTarget::Page {
                module_id: "m1".into(),
                version_id: "v1".into(),
                page_id: "p1".into(),
                reference_id: String::new(),
            },
        )];
        assert!(search_delete_targets(&no_reference).is_empty());
    }
}

#[cfg(test)]
mod org_batch_delete_tests {
    use super::org_batch_delete_refusal;

    #[test]
    fn refusal_names_blockers_count_reason_and_zero_deletion() {
        let msg = org_batch_delete_refusal(
            &["甲演示".to_string(), "乙演示".to_string()],
            10,
        );
        // Zero deletion of the whole batch is stated, the
        // blocking decks are named with their count, the
        // reason is given, and the way out (deselect and
        // retry, or delete one by one) is spelled out.
        assert!(msg.contains("本批 10 项未删除任何一项"), "{msg}");
        assert!(msg.contains("「甲演示」"), "{msg}");
        assert!(msg.contains("「乙演示」"), "{msg}");
        assert!(msg.contains("共 2 个组织演示"), "{msg}");
        assert!(msg.contains("下架会影响其他成员"), "{msg}");
        assert!(msg.contains("取消选中上述组织演示后重试"), "{msg}");
        assert!(msg.contains("逐条删除"), "{msg}");
    }

    #[test]
    fn refusal_caps_named_blockers_and_counts_the_rest() {
        let blockers: Vec<String> =
            (1..=8).map(|n| format!("演示{n}")).collect();
        let msg = org_batch_delete_refusal(&blockers, 8);
        assert!(msg.contains("「演示5」"), "{msg}");
        assert!(!msg.contains("「演示6」"), "{msg}");
        assert!(msg.contains("等 8 个组织演示"), "{msg}");
        assert!(msg.contains("未删除任何一项"), "{msg}");
    }
}
