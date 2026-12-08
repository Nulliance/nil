//! Bots: lasting teammates, each with a name, a job, one conversation that never
//! ends, its own memory and its own permissions. They share this machine.

use leptos::prelude::*;

use super::{
    cards::{state_word, Group, Header, Link, ModelPanel, PageHead, PermissionsPanel, Setting},
    chat::SubagentCard,
    groups::GroupCard,
    layout::{Edge, ResizeHandle},
    memory::FactItem,
    messages::Conversation,
    store::{Bot, Store},
    Frame, View,
};
use crate::components::{
    Avatar, Button, Glyph, Look, LookEditor, Mark, ModelChoice, ModelPicker, Panel, Plan, Size,
    State, Status, TextField, Tone,
};

fn ids(store: Store) -> Vec<u32> {
    store.bots.with(|all| all.iter().map(|b| b.id).collect())
}

/// Every bot.
#[component]
pub fn Bots(store: Store, frame: Frame) -> impl IntoView {
    let count = Signal::derive(move || {
        format!(
            "{} on this machine, sharing {}",
            store.bots.with(Vec::len),
            store.default_workspace()
        )
    });
    let add = Callback::new(move |()| frame.go(View::NewBot));
    let gather = Callback::new(move |()| frame.go(View::NewGroup));
    let groups = Memo::new(move |_| store.groups());

    view! {
        <div class="page">
            <PageHead title=Signal::stored("Bots".to_string()) subtitle=count>
                <Button label="New group" icon=Glyph::People on_press=gather />
                <Button label="New bot" tone=Tone::Primary icon=Glyph::Plus on_press=add />
            </PageHead>
            <div class="cards cards--wide">
                <For each=move || ids(store) key=|id| *id let:id>
                    <BotCard store=store frame=frame id=id />
                </For>
            </div>
            <Show when=move || store.bots.with(Vec::is_empty)>
                <p class="group__more">"No bots yet. Create one to have a teammate that remembers."</p>
            </Show>
            <Show when=move || !groups.with(Vec::is_empty)>
                <Group name="Groups">
                    <div class="cards cards--wide">
                        <For each=move || groups.get() key=|id| *id let:id>
                            <GroupCard store=store frame=frame id=id />
                        </For>
                    </div>
                </Group>
            </Show>
        </div>
    }
}

#[component]
fn BotCard(store: Store, frame: Frame, id: u32) -> impl IntoView {
    let Some(bot) = untrack(|| store.bot(id)) else {
        return ().into_any();
    };
    let name = Signal::derive(move || store.bot_name(id));
    let subtitle =
        Signal::derive(move || format!("{} · {}", store.bot_kind(id), store.bot_model_name(id)));
    let job = bot.job;
    let state = Memo::new(move |_| store.bot_state(id));
    let open = Callback::new(move |()| frame.open_bot(store, id));
    let look = Signal::derive(move || store.look(id));

    view! {
        <Panel
            title=name
            subtitle=subtitle
            actions=move || view! { <Avatar look=look large=true state=state /> }
            on_open=open
            footer=move || view! {
                <Status
                    state=state
                    label=Signal::derive(move || state_word(state.get()).to_string())
                />
            }
            working=Signal::derive(move || state.get() == State::Working)
            waiting=Signal::derive(move || state.get() == State::Waiting)
            fault=Signal::derive(move || state.get() == State::Fault)
        >
            <p class="card__line">{move || job.get()}</p>
        </Panel>
    }
    .into_any()
}

/// One bot: its conversation, with what it is beside it on request.
#[component]
pub fn BotView(store: Store, frame: Frame, id: u32) -> impl IntoView {
    let Some(bot) = untrack(|| store.bot(id)) else {
        return view! {
            <Header
                title=Signal::stored("Bot".to_string())
                subtitle=Signal::stored("This bot no longer exists".to_string())
            />
        }
        .into_any();
    };

    let session = bot.session;
    let name = Signal::derive(move || store.bot_name(id));
    let subtitle =
        Signal::derive(move || format!("{} · {}", store.bot_kind(id), store.bot_model_name(id)));
    let state = Memo::new(move |_| store.bot_state(id));
    let details = RwSignal::new(false);
    let toggle = Callback::new(move |()| details.update(|open| *open = !*open));
    let stop = Callback::new(move |()| store.stop(session));

    view! {
        <Header title=name subtitle=subtitle mark=Some(Mark::Bot(Signal::derive(move || store.look(id))))>
            <Show when=move || state.get() == State::Working>
                <Button label="Stop" tone=Tone::Working size=Size::Small on_press=stop />
            </Show>
            <Button
                label="Details"
                size=Size::Small
                tone=Signal::derive(move || if details.get() { Tone::Secondary } else { Tone::Quiet })
                on_press=toggle
            />
            <Status
                framed=true
                state=state
                label=Signal::derive(move || state_word(state.get()).to_string())
            />
        </Header>
        <div class="messenger" class:is-detailing=move || details.get()>
            <Conversation
                store=store
                frame=frame
                session=session
                on_inspect_subagent=Callback::new(move |()| details.set(true))
            />
            <Show when=move || details.get()>
                <ResizeHandle edge=Edge::Side />
                <Details store=store frame=frame bot=bot.clone() />
            </Show>
        </div>
    }
    .into_any()
}

/// What a bot is and what it will do: profile, schedules, memory, model,
/// permissions and skills.
#[component]
fn Details(store: Store, frame: Frame, bot: Bot) -> impl IntoView {
    let id = bot.id;
    let session = bot.session;
    let uses = bot.uses.clone();
    let facts = Memo::new(move |_| {
        store.facts.with(|all| {
            all.iter()
                .filter(|f| f.bot == Some(id))
                .map(|f| f.id)
                .collect::<Vec<_>>()
        })
    });
    let routines = Memo::new(move |_| {
        store.routines.with(|all| {
            all.iter()
                .filter(|r| r.bot == id)
                .map(|r| (r.id, r.name.clone(), r.when.clone(), r.on))
                .collect::<Vec<_>>()
        })
    });
    let plan = Signal::derive(move || store.read(session, |s| s.plan.clone()));
    let subagents = Memo::new(move |_| store.read(session, |s| s.subagents.clone()));
    let state = Signal::derive(move || store.bot_state(id));
    let context_info = Memo::new(move |_| {
        let max_ctx = store.context_window(&store.access(Some(id)).model.get());
        store.read(session, |s| {
            s.usage.as_ref().map(|u| {
                let used = u.input_tokens.saturating_add(u.output_tokens);
                let pct = ((used as u64 * 100) / max_ctx as u64).min(100) as u32;
                let cache_pct = if u.input_tokens > 0 && u.cached_tokens > 0 {
                    Some(((u.cached_tokens as u64 * 100) / u.input_tokens as u64).min(100) as u32)
                } else {
                    None
                };
                (used, max_ctx, pct, cache_pct)
            })
        })
    });
    let compact_now = Callback::new(move |()| store.compact_session(session));
    let nameless = Signal::derive({
        let name = bot.name;
        move || {
            name.with(|n| n.trim().is_empty())
                .then(|| "Give the bot a name.".to_string())
        }
    });
    let promote = Callback::new(move |()| store.primary.set(Some(id)));
    let add_schedule = Callback::new(move |()| {
        store.schedule_draft_bot.set(Some(id));
        frame.go(View::Schedules);
    });
    let (name, job, instructions, workspace, access, look) = (
        bot.name,
        bot.job,
        bot.instructions,
        bot.workspace,
        bot.access,
        bot.look,
    );
    let default_ws = untrack(|| store.default_workspace());
    let browse_ws = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| workspace.set(path)));
    });

    view! {
        <aside class="details" aria-label="Details">
            <Panel
                title="Profile"
                footer=move || {
                    if store.primary.get() == Some(id) {
                        view! { <Status label="Your primary bot" /> }.into_any()
                    } else {
                        view! { <Button label="Make primary" size=Size::Small on_press=promote /> }
                            .into_any()
                    }
                }
            >
                <div class="form">
                    <TextField label="Name" value=name error=nameless />
                    <TextField label="Job" value=job multiline=true />
                    <TextField
                        label="Instructions"
                        value=instructions
                        multiline=true
                        placeholder="Extra tone, rules, or formatting preferences"
                        hint="Appended to this bot’s system prompt."
                    />
                    <div class="inline-add">
                        <TextField
                            label="Workspace"
                            value=workspace
                            placeholder=default_ws
                            icon=Glyph::Folder
                            mono=true
                            clearable=true
                            hint="Leave blank to follow the default workspace."
                        />
                        <Show when=move || store.backend_connected.get()>
                            <Button label="Browse" size=Size::Small on_press=browse_ws />
                        </Show>
                    </div>
                </div>
            </Panel>
            <Panel title="Avatar">
                <LookEditor look=look />
            </Panel>
            <Show when=move || !plan.with(Vec::is_empty)>
                <Group name="Plan">
                    <Plan steps=plan state=state />
                </Group>
            </Show>
            <Show when=move || !subagents.with(Vec::is_empty)>
                <Group name="Subagents">
                    {move || {
                        subagents
                            .get()
                            .into_iter()
                            .map(|agent| view! { <SubagentCard store=store session_id=session agent=agent /> })
                            .collect_view()
                    }}
                </Group>
            </Show>
            <Panel
                title="Its memory"
                subtitle="Global memory also applies to every chat and bot"
                footer=move || view! {
                    <span class="panel__foot-note">
                        {move || format!("Global memory · {} items", store.global_fact_count())}
                    </span>
                    <Button
                        label="Open Memory"
                        tone=Tone::Quiet
                        size=Size::Small
                        on_press=Callback::new(move |()| frame.go(View::Memory))
                    />
                }
            >
                <ul class="facts">
                    <For each=move || facts.get() key=|id| *id let:fact>
                        <FactItem store=store id=fact />
                    </For>
                </ul>
                <Show when=move || facts.with(Vec::is_empty)>
                    <p>"Nothing of its own yet. Tell it something to remember."</p>
                </Show>
            </Panel>
            <WorkLog store=store bot=id />
            <Panel
                title="Active context"
                subtitle="Compacting keeps full scrollback intact; the bot can search earlier messages on demand"
                footer=move || view! {
                    <Button label="Compact context" size=Size::Small on_press=compact_now />
                }
            >
                {move || match context_info.get() {
                    Some((used, max_ctx, pct, cache_pct)) => {
                        let width = format!("{pct}%");
                        let readout = match cache_pct {
                            Some(cp) => format!(
                                "{:.1}k / {} ({pct}% · {cp}% cached)",
                                used as f64 / 1000.0,
                                super::store::short_tokens(max_ctx)
                            ),
                            None => format!(
                                "{:.1}k / {} ({pct}%)",
                                used as f64 / 1000.0,
                                super::store::short_tokens(max_ctx)
                            ),
                        };
                        view! {
                            <div class="context-meter">
                                <div class="context-meter__head">
                                    <span>"Window"</span>
                                    <span>{readout}</span>
                                </div>
                                <div class="context-meter__track" role="progressbar" aria-valuenow=pct.to_string() aria-valuemin="0" aria-valuemax="100">
                                    <span class="context-meter__fill" style:width=width></span>
                                </div>
                            </div>
                        }
                        .into_any()
                    }
                    None => view! {
                        <p class="card__note">"Context usage updates after the next reply."</p>
                    }
                    .into_any(),
                }}
            </Panel>
            <Panel
                title="Schedules"
                subtitle="What it starts on its own"
                actions=move || view! {
                    <Button
                        label="New schedule"
                        tone=Tone::Quiet
                        size=Size::Small
                        icon=Glyph::Plus
                        icon_only=true
                        on_press=add_schedule
                    />
                }
            >
                <div class="list">
                    <For each=move || routines.get() key=|r| r.0 let:routine>
                        <Link
                            title=routine.1.clone()
                            meta=Signal::derive(move || {
                                if routine.3.get() { routine.2.clone() } else { "Paused".to_string() }
                            })
                            on_press=Callback::new(move |()| frame.go(View::Schedules))
                        />
                    </For>
                </div>
                <Show when=move || routines.with(Vec::is_empty)>
                    <p>"Nothing scheduled."</p>
                </Show>
            </Panel>
            <PermissionsPanel
                edit=access.edit_freely
                run=access.run_freely
                web=access.web_freely
            />
            <ModelPanel choice=store.model_choice(Some(id)) />
            <Panel title="Agent capabilities" subtitle="What this bot may reach for">
                {move || {
                    store
                        .skills
                        .get()
                        .into_iter()
                        .zip(uses.clone())
                        .map(|(skill, on)| {
                            let blocked = Signal::derive(move || {
                                (!skill.on.get()).then(|| "Off everywhere".to_string())
                            });
                            view! { <Setting label=skill.name on=on blocked=blocked /> }
                        })
                        .collect_view()
                }}
            </Panel>
            <Removal store=store frame=frame id=id />
        </aside>
    }
}

/// What a bot has done, by day. This is what it carries forward.
#[component]
fn WorkLog(store: Store, bot: u32) -> impl IntoView {
    let days = Memo::new(move |_| {
        store.log.with(|all| {
            let mut days: Vec<(String, Vec<(String, String)>)> = Vec::new();
            for work in all.iter().filter(|work| work.bot == bot) {
                let line = (work.at.clone(), work.what.clone());
                match days.last_mut() {
                    Some((day, lines)) if *day == work.day => lines.push(line),
                    _ => days.push((work.day.clone(), vec![line])),
                }
            }
            days
        })
    });

    view! {
        <Panel title="Work log" subtitle="What it carries forward, by day">
            {move || {
                days.get()
                    .into_iter()
                    .map(|(day, lines)| {
                        view! {
                            <h3 class="log__day">{day}</h3>
                            <ul class="log">
                                {lines
                                    .into_iter()
                                    .map(|(at, what)| view! {
                                        <li><span class="log__at">{at}</span><span>{what}</span></li>
                                    })
                                    .collect_view()}
                            </ul>
                        }
                    })
                    .collect_view()
            }}
            <p class="log__note">
                {move || {
                    if days.with(Vec::is_empty) {
                        "Nothing done yet."
                    } else {
                        "It works from this and its memory, so the conversation never has to end."
                    }
                }}
            </p>
        </Panel>
    }
}

/// Deleting a bot takes two presses, and says what is lost.
#[component]
fn Removal(store: Store, frame: Frame, id: u32) -> impl IntoView {
    let sure = RwSignal::new(false);
    let ask = Callback::new(move |()| sure.set(true));
    let keep = Callback::new(move |()| sure.set(false));
    let delete = Callback::new(move |()| {
        frame.go(View::Bots);
        store.delete_bot(id);
    });

    view! {
        <Panel
            title="Delete bot"
            footer=move || {
                if sure.get() {
                    view! {
                        <Button label="Keep it" tone=Tone::Quiet size=Size::Small on_press=keep />
                        <Button label="Delete for good" size=Size::Small on_press=delete />
                    }
                    .into_any()
                } else {
                    view! { <Button label="Delete…" size=Size::Small on_press=ask /> }.into_any()
                }
            }
        >
            <p>"Its conversation, memory and schedules are erased and cannot be recovered."</p>
        </Panel>
    }
}

/// Makes a new bot.
#[component]
pub fn NewBot(store: Store, frame: Frame) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let job = RwSignal::new(String::new());
    let instructions = RwSignal::new(String::new());
    let workspace = RwSignal::new(String::new());
    let model = RwSignal::new(store.chat_access.model.get_untracked());
    let choice = ModelChoice {
        models: store.all_models(),
        chosen: model,
        favorites: store.favorites,
        provider_order: store.provider_order,
    };
    // Its look follows its name until one is picked
    let look = RwSignal::new(Look::suggested(""));
    let picked = RwSignal::new(false);
    Effect::new(move |_| {
        let name = name.get();
        if !picked.get_untracked() {
            look.set(Look::suggested(&name));
        }
    });
    let pick = Callback::new(move |()| picked.set(true));
    let nameless = Signal::derive(move || name.with(|n| n.trim().is_empty()));
    let cancel = Callback::new(move |()| frame.go(View::Bots));
    let create = Callback::new(move |()| {
        let id = store.create_bot(
            name.get_untracked().trim().to_string(),
            job.get_untracked().trim().to_string(),
            instructions.get_untracked().trim().to_string(),
            workspace.get_untracked().trim().to_string(),
            look.get_untracked(),
            model.get_untracked(),
        );
        frame.open_bot(store, id);
    });
    let default_ws = untrack(|| store.default_workspace());
    let browse_ws = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| workspace.set(path)));
    });

    view! {
        <div class="page">
            <PageHead
                title=Signal::stored("New bot".to_string())
                subtitle=Signal::stored("A teammate with a name and a job".to_string())
            />
            <Panel
                footer=move || view! {
                    <Button label="Cancel" tone=Tone::Quiet size=Size::Small on_press=cancel />
                    <Button
                        label="Create bot"
                        tone=Tone::Primary
                        size=Size::Small
                        disabled=nameless
                        on_press=create
                    />
                }
            >
                <div class="form">
                    <TextField
                        label="Name"
                        value=name
                        placeholder="Scribe"
                        autofocus=true
                    />
                    <TextField
                        label="Job"
                        value=job
                        multiline=true
                        placeholder="Drafts release notes from merged changes."
                        hint="What it is for, what it should look at, and when it should ask you."
                    />
                    <TextField
                        label="Instructions (optional)"
                        value=instructions
                        multiline=true
                        placeholder="Use bullet points grouped by Added, Changed and Fixed."
                    />
                    <div class="inline-add">
                        <TextField
                            label="Workspace (optional)"
                            value=workspace
                            placeholder=default_ws
                            icon=Glyph::Folder
                            mono=true
                            clearable=true
                            hint="Leave blank to share the default workspace."
                        />
                        <Show when=move || store.backend_connected.get()>
                            <Button label="Browse" size=Size::Small on_press=browse_ws />
                        </Show>
                    </div>
                    <div class="field">
                        <span class="field__label">"Model"</span>
                        <div class="choice-row">
                            <ModelPicker choice=choice framed=true />
                        </div>
                        <p class="field__note">
                            {move || {
                                if store.is_local_model(&model.get()) {
                                    "Runs on this machine and works offline."
                                } else {
                                    "What it is sent leaves this machine."
                                }
                            }}
                        </p>
                    </div>
                    <LookEditor look=look on_edit=pick />
                </div>
            </Panel>
            <p class="group__more">
                "It starts with the permissions set in Settings."
            </p>
        </div>
    }
}
