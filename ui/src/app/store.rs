//! What the mockup shows, and how it reacts.
//!
//! There is no agent behind this yet. The chats, bots and schedules are
//! invented, and "work" is a timer, so that every state of the interface can be
//! seen.
//!
//! A chat is a session of ordinary work with the agent; there can be any number.
//! A bot is a lasting teammate with exactly one conversation, which never ends.
//! A group is a conversation with several bots at once. How messaging works is
//! in `messaging.rs`.

mod messaging;
pub use messaging::GROUP_SIZE;

use std::time::Duration;

use leptos::prelude::*;

use super::models;
use crate::components::{
    LivePlan, Look, ModelChoice, PlanStep, Progress, State, Step, Submission, TextStream,
};

/// A lasting teammate: a name, a job, one conversation, and what it is allowed
/// to do.
#[derive(Clone)]
pub struct Bot {
    pub id: u32,
    pub name: RwSignal<String>,
    pub job: RwSignal<String>,
    /// Its pixel mark and color.
    pub look: RwSignal<Look>,
    /// Its one conversation, in `Store::sessions`.
    pub session: u32,
    pub access: Access,
    /// One switch for each skill, in the order of `Store::skills`.
    pub uses: Vec<RwSignal<bool>>,
}

/// Which model answers, and what may be done without asking.
#[derive(Clone, Copy)]
pub struct Access {
    pub model: RwSignal<&'static str>,
    pub edit_freely: RwSignal<bool>,
    pub run_freely: RwSignal<bool>,
}

impl Access {
    fn new(model: &'static str, edit_freely: bool, run_freely: bool) -> Self {
        Self {
            model: RwSignal::new(model),
            edit_freely: RwSignal::new(edit_freely),
            run_freely: RwSignal::new(run_freely),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allowed,
    Always,
    Declined,
}

/// One thing that happens once a request is allowed.
#[derive(Clone, Copy)]
pub struct Action {
    running: &'static str,
    done: &'static str,
    doing: &'static str,
    result: &'static str,
    output: &'static str,
}

/// The agent asking before it does something.
#[derive(Clone)]
pub struct Request {
    pub question: &'static str,
    /// A change to files is allowed only where the change can be seen.
    pub edits: bool,
    pub runs: bool,
    pub answer: Option<Answer>,
    then: &'static [Action],
    outcome: &'static str,
    refused: &'static str,
}

#[derive(Clone)]
pub enum Kind {
    Said {
        text: String,
        files: Vec<String>,
    },
    Reply(String),
    /// A chat reply streaming in from the model. Bots send instant replies instead.
    Streaming(TextStream),
    /// A live-updating step-by-step checklist generated for a non-simple chat task.
    Plan(LivePlan),
    Steps(Vec<Step>),
    Change {
        file: String,
        removed: Vec<String>,
        added: Vec<String>,
    },
    Ask(Request),
    /// Another bot passed this on.
    Handoff {
        from: u32,
    },
    /// A schedule started here.
    Routine(String),
    /// The bot kept something: the fact, in `Store::facts`.
    Remembered(u32),
}

#[derive(Clone)]
pub struct Entry {
    pub id: u32,
    /// Raised whenever the entry changes, so that it is drawn again.
    pub revision: u32,
    pub kind: Kind,
    /// When a stretch of messaging began, where one begins here.
    pub at: Option<&'static str>,
    /// Whether a bot has taken in what you said.
    pub read: bool,
    /// The bot that said or did it, or that you said it to. None in a chat.
    pub from: Option<u32>,
    pub reactions: Vec<Pinned>,
    /// The message this one answers.
    pub reply_to: Option<u32>,
    pub edited: bool,
}

/// An emoji put on a message, by a bot or, as None, by you.
#[derive(Clone)]
pub struct Pinned {
    pub emoji: String,
    pub by: Option<u32>,
}

/// What makes a conversation a group: its name and who is in it.
#[derive(Clone, Copy)]
pub struct Group {
    pub name: RwSignal<String>,
    pub members: RwSignal<Vec<u32>>,
}

/// The three kinds of conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Talk {
    Chat,
    Bot(u32),
    Group,
}

impl Entry {
    fn new(id: u32, kind: Kind) -> Self {
        Self {
            id,
            revision: 0,
            kind,
            at: None,
            read: false,
            from: None,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
        }
    }

    fn is_today(&self) -> bool {
        self.at
            .is_some_and(|at| at == "Now" || at.starts_with("Today"))
    }
}

/// One conversation and the work done in it.
#[derive(Clone)]
pub struct Session {
    pub id: u32,
    /// The bot whose conversation this is, where it is one bot's.
    pub bot: Option<u32>,
    pub group: Option<Group>,
    /// Which bot is writing, while one is.
    pub typing: Option<u32>,
    /// What a chat is about. A bot's conversation goes by the bot's name.
    pub title: String,
    pub workspace: String,
    pub when: String,
    pub files: Vec<String>,
    pub entries: Vec<Entry>,
    pub plan: Vec<PlanStep>,
    busy: bool,
    /// What went wrong, and what to do about it.
    pub fault: Option<&'static str>,
    /// Counts runs, so that a stopped run cannot report back later.
    run: u32,
}

impl Session {
    pub fn talk(&self) -> Talk {
        match (self.bot, self.group) {
            (Some(bot), _) => Talk::Bot(bot),
            (None, Some(_)) => Talk::Group,
            (None, None) => Talk::Chat,
        }
    }

    pub fn is_chat(&self) -> bool {
        self.talk() == Talk::Chat
    }

    pub fn entry(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn state(&self) -> State {
        if self.busy {
            State::Working
        } else if self.fault.is_some() {
            State::Fault
        } else if self.request().is_some() {
            State::Waiting
        } else {
            State::Idle
        }
    }

    /// The request still waiting for an answer, with the entry it is in.
    pub fn request(&self) -> Option<(u32, Request)> {
        self.entries.iter().find_map(|entry| match &entry.kind {
            Kind::Ask(request) if request.answer.is_none() => Some((entry.id, request.clone())),
            _ => None,
        })
    }

    /// The folder the work is carried out in, without the path to it.
    pub fn place(&self) -> &str {
        self.workspace.rsplit('/').next().unwrap_or_default()
    }

    /// What was first asked for.
    pub fn brief(&self) -> (String, Vec<String>) {
        self.entries
            .iter()
            .find_map(|entry| match &entry.kind {
                Kind::Said { text, files } => Some((text.clone(), files.clone())),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn changes(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, Kind::Change { .. }))
            .count()
    }

    /// Everything that printed something, with what it printed.
    pub fn outputs(&self) -> Vec<(String, String)> {
        self.entries
            .iter()
            .filter_map(|entry| match &entry.kind {
                Kind::Steps(steps) => Some(steps),
                _ => None,
            })
            .flatten()
            .filter(|step| !step.output.is_empty())
            .map(|step| (step.title.clone(), step.output.clone()))
            .collect()
    }

    /// Whether there is anything to show beside the conversation.
    pub fn has_work(&self) -> bool {
        !self.plan.is_empty()
            || !self.files.is_empty()
            || self.changes() > 0
            || self.request().is_some()
            || !self.outputs().is_empty()
    }

    /// One line saying where things stand.
    pub fn standing(&self) -> String {
        let newest = || self.entries.iter().rev().map(|e| &e.kind);
        let said = || {
            newest()
                .find_map(|kind| match kind {
                    Kind::Reply(text) => Some(text.clone()),
                    Kind::Streaming(stream) => Some(stream.text()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        match self.state() {
            State::Waiting => self
                .request()
                .map(|(_, request)| request.question.to_string())
                .unwrap_or_default(),
            State::Working => newest()
                .find_map(|kind| match kind {
                    Kind::Steps(steps) => steps
                        .iter()
                        .find(|step| step.state == State::Working)
                        .map(|step| match step.detail.as_str() {
                            "" => step.title.clone(),
                            detail => format!("{} · {detail}", step.title),
                        }),
                    Kind::Plan(plan) => plan.active_title(),
                    _ => None,
                })
                .unwrap_or_else(|| "Working on it".into()),
            State::Fault => self.fault.unwrap_or_default().to_string(),
            State::Idle => said(),
        }
    }
}

/// Work a bot starts on its own, at times you set.
#[derive(Clone)]
pub struct Routine {
    pub id: u32,
    pub bot: u32,
    pub name: String,
    pub when: String,
    pub about: String,
    pub next: String,
    pub on: RwSignal<bool>,
    /// The conversation its last run is reported in, once it has run.
    pub ran_in: Option<u32>,
}

#[derive(Clone)]
pub struct Fact {
    pub id: u32,
    pub text: String,
    pub source: String,
    /// The bot that remembers it. None is shared by all of them.
    pub bot: Option<u32>,
}

/// A line in a bot's work log: what it carries forward, so that its
/// conversation can go on for good without being read from the start.
#[derive(Clone)]
pub struct Work {
    pub bot: u32,
    pub day: &'static str,
    pub at: &'static str,
    pub what: String,
}

#[derive(Clone, Copy)]
pub struct Skill {
    pub name: &'static str,
    pub about: &'static str,
    pub on: RwSignal<bool>,
}

#[derive(Clone, Copy)]
pub struct Store {
    pub bots: RwSignal<Vec<Bot>>,
    /// Every conversation: the chats, and one for each bot.
    pub sessions: RwSignal<Vec<Session>>,
    pub routines: RwSignal<Vec<Routine>>,
    pub facts: RwSignal<Vec<Fact>>,
    /// Every bot's work log, newest first.
    pub log: RwSignal<Vec<Work>>,
    pub skills: StoredValue<Vec<Skill>>,
    /// What chats use, and what a new bot starts with.
    pub chat_access: Access,
    /// The models kept to hand, in the order they were kept.
    pub favorites: RwSignal<Vec<&'static str>>,
    /// The bot that is the main point of contact, if one is.
    pub primary: RwSignal<Option<u32>>,
    /// Where the local model server listens.
    pub server: RwSignal<String>,
    pub current_chat: RwSignal<u32>,
    pub current_bot: RwSignal<u32>,
    pub current_group: RwSignal<u32>,
    /// Signals made later belong to the app, not to whatever screen asked.
    owner: StoredValue<Owner>,
    ids: StoredValue<u32>,
}

/// The sample bots, and the conversation of each.
const CHIEF: u32 = 1;
const ENGINEER: u32 = 2;
const ARCHIVIST: u32 = 3;
const WATCH: u32 = 4;
const CHIEF_SESSION: u32 = 11;
const ENGINEER_SESSION: u32 = 12;
const ARCHIVIST_SESSION: u32 = 13;
/// Where the nightly report failed.
const WATCH_SESSION: u32 = 14;
/// A sample group of bots.
const RELEASE_GROUP: u32 = 15;

/// Where new work is carried out.
pub const WORKSPACE: &str = "~/projects/lantern";

const UNREACHED: &str =
    "Nothing answered at localhost:11434. Check that your model server is running.";

impl Store {
    pub fn new() -> Self {
        let skill = |name, about, on| Skill {
            name,
            about,
            on: RwSignal::new(on),
        };
        let store = Self {
            bots: RwSignal::new(Vec::new()),
            sessions: RwSignal::new(sample_sessions()),
            routines: RwSignal::new(Vec::new()),
            facts: RwSignal::new(sample_facts()),
            log: RwSignal::new(sample_log()),
            skills: StoredValue::new(vec![
                skill(
                    "Files",
                    "Read, search and edit files in the workspace.",
                    true,
                ),
                skill("Terminal", "Run commands and read what they print.", true),
                skill(
                    "Web search",
                    "Look things up and cite where they came from.",
                    true,
                ),
                skill("Browser", "Open pages and fill in forms.", false),
                skill("Messages", "Send you updates in a chat app.", false),
                skill("Schedules", "Start work at times you set.", true),
            ]),
            chat_access: Access::new(models::QWEN, false, false),
            favorites: RwSignal::new(vec![models::QWEN, models::SONNET]),
            primary: RwSignal::new(Some(CHIEF)),
            server: RwSignal::new("localhost:11434".into()),
            current_chat: RwSignal::new(1),
            current_bot: RwSignal::new(CHIEF),
            current_group: RwSignal::new(RELEASE_GROUP),
            owner: StoredValue::new(Owner::current().expect("a store is made inside the app")),
            ids: StoredValue::new(1000),
        };
        let team = vec![
            store.make_bot(
                CHIEF,
                CHIEF_SESSION,
                "Chief",
                "Your main point of contact. Keeps track of everything, and hands work to the bot best placed to do it.",
                models::SONNET,
                &[0, 1, 2, 5],
            ),
            store.make_bot(
                ENGINEER,
                ENGINEER_SESSION,
                "Engineer",
                "Looks after the code in ~/projects/lantern and keeps its tests honest.",
                models::ASTRA,
                &[0, 1],
            ),
            store.make_bot(
                ARCHIVIST,
                ARCHIVIST_SESSION,
                "Archivist",
                "Reads, files and indexes your notes and documents.",
                models::NEON,
                &[0],
            ),
            store.make_bot(
                WATCH,
                WATCH_SESSION,
                "Watch",
                "Keeps an eye on dependencies and nightly checks, and reports what changed.",
                models::QWEN,
                &[1, 2, 5],
            ),
        ];
        // Colors that tell the sample bots apart at a glance
        for (bot, color) in team
            .iter()
            .zip(["#7fafd4", "#4fd992", "#b197fc", "#f472b6"])
        {
            if let Some(look) = bot.look.get_untracked().colored(color) {
                bot.look.set(look);
            }
        }
        store.bots.set(team);
        store.routines.set(vec![
            store.make_routine(
                1,
                CHIEF,
                ["Morning summary", "Every day at 8:00", "tomorrow 8:00"],
                "Sum up what changed in your projects overnight.",
                true,
                Some(CHIEF_SESSION),
            ),
            store.make_routine(
                2,
                WATCH,
                ["Dependency check", "Mondays at 9:00", "Monday 9:00"],
                "Look for newer versions and say which are safe to take.",
                false,
                None,
            ),
            store.make_routine(
                3,
                WATCH,
                ["Nightly report", "Every day at 23:00", "tonight 23:00"],
                "Report dependency updates and failing checks.",
                true,
                Some(WATCH_SESSION),
            ),
        ]);
        store
    }

    fn make_bot(
        &self,
        id: u32,
        session: u32,
        name: &str,
        job: &str,
        model: &'static str,
        uses: &[usize],
    ) -> Bot {
        let count = self.skills.with_value(Vec::len);
        let (edit, run) = untrack(|| {
            let chat = self.chat_access;
            (chat.edit_freely.get(), chat.run_freely.get())
        });
        self.owner.get_value().with(|| Bot {
            id,
            name: RwSignal::new(name.into()),
            job: RwSignal::new(job.into()),
            look: RwSignal::new(Look::suggested(name)),
            session,
            access: Access::new(model, edit, run),
            uses: (0..count)
                .map(|i| RwSignal::new(uses.contains(&i)))
                .collect(),
        })
    }

    fn make_routine(
        &self,
        id: u32,
        bot: u32,
        [name, when, next]: [&str; 3],
        about: &str,
        on: bool,
        ran_in: Option<u32>,
    ) -> Routine {
        self.owner.get_value().with(|| Routine {
            id,
            bot,
            name: name.into(),
            when: when.into(),
            about: about.into(),
            next: next.into(),
            on: RwSignal::new(on),
            ran_in,
        })
    }

    fn next_id(&self) -> u32 {
        self.ids.update_value(|id| *id += 1);
        self.ids.get_value()
    }

    // ---------- Reading ----------

    pub fn read<T: Default>(&self, id: u32, f: impl FnOnce(&Session) -> T) -> T {
        self.sessions
            .with(|all| all.iter().find(|s| s.id == id).map(f).unwrap_or_default())
    }

    pub fn bot(&self, id: u32) -> Option<Bot> {
        self.bots
            .with(|all| all.iter().find(|b| b.id == id).cloned())
    }

    pub fn bot_name(&self, id: u32) -> String {
        match self.bot(id) {
            Some(bot) => {
                let name = bot.name.get();
                if name.trim().is_empty() {
                    "Unnamed bot".into()
                } else {
                    name
                }
            }
            None => "A deleted bot".into(),
        }
    }

    /// A bot's mark and color, kept up as they are changed.
    pub fn look(&self, id: u32) -> Look {
        self.bot(id)
            .map_or_else(|| Look::suggested(""), |bot| bot.look.get())
    }

    /// "Primary bot" or "Bot".
    pub fn bot_kind(&self, id: u32) -> &'static str {
        if self.primary.get() == Some(id) {
            "Primary bot"
        } else {
            "Bot"
        }
    }

    pub fn bot_state(&self, id: u32) -> State {
        self.bot(id).map_or(State::Idle, |bot| {
            self.sessions.with(|all| {
                all.iter()
                    .find(|s| s.id == bot.session)
                    .map_or(State::Idle, Session::state)
            })
        })
    }

    /// What a bot is up to, in a line.
    pub fn bot_doing(&self, id: u32) -> String {
        match self.bot(id) {
            Some(bot) if self.bot_state(id) != State::Idle => {
                self.read(bot.session, |s| s.standing())
            }
            _ => "Ready".into(),
        }
    }

    /// A bot's access, or that of chats.
    pub fn access(&self, bot: Option<u32>) -> Access {
        bot.and_then(|id| self.bot(id))
            .map_or(self.chat_access, |bot| bot.access)
    }

    /// The display name of a bot's own model.
    pub fn bot_model_name(&self, id: u32) -> &'static str {
        let model = self.access(Some(id)).model.get();
        models::name(model)
    }

    /// The model a bot uses, or that chats do, and what else it could be.
    pub fn model_choice(&self, bot: Option<u32>) -> ModelChoice {
        ModelChoice {
            models: &models::MODELS,
            chosen: self.access(bot).model,
            favorites: self.favorites,
        }
    }

    /// What may be done without asking, in a few words.
    pub fn permissions_of(&self, bot: Option<u32>) -> &'static str {
        let access = self.access(bot);
        match (access.edit_freely.get(), access.run_freely.get()) {
            (false, false) => "asks first",
            (true, false) => "edits without asking",
            (false, true) => "runs commands without asking",
            (true, true) => "edits and runs without asking",
        }
    }

    /// How many chats, or bots and groups, are waiting on the person.
    pub fn needs_you(&self, bots: bool) -> usize {
        self.sessions.with(|all| {
            all.iter()
                .filter(|s| s.is_chat() != bots)
                .filter(|s| matches!(s.state(), State::Waiting | State::Fault))
                .count()
        })
    }

    pub fn routine_failed(&self, routine: &Routine) -> bool {
        routine
            .ran_in
            // Only the nightly report has failed in this mockup
            .filter(|&session| session == WATCH_SESSION && routine.name == "Nightly report")
            .is_some_and(|session| self.read(session, |s| s.state() == State::Fault))
    }

    /// Whether the last attempt to reach the model server failed.
    pub fn server_unreached(&self) -> bool {
        self.read(WATCH_SESSION, |s| s.fault.is_some())
    }

    // ---------- Bots ----------

    pub fn create_bot(&self, name: String, job: String, look: Look, model: &'static str) -> u32 {
        let id = self.next_id();
        let session = self.next_id();
        let bot = self.make_bot(id, session, &name, &job, model, &[0, 1]);
        bot.look.set(look);
        self.sessions
            .update(|all| all.push(blank(session, Some(id))));
        self.bots.update(|all| all.push(bot));
        if self.primary.get_untracked().is_none() {
            self.primary.set(Some(id));
        }
        id
    }

    /// Takes a bot away, with its conversation, its schedules and what only it
    /// remembered.
    pub fn delete_bot(&self, id: u32) {
        if self.primary.get_untracked() == Some(id) {
            self.primary.set(None);
        }
        self.routines.update(|all| all.retain(|r| r.bot != id));
        self.facts
            .update(|all| all.retain(|fact| fact.bot != Some(id)));
        self.log.update(|all| all.retain(|work| work.bot != id));
        for group in untrack(|| self.groups()) {
            if let Some(group) = untrack(|| self.read(group, |s| s.group)) {
                group
                    .members
                    .update(|all| all.retain(|&member| member != id));
            }
        }
        // A group with nobody left in it goes too
        self.sessions.update(|all| {
            all.retain(|s| {
                s.bot != Some(id)
                    && s.group
                        .is_none_or(|g| !g.members.with_untracked(Vec::is_empty))
            })
        });
        self.bots.update(|all| all.retain(|bot| bot.id != id));
    }

    // ---------- Schedules and memory ----------

    pub fn add_routine(&self, bot: u32, name: &str, when: &str, about: &str) {
        let id = self.next_id();
        let routine =
            self.make_routine(id, bot, [name, when, "at its next time"], about, true, None);
        self.routines.update(|all| all.push(routine));
    }

    pub fn remove_routine(&self, id: u32) {
        self.routines.update(|all| all.retain(|r| r.id != id));
    }

    /// Runs a schedule now, in its bot's conversation, and returns the bot.
    pub fn run_routine(&self, id: u32) -> Option<u32> {
        let routine = self
            .routines
            .with_untracked(|all| all.iter().find(|r| r.id == id).cloned())?;
        let session = untrack(|| self.bot(routine.bot))?.session;
        if untrack(|| self.routine_failed(&routine)) {
            self.retry(session);
        } else if untrack(|| self.read(session, |s| s.state())) != State::Working {
            let store = *self;
            let name = routine.name.clone();
            let run = self.begin(session, |s| {
                store.push(s, Kind::Routine(name));
            });
            let ran = format!("Ran the schedule “{}”", routine.name);
            self.later(session, run, 1800, move |store, s| {
                s.busy = false;
                store.record(s.bot, ran);
                store.push(
                    s,
                    Kind::Reply(
                        "This is a mockup with no model connected, so the schedule did nothing."
                            .into(),
                    ),
                );
            });
            self.routines.update(|all| {
                if let Some(r) = all.iter_mut().find(|r| r.id == id) {
                    r.ran_in = Some(session);
                }
            });
        }
        Some(routine.bot)
    }

    /// Keeps something you wrote down yourself.
    pub fn remember(&self, bot: Option<u32>, text: String) {
        self.keep(bot, text, "what you wrote");
    }

    fn keep(&self, bot: Option<u32>, text: String, source: &str) -> u32 {
        let id = self.next_id();
        self.facts.update(|all| {
            all.insert(
                0,
                Fact {
                    id,
                    text,
                    source: source.into(),
                    bot,
                },
            )
        });
        id
    }

    pub fn fact(&self, id: u32) -> Option<Fact> {
        self.facts
            .with(|all| all.iter().find(|f| f.id == id).cloned())
    }

    pub fn correct(&self, id: u32, text: String) {
        self.facts.update(|all| {
            if let Some(fact) = all.iter_mut().find(|f| f.id == id) {
                if fact.text != text {
                    fact.text = text;
                    fact.source = "your correction".into();
                }
            }
        });
    }

    pub fn forget(&self, id: u32) {
        self.facts.update(|all| all.retain(|f| f.id != id));
    }

    /// Adds to a bot's work log. Chats keep none.
    fn record(&self, bot: Option<u32>, what: impl Into<String>) {
        let Some(bot) = bot else { return };
        let what = what.into();
        self.log.update(|all| {
            all.insert(
                0,
                Work {
                    bot,
                    day: "Today",
                    at: "Now",
                    what,
                },
            )
        });
    }

    /// Does what was asked of a bot's memory. Returns anything newly kept, and
    /// what the bot says about it.
    fn mind(&self, bot: u32, asked: Asked) -> (Option<u32>, String) {
        let known = untrack(|| self.facts.get());
        let reach = |fact: &&Fact| fact.bot.is_none() || fact.bot == Some(bot);
        match asked {
            Asked::Keep(text) => {
                if known
                    .iter()
                    .filter(reach)
                    .any(|f| f.text.eq_ignore_ascii_case(&text))
                {
                    (None, "I already have that.".into())
                } else {
                    let id = self.keep(Some(bot), text, "its conversation");
                    (Some(id), "Got it. I’ll keep that in mind.".into())
                }
            }
            Asked::Recall => {
                let list = known
                    .iter()
                    .filter(reach)
                    .map(|f| format!("• {}", f.text))
                    .collect::<Vec<_>>();
                if list.is_empty() {
                    (None, "Nothing yet. Tell me something to remember.".into())
                } else {
                    (
                        None,
                        format!("Here’s what I remember:\n{}", list.join("\n")),
                    )
                }
            }
            Asked::Drop(about) => {
                let found = closest(known.iter().filter(reach), &about);
                let reply = match found {
                    Some(fact) if fact.bot.is_none() => {
                        "That one is shared by every bot. You can forget it under Memory."
                    }
                    Some(fact) => {
                        self.forget(fact.id);
                        "Done, that’s forgotten."
                    }
                    None => "I don’t have anything like that saved. Ask “what do you remember?” to see what I do.",
                };
                (None, reply.into())
            }
        }
    }

    // ---------- Conversations ----------

    fn edit(&self, id: u32, f: impl FnOnce(&mut Session)) {
        self.sessions.update(|all| {
            if let Some(session) = all.iter_mut().find(|s| s.id == id) {
                f(session);
            }
        });
    }

    fn push(&self, session: &mut Session, kind: Kind) -> u32 {
        let id = self.next_id();
        let mut entry = Entry::new(id, kind);
        entry.from = session.bot;
        // The first thing to happen with a bot today breaks the day
        if !session.is_chat() && !session.entries.iter().any(Entry::is_today) {
            entry.at = Some("Now");
        }
        session.entries.push(entry);
        id
    }

    /// Adds something a particular bot said or did.
    fn push_from(&self, session: &mut Session, bot: Option<u32>, kind: Kind) -> u32 {
        let id = self.push(session, kind);
        if let Some(entry) = session.entries.last_mut() {
            entry.from = bot;
        }
        id
    }

    /// Does something later, unless the run it belongs to has ended.
    fn later(&self, id: u32, run: u32, millis: u64, f: impl FnOnce(Store, &mut Session) + 'static) {
        let store = *self;
        set_timeout(
            move || {
                store.edit(id, |t| {
                    if t.run == run {
                        f(store, t);
                    }
                })
            },
            Duration::from_millis(millis),
        );
    }

    /// Starts a new run and returns its number.
    fn begin(&self, id: u32, f: impl FnOnce(&mut Session)) -> u32 {
        let mut run = 0;
        self.edit(id, |t| {
            t.run += 1;
            t.busy = true;
            f(t);
            run = t.run;
        });
        run
    }

    /// Starts a new chat, and returns it.
    pub fn start(&self, submission: Submission) -> u32 {
        let id = self.next_id();
        self.sessions.update(|all| all.insert(0, blank(id, None)));
        self.send(id, submission, None);
        id
    }

    /// Streams a reply smoothly into a chat, piece by piece, so new characters
    /// blur into focus. Bots and groups never stream — they reply instantly.
    fn stream_reply(&self, id: u32, run: u32, text: String) {
        let stream = self.owner.get_value().with(TextStream::new);
        let store = *self;
        let mut active = false;
        self.edit(id, |t| {
            if t.run == run && t.is_chat() {
                store.push(t, Kind::Streaming(stream));
                active = true;
            }
        });
        if !active {
            return;
        }

        let pieces = TextStream::split_tokens(&text);
        let total = pieces.len();
        if total == 0 {
            stream.finish();
            self.edit(id, |t| {
                if t.run == run {
                    t.busy = false;
                }
            });
            return;
        }

        let mut delay_ms: u64 = 0;
        for (index, piece) in pieces.into_iter().enumerate() {
            let pause = if piece.ends_with(['.', '!', '?', '\n']) {
                55
            } else if piece.ends_with([',', ';', ':']) {
                35
            } else {
                22
            };
            let is_last = index + 1 == total;
            let this_delay = delay_ms;
            delay_ms += pause;
            set_timeout(
                move || {
                    let still_running = untrack(|| store.read(id, |t| t.run == run));
                    if !still_running {
                        stream.finish();
                        return;
                    }
                    stream.push(piece);
                    if is_last {
                        stream.finish();
                        store.edit(id, |t| {
                            if t.run == run {
                                t.busy = false;
                            }
                        });
                    }
                },
                Duration::from_millis(this_delay),
            );
        }
    }

    pub fn send(&self, id: u32, submission: Submission, reply_to: Option<u32>) {
        let store = *self;
        let plan_steps = plan_for_task(&submission.text, !submission.files.is_empty());
        let run = self.begin(id, |t| {
            t.fault = None;
            let Submission { text, files } = submission;
            if t.is_chat() && t.entries.is_empty() {
                let source = if text.is_empty() {
                    files.first().cloned().unwrap_or_default()
                } else {
                    text.clone()
                };
                t.title = shorten(&source, 40);
            }
            for file in &files {
                if !t.files.contains(file) {
                    t.files.push(file.clone());
                }
            }
            store.push(t, Kind::Said { text, files });
            if let Some(entry) = t.entries.last_mut() {
                entry.reply_to = reply_to;
            }
        });
        let model = models::name(untrack(|| self.chat_access.model.get()));
        let is_chat = untrack(|| self.read(id, |t| t.run == run && t.is_chat()));

        if is_chat {
            if let Some(titles) = plan_steps {
                let count = titles.len();
                let reply = format!(
                    "Walked through all {count} steps with {model}. No live model backend is \
                     connected yet, so nothing ran on your machine — this previews how complex \
                     tasks track progress step by step and stream their summary."
                );
                self.run_chat_plan(id, run, titles, reply);
                return;
            }
        }

        let reply = format!(
            "Streaming with {model}. No live model backend is connected yet, so nothing ran on \
             your machine — your message is kept here so you can preview the streaming response."
        );
        set_timeout(
            move || {
                let active_chat = untrack(|| store.read(id, |t| t.run == run && t.is_chat()));
                if active_chat {
                    store.stream_reply(id, run, reply);
                } else {
                    store.edit(id, |t| {
                        if t.run == run {
                            t.busy = false;
                            store.push(t, Kind::Reply(reply));
                        }
                    });
                }
            },
            Duration::from_millis(260),
        );
    }

    /// Generates an inline step-by-step checklist in a chat, advances each step
    /// live as work progresses, and streams the closing reply once finished.
    fn run_chat_plan(&self, id: u32, run: u32, titles: Vec<String>, reply: String) {
        let store = *self;
        let step_count = titles.len();
        set_timeout(
            move || {
                let plan = store.owner.get_value().with(|| LivePlan::new(titles));
                let mut inserted = false;
                store.edit(id, |t| {
                    if t.run == run && t.is_chat() {
                        store.push(t, Kind::Plan(plan));
                        inserted = true;
                    }
                });
                if !inserted {
                    return;
                }

                let mut elapsed_ms: u64 = 0;
                for index in 0..step_count {
                    elapsed_ms += 680 + (index as u64 % 2) * 140;
                    let is_last = index + 1 == step_count;
                    let reply = is_last.then(|| reply.clone());
                    set_timeout(
                        move || {
                            let still_running = untrack(|| store.read(id, |t| t.run == run));
                            if !still_running {
                                plan.stop();
                                return;
                            }
                            plan.advance();
                            if let Some(reply) = reply {
                                store.stream_reply(id, run, reply);
                            }
                        },
                        Duration::from_millis(elapsed_ms),
                    );
                }
            },
            Duration::from_millis(160),
        );
    }

    /// Does something to a conversation a moment from now.
    fn after(&self, id: u32, millis: u64, f: impl FnOnce(&mut Session) + 'static) {
        let store = *self;
        set_timeout(move || store.edit(id, f), Duration::from_millis(millis));
    }

    pub fn stop(&self, id: u32) {
        let store = *self;
        self.edit(id, |t| {
            t.run += 1;
            t.busy = false;
            let speaker = t.typing.take().or(t.bot);
            for entry in &mut t.entries {
                match &mut entry.kind {
                    Kind::Steps(steps) => {
                        for step in steps.iter_mut().filter(|step| step.state == State::Working) {
                            step.state = State::Idle;
                            step.detail = "stopped".into();
                            entry.revision += 1;
                        }
                    }
                    Kind::Streaming(stream) if stream.is_streaming_untracked() => {
                        stream.finish();
                    }
                    Kind::Plan(plan) => {
                        plan.stop();
                    }
                    _ => {}
                }
            }
            pause(&mut t.plan);
            store.record(speaker, "Stopped when you asked");
            store.push_from(
                t,
                speaker,
                Kind::Reply("Stopped. Nothing else will run.".into()),
            );
        });
    }

    /// Answers a permission request.
    pub fn answer(&self, id: u32, entry_id: u32, answer: Answer) {
        let mut found = None;
        self.edit(id, |t| {
            if let Some(entry) = t.entries.iter_mut().find(|e| e.id == entry_id) {
                if let Kind::Ask(request) = &mut entry.kind {
                    request.answer = Some(answer);
                    entry.revision += 1;
                    found = Some((entry.from.or(t.bot), request.clone()));
                }
            }
        });
        let Some((bot, request)) = found else {
            return;
        };
        let store = *self;

        if answer == Answer::Declined {
            let is_chat = untrack(|| self.read(id, Session::is_chat));
            if is_chat {
                let run = self.begin(id, |t| pause(&mut t.plan));
                self.stream_reply(id, run, request.refused.into());
            } else {
                self.edit(id, |t| {
                    pause(&mut t.plan);
                    store.push_from(t, bot, Kind::Reply(request.refused.into()));
                });
            }
            return;
        }
        if answer == Answer::Always {
            let access = untrack(|| self.access(bot));
            if request.edits {
                access.edit_freely.set(true);
            }
            if request.runs {
                access.run_freely.set(true);
            }
        }

        let actions = request.then;
        let Some(first) = actions.first().copied() else {
            return;
        };
        let mut activity = 0;
        let run = self.begin(id, |t| {
            activity = store.push_from(t, bot, Kind::Steps(vec![first.started()]));
        });
        let mut at = 0;
        for (index, action) in actions.iter().copied().enumerate() {
            at += 1400 + index as u64 * 1200;
            let next = actions.get(index + 1).copied();
            let outcome = request.outcome;
            self.later(id, run, at, move |store, t| {
                update_steps(t, activity, |steps| {
                    steps[index] = action.finished();
                    steps.extend(next.map(Action::started));
                });
                advance(&mut t.plan);
                store.record(bot, format!("{} · {}", action.done, action.result));
                if next.is_none() {
                    t.plan.iter_mut().for_each(|s| s.progress = Progress::Done);
                    if t.is_chat() {
                        set_timeout(
                            move || store.stream_reply(id, run, outcome.into()),
                            Duration::from_millis(120),
                        );
                    } else {
                        t.busy = false;
                        store.push_from(t, bot, Kind::Reply(outcome.into()));
                    }
                }
            });
        }
    }

    /// Tries again after a fault, or runs the report again.
    pub fn retry(&self, id: u32) {
        let run = self.begin(id, |t| t.fault = None);
        self.later(id, run, 1800, |store, t| {
            t.busy = false;
            t.entries.iter_mut().for_each(mark_read);
            store.record(t.bot, "Ran the nightly report · 3 updates");
            store.push(
                t,
                Kind::Steps(vec![step(
                    "Reached the model server",
                    "localhost:11434",
                    State::Idle,
                    "",
                )]),
            );
            store.push(
                t,
                Kind::Reply(
                    "Connected. The report found 3 dependency updates and no failing checks."
                        .into(),
                ),
            );
        });
    }
}

impl Action {
    fn started(self) -> Step {
        step(self.running, self.doing, State::Working, "")
    }

    fn finished(self) -> Step {
        step(self.done, self.result, State::Idle, self.output)
    }
}

/// Marks something you said as taken in.
fn mark_read(entry: &mut Entry) {
    if matches!(entry.kind, Kind::Said { .. }) && !entry.read {
        entry.read = true;
        entry.revision += 1;
    }
}

/// Gives a sample entry its time, and the reaction its bot gave it.
fn stamp(session: &mut Session, index: usize, at: Option<&'static str>, theirs: Option<&str>) {
    let bot = session.bot;
    if let Some(entry) = session.entries.get_mut(index) {
        entry.at = at;
        entry.reactions.extend(theirs.map(|emoji| Pinned {
            emoji: emoji.into(),
            by: bot,
        }));
    }
}

/// Moves a plan on by one step.
fn advance(plan: &mut [PlanStep]) {
    if let Some(now) = plan.iter().position(|s| s.progress == Progress::Now) {
        plan[now].progress = Progress::Done;
        if let Some(next) = plan.get_mut(now + 1) {
            next.progress = Progress::Now;
        }
    }
}

/// Leaves a plan where it is, with no step under way.
fn pause(plan: &mut [PlanStep]) {
    plan.iter_mut()
        .filter(|s| s.progress == Progress::Now)
        .for_each(|s| s.progress = Progress::Next);
}

fn update_steps(session: &mut Session, entry_id: u32, f: impl FnOnce(&mut Vec<Step>)) {
    if let Some(entry) = session.entries.iter_mut().find(|e| e.id == entry_id) {
        if let Kind::Steps(steps) = &mut entry.kind {
            f(steps);
            entry.revision += 1;
        }
    }
}

fn shorten(text: &str, limit: usize) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() <= limit {
        line.to_string()
    } else {
        let cut: String = line.chars().take(limit).collect();
        format!("{}…", cut.trim_end())
    }
}

/// Decides whether a chat message is a non-simple task that warrants a live
/// step-by-step checklist, and returns tailored steps for it.
fn plan_for_task(text: &str, has_files: bool) -> Option<Vec<String>> {
    let trimmed = text.trim();
    if trimmed.is_empty() && !has_files {
        return None;
    }

    let lower = trimmed.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| !w.is_empty())
        .collect();

    let has_word = |list: &[&str]| words.iter().any(|w| list.contains(w));

    let audit_verbs = [
        "audit", "review", "inspect", "evaluate", "assess", "critique",
    ];
    let fix_verbs = [
        "fix",
        "debug",
        "investigate",
        "diagnose",
        "resolve",
        "troubleshoot",
    ];
    let build_verbs = [
        "implement",
        "build",
        "create",
        "add",
        "design",
        "setup",
        "configure",
        "integrate",
        "wire",
        "write",
        "make",
    ];
    let refactor_verbs = [
        "refactor", "clean", "cleanup", "optimize", "migrate", "redesign", "rename", "extract",
        "convert", "replace", "upgrade", "update",
    ];
    let general_verbs = [
        "analyze",
        "analyse",
        "compare",
        "plan",
        "check",
        "deploy",
        "benchmark",
        "profile",
        "document",
        "test",
        "verify",
    ];

    let multi_part = trimmed.contains('\n')
        || trimmed.contains(';')
        || trimmed.contains(',')
        || lower.contains(" and ")
        || lower.contains(" then ")
        || lower.contains(" also ")
        || lower.contains("set up")
        || lower.contains("hook up");

    let is_complex = has_files
        || multi_part
        || words.len() >= 7
        || has_word(&audit_verbs)
        || has_word(&fix_verbs)
        || has_word(&build_verbs)
        || has_word(&refactor_verbs)
        || has_word(&general_verbs);

    if !is_complex {
        return None;
    }

    let steps: &[&str] = if has_word(&audit_verbs) {
        &[
            "Load project guidelines and design rules",
            "Read relevant source files and styles",
            "Check layout, contrast and edge cases",
            "Verify against existing checks and tests",
            "Write up ranked findings",
        ]
    } else if has_word(&fix_verbs) {
        &[
            "Locate relevant files and trace the issue",
            "Isolate root cause and check edge cases",
            "Draft a focused fix",
            "Verify behavior and check for regressions",
        ]
    } else if has_word(&refactor_verbs) {
        &[
            "Map current structure and call sites",
            "Plan safe incremental changes",
            "Apply the updates cleanly",
            "Verify formatting and tests",
        ]
    } else if has_word(&build_verbs) {
        &[
            "Inspect existing architecture and conventions",
            "Outline components and state changes",
            "Implement the requested changes",
            "Run checks and verify edge cases",
        ]
    } else {
        &[
            "Gather context from the workspace",
            "Inspect relevant files and constraints",
            "Work through the requested task",
            "Verify results and summarize",
        ]
    };

    Some(steps.iter().map(|s| (*s).to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::plan_for_task;

    #[test]
    fn simple_messages_skip_plan_and_complex_tasks_generate_one() {
        assert!(plan_for_task("hello", false).is_none());
        assert!(plan_for_task("what is 2 + 2?", false).is_none());
        assert!(plan_for_task("explain closures briefly", false).is_none());

        let audit = plan_for_task("Audit the UI", false).expect("audit should generate a plan");
        assert_eq!(audit.len(), 5);
        assert!(audit[0].contains("guidelines"));

        let multi = plan_for_task("Read the config and summarize changes", false)
            .expect("multi-clause task should generate a plan");
        assert!(multi.len() >= 4);

        assert!(plan_for_task("Look at this", true).is_some());
    }
}

fn step(title: &str, detail: &str, state: State, output: &str) -> Step {
    Step {
        title: title.into(),
        detail: detail.into(),
        state,
        output: output.into(),
    }
}

// ---------- Memory, as the mockup hears it ----------

/// What a message asks of a bot's memory.
enum Asked {
    Keep(String),
    Recall,
    Drop(String),
}

/// A stand-in for the model, which will judge for itself what is worth keeping.
fn asked_of_memory(text: &str) -> Option<Asked> {
    let line = text.trim();
    let plain = line.to_ascii_lowercase();
    if plain.contains("what do you remember") || plain.contains("what do you know about me") {
        return Some(Asked::Recall);
    }
    if plain.ends_with('?') {
        return None;
    }
    let skip = if plain.starts_with("please ") { 7 } else { 0 };
    let (line, plain) = (&line[skip..], &plain[skip..]);
    for opening in ["remember that ", "remember: ", "remember "] {
        if plain.starts_with(opening) {
            return Some(Asked::Keep(sentence(&line[opening.len()..])));
        }
    }
    if let Some(about) = plain.strip_prefix("forget ") {
        return Some(Asked::Drop(about.to_string()));
    }
    // Things it keeps without being told to
    ["i prefer ", "i like ", "always ", "never ", "from now on"]
        .iter()
        .any(|opening| plain.starts_with(opening))
        .then(|| Asked::Keep(sentence(line)))
}

/// The fact that shares the most telling words with a description.
fn closest<'a>(facts: impl Iterator<Item = &'a Fact>, about: &str) -> Option<&'a Fact> {
    let words: Vec<&str> = about
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| word.len() > 3 && !["that", "about", "what", "this", "your"].contains(word))
        .collect();
    facts
        .map(|fact| {
            let text = fact.text.to_ascii_lowercase();
            (
                words.iter().filter(|word| text.contains(*word)).count(),
                fact,
            )
        })
        .filter(|(shared, _)| *shared > 0)
        .max_by_key(|(shared, _)| *shared)
        .map(|(_, fact)| fact)
}

/// Sets words down as a sentence.
fn sentence(words: &str) -> String {
    let words = words.trim();
    let mut letters = words.chars();
    let mut line: String = letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default();
    if !line.is_empty() && !line.ends_with(['.', '!', '?']) {
        line.push('.');
    }
    line
}

// ---------- Samples ----------

const SYNC_ACTIONS: [Action; 2] = [
    Action {
        running: "Editing tests/sync.rs",
        done: "Edited tests/sync.rs",
        doing: "",
        result: "1 line",
        output: "",
    },
    Action {
        running: "Running the sync test 20 times",
        done: "Ran the sync test 20 times",
        doing: "cargo test sync",
        result: "20 passed",
        output:
            "running 1 test\ntest sync::delivers_in_order ... ok\n\n20 runs, 20 passed, 0 failed",
    },
];

const CONFIG_ACTIONS: [Action; 1] = [Action {
    running: "Running the config tests",
    done: "Ran the config tests",
    doing: "cargo test config",
    result: "9 passed",
    output: "running 9 tests\n\n9 passed, 0 failed",
}];

const AUDIT_ACTIONS: [Action; 1] = [Action {
    running: "Running cargo audit",
    done: "Ran cargo audit",
    doing: "cargo audit",
    result: "2 advisories",
    output: "Scanning Cargo.lock (214 crates)\nwarning: 2 advisories found",
}];

fn plan(titles: &[&str], now: usize) -> Vec<PlanStep> {
    titles
        .iter()
        .enumerate()
        .map(|(index, title)| PlanStep {
            title: title.to_string(),
            progress: match index.cmp(&now) {
                std::cmp::Ordering::Less => Progress::Done,
                std::cmp::Ordering::Equal => Progress::Now,
                std::cmp::Ordering::Greater => Progress::Next,
            },
        })
        .collect()
}

fn said(text: &str) -> Kind {
    Kind::Said {
        text: text.into(),
        files: Vec::new(),
    }
}

fn reply(text: &str) -> Kind {
    Kind::Reply(text.into())
}

/// A conversation with nothing in it yet.
fn blank(id: u32, bot: Option<u32>) -> Session {
    Session {
        id,
        bot,
        group: None,
        typing: None,
        title: String::new(),
        workspace: WORKSPACE.into(),
        when: "Now".into(),
        files: Vec::new(),
        entries: Vec::new(),
        plan: Vec::new(),
        busy: false,
        fault: None,
        run: 0,
    }
}

fn session(id: u32, bot: Option<u32>, title: &str, when: &str, kinds: Vec<Kind>) -> Session {
    Session {
        title: title.into(),
        when: when.into(),
        entries: kinds
            .into_iter()
            .zip(1..)
            .map(|(kind, entry)| Entry {
                from: bot,
                // Numbered apart from other conversations, so quotes stay put
                ..Entry::new(id * 100 + entry, kind)
            })
            .collect(),
        ..blank(id, bot)
    }
}

/// Three bots working out a release together.
fn sample_group() -> Session {
    let mut release = Session {
        group: Some(Group {
            name: RwSignal::new("Lantern release".into()),
            members: RwSignal::new(vec![CHIEF, ENGINEER, WATCH]),
        }),
        ..session(
            RELEASE_GROUP,
            None,
            "",
            "Monday",
            vec![
                said("Can we get the release ready this week?"),
                reply("I’ll keep track. @Engineer, can you check that the changelog is complete?"),
                reply("It’s missing the config key rename. I’ll add it."),
                reply("Two dependency updates are safe to take before the release."),
            ],
        )
    };
    for (index, bot) in [(1, CHIEF), (2, ENGINEER), (3, WATCH)] {
        release.entries[index].from = Some(bot);
    }
    release.entries[0].at = Some("Monday 16:05");
    release.entries[0].read = true;
    let pin = |emoji: &str, by| Pinned {
        emoji: emoji.into(),
        by,
    };
    release.entries[0].reactions = vec![pin("👍", Some(CHIEF)), pin("👍", Some(ENGINEER))];
    release.entries[2].reactions = vec![pin("🎉", None), pin("👀", Some(CHIEF))];
    release.entries[2].reply_to = Some(release.entries[1].id);
    release
}

/// Three chats, then the conversation of each sample bot, then a group.
fn sample_sessions() -> Vec<Session> {
    let sync = Session {
        files: vec!["tests/sync.rs".into(), "src/client.rs".into()],
        plan: plan(&["Reproduce", "Find the cause", "Edit", "Verify"], 2),
        ..session(
            1,
            None,
            "Fix the flaky sync test",
            "9:14",
            vec![
                said("The sync test fails about one run in five. Find out why and fix it."),
                reply("I’ll reproduce it first, then look at how the test waits for the server."),
                Kind::Steps(vec![
                    step(
                        "Searched the workspace",
                        "3 matches",
                        State::Idle,
                        "tests/sync.rs\nsrc/client.rs\nsrc/server.rs",
                    ),
                    step("Read tests/sync.rs", "148 lines", State::Idle, ""),
                    step(
                        "Ran the sync test 20 times",
                        "4 failed",
                        State::Fault,
                        "test sync::delivers_in_order ... FAILED\n  expected 3 messages, found 2\n\n20 runs, 16 passed, 4 failed",
                    ),
                ]),
                reply(
                    "The test reads the result 50 ms after sending, but the server sometimes takes longer. \
                     Waiting for the server to acknowledge the message removes the race.",
                ),
                Kind::Change {
                    file: "tests/sync.rs".into(),
                    removed: vec!["sleep(Duration::from_millis(50)).await;".into()],
                    added: vec!["client.acknowledged().await?;".into()],
                },
                Kind::Ask(Request {
                    question: "Edit tests/sync.rs, then run the test 20 more times.",
                    edits: true,
                    runs: true,
                    answer: None,
                    then: &SYNC_ACTIONS,
                    outcome: "Fixed. The test now waits for the server to acknowledge the message, \
                              and it passed 20 runs out of 20.",
                    refused: "Nothing was changed. Ask again when you want the edit.",
                }),
            ],
        )
    };

    let audit = Session {
        files: vec!["Cargo.lock".into()],
        plan: plan(&["Read the lockfile", "Run the audit", "Report"], 1),
        ..session(
            5,
            None,
            "Check for security advisories",
            "8:30",
            vec![
                said("Check whether any of our dependencies have known security advisories."),
                reply("I’ve read the lockfile. The audit needs to run a command."),
                Kind::Ask(Request {
                    question: "Run cargo audit in ~/projects/lantern. It changes no files.",
                    edits: false,
                    runs: true,
                    answer: None,
                    then: &AUDIT_ACTIONS,
                    outcome:
                        "Two advisories, both in crates used only by tests. Updating them is safe.",
                    refused: "I didn’t run the audit. Ask again when you want it.",
                }),
            ],
        )
    };

    let config = session(
        4,
        None,
        "Rename the config keys",
        "Monday",
        vec![
            said("Rename the old config keys to snake_case."),
            reply(
                "Done. I renamed 11 keys in config.toml and updated the 4 places that read them.",
            ),
        ],
    );

    let mut chief = session(
        CHIEF_SESSION,
        Some(CHIEF),
        "",
        "8:00",
        vec![
            said("Keep an eye on my projects and tell me each morning what changed."),
            reply("Will do. You’ll find it here every day at 8:00."),
            Kind::Remembered(5),
            Kind::Routine("Morning summary".into()),
            reply("Morning. Watch’s nightly report didn’t run last night."),
            reply("Archivist has started on your design notes."),
        ],
    );
    stamp(&mut chief, 0, Some("Monday 17:40"), Some("👍"));
    stamp(&mut chief, 3, Some("Today 8:00"), None);

    let mut engineer = session(
        ENGINEER_SESSION,
        Some(ENGINEER),
        "",
        "Monday",
        vec![
            Kind::Handoff { from: CHIEF },
            reply("I’ll watch the config loader for the old key names."),
            Kind::Remembered(4),
            reply("Mind if I run its tests now, to be sure nothing still reads them?"),
            Kind::Ask(Request {
                question: "Run cargo test config in ~/projects/lantern. It changes no files.",
                edits: false,
                runs: true,
                answer: None,
                then: &CONFIG_ACTIONS,
                outcome: "All 9 pass, and nothing reads the old names any more.",
                refused: "No problem. I’ll leave them for now.",
            }),
        ],
    );
    stamp(&mut engineer, 0, Some("Today 9:30"), None);

    let mut archivist = Session {
        workspace: "~/notes".into(),
        plan: plan(
            &["Read the notes", "Build the index", "Check the results"],
            1,
        ),
        busy: true,
        ..session(
            ARCHIVIST_SESSION,
            Some(ARCHIVIST),
            "",
            "8:52",
            vec![
                said("Read through my design notes and make them searchable."),
                reply("On it. I’ll message you when the index is ready."),
                Kind::Steps(vec![
                    step("Read the notes folder", "86 files", State::Idle, ""),
                    step("Building the index", "52 of 86", State::Working, ""),
                ]),
            ],
        )
    };
    stamp(&mut archivist, 0, Some("Today 8:52"), Some("👍"));
    archivist.entries.iter_mut().for_each(mark_read);

    let mut watch = Session {
        fault: Some(UNREACHED),
        ..session(
            WATCH_SESSION,
            Some(WATCH),
            "",
            "Yesterday",
            vec![
                said("Every night, send me a summary of dependency updates."),
                reply("You’ll have it every day at 23:00."),
                Kind::Routine("Nightly report".into()),
                reply("Last night’s report didn’t run."),
            ],
        )
    };
    stamp(&mut watch, 0, Some("Sunday 19:12"), None);
    stamp(&mut watch, 2, Some("Yesterday 23:00"), None);
    if let Some(entry) = watch.entries.get_mut(1) {
        entry.reactions.push(Pinned {
            emoji: "❤️".into(),
            by: None,
        });
    }
    for entry in chief.entries.iter_mut().chain(watch.entries.iter_mut()) {
        mark_read(entry);
    }

    vec![
        sync,
        audit,
        config,
        chief,
        engineer,
        archivist,
        watch,
        sample_group(),
    ]
}

fn sample_facts() -> Vec<Fact> {
    let fact = |id, text: &str, source: &str, bot| Fact {
        id,
        text: text.into(),
        source: source.into(),
        bot,
    };
    vec![
        fact(
            1,
            "Prefers small, focused changes over broad rewrites.",
            "Fix the flaky sync test",
            None,
        ),
        fact(
            2,
            "Run the tests before calling anything done.",
            "its conversation",
            Some(ENGINEER),
        ),
        fact(
            3,
            "Design notes live in the notes folder.",
            "its conversation",
            Some(ARCHIVIST),
        ),
        fact(
            4,
            "Config keys are written in snake_case.",
            "its conversation",
            Some(ENGINEER),
        ),
        fact(
            5,
            "You want to hear each morning what changed in your projects.",
            "its conversation",
            Some(CHIEF),
        ),
    ]
}

fn sample_log() -> Vec<Work> {
    let work = |bot, day, at, what: &str| Work {
        bot,
        day,
        at,
        what: what.into(),
    };
    vec![
        work(
            ENGINEER,
            "Today",
            "9:30",
            "Took over the config loader from Chief",
        ),
        work(
            ARCHIVIST,
            "Today",
            "8:52",
            "Read the notes folder · 86 files",
        ),
        work(CHIEF, "Today", "8:00", "Summed up what changed overnight"),
        work(
            CHIEF,
            "Today",
            "8:00",
            "Noted that Watch’s nightly report didn’t run",
        ),
        work(
            WATCH,
            "Yesterday",
            "23:00",
            "Nightly report didn’t run: no answer from the model server",
        ),
        work(CHIEF, "Monday", "17:40", "Set up the morning summary"),
        work(WATCH, "Sunday", "19:12", "Set up the nightly report"),
    ]
}
