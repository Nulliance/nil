//! In-memory drafts survive page switches and the four-conversation view cache.
//! A draft is never written to settings, a chat export or browser storage.

use leptos::prelude::*;
use std::collections::{HashMap, HashSet};

use crate::components::Attachments;

#[derive(Default)]
struct SavedDraft {
    text: ArcRwSignal<String>,
    files: ArcRwSignal<Vec<String>>,
    pending: ArcRwSignal<usize>,
    failed: ArcRwSignal<bool>,
    replying: ArcRwSignal<Option<u32>>,
    quoting: ArcRwSignal<Option<String>>,
    editing: ArcRwSignal<Option<u32>>,
}

#[derive(Clone, Copy)]
pub(super) struct Draft {
    pub text: RwSignal<String>,
    pub attachments: Attachments,
    pub replying: RwSignal<Option<u32>>,
    pub quoting: RwSignal<Option<String>>,
    pub editing: RwSignal<Option<u32>>,
}

impl SavedDraft {
    fn mount(&self) -> Draft {
        Draft {
            text: self.text.clone().into(),
            attachments: Attachments {
                files: self.files.clone().into(),
                pending: self.pending.clone().into(),
                failed: self.failed.clone().into(),
            },
            replying: self.replying.clone().into(),
            quoting: self.quoting.clone().into(),
            editing: self.editing.clone().into(),
        }
    }
}

impl Draft {
    /// Replacing text must never silently discard a different draft,
    /// its reply target, or an attachment still arriving from the desktop.
    pub fn occupied(&self) -> bool {
        !self.text.with_untracked(String::is_empty)
            || !self.attachments.files.with_untracked(Vec::is_empty)
            || self.attachments.pending.get_untracked() != 0
            || self.attachments.failed.get_untracked()
            || self.replying.get_untracked().is_some()
            || self.editing.get_untracked().is_some()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Drafts {
    pub new_chat: Draft,
    pub workspace: RwSignal<String>,
    conversations: StoredValue<HashMap<u32, SavedDraft>>,
}

impl Drafts {
    pub fn new() -> Self {
        Self {
            new_chat: SavedDraft::default().mount(),
            workspace: RwSignal::new(String::new()),
            conversations: StoredValue::new(HashMap::new()),
        }
    }

    pub fn for_session(&self, id: u32) -> Draft {
        self.conversations
            .try_update_value(|all| all.entry(id).or_default().mount())
            .expect("the app owns the draft store")
    }

    pub fn retain(&self, live: &HashSet<u32>) {
        self.conversations
            .update_value(|all| all.retain(|id, _| live.contains(id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_survive_view_disposal_but_not_session_deletion() {
        let app = Owner::new();
        app.with(|| {
            let drafts = Drafts::new();
            let view = Owner::new();
            view.with(|| {
                let draft = drafts.for_session(7);
                draft.text.set("Unsent".into());
                draft.attachments.files.set(vec!["notes.md".into()]);
                draft.replying.set(Some(4));
                draft.quoting.set(Some("Quote".into()));
            });
            view.cleanup();
            assert!(!drafts.new_chat.occupied());
            for id in 10..17 {
                assert!(!drafts.for_session(id).occupied());
            }
            let restored = drafts.for_session(7);
            assert_eq!(restored.text.get_untracked(), "Unsent");
            assert_eq!(restored.attachments.files.get_untracked(), ["notes.md"]);
            assert_eq!(restored.replying.get_untracked(), Some(4));
            assert_eq!(restored.quoting.get_untracked().as_deref(), Some("Quote"));
            drafts.retain(&HashSet::from([10]));
            assert!(!drafts.for_session(7).occupied());
        });
    }

    #[test]
    fn an_in_flight_file_or_an_empty_edit_still_counts_as_a_draft() {
        let app = Owner::new();
        app.with(|| {
            let draft = Drafts::new().new_chat;
            assert!(!draft.occupied());
            draft.attachments.pending.set(1);
            assert!(draft.occupied());
            draft.attachments.pending.set(0);
            draft.editing.set(Some(2));
            assert!(draft.occupied());
        });
    }
}
