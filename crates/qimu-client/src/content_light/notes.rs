//! #105 备注域：备注视图本体与讲稿的保存、提交。

use super::*;

impl App {
    /// Commit the #406 note editor (user ruling 2026-11-30).
    /// A Canon light's note is the page entity's notes_text
    /// and writes through the canonical page channel
    /// (save_light_note_canon); saving never bumps the
    /// version. A Deck light's official note is read-only
    /// since the legacy scripts channel retired (retire
    /// batch 5) — its editor never opens on the official
    /// track, and a buffer that somehow stands here is
    /// dropped rather than filed through a dead channel
    /// (the personal-note track keeps its own save,
    /// save_my_note). Every commit site (focus loss, the
    /// close discipline) funnels through this one function,
    /// so the dispatch lives here, not at the callers.
    pub(super) fn save_light_note(&mut self, light: &mut LightState) {
        if light.note_edit.is_none() {
            return;
        }
        if matches!(light.ctx, LightCtx::Canon) {
            self.save_light_note_canon(light);
        } else {
            light.note_edit = None;
        }
    }

    /// The canonical arm of the light's note save (line
    /// VM): the edited page's notes_text written back
    /// through the unified page channel — the PUT carries
    /// the page's standing meta with the new notes (the
    /// notes view's canonical save shape, save_present_
    /// script's canon arm), and the store's notes write
    /// runs the fingerprint-refresh chain, so a notes edit
    /// never leaves a stale fingerprint behind. The write
    /// is synchronous, like the canonical faces' own
    /// writes. A failure keeps the buffer (the
    /// next focus loss retries) and reports through the
    /// status line; an unchanged buffer closes without a
    /// request — save_light_note's own discipline.
    fn save_light_note_canon(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        let slot = light.slot;
        let Some(cref) = light.canon_notes.get(&(vid.clone(), slot)).cloned() else {
            self.say_important("讲稿保存失败：页面信息未就绪");
            return;
        };
        if light.cur_page().is_some_and(|p| p.note == new_text) {
            light.note_edit = None;
            return;
        }
        match self.call_work(
            "PUT",
            &format!("/v1/module-pages/{}", cref.page_id),
            Some(json!({
                "content_hash": cref.content_hash,
                "title": cref.title,
                "description": cref.description,
                "notes_text": new_text,
            })),
        ) {
            Ok(_) => {
                // Every sequence position holding this
                // entity takes the note (a group may
                // reference one entity more than once;
                // each position keeps its own save base).
                let page_id = cref.page_id.clone();
                for (at, page) in light.pages.iter_mut().enumerate() {
                    let holds = light
                        .canon_notes
                        .get(&(vid.clone(), at))
                        .is_some_and(|r| r.page_id == page_id);
                    if holds {
                        page.note = new_text.clone();
                    }
                }
                light.note_edit = None;
                // The notes write rebuilt the page's
                // package, so its content hash moved: the
                // store's metadata entry refuses a stale
                // asserted hash, and a second edit in this
                // same light would ride the dead one.
                // Re-read the group and refresh every save
                // base (and any note another writer moved)
                // from the fresh rows. A failed re-read
                // keeps the standing refs — the next save
                // then fails honestly at the store, the
                // notes view's posture for the same case.
                let language = light.cur_lang.clone();
                if !language.is_empty() {
                    if let Ok(resp) = self.call_work(
                        "GET",
                        &format!("/v1/module-versions/{vid}/pages?language={language}"),
                        None,
                    ) {
                        let (_resolved, _fallback, fresh) =
                            crate::content_detail::canonical_pages_from(&resp);
                        if fresh.len() == light.pages.len() {
                            for (at, p) in fresh.iter().enumerate() {
                                light.canon_notes.insert(
                                    (vid.clone(), at),
                                    CanonNoteRef {
                                        page_id: p.id.clone(),
                                        reference_id: p.reference_id.clone(),
                                        content_hash: p.content_hash.clone(),
                                        title: p.title.clone(),
                                        description: p.description.clone(),
                                    },
                                );
                                if let Some(page) = light.pages.get_mut(at) {
                                    page.note = p.notes_text.clone();
                                }
                            }
                        }
                    }
                }
            }
            Err(e) => self.say_important(format!("讲稿保存失败：{e}")),
        }
    }


    /// Commit the #406 personal-note editor (org dual-track,
    /// user ruling 2026-11-30): the buffer goes to the local
    /// client-settings KV only — the version's official
    /// scripts are never touched, so an official update can
    /// never overwrite a personal note (it only re-seeds the
    /// base shown while no personal note exists). An empty
    /// buffer deletes the personal note.
    pub(super) fn save_my_note(&mut self, light: &mut LightState) {
        let Some(new_text) = light.note_edit.clone() else {
            return;
        };
        let vid = s(&light.version, "id");
        store_my_note(&vid, light.slot, &new_text);
        light.my_note = if new_text.is_empty() {
            None
        } else {
            Some(new_text)
        };
        light.note_edit = None;
    }
}
