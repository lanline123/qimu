//! #105 视图壳：Deck/Canon 光的关闭与宿主匹配（旧 Unit 整块视图已随旧对象面退役）。

use super::*;

impl App {
    /// Close the Deck-context light ahead of a deck view-page
    /// switch: the switch opens its page over the deck frame,
    /// and the light may not stay floating above it (the
    /// #406 convergence disposition). An editor still open
    /// on the light commits first, through the same dispatch
    /// light_ui's focus loss uses — a close never eats an
    /// unsaved script (the #212 close discipline). No-op
    /// when no Deck light is open.
    pub(crate) fn close_deck_light(&mut self) {
        let Some(pos) = self.overlays.iter().rposition(|o| {
            matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Deck { .. }))
        }) else {
            return;
        };
        if let Overlay::Light(mut light) = self.overlays.remove(pos) {
            if light.note_edit.is_some() {
                if self.org_attached() && light.note_mine {
                    self.save_my_note(&mut light);
                } else {
                    self.save_light_note(&mut light);
                }
            }
        }
    }

    /// Close the open light, whichever context it carries
    /// (Deck / Canon) — the bottom-bar view
    /// switches' close-first. #105 is an overlay that every
    /// view body renders in its own place (the substitution
    /// in the content / index / showroom bodies and in
    /// seq_thumbs_body / notes_body / normal_slot_body), so
    /// a switch that leaves it open installs its view where
    /// nobody can see it: the slot lands, the lit state
    /// follows, and the screen stays on the light. The
    /// close runs the same note commit as close_deck_light
    /// — an editor still open on the light files first, a
    /// close never eats an unsaved script. No-op when no
    /// light is open.
    pub(crate) fn close_light(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        else {
            return;
        };
        if let Overlay::Light(mut light) = self.overlays.remove(pos) {
            if light.note_edit.is_some() {
                if self.org_attached() && light.note_mine {
                    self.save_my_note(&mut light);
                } else {
                    self.save_light_note(&mut light);
                }
            }
        }
    }

    /// Whether this light is the Deck-context light of the
    /// deck frame currently on top of the showroom stack —
    /// the gate both the showroom host (showroom_body) and
    /// the overlay stack's keep condition read, so a light
    /// whose deck is gone is never rendered or kept.
    pub(crate) fn deck_light_matches(&self, light: &LightState) -> bool {
        let LightCtx::Deck { item } = &light.ctx else {
            return false;
        };
        match self.showroom.stack.top() {
            SrFrame::Deck(d) => s(&d.item, "id") == s(item, "id"),
            _ => false,
        }
    }
}
