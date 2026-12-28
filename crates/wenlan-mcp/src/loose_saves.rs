// SPDX-License-Identifier: Apache-2.0
//! What one connection saved in no Space (UX-CHAT-23).
//!
//! A new library has no Space, so the first chat about something saves its
//! facts in none and then makes the Space with its handoff. The reply to that
//! handoff names the facts, and saving one again with the same text for that
//! Space moves it. Only this connection's own saves are ever offered or moved.

use std::time::{Duration, Instant};
use wenlan_types::brief::{HandoffReceipt, MADE_NEW_SPACE};
use wenlan_types::memory::MemoryItem;
use wenlan_types::requests::StoreMemoryRequest;
use wenlan_types::responses::StoreMemoryResponse;

/// How many saves are remembered; the oldest drop out first.
const KEPT: usize = 20;
/// How long. A connection can stay open for days and serve many chats.
const KEPT_FOR: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LooseSave {
    pub id: String,
    pub text: String,
    at: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct LooseSaves {
    saves: Vec<LooseSave>,
    /// The Space a handoff of this connection made last.
    made: Option<String>,
}

impl LooseSaves {
    pub fn note(&mut self, saved: &StoreMemoryResponse, req: &StoreMemoryRequest) {
        if let Some(old) = req.supersedes.as_deref() {
            // Neither moves: apart from the one that replaced it, an old fact
            // reads as current.
            self.drop_ids(&[old]);
            return;
        }
        if saved.space.is_some()
            || saved.gated
            || about_the_person(req.memory_type.as_deref())
            || about_the_person(Some(&saved.memory_type))
        {
            return;
        }
        self.saves.push(LooseSave {
            id: saved.source_id.clone(),
            text: req.content.trim().to_string(),
            at: Instant::now(),
        });
        let extra = self.saves.len().saturating_sub(KEPT);
        self.saves.drain(..extra);
    }

    /// Forgets saves that were deleted, or that a page now cites and could no
    /// longer read from another Space.
    pub fn drop_ids<T: AsRef<str>>(&mut self, ids: &[T]) {
        self.saves
            .retain(|save| !ids.iter().any(|id| id.as_ref() == save.id));
    }

    /// Remembers the Space when this handoff made it, and returns the ids of
    /// the saves to look at again before they are offered. None for a Space
    /// that was there: other people may read it.
    pub fn made_space(&mut self, receipt: &HandoffReceipt) -> Vec<String> {
        if !receipt
            .warnings
            .iter()
            .any(|warning| warning.starts_with(MADE_NEW_SPACE))
        {
            return Vec::new();
        }
        self.made = Some(receipt.space.clone());
        self.saves.retain(|save| save.at.elapsed() < KEPT_FOR);
        self.saves.iter().map(|save| save.id.clone()).collect()
    }

    /// What the reply to the handoff that made the Space says about the saves.
    pub fn offer(&self, receipt: &HandoffReceipt) -> Option<serde_json::Value> {
        if self.made.as_deref() != Some(receipt.space.as_str()) || self.saves.is_empty() {
            return None;
        }
        let memories: Vec<serde_json::Value> = self
            .saves
            .iter()
            .map(|save| serde_json::json!({ "id": save.id, "content": save.text }))
            .collect();
        Some(serde_json::json!({
            "next_step": format!(
                "These were saved before \"{0}\" existed, so a chat that reads \"{0}\" does not \
                 find them. For each that belongs to it, call capture with exactly the same \
                 content and space \"{0}\": that moves it, without a second copy.",
                receipt.space
            ),
            "memories": memories,
        }))
    }

    /// Takes out the save with this whole text, when `space` is the one this
    /// connection made.
    pub fn take(&mut self, space: &str, text: &str) -> Option<LooseSave> {
        if self.made.as_deref() != Some(space) {
            return None;
        }
        self.saves.retain(|save| save.at.elapsed() < KEPT_FOR);
        let at = self
            .saves
            .iter()
            .position(|save| save.text == text.trim())?;
        Some(self.saves.remove(at))
    }
}

/// What the person likes or is belongs to every Space.
fn about_the_person(memory_type: Option<&str>) -> bool {
    matches!(memory_type, Some("preference" | "identity" | "profile"))
}

/// Whether the saved memory is still as this connection left it. The person,
/// or Wenlan, may have filed, replaced, confirmed or retyped it since.
pub(crate) fn still_loose(memory: &MemoryItem) -> bool {
    memory.space.is_none()
        && !memory.is_archived
        && memory.supersede_mode != "evicted"
        && !memory.pending_revision
        && !memory.confirmed
        && !memory.pinned
        && memory.on_hold.is_none()
        && !about_the_person(memory.memory_type.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(saves: &mut LooseSaves, id: &str, text: &str, kind: &str, supersedes: Option<&str>) {
        let saved = serde_json::from_value(serde_json::json!({
            "source_id": id, "chunks_created": 1, "memory_type": kind,
            "warnings": [], "extraction_method": "none"
        }))
        .unwrap();
        let req = serde_json::from_value(serde_json::json!({
            "content": text, "supersedes": supersedes
        }))
        .unwrap();
        saves.note(&saved, &req);
    }

    fn receipt(warnings: &[&str]) -> HandoffReceipt {
        serde_json::from_value(serde_json::json!({
            "space": "Zeewind", "brief_version": 1, "applied": [], "conflicts": [],
            "warnings": warnings
        }))
        .unwrap()
    }

    #[test]
    fn only_what_still_stands_is_offered_and_moved() {
        let mut saves = LooseSaves::default();
        save(&mut saves, "mem_old", "Concert on 5 May", "fact", None);
        save(
            &mut saves,
            "mem_new",
            "Concert on 6 May",
            "fact",
            Some("mem_old"),
        );
        save(&mut saves, "mem_gone", "Joost sings bass", "fact", None);
        save(
            &mut saves,
            "mem_cited",
            "Tickets cost 12 euro",
            "fact",
            None,
        );
        save(
            &mut saves,
            "mem_me",
            "I like short answers",
            "preference",
            None,
        );
        save(
            &mut saves,
            "mem_stays",
            "Joost makes the posters",
            "fact",
            None,
        );
        saves.drop_ids(&["mem_gone"]);
        saves.drop_ids(&["mem_cited".to_string()]);

        assert_eq!(saves.take("Zeewind", "Joost makes the posters"), None);
        assert!(saves.made_space(&receipt(&[])).is_empty());
        assert!(saves.offer(&receipt(&[])).is_none());
        let made = receipt(&["Made a new Space \"Zeewind\", because …"]);
        assert_eq!(saves.made_space(&made), ["mem_stays"]);
        let offer = saves.offer(&made).unwrap();
        assert_eq!(
            offer["memories"],
            serde_json::json!([{ "id": "mem_stays", "content": "Joost makes the posters" }])
        );
        assert_eq!(saves.take("Work", "Joost makes the posters"), None);
        let moved = saves.take("Zeewind", " Joost makes the posters ").unwrap();
        assert_eq!(moved.id, "mem_stays");
        assert_eq!(saves.take("Zeewind", "Joost makes the posters"), None);
    }

    #[test]
    fn a_memory_that_changed_since_is_not_moved() {
        let as_saved = serde_json::json!({
            "source_id": "mem_1", "title": "Posters", "content": "Joost makes the posters",
            "summary": null, "memory_type": "fact", "space": null, "source_agent": "codex",
            "confidence": 0.7, "confirmed": false, "stability": "new", "pinned": false,
            "supersedes": null, "last_modified": 1, "chunk_count": 1, "entity_id": null,
            "quality": null, "is_recap": false, "enrichment_status": "raw",
            "supersede_mode": "hide", "structured_fields": null, "retrieval_cue": null,
            "access_count": 0, "source_text": null, "version": 1, "changelog": null,
            "pending_revision": false
        });
        let with = |key: &str, value: serde_json::Value| {
            let mut memory = as_saved.clone();
            memory[key] = value;
            still_loose(&serde_json::from_value(memory).unwrap())
        };
        assert!(with("title", "Posters".into()));
        for (key, value) in [
            ("space", serde_json::json!("Work")),
            ("supersede_mode", "evicted".into()),
            ("is_archived", true.into()),
            ("confirmed", true.into()),
            ("memory_type", "preference".into()),
            ("on_hold", "it may be private".into()),
        ] {
            assert!(!with(key, value), "{key}");
        }
    }
}
