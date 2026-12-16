//! The dashboard: everything at once. Start a chat, answer what is waiting, and
//! see what each bot is doing and what is coming up.

use leptos::prelude::*;

use super::{
    cards::{sessions_where, Link, PageHead, ProviderNotice, SessionGroup},
    settings::SettingsTab,
    store::{Store, Talk},
    Frame, View,
};
use crate::components::{
    Button, Composer, Glyph, Mark, Panel, Size, State, Submission, TextField, Tone,
};

/// How many quiet chats the dashboard keeps in view.
const RECENT_SHOWN: usize = 4;

#[component]
pub fn Dashboard(store: Store, frame: Frame) -> impl IntoView {
    let custom_workspace = RwSignal::new(String::new());
    let picking_ws = RwSignal::new(false);
    let active_workspace = Signal::derive(move || {
        let custom = custom_workspace.get();
        if custom.trim().is_empty() {
            store.default_workspace()
        } else {
            custom
        }
    });

    let start = Callback::new(move |submission: Submission| {
        let ws = custom_workspace.get_untracked();
        let chat = store.start_in(submission, (!ws.trim().is_empty()).then_some(ws));
        frame.open_chat(store, chat);
    });
    let needs = sessions_where(store, |_, state| {
        matches!(state, State::Waiting | State::Fault)
    });
    let working = sessions_where(store, |_, state| state == State::Working);
    let recent = sessions_where(store, |talk, state| {
        talk == Talk::Chat && state == State::Idle
    });

    let summary = move || {
        let waiting = needs.with(Vec::len);
        let busy = working.with(Vec::len);
        match (waiting, busy) {
            (0, 0) => "All quiet. Nothing is running or waiting.".to_string(),
            (0, busy) => format!("{busy} working. Nothing needs you."),
            (waiting, 0) => format!("{waiting} waiting for you."),
            (waiting, busy) => format!("{waiting} waiting for you, {busy} working."),
        }
    };

    let browse_ws = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| custom_workspace.set(path)));
    });

    view! {
        <div class="page dashboard">
            <div class="dash">
                <div class="dash__main">
                    <PageHead
                        title=Signal::stored("What should Nil Agent work on?".to_string())
                        subtitle=Signal::derive(summary)
                    >
                        <Button
                            label=Signal::derive(move || {
                                if picking_ws.get() { "Done" } else { "Workspace" }.to_string()
                            })
                            tone=Signal::derive(move || {
                                if picking_ws.get() { Tone::Secondary } else { Tone::Quiet }
                            })
                            size=Size::Small
                            pressed=picking_ws.into()
                            icon=Glyph::Folder
                            on_press=Callback::new(move |()| picking_ws.update(|open| *open = !*open))
                        />
                    </PageHead>
                    <div class="composer-stack">
                        <Show when=move || picking_ws.get()>
                            <div class="inline-add">
                                <TextField
                                    label="Workspace for new chat"
                                    hide_label=true
                                    value=custom_workspace
                                    placeholder=store.default_workspace()
                                    icon=Glyph::Folder
                                    mono=true
                                    clearable=true
                                    size=Size::Small
                                />
                                <Show when=move || store.backend_connected.get()>
                                    <Button label="Browse…" size=Size::Small on_press=browse_ws />
                                </Show>
                            </div>
                        </Show>
                        <Composer
                            working=false
                            model=store.model_choice(None)
                            detail=active_workspace
                            send_on_enter=store.send_on_enter()
                            on_send=start
                            on_stop=Callback::new(|()| {})
                        />
                        <ProviderNotice
                            store=store
                            frame=frame
                            model=Signal::derive(move || store.chat_access.model.get())
                        />
                    </div>
                    <SessionGroup store=store frame=frame name="Needs you" sessions=needs />
                    <SessionGroup store=store frame=frame name="Working" sessions=working />
                    <SessionGroup store=store frame=frame name="Recent chats" sessions=recent limit=RECENT_SHOWN />
                </div>
                <section class="dash__side" aria-label="At a glance">
                    <TeamPanel store=store frame=frame />
                    <ComingPanel store=store frame=frame />
                    <MachinePanel store=store frame=frame />
                </section>
            </div>
        </div>
    }
}

/// Every bot, and what it is doing.
#[component]
fn TeamPanel(store: Store, frame: Frame) -> impl IntoView {
    let add = Callback::new(move |()| frame.go(View::NewBot));

    let bots = Memo::new(move |_| {
        store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>())
    });
    let groups = Memo::new(move |_| store.groups());

    view! {
        <Panel
            title="Bots"
            actions=move || view! {
                <Button
                    label="New bot"
                    tone=Tone::Quiet
                    size=Size::Small
                    icon=Glyph::Plus
                    icon_only=true
                    on_press=add
                />
            }
        >
            <div class="list">
                <For each=move || bots.get() key=|id| *id let:id>
                    <Link
                        title=Signal::derive(move || store.bot_name(id))
                        meta=Signal::derive(move || store.bot_doing(id))
                        state=Signal::derive(move || store.bot_state(id))
                        mark=Some(Mark::Bot(Signal::derive(move || store.look(id))))
                        on_press=Callback::new(move |()| frame.open_bot(store, id))
                    />
                </For>
                <For each=move || groups.get() key=|id| *id let:id>
                    <Link
                        title=Signal::derive(move || store.group_name(id))
                        meta=Signal::derive(move || store.names(id))
                        state=Signal::derive(move || store.read(id, |s| s.state()))
                        mark=Some(Mark::Group(Signal::derive(move || store.looks(id))))
                        on_press=Callback::new(move |()| frame.open_group(store, id))
                    />
                </For>
            </div>
            <Show when=move || store.bots.with(Vec::is_empty)>
                <p>"No bots yet."</p>
            </Show>
        </Panel>
    }
}

/// The schedules that will run next.
#[component]
fn ComingPanel(store: Store, frame: Frame) -> impl IntoView {
    let on = Memo::new(move |_| {
        store.routines.with(|all| {
            all.iter()
                .filter(|r| r.on.get())
                .map(|r| (r.id, r.bot, r.name.clone(), r.next.clone()))
                .collect::<Vec<_>>()
        })
    });

    view! {
        <Panel title="Coming up">
            <div class="list">
                <For each=move || on.get() key=|routine| routine.clone() let:routine>
                    <Link
                        title=routine.2.clone()
                        meta=Signal::derive(move || {
                            format!("{} · {}", routine.3, store.bot_name(routine.1))
                        })
                        on_press=Callback::new(move |()| frame.go(View::Schedules))
                    />
                </For>
            </div>
            <Show when=move || on.with(Vec::is_empty)>
                <p>"Nothing is scheduled."</p>
            </Show>
        </Panel>
    }
}

/// The things chats and bots rely on.
#[component]
fn MachinePanel(store: Store, frame: Frame) -> impl IntoView {
    let go = move |view| Callback::new(move |()| frame.go(view));
    let go_settings = move |tab| Callback::new(move |()| frame.open_settings(tab));

    let server = Signal::derive(move || {
        let address = store.settings.with(|s| s.local_server.base_url.clone());
        if let Some(check) = store.check_status("local") {
            return check.message;
        }
        if store.server_unreached() {
            format!("No answer at {address}")
        } else {
            address
        }
    });
    let server_state = Signal::derive(move || {
        if let Some(check) = store.check_status("local") {
            return check.state;
        }
        if store.server_unreached() {
            State::Fault
        } else {
            State::Idle
        }
    });
    let providers = Signal::derive(move || {
        store.settings.with(|s| {
            let ready = s.providers.iter().filter(|p| p.is_configured()).count();
            if ready == 0 {
                "None connected yet".to_string()
            } else {
                format!("{ready} of {} connected", s.providers.len())
            }
        })
    });
    let mcp = Signal::derive(move || {
        store.settings.with(|s| {
            let on = s.mcp_servers.iter().filter(|m| m.enabled).count();
            format!("{on} of {} switched on", s.mcp_servers.len())
        })
    });
    let skills = Signal::derive(move || {
        store.skills.with(|all| {
            let on = all.iter().filter(|s| s.on.get()).count();
            format!("{on} of {} switched on", all.len())
        })
    });
    let memory =
        Signal::derive(move || format!("{} things remembered", store.facts.with(Vec::len)));

    view! {
        <Panel title="This machine">
            <div class="list">
                <Link title="Model server" meta=server state=server_state on_press=go_settings(SettingsTab::Providers) />
                <Link title="Providers" meta=providers on_press=go_settings(SettingsTab::Providers) />
                <Link title="MCP servers" meta=mcp on_press=go_settings(SettingsTab::Tools) />
                <Link title="Agent capabilities" meta=skills on_press=go(View::Skills) />
                <Link title="Memory" meta=memory on_press=go(View::Memory) />
            </div>
        </Panel>
    }
}
