//! Messaging bots, one at a time or several in a group: who answers, reactions,
//! and changing what has been said.

use leptos::prelude::*;

use super::{asked_of_memory, blank, mark_read, Group, Kind, Pinned, Session, Store};
use crate::components::{Look, State, Submission};

/// The fewest and most bots a group can hold.
pub const GROUP_SIZE: std::ops::RangeInclusive<usize> = 2..=6;

const HEARD: &str =
    "I’ve got that. This is a mockup with no model connected, so I haven’t done anything yet.";

impl Store {
    // ---------- Groups ----------

    /// Every group conversation.
    pub fn groups(&self) -> Vec<u32> {
        self.sessions.with(|all| {
            all.iter()
                .filter(|s| s.group.is_some())
                .map(|s| s.id)
                .collect()
        })
    }

    /// The bots in a conversation: one, or a group's.
    pub fn members(&self, session: u32) -> Vec<u32> {
        let (bot, group) = self.read(session, |s| (s.bot, s.group));
        match group {
            Some(group) => group.members.get(),
            None => bot.into_iter().collect(),
        }
    }

    /// A group's name, or who is in it where it has been given none.
    pub fn group_name(&self, session: u32) -> String {
        let Some(group) = self.read(session, |s| s.group) else {
            return "A deleted group".into();
        };
        let name = group.name.get();
        if name.trim().is_empty() {
            self.names(session)
        } else {
            name
        }
    }

    /// Who is in a conversation, in a line.
    pub fn names(&self, session: u32) -> String {
        self.members(session)
            .into_iter()
            .map(|bot| self.bot_name(bot))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The looks of the bots in a conversation.
    pub fn looks(&self, session: u32) -> Vec<Look> {
        self.members(session)
            .into_iter()
            .map(|bot| self.look(bot))
            .collect()
    }

    /// Where a conversation stands, in a line. In a group, a bot's last words are
    /// put to its name.
    pub fn standing(&self, session: u32) -> String {
        let (line, speaker) = self.read(session, |s| {
            let quiet = s.group.is_some() && s.state() == State::Idle;
            let speaker = quiet
                .then(|| {
                    s.entries
                        .iter()
                        .rev()
                        .find(|e| matches!(e.kind, Kind::Reply(_)))
                        .and_then(|e| e.from)
                })
                .flatten();
            (s.standing(), speaker)
        });
        match speaker {
            Some(bot) => format!("{}: {line}", self.bot_name(bot)),
            None => line,
        }
    }

    pub fn create_group(&self, name: &str, members: Vec<u32>) -> u32 {
        let id = self.next_id();
        let group = self.owner.get_value().with(|| Group {
            name: RwSignal::new(name.trim().into()),
            members: RwSignal::new(members),
        });
        self.sessions.update(|all| {
            all.push(Session {
                group: Some(group),
                ..blank(id, None)
            })
        });
        id
    }

    pub fn delete_group(&self, id: u32) {
        self.sessions.update(|all| all.retain(|s| s.id != id));
    }

    // ---------- Messages ----------

    /// The bots a message is meant for: those it names, else the one it answers,
    /// else the primary bot if it is there, else the first.
    fn called(&self, members: &[u32], text: &str, answering: Option<u32>) -> Vec<u32> {
        let text = text.to_lowercase();
        if text.contains("@all") || text.contains("@everyone") {
            return members.to_vec();
        }
        let mut named: Vec<(usize, u32)> = members
            .iter()
            .filter_map(|&bot| {
                let mention = format!("@{}", self.bot_name(bot).to_lowercase());
                text.find(&mention).map(|at| (at, bot))
            })
            .collect();
        if !named.is_empty() {
            named.sort_unstable();
            return named.into_iter().map(|(_, bot)| bot).collect();
        }
        answering
            .filter(|bot| members.contains(bot))
            .or_else(|| self.primary.get().filter(|bot| members.contains(bot)))
            .or_else(|| members.first().copied())
            .into_iter()
            .collect()
    }

    /// What a message says, with the names it calls out left off.
    fn without_mentions(&self, members: &[u32], text: &str) -> String {
        let mut left = text.to_string();
        let names = members
            .iter()
            .map(|&bot| self.bot_name(bot))
            .chain(["all".to_string(), "everyone".to_string()]);
        for name in names {
            let mention = format!("@{}", name.to_ascii_lowercase());
            while let Some(at) = left.to_ascii_lowercase().find(&mention) {
                left.replace_range(at..at + mention.len(), "");
            }
        }
        left.trim_matches([' ', ',', ':']).to_string()
    }

    /// Sends a message to a bot or a group. They may be busy: messaging never
    /// cuts their work short.
    pub fn message(&self, id: u32, submission: Submission, reply_to: Option<u32>) {
        let (busy, faulted, answering) = untrack(|| {
            self.read(id, |s| {
                let answering = reply_to.and_then(|to| s.entry(to)).and_then(|e| e.from);
                (s.busy, s.fault.is_some(), answering)
            })
        });
        let (called, asked) = untrack(|| {
            let members = self.members(id);
            let words = self.without_mentions(&members, &submission.text);
            (
                self.called(&members, &submission.text, answering),
                asked_of_memory(&words),
            )
        });
        let thanks = submission.text.to_lowercase().contains("thank");
        let lead = called.first().copied();
        // Said to one bot, it takes that bot's color
        let to = lead.filter(|_| called.len() == 1);
        let store = *self;
        let mut sent = 0;
        self.edit(id, |s| {
            let Submission { text, files } = submission;
            for file in &files {
                if !s.files.contains(file) {
                    s.files.push(file.clone());
                }
            }
            sent = store.push_from(s, to, Kind::Said { text, files });
            if let Some(entry) = s.entries.last_mut() {
                entry.reply_to = reply_to;
            }
        });
        let Some(lead) = lead else {
            return;
        };
        // With no model to reach, the message waits
        if faulted {
            return;
        }
        if let Some(asked) = asked {
            // Seeing to its memory never disturbs work under way
            self.after(id, 900, move |s| {
                let (kept, reply) = store.mind(lead, asked);
                if let Some(entry) = s.entries.iter_mut().find(|e| e.id == sent) {
                    mark_read(entry);
                }
                if let Some(fact) = kept {
                    store.push_from(s, Some(lead), Kind::Remembered(fact));
                }
                store.push_from(s, Some(lead), Kind::Reply(reply));
            });
            return;
        }
        // Thanks, or a note while they work, get a reaction instead of a reply
        let (emoji, reactors) = if thanks {
            (Some("❤️"), called.clone())
        } else if busy {
            (Some("👍"), vec![lead])
        } else {
            (None, Vec::new())
        };
        self.after(id, 600, move |s| {
            if let Some(entry) = s.entries.iter_mut().find(|e| e.id == sent) {
                mark_read(entry);
                if let Some(emoji) = emoji {
                    entry
                        .reactions
                        .extend(reactors.into_iter().map(|bot| Pinned {
                            emoji: emoji.into(),
                            by: Some(bot),
                        }));
                    entry.revision += 1;
                }
            }
        });
        if emoji.is_some() {
            return;
        }
        // Everyone called answers in turn
        let run = self.begin(id, |s| s.typing = Some(lead));
        for (turn, &bot) in called.iter().enumerate() {
            let next = called.get(turn + 1).copied();
            self.later(id, run, 2200 + turn as u64 * 1800, move |store, s| {
                store.push_from(s, Some(bot), Kind::Reply(HEARD.into()));
                s.typing = next;
                s.busy = next.is_some();
            });
        }
    }

    /// Puts your emoji on a message, or takes that one off again.
    pub fn react(&self, id: u32, entry: u32, emoji: &str) {
        self.edit(id, |s| {
            if let Some(entry) = s.entries.iter_mut().find(|e| e.id == entry) {
                let before = entry.reactions.len();
                entry
                    .reactions
                    .retain(|r| !(r.by.is_none() && r.emoji == emoji));
                if entry.reactions.len() == before {
                    entry.reactions.push(Pinned {
                        emoji: emoji.into(),
                        by: None,
                    });
                }
                entry.revision += 1;
            }
        });
    }

    /// Changes something you said.
    pub fn rewrite(&self, id: u32, entry: u32, words: String) {
        self.edit(id, |s| {
            if let Some(found) = s.entries.iter_mut().find(|e| e.id == entry) {
                if let Kind::Said { text, .. } = &mut found.kind {
                    if *text != words {
                        *text = words;
                        found.edited = true;
                        found.revision += 1;
                    }
                }
            }
            redraw_answers(s, entry);
        });
    }

    pub fn delete_message(&self, id: u32, entry: u32) {
        self.edit(id, |s| {
            s.entries.retain(|e| e.id != entry);
            redraw_answers(s, entry);
        });
    }

    /// Who said a message, and what it says. None once it is gone.
    pub fn words(&self, session: u32, entry: u32) -> Option<(String, String)> {
        let found = self.read(session, |s| {
            s.entry(entry).and_then(|e| match &e.kind {
                Kind::Said { text, files } => {
                    let text = match text.as_str() {
                        "" => files.join(", "),
                        text => text.to_string(),
                    };
                    Some((true, e.from, text))
                }
                Kind::Reply(text) => Some((false, e.from, text.clone())),
                Kind::Streaming(stream) => Some((false, e.from, stream.text())),
                _ => None,
            })
        });
        found.map(|(mine, from, text)| {
            let who = match (mine, from) {
                (true, _) => "You".to_string(),
                (false, Some(bot)) => self.bot_name(bot),
                (false, None) => "Null Agent".to_string(),
            };
            (who, text)
        })
    }
}

/// Draws again whatever quotes a message that has changed.
fn redraw_answers(session: &mut Session, entry: u32) {
    for answer in session
        .entries
        .iter_mut()
        .filter(|e| e.reply_to == Some(entry))
    {
        answer.revision += 1;
    }
}
