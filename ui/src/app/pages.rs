//! Schedules, skills, memory and settings.

use leptos::prelude::*;

use super::{
    cards::{BotPicker, ModelPanel, PageHead, PermissionsPanel},
    layout::Layout,
    memory::FactItem,
    store::{Routine, Store},
    Frame, View,
};
use crate::{
    components::{choices, Button, Glyph, Panel, Size, State, Status, Switch, TextField, Tone},
    theme::{Appearance, SKINS, THEMES},
};

#[component]
pub fn Schedules(store: Store, frame: Frame) -> impl IntoView {
    let adding = RwSignal::new(false);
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
                <NewSchedule store=store adding=adding />
            </Show>
            <div class="cards cards--wide">
                <For
                    each=move || store.routines.get()
                    key=|routine| (routine.id, routine.bot)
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
    let next = routine.next.clone();
    let subtitle = untrack(|| format!("{when} · {}", store.bot_name(bot)));
    let failed = Signal::derive({
        let routine = routine.clone();
        move || store.routine_failed(&routine)
    });
    let switch_name = name.clone();
    let sure = RwSignal::new(false);

    let footer = move || {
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
                label=Signal::derive(move || if on.get() { "On" } else { "Paused" }.to_string())
                detail=Signal::derive(move || if on.get() { next.clone() } else { String::new() })
            />
            // Deleting takes two presses
            {move || {
                if sure.get() {
                    view! { <Button label="Delete for good" size=Size::Small on_press=remove /> }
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
    };

    view! {
        <Panel
            title=name
            subtitle=subtitle
            actions=move || view! { <Switch label=switch_name.clone() on=on /> }
            footer=footer
            fault=failed
        >
            <p>{move || {
                if failed.get() {
                    "Didn’t run last night: the model server did not answer.".to_string()
                } else {
                    about.clone()
                }
            }}</p>
        </Panel>
    }
}

#[component]
fn NewSchedule(store: Store, adding: RwSignal<bool>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let when = RwSignal::new(String::new());
    let about = RwSignal::new(String::new());
    let bot = RwSignal::new(untrack(|| {
        store
            .primary
            .get()
            .or_else(|| store.bots.with(|all| all.first().map(|b| b.id)))
            .unwrap_or_default()
    }));
    let incomplete = Signal::derive(move || {
        [name, when, about]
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
                <TextField label="When" value=when placeholder="Fridays at 16:00" />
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
pub fn Skills(store: Store) -> impl IntoView {
    let skills = store.skills.get_value();
    let count = {
        let skills = skills.clone();
        Signal::derive(move || {
            let on = skills.iter().filter(|s| s.on.get()).count();
            format!("{on} of {} switched on", skills.len())
        })
    };

    view! {
        <div class="page">
            <PageHead title=Signal::stored("Skills".to_string()) subtitle=count />
            <div class="cards">
                {skills
                    .into_iter()
                    .enumerate()
                    .map(|(index, skill)| {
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
                                    .filter(|bot| bot.uses.get(index).is_some_and(|on| on.get()))
                                    .map(|bot| bot.name.get()),
                            );
                            users.join(", ")
                        });
                        view! {
                            <Panel
                                title=skill.name
                                actions=move || view! { <Switch label=skill.name on=skill.on /> }
                            >
                                <p>{skill.about}</p>
                                <p class="card__note">{move || users.get()}</p>
                            </Panel>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

/// Whose memory is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whose {
    Everything,
    Shared,
    Bot(u32),
}

#[component]
pub fn Memory(store: Store) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let draft = RwSignal::new(String::new());
    let whose = RwSignal::new(Whose::Everything);
    let shown = Memo::new(move |_| {
        let needle = query.get().trim().to_lowercase();
        let whose = whose.get();
        store.facts.with(|facts| {
            facts
                .iter()
                .filter(|f| match whose {
                    Whose::Everything => true,
                    Whose::Shared => f.bot.is_none(),
                    Whose::Bot(id) => f.bot == Some(id),
                })
                .filter(|f| f.text.to_lowercase().contains(&needle))
                .map(|f| f.id)
                .collect::<Vec<_>>()
        })
    });
    let count = Signal::derive(move || format!("{} things remembered", store.facts.with(Vec::len)));
    let blank = Signal::derive(move || draft.with(|d| d.trim().is_empty()));
    let remember = Callback::new(move |()| {
        let bot = match whose.get_untracked() {
            Whose::Bot(id) => Some(id),
            _ => None,
        };
        store.remember(bot, draft.get_untracked().trim().to_string());
        draft.set(String::new());
    });

    let filters = move || {
        let bots = store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>());
        [
            (Whose::Everything, "Everything".to_string()),
            (Whose::Shared, "Shared".to_string()),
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
            view! { <Button label=label tone=tone size=Size::Small on_press=choose /> }
        })
        .collect_view()
    };

    view! {
        <div class="page">
            <PageHead title=Signal::stored("Memory".to_string()) subtitle=count />
            <TextField
                label="Search memory"
                hide_label=true
                value=query
                placeholder="Search what is remembered"
                icon=Glyph::Search
                clearable=true
            />
            <div class="choice-row" role="group" aria-label="Whose memory">{filters}</div>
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
                                        .map_or_else(|| "Shared".to_string(), |bot| store.bot_name(bot));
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
            <div class="remember">
                <TextField
                    label="Something to remember"
                    value=draft
                    placeholder="I prefer British spelling."
                    hint="Kept by the bot chosen above, or shared by all."
                />
                <Button label="Remember" disabled=blank on_press=remember />
            </div>
        </div>
    }
}

#[component]
pub fn Settings(store: Store, frame: Frame, appearance: Appearance) -> impl IntoView {
    let components = Callback::new(move |()| frame.go(View::Components));
    let layout = expect_context::<Layout>();
    let reset_sidebars = Callback::new(move |()| layout.reset());
    let sidebars_default = Signal::derive(move || layout.is_default());
    let sidebars_note = Signal::derive(move || {
        if layout.is_default() {
            "Sidebars at default width".to_string()
        } else {
            format!(
                "Left {:.0}px · Right {:.0}px",
                layout.rail.get(),
                layout.side.get()
            )
        }
    });
    let server_state = Signal::derive(move || {
        if store.server_unreached() {
            State::Fault
        } else {
            State::Idle
        }
    });
    let server_word = Signal::derive(move || {
        if store.server_unreached() {
            "No answer last night"
        } else {
            "Not checked: this is a mockup"
        }
        .to_string()
    });

    view! {
        <div class="page">
            <PageHead
                title=Signal::stored("Settings".to_string())
                subtitle=Signal::stored("Looks, and how chats behave".to_string())
            />
            <div class="cards cards--wide">
                <Panel
                    title="Appearance"
                    footer=move || view! {
                        <span class="panel__foot-note">{move || sidebars_note.get()}</span>
                        <Button
                            label="Reset sidebars"
                            size=Size::Small
                            disabled=sidebars_default
                            on_press=reset_sidebars
                        />
                    }
                >
                    <div class="choice-row" role="group" aria-label="Mode">
                        {choices(&THEMES, appearance.theme)}
                    </div>
                    <p>"System follows your computer."</p>
                    <div class="choice-row choice-row--next" role="group" aria-label="Skin">
                        {choices(&SKINS, appearance.skin)}
                    </div>
                    <p>"The skin sets color, shape and type. Modern uses clean neutral surfaces, hairline borders and no light strips."</p>
                </Panel>
                <Panel title="Local model server" fault=Signal::derive(move || server_state.get() == State::Fault)>
                    <div class="form">
                        <TextField label="Address" value=store.server />
                        <Status state=server_state label=server_word />
                    </div>
                </Panel>
                <ModelPanel choice=store.model_choice(None) />
                <PermissionsPanel edit=store.chat_access.edit_freely run=store.chat_access.run_freely />
                <Panel
                    title="Component reference"
                    subtitle="For building this mockup"
                    footer=move || view! { <Button label="Open" size=Size::Small on_press=components /> }
                >
                    <p>"Every part of the interface, each in all of its states."</p>
                </Panel>
            </div>
            <p class="group__more">"Model and permissions here are what chats use, and what new bots start with."</p>
        </div>
    }
}
