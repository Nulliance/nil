//! Messaging bots, one at a time or several in a group: who answers, reactions,
//! and changing what has been said.

use leptos::prelude::*;

use super::{
    asked_of_memory, blank, mark_read, pause, BackgroundTask, Group, Kind, Pinned, Session, Store,
};
use crate::{
    backend::commands,
    components::{Look, State, Submission},
};

/// The fewest and most bots a group can hold.
pub const GROUP_SIZE: std::ops::RangeInclusive<usize> = 2..=6;

const HEARD: &str =
    "I’ve got that. This is a preview with no model connected yet, so I haven’t run anything.";

fn is_halt_command(text: &str) -> bool {
    let clean = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    matches!(
        clean.as_str(),
        "stop" | "stop now" | "halt" | "cancel" | "abort" | "hold on" | "wait"
    )
}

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
        let workspace = self.default_workspace();
        let group = self.owner.get_value().with(|| {
            let g = Group {
                name: RwSignal::new(name.trim().into()),
                members: RwSignal::new(members),
            };
            self.watch_group(id, g);
            g
        });
        self.sessions.update(|all| {
            all.push(Session {
                group: Some(group),
                ..blank(id, None, &workspace)
            })
        });
        self.dispatch(
            commands::CREATE_GROUP,
            serde_json::json!({ "id": id, "name": name.trim(), "members": untrack(|| self.members(id)) }),
        );
        id
    }

    pub fn delete_group(&self, id: u32) {
        self.sessions.update(|all| all.retain(|s| s.id != id));
        self.dispatch(commands::DELETE_GROUP, serde_json::json!({ "id": id }));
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

    /// Sends a direct message to a bot or a group.
    ///
    /// Follows the Grok Bot model: direct user messages take immediate precedence
    /// over ongoing work or background schedules — interrupting the active turn
    /// (without undoing completed steps), keeping lower-priority background tasks
    /// queued behind it, and batching rapid consecutive direct messages together.
    pub fn message(&self, id: u32, submission: Submission, reply_to: Option<u32>) {
        let (busy, faulted, answering, active_routine) = untrack(|| {
            self.read(id, |s| {
                let answering = reply_to.and_then(|to| s.entry(to)).and_then(|e| e.from);
                (
                    s.busy,
                    s.fault.is_some(),
                    answering,
                    s.active_routine.clone(),
                )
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
        let halt = is_halt_command(&submission.text);
        let thanks = submission.text.to_lowercase().contains("thank");
        let lead = called.first().copied();
        // Said to one bot, it takes that bot's color
        let to = lead.filter(|_| called.len() == 1);
        let payload_text = submission.text.clone();
        let payload_files = submission.files.clone();
        let store = *self;
        let ready = self.backend_ready.get_untracked();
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
            if ready {
                if let Some(lead) = lead {
                    if busy {
                        if let Some((routine_id, label)) = s.active_routine.take() {
                            let task_id = store.next_id();
                            s.background_queue.push(BackgroundTask {
                                id: task_id,
                                routine_id: Some(routine_id),
                                label,
                            });
                        }
                    } else {
                        s.run += 1;
                        s.busy = true;
                        s.fault = None;
                    }
                    s.typing = Some(lead);
                }
            }
        });
        let Some(lead) = lead else {
            return;
        };
        if ready {
            self.dispatch(
                commands::SEND_MESSAGE,
                serde_json::json!({
                    "session_id": id,
                    "text": payload_text,
                    "files": payload_files,
                    "reply_to": reply_to,
                    "targets": called,
                    "priority": "direct",
                    "interrupt": busy,
                    "halt": halt,
                }),
            );
            return;
        }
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
        // Pure appreciation while idle gets a quick heart reaction
        if thanks && !busy {
            self.after(id, 600, move |s| {
                if let Some(entry) = s.entries.iter_mut().find(|e| e.id == sent) {
                    mark_read(entry);
                    entry
                        .reactions
                        .extend(called.into_iter().map(|bot| Pinned {
                            emoji: "❤️".into(),
                            by: Some(bot),
                        }));
                    entry.revision += 1;
                }
            });
            return;
        }

        // Direct user halt while working: immediately stop, keeping completed steps intact
        if busy && halt {
            self.edit(id, |s| {
                s.run += 1;
                s.busy = false;
                s.typing = None;
                s.active_routine = None;
                for entry in &mut s.entries {
                    if let Kind::Steps(steps) = &mut entry.kind {
                        for step in steps.iter_mut().filter(|st| st.state == State::Working) {
                            step.state = State::Idle;
                            step.detail = "stopped".into();
                            entry.revision += 1;
                        }
                    }
                }
                pause(&mut s.plan);
                if let Some(entry) = s.entries.iter_mut().find(|e| e.id == sent) {
                    mark_read(entry);
                }
                store.record(Some(lead), "Stopped when you asked");
                store.push_from(
                    s,
                    Some(lead),
                    Kind::Reply(
                        "Stopped right away. Everything already completed was kept.".into(),
                    ),
                );
            });
            return;
        }

        // Direct message while busy: interrupt active work/schedule immediately (Grok Bot model)
        let interrupted_work = busy;
        let bg_task_id = self.next_id();
        let mut batched_count = 1usize;
        let run = self.begin(id, |s| {
            // Count consecutive unread direct messages batched into this pivot
            batched_count = s
                .entries
                .iter()
                .rev()
                .take_while(|e| matches!(e.kind, Kind::Said { .. }) && !e.read)
                .count()
                .max(1);

            if interrupted_work {
                // Preserve completed steps; pause only what was actively in flight
                let mut paused_step = false;
                for entry in &mut s.entries {
                    if let Kind::Steps(steps) = &mut entry.kind {
                        for step in steps.iter_mut().filter(|st| st.state == State::Working) {
                            step.state = State::Idle;
                            step.detail = "paused for you".into();
                            entry.revision += 1;
                            paused_step = true;
                        }
                    }
                }
                pause(&mut s.plan);

                if let Some((routine_id, label)) = s.active_routine.take().or(active_routine) {
                    s.background_queue.push(BackgroundTask {
                        id: bg_task_id,
                        routine_id: Some(routine_id),
                        label: label.clone(),
                    });
                    store.push(s, Kind::Note(format!("Paused schedule · {label} to answer you")));
                } else if paused_step {
                    store.push(s, Kind::Note("Interrupted current work to answer you".into()));
                }
            }
            s.typing = Some(lead);
        });

        // Mark all pending direct messages in this batch as Read only if this turn is still active
        self.later(id, run, 420, |_store, s| {
            for entry in s.entries.iter_mut() {
                mark_read(entry);
            }
        });

        // Everyone called answers in turn; once settled, any paused background task resumes
        for (turn, &bot) in called.iter().enumerate() {
            let next = called.get(turn + 1).copied();
            let reply_text = if interrupted_work && turn == 0 {
                if batched_count > 1 {
                    format!(
                        "Paused what I was doing and caught all {batched_count} of your messages. Once the live backend is connected, I’ll handle your update immediately and resume any background work after."
                    )
                } else {
                    "Paused what I was doing to handle your message first. Once the live backend is connected, I’ll pivot right away and resume any queued background tasks afterward.".to_string()
                }
            } else {
                HEARD.to_string()
            };
            self.later(id, run, 1600 + turn as u64 * 1400, move |store, s| {
                store.push_from(s, Some(bot), Kind::Reply(reply_text));
                s.typing = next;
                s.busy = next.is_some();
                // If direct turn finished and a paused background task is waiting, resume it cleanly
                if next.is_none() && !s.background_queue.is_empty() {
                    let resumed = s.background_queue.remove(0);
                    store.push(
                        s,
                        Kind::Note(format!("Resumed queued task · {}", resumed.label)),
                    );
                }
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
        self.dispatch(
            commands::REACT_MESSAGE,
            serde_json::json!({ "session_id": id, "entry_id": entry, "emoji": emoji }),
        );
    }

    /// Changes something you said.
    pub fn rewrite(&self, id: u32, entry: u32, words: String) {
        self.dispatch(
            commands::EDIT_MESSAGE,
            serde_json::json!({ "session_id": id, "entry_id": entry, "text": words }),
        );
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
        self.dispatch(
            commands::DELETE_MESSAGE,
            serde_json::json!({ "session_id": id, "entry_id": entry }),
        );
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
                (false, None) => "Nil Agent".to_string(),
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
