// SPDX-License-Identifier: Apache-2.0
//! What one connection saved in no Space (UX-CHAT-23).
//!
//! A new library has no Space, so the first chat about something saves its
//! facts in none and then makes the Space with its handoff. The reply to that
//! handoff names the facts, and saving one again with the same text for that
//! Space moves it. Only this connection's own saves are ever offered or moved.

use wenlan_types::brief::{HandoffReceipt, MADE_NEW_SPACE};
use wenlan_types::requests::StoreMemoryRequest;
use wenlan_types::responses::StoreMemoryResponse;

/// How many saves are remembered; the oldest drop out first.
const KEPT: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LooseSave {
    pub id: String,
    pub text: String,
    /// The connection's own loose saves this one replaced, oldest first.
    pub replaced: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct LooseSaves {
    saves: Vec<LooseSave>,
    /// The Space a handoff of this connection made last.
    made: Option<String>,
}

impl LooseSaves {
    pub fn note(&mut self, saved: &StoreMemoryResponse, req: &StoreMemoryRequest) {
        let mut replaced = Vec::new();
        if let Some(old) = req.supersedes.as_deref() {
            if saved.gated {
                // The one it would replace still stands until the person says.
                return;
            }
            let Some(at) = self.saves.iter().position(|save| save.id == old) else {
                return;
            };
            let old = self.saves.remove(at);
            replaced = old.replaced;
            replaced.push(old.id);
        }
        // What the person likes or is belongs to every Space.
        let about_the_person = [&saved.memory_type]
            .into_iter()
            .chain(req.memory_type.as_ref())
            .any(|kind| matches!(kind.as_str(), "preference" | "identity" | "profile"));
        if saved.space.is_some() || saved.gated || about_the_person {
            return;
        }
        self.saves.push(LooseSave {
            id: saved.source_id.clone(),
            text: req.content.trim().to_string(),
            replaced,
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

    /// What the handoff's reply says about the saves, when it made its Space.
    /// Nothing for a Space that was there: other people may read it.
    pub fn offer(&mut self, receipt: &HandoffReceipt) -> Option<serde_json::Value> {
        if !receipt
            .warnings
            .iter()
            .any(|warning| warning.starts_with(MADE_NEW_SPACE))
        {
            return None;
        }
        self.made = Some(receipt.space.clone());
        if self.saves.is_empty() {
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
        let at = self
            .saves
            .iter()
            .position(|save| save.text == text.trim())?;
        Some(self.saves.remove(at))
    }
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
            "mem_far",
            "Replaces another chat's",
            "fact",
            Some("mem_x"),
        );
        saves.drop_ids(&["mem_gone"]);
        saves.drop_ids(&["mem_cited".to_string()]);

        assert_eq!(saves.take("Zeewind", "Concert on 6 May"), None);
        assert!(saves.offer(&receipt(&[])).is_none());
        let offer = saves
            .offer(&receipt(&["Made a new Space \"Zeewind\", because …"]))
            .unwrap();
        assert_eq!(
            offer["memories"],
            serde_json::json!([{ "id": "mem_new", "content": "Concert on 6 May" }])
        );
        assert_eq!(saves.take("Work", "Concert on 6 May"), None);
        let moved = saves.take("Zeewind", " Concert on 6 May ").unwrap();
        assert_eq!(moved.id, "mem_new");
        assert_eq!(moved.replaced, ["mem_old"]);
        assert_eq!(saves.take("Zeewind", "Concert on 6 May"), None);
    }
}
