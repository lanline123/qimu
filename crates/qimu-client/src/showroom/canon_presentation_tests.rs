//! Tests for `super`, extracted verbatim (converge batch 5).
//! Indentation is the original `mod tests` body indentation,
//! kept so the move stays byte-pure.

    use super::*;

    fn canon_item() -> Value {
        json!({
            "id": "shr-1",
            "title": "演示",
            "canon_index_id": "midx-1",
            "canon_commit_id": "mc-1",
            "canon_entries": [
                {"version_id": "mv-1", "language": "en", "policy_json": "{\"mode\":\"latest\"}", "entry_json": "{}"},
                {"version_id": "mv-2", "language": "en", "policy_json": "{\"mode\":\"locked\"}", "entry_json": "{}"}
            ]
        })
    }

    #[test]
    fn canon_items_present_through_canon_entries() {
        let item = canon_item();
        assert!(showroom_is_canon(&item));
        assert_eq!(showroom_canon_entries(&item).len(), 2);
        // The list payload carries entries, not pages: no
        // page count is presented rather than a fabricated
        // zero.
        assert_eq!(showroom_card_pages(&item), None);
        // The deck's own language is the first canonical
        // entry's landed language.
        assert_eq!(deck_own_lang(&item), "en");
    }

    #[test]
    fn legacy_items_present_no_card_pages() {
        let legacy = json!({
            "id": "shr-2",
            "resolved_entries": [
                {"entry": {}, "resolved": {"id": "v-1", "page_count": 3, "pages": [{}, {}, {}], "scripts": []}}
            ]
        });
        assert!(!showroom_is_canon(&legacy));
        assert!(showroom_canon_entries(&legacy).is_empty());
        assert_eq!(showroom_card_pages(&legacy), None);
        assert_eq!(showroom_pages(&legacy).len(), 3);
    }
