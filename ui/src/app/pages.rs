//! Schedules, skills and memory.

use leptos::prelude::*;

use super::{
    cards::{BotPicker, Group, PageHead},
    memory::FactItem,
    settings::SettingsTab,
    store::{MemorySelection, Routine, Store},
    Frame,
};
use crate::{
    backend::McpTransport,
    components::{choices, Button, Glyph, Panel, Size, State, Status, Switch, TextField, Tone},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cadence {
    Daily,
    Weekdays,
    Weekly,
    Hourly,
    Custom,
}

const CADENCES: [(&str, Cadence); 5] = [
    ("Every day", Cadence::Daily),
    ("Weekdays", Cadence::Weekdays),
    ("Weekly", Cadence::Weekly),
    ("Hourly", Cadence::Hourly),
    ("Custom cron", Cadence::Custom),
];

fn cadence_defaults(cadence: Cadence) -> (&'static str, &'static str) {
    match cadence {
        Cadence::Daily => ("0 9 * * *", "Every day at 9:00"),
        Cadence::Weekdays => ("0 9 * * 1-5", "Weekdays at 9:00"),
        Cadence::Weekly => ("0 16 * * 5", "Fridays at 16:00"),
        Cadence::Hourly => ("0 * * * *", "Every hour"),
        Cadence::Custom => ("0 9 * * *", "Custom schedule"),
    }
}

#[component]
pub fn Schedules(store: Store, frame: Frame) -> impl IntoView {
    let initial_bot = untrack(|| store.schedule_draft_bot.get());
    let adding = RwSignal::new(initial_bot.is_some());
    if initial_bot.is_some() {
        store.schedule_draft_bot.set(None);
    }
    let add = Callback::new(move |()| adding.set(true));

    view! {
        <div class="page">
            <PageHead
                title=Signal::stored("Schedules".to_string())
                subtitle=Signal::stored("Work that runs on its own".to_string())
            >
                <Button label="New schedule" icon=Glyph::Plus on_press=add />
            </PageHead>
            <Show when=move || adding.get()>
                <NewSchedule store=store adding=adding preselected_bot=initial_bot />
            </Show>
            <div class="cards cards--wide">
                <For
                    each=move || store.routines.get()
                    key=|routine| (
                        routine.id,
                        routine.bot,
                        routine.name.clone(),
                        routine.cron.clone(),
                        routine.when.clone(),
                        routine.about.clone(),
                        routine.last_error.clone(),
                    )
                    let:routine
                >
                    <ScheduleCard store=store frame=frame routine=routine />
                </For>
            </div>
            <Show when=move || store.routines.with(Vec::is_empty)>
                <p class="group__more">"Nothing is scheduled. Add a schedule to have a bot work on its own."</p>
            </Show>
        </div>
    }
}

#[component]
fn ScheduleCard(store: Store, frame: Frame, routine: Routine) -> impl IntoView {
    let id = routine.id;
    let on = routine.on;
    let bot = routine.bot;
    let reported = routine.ran_in.is_some();
    let name = routine.name.clone();
    let about = routine.about.clone();
    let when = routine.when.clone();
    let cron = routine.cron.clone();
    let next = routine.next.clone();
    let last_run = routine.last_run.clone();
    let last_error = routine.last_error.clone();
    let subtitle = untrack(|| format!("{when} · {}", store.bot_name(bot)));
    let failed = Signal::derive({
        let routine = routine.clone();
        move || store.routine_failed(&routine)
    });
    let switch_name = name.clone();
    let sure = RwSignal::new(false);
    let editing = RwSignal::new(false);

    // Edit form signals
    let edit_name = RwSignal::new(name.clone());
    let edit_when = RwSignal::new(when.clone());
    let edit_cron = RwSignal::new(cron.clone());
    let edit_about = RwSignal::new(about.clone());
    let edit_bot = RwSignal::new(bot);
    let edit_incomplete = Signal::derive(move || {
        [edit_name, edit_when, edit_cron, edit_about]
            .iter()
            .any(|f| f.with(|v| v.trim().is_empty()))
    });
    let save_edit = Callback::new(move |()| {
        store.update_routine(
            id,
            edit_bot.get_untracked(),
            edit_name.get_untracked().trim(),
            edit_cron.get_untracked().trim(),
            edit_when.get_untracked().trim(),
            edit_about.get_untracked().trim(),
        );
        editing.set(false);
    });

    let footer = move || {
        if editing.get() {
            return view! {
                <Button
                    label="Cancel"
                    tone=Tone::Quiet
                    size=Size::Small
                    on_press=Callback::new(move |()| editing.set(false))
                />
                <Button
                    label="Save"
                    tone=Tone::Primary
                    size=Size::Small
                    disabled=edit_incomplete
                    on_press=save_edit
                />
            }
            .into_any();
        }
        let next = next.clone();
        let run = Callback::new(move |()| {
            if let Some(bot) = store.run_routine(id) {
                frame.open_bot(store, bot);
            }
        });
        let remove = Callback::new(move |()| store.remove_routine(id));
        let ask = Callback::new(move |()| sure.set(true));
        view! {
            <Status
                state=Signal::derive(move || if failed.get() { State::Fault } else { State::Idle })
                label=Signal::derive(move || if on.get() { "On" } else { "Paused" }.to_string())
                detail=Signal::derive(move || if on.get() { next.clone() } else { String::new() })
            />
            <Button
                label="Edit"
                tone=Tone::Quiet
                size=Size::Small
                on_press=Callback::new(move |()| editing.set(true))
            />
            // Deleting takes two presses
            {move || {
                if sure.get() {
                    view! {
                        <Button
                            label="Keep"
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| sure.set(false))
                        />
                        <Button label="Delete for good" size=Size::Small on_press=remove />
                    }
                    .into_any()
                } else {
                    view! { <Button label="Delete…" tone=Tone::Quiet size=Size::Small on_press=ask /> }
                        .into_any()
                }
            }}
            {reported.then(|| {
                let open = Callback::new(move |()| frame.open_bot(store, bot));
                view! { <Button label="Open bot" tone=Tone::Quiet size=Size::Small on_press=open /> }
            })}
            <Button label="Run now" size=Size::Small on_press=run />
        }
        .into_any()
    };

    view! {
        <Panel
            title=name
            subtitle=subtitle
            actions=move || view! { <Switch label=switch_name.clone() on=on /> }
            footer=footer
            fault=failed
        >
            {move || {
                if editing.get() {
                    view! {
                        <div class="form">
                            <TextField label="Name" value=edit_name autofocus=true />
                            <div class="pair-fields">
                                <TextField label="Summary" value=edit_when placeholder="Fridays at 16:00" />
                                <TextField label="Cron" value=edit_cron placeholder="0 16 * * 5" mono=true />
                            </div>
                            <TextField label="What to do" value=edit_about multiline=true />
                            <BotPicker store=store chosen=edit_bot />
                        </div>
                    }
                    .into_any()
                } else {
                    let body = if failed.get() {
                        last_error
                            .clone()
                            .unwrap_or_else(|| "Last run failed. Check the bot conversation.".into())
                    } else {
                        about.clone()
                    };
                    let ran = last_run
                        .as_ref()
                        .map(|ran| format!(" · last run {ran}"))
                        .unwrap_or_default();
                    view! {
                        <p>{body}</p>
                        <p class="card__note">"Cron "<code>{cron.clone()}</code>{ran}</p>
                    }
                    .into_any()
                }
            }}
        </Panel>
    }
}

#[component]
fn NewSchedule(
    store: Store,
    adding: RwSignal<bool>,
    preselected_bot: Option<u32>,
) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let cadence = RwSignal::new(Cadence::Daily);
    let cron = RwSignal::new("0 9 * * *".to_string());
    let when = RwSignal::new("Every day at 9:00".to_string());
    let about = RwSignal::new(String::new());

    Effect::new(move |prev: Option<Cadence>| {
        let now = cadence.get();
        if prev.is_some() && now != Cadence::Custom {
            let (c, w) = cadence_defaults(now);
            cron.set(c.into());
            when.set(w.into());
        }
        now
    });

    let bot = RwSignal::new(untrack(|| {
        preselected_bot
            .or_else(|| store.primary.get())
            .or_else(|| store.bots.with(|all| all.first().map(|b| b.id)))
            .unwrap_or_default()
    }));
    let incomplete = Signal::derive(move || {
        [name, when, cron, about]
            .iter()
            .any(|field| field.with(|f| f.trim().is_empty()))
            // A schedule is always some bot's
            || !store.bots.with(|all| all.iter().any(|b| b.id == bot.get()))
    });
    let cancel = Callback::new(move |()| adding.set(false));
    let create = Callback::new(move |()| {
        store.add_routine(
            bot.get_untracked(),
            name.get_untracked().trim(),
            cron.get_untracked().trim(),
            when.get_untracked().trim(),
            about.get_untracked().trim(),
        );
        adding.set(false);
    });

    view! {
        <Panel
            title="New schedule"
            footer=move || view! {
                <Button label="Cancel" tone=Tone::Quiet size=Size::Small on_press=cancel />
                <Button
                    label="Add schedule"
                    tone=Tone::Primary
                    size=Size::Small
                    disabled=incomplete
                    on_press=create
                />
            }
        >
            <div class="form">
                <TextField label="Name" value=name placeholder="Friday tidy-up" autofocus=true />
                <div class="field">
                    <span class="field__label">"Cadence"</span>
                    <div class="choice-row" role="group" aria-label="Cadence">
                        {choices(&CADENCES, cadence)}
                    </div>
                </div>
                <div class="pair-fields">
                    <TextField label="When" value=when placeholder="Fridays at 16:00" />
                    <TextField
                        label="Cron expression"
                        value=cron
                        placeholder="0 16 * * 5"
                        mono=true
                        hint="Minute Hour Day Month Weekday"
                    />
                </div>
                <TextField
                    label="What to do"
                    value=about
                    multiline=true
                    placeholder="List branches that can be deleted."
                />
                <BotPicker store=store chosen=bot />
            </div>
        </Panel>
    }
}

#[component]
pub fn Skills(store: Store, frame: Frame) -> impl IntoView {
    let count = Signal::derive(move || {
        store.skills.with(|skills| {
            let on = skills.iter().filter(|s| s.on.get()).count();
            let mcp_on = store
                .settings
                .with(|s| s.mcp_servers.iter().filter(|m| m.enabled).count());
            if mcp_on > 0 {
                format!("{on} of {} built-in · {mcp_on} MCP active", skills.len())
            } else {
                format!("{on} of {} switched on", skills.len())
            }
        })
    });
    let manage_mcp = Callback::new(move |()| frame.open_settings(SettingsTab::Tools));
    let mcp_servers = Memo::new(move |_| store.settings.with(|s| s.mcp_servers.clone()));

    view! {
        <div class="page">
            <PageHead title=Signal::stored("Agent capabilities".to_string()) subtitle=count>
                <Button
                    label="Configure tools & MCP"
                    icon=Glyph::Plug
                    on_press=manage_mcp
                />
            </PageHead>
            <div class="cards">
                {move || {
                    store
                        .skills
                        .get()
                        .into_iter()
                        .enumerate()
                        .map(|(index, skill)| {
                            let switch_name = skill.name.clone();
                            let users = Signal::derive(move || {
                                if !skill.on.get() {
                                    return "Off everywhere".to_string();
                                }
                                // Chats use whatever is switched on
                                let mut users = vec!["Chats".to_string()];
                                users.extend(
                                    store
                                        .bots
                                        .get()
                                        .into_iter()
                                        .filter(|bot| {
                                            bot.uses.get(index).is_some_and(|on| on.get())
                                        })
                                        .map(|bot| bot.name.get()),
                                );
                                users.join(", ")
                            });
                            view! {
                                <Panel
                                    title=skill.name
                                    actions=move || view! { <Switch label=switch_name.clone() on=skill.on /> }
                                >
                                    <p>{skill.about}</p>
                                    <p class="card__note">{move || users.get()}</p>
                                </Panel>
                            }
                        })
                        .collect_view()
                }}
            </div>

            <Group name="MCP tool servers">
                <Show
                    when=move || !mcp_servers.with(Vec::is_empty)
                    fallback=move || view! {
                        <p class="group__more">"No external MCP tool servers added yet. Add one under Settings → Tools & MCP servers."</p>
                    }
                >
                    <div class="cards">
                        <For each=move || mcp_servers.get() key=|m| m.id.clone() let:server>
                            {
                                let spec = match server.transport {
                                    McpTransport::Stdio => {
                                        format!("Stdio · {} {}", server.command, server.args)
                                            .trim()
                                            .to_string()
                                    }
                                    McpTransport::HttpSse => format!("HTTP / SSE · {}", server.url),
                                };
                                let state_label = if server.enabled { "Enabled" } else { "Off" };
                                view! {
                                    <Panel
                                        title=server.name
                                        subtitle=state_label
                                        footer=move || view! {
                                            <Button
                                                label="Configure"
                                                tone=Tone::Quiet
                                                size=Size::Small
                                                on_press=manage_mcp
                                            />
                                        }
                                    >
                                        <p class="card__note">{spec}</p>
                                    </Panel>
                                }
                            }
                        </For>
                    </div>
                </Show>
            </Group>
        </div>
    }
}

/// Whose memory is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whose {
    Everything,
    Global,
    Bot(u32),
}

#[component]
pub fn Memory(store: Store, frame: Frame) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let draft = RwSignal::new(String::new());
    let whose = RwSignal::new(Whose::Everything);
    // Explicit target when saving a new memory (None = Global)
    let save_to = RwSignal::new(None::<u32>);
    let copied = crate::clipboard::CopyFeedback::new();
    let pending = RwSignal::new(None::<Vec<u32>>);
    let focus_action = |id: &'static str| {
        leptos::leptos_dom::helpers::request_animation_frame(move || {
            use leptos::wasm_bindgen::JsCast;
            if let Some(el) = document().get_element_by_id(id).filter(|e| e.client_width() > 0) {
                if let Some(button) = el.dyn_ref::<web_sys::HtmlElement>() {
                    let _ = button.focus();
                }
            }
        });
    };
    let cancel = Callback::new(move |()| {
        pending.set(None);
        focus_action("memory-forget");
    });

    Effect::new(move |_| {
        match whose.get() {
            Whose::Everything | Whose::Global => save_to.set(None),
            Whose::Bot(id) => save_to.set(Some(id)),
        }
    });
    // A confirmation belongs to one review, even if the next filter has
    // the same number of matches or the page is kept alive in the background.
    Effect::new(move |_| {
        query.track();
        whose.track();
        store.facts.track();
        frame.view.track();
        frame.finding.track();
        pending.set(None);
        copied.clear();
    });

    let shown = Memo::new(move |_| {
        let needle = query.get().trim().to_lowercase();
        let whose = whose.get();
        store.facts.with(|facts| {
            facts
                .iter()
                .filter(|f| match whose {
                    Whose::Everything => true,
                    Whose::Global => f.bot.is_none(),
                    Whose::Bot(id) => f.bot == Some(id),
                })
                .filter(|f| f.text.to_lowercase().contains(&needle))
                .map(|f| f.id)
                .collect::<Vec<_>>()
        })
    });
    let count = Signal::derive(move || {
        let total = store.facts.with(Vec::len);
        let matches = shown.with(Vec::len);
        if whose.get() != Whose::Everything || query.with(|q| !q.trim().is_empty()) {
            format!("{matches} of {total} shown")
        } else {
            let global = store.global_fact_count();
            let noun = if total == 1 { "memory" } else { "memories" };
            format!("{total} {noun} · {global} global")
        }
    });
    let blank = Signal::derive(move || draft.with(|d| d.trim().is_empty()));
    let remember = Callback::new(move |()| {
        let text = draft.get_untracked();
        if !text.trim().is_empty() {
            store.remember(save_to.get_untracked(), text.trim().to_string());
            draft.set(String::new());
        }
    });
    let copy_json = Callback::new(move |()| {
        let json = store.export_facts_json(&shown.get_untracked());
        copied.write(&json);
    });
    let clear_scope = Callback::new(move |()| {
        if let Some(ids) = pending.get_untracked() {
            if !ids.is_empty() && shown.with_untracked(|now| *now == ids) {
                store.clear_facts(MemorySelection::Ids(ids.into_iter().collect()));
            }
        }
        pending.set(None);
    });

    let filters = move || {
        let bots = store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>());
        [
            (Whose::Everything, "Everything".to_string()),
            (Whose::Global, "Global".to_string()),
        ]
        .into_iter()
        .chain(
            bots.into_iter()
                .map(|id| (Whose::Bot(id), store.bot_name(id))),
        )
        .map(|(option, label)| {
            let tone = Signal::derive(move || {
                if whose.get() == option {
                    Tone::Secondary
                } else {
                    Tone::Quiet
                }
            });
            let choose = Callback::new(move |()| whose.set(option));
            let selected = Signal::derive(move || whose.get() == option);
            view! { <Button label=label tone=tone pressed=selected size=Size::Small on_press=choose /> }
        })
        .collect_view()
    };

    view! {
        <div class="page memory" on:keydown=move |event: leptos::ev::KeyboardEvent| {
            if event.key() == "Escape" && !event.is_composing() && pending.with_untracked(Option::is_some) {
                cancel.run(());
            }
        }>
            <PageHead title=Signal::stored("Memory".to_string()) subtitle=count>
                <Button
                    label=Signal::derive(move || {
                        copied.label("Copy JSON", "Copied JSON")
                    })
                    tone=Tone::Quiet
                    icon=Glyph::Copy
                    disabled=Signal::derive(move || shown.with(Vec::is_empty))
                    on_press=copy_json
                />
                {move || {
                    if let Some(count) = pending.with(|p| p.as_ref().map(Vec::len)) {
                        view! {
                            <Button
                                label="Cancel"
                                tone=Tone::Quiet
                                attr:id="memory-cancel"
                                on_press=cancel
                            />
                            <Button label=format!("Forget {count} for good") on_press=clear_scope />
                        }
                        .into_any()
                    } else {
                        view! {
                            <Button
                                label=Signal::derive(move || match shown.with(Vec::len) {
                                    0 => "Forget shown…".to_string(),
                                    1 => "Forget 1 memory…".to_string(),
                                    count => format!("Forget {count} memories…"),
                                })
                                tone=Tone::Quiet
                                disabled=Signal::derive(move || shown.with(Vec::is_empty))
                                attr:id="memory-forget"
                                on_press=Callback::new(move |()| {
                                    pending.set(Some(shown.get_untracked()));
                                    focus_action("memory-cancel");
                                })
                            />
                        }
                        .into_any()
                    }
                }}
            </PageHead>
            <TextField
                label="Search memory"
                hide_label=true
                value=query
                placeholder="Search what is remembered"
                icon=Glyph::Search
                clearable=true
            />
            <div class="choice-row memory__filters" role="group" aria-label="Whose memory">{filters}</div>
            <Panel>
                <ul class="facts">
                    <For each=move || shown.get() key=|id| *id let:id>
                        <FactItem
                            store=store
                            id=id
                            told=Signal::derive(move || {
                                store.fact(id).map_or_else(String::new, |fact| {
                                    let whose = fact
                                        .bot
                                        .map_or_else(|| "Global".to_string(), |bot| store.bot_name(bot));
                                    format!("{whose} · from {}", fact.source)
                                })
                            })
                        />
                    </For>
                </ul>
                <Show when=move || shown.with(Vec::is_empty)>
                    <p>
                        {move || {
                            if query.with(|q| q.is_empty()) {
                                "Nothing remembered here yet."
                            } else {
                                "Nothing remembered matches that."
                            }
                        }}
                    </p>
                </Show>
            </Panel>
            <Panel
                title="Add to memory"
                subtitle="Global memory is read by every chat and every bot"
                footer=move || view! {
                    <Button label="Remember" tone=Tone::Primary size=Size::Small disabled=blank on_press=remember />
                }
            >
                <div class="form">
                    <TextField
                        label="Something to remember"
                        value=draft
                        placeholder="I prefer British spelling."
                        on_submit=remember
                    />
                    <div class="field">
                        <span class="field__label">"Save to"</span>
                        <div class="choice-row" role="group" aria-label="Save memory to">
                            {move || {
                                let bots = store
                                    .bots
                                    .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>());
                                std::iter::once((None, "Global (chats & all bots)".to_string()))
                                    .chain(bots.into_iter().map(|id| (Some(id), store.bot_name(id))))
                                    .map(|(opt, label)| {
                                        let tone = Signal::derive(move || {
                                            if save_to.get() == opt {
                                                Tone::Secondary
                                            } else {
                                                Tone::Quiet
                                            }
                                        });
                                        let choose = Callback::new(move |()| save_to.set(opt));
                                        let selected = Signal::derive(move || save_to.get() == opt);
                                        view! { <Button label=label tone=tone pressed=selected size=Size::Small on_press=choose /> }
                                    })
                                    .collect_view()
                            }}
                        </div>
                    </div>
                </div>
            </Panel>
        </div>
    }
}
