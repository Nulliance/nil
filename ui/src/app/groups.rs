//! Groups: one conversation with several bots at once.

use leptos::prelude::*;

use super::{
    cards::{state_word, Group, Header, PageHead},
    chat::SubagentCard,
    layout::{Edge, ResizeHandle},
    messages::Conversation,
    store::{Store, GROUP_SIZE},
    Frame, View,
};
use crate::components::{
    Avatar, Button, Faces, Glyph, Mark, Panel, Size, State, Status, TextField, Tone,
};

/// Every bot, each with whether it is in the group.
#[component]
fn Members(
    store: Store,
    chosen: RwSignal<Vec<u32>>,
    /// The fewest the group may be brought down to.
    #[prop(optional)]
    least: usize,
) -> impl IntoView {
    view! {
        <ul class="members">
            <For
                each=move || store.bots.with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>())
                key=|id| *id
                let:id
            >
                <li class="member" class:is-in=move || chosen.with(|all| all.contains(&id))>
                    <Avatar look=Signal::derive(move || store.look(id)) />
                    <span class="member__name">{move || store.bot_name(id)}</span>
                    {move || {
                        if chosen.with(|all| all.contains(&id)) {
                            let remove = Callback::new(move |()| {
                                chosen.update(|all| all.retain(|&bot| bot != id));
                            });
                            view! {
                                <Button
                                    label="Remove"
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    disabled=Signal::derive(move || chosen.with(Vec::len) <= least)
                                    on_press=remove
                                />
                            }
                            .into_any()
                        } else {
                            let add = Callback::new(move |()| chosen.update(|all| all.push(id)));
                            view! {
                                <Button
                                    label="Add"
                                    size=Size::Small
                                    disabled=Signal::derive(move || {
                                        chosen.with(Vec::len) >= *GROUP_SIZE.end()
                                    })
                                    on_press=add
                                />
                            }
                            .into_any()
                        }
                    }}
                </li>
            </For>
        </ul>
    }
}

/// One group: its conversation, with who is in it beside on request.
#[component]
pub fn GroupView(store: Store, frame: Frame, id: u32) -> impl IntoView {
    let Some(group) = untrack(|| store.read(id, |s| s.group)) else {
        return view! {
            <Header
                title=Signal::stored("Group".to_string())
                subtitle=Signal::stored("This group no longer exists".to_string())
            />
        }
        .into_any();
    };

    let title = Signal::derive(move || store.group_name(id));
    let names = Signal::derive(move || store.names(id));
    let looks = Signal::derive(move || store.looks(id));
    let state = Memo::new(move |_| store.read(id, |s| s.state()));
    let details = RwSignal::new(false);
    let toggle = Callback::new(move |()| details.update(|open| *open = !*open));
    let stop = Callback::new(move |()| store.stop(id));
    let subagents = Memo::new(move |_| store.read(id, |s| s.subagents.clone()));
    let compact_now = Callback::new(move |()| store.compact_session(id));

    view! {
        <Header title=title subtitle=names mark=Some(Mark::Group(looks))>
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
        <div
            class="messenger"
            class:is-detailing=move || details.get()
            on:nilshowconversation=move |_: web_sys::Event| details.set(false)
        >
            <Conversation
                store=store
                frame=frame
                session=id
                on_inspect_subagent=Callback::new(move |()| details.set(true))
            />
            <Show when=move || details.get()>
                <ResizeHandle edge=Edge::Side />
                <section class="details" aria-label="Details">
                    <Panel title="Group">
                        <TextField
                            label="Name"
                            value=group.name
                            placeholder=untrack(|| store.names(id))
                            hint="Leave blank to name it after its bots."
                        />
                    </Panel>
                    <Panel title="Bots" subtitle="Two to six of them">
                        <Members store=store chosen=group.members least=*GROUP_SIZE.start() />
                    </Panel>
                    <Panel
                        title="Active context"
                        subtitle="Compacting keeps full scrollback searchable"
                        footer=move || view! {
                            <Button label="Compact context" size=Size::Small on_press=compact_now />
                        }
                    >
                        <p class="card__note">"Inserts a checkpoint so bots only carry recent turns forward."</p>
                    </Panel>
                    <Show when=move || !subagents.with(Vec::is_empty)>
                        <Group name="Subagents">
                            {move || {
                                subagents
                                    .get()
                                    .into_iter()
                                    .map(|agent| view! { <SubagentCard store=store session_id=id agent=agent /> })
                                    .collect_view()
                            }}
                        </Group>
                    </Show>
                    <Removal store=store frame=frame id=id />
                </section>
            </Show>
        </div>
    }
    .into_any()
}

/// Deleting a group takes two presses, and says what is lost.
#[component]
fn Removal(store: Store, frame: Frame, id: u32) -> impl IntoView {
    let sure = RwSignal::new(false);
    let ask = Callback::new(move |()| sure.set(true));
    let keep = Callback::new(move |()| sure.set(false));
    let delete = Callback::new(move |()| {
        frame.go(View::Bots);
        store.delete_group(id);
    });

    view! {
        <Panel
            title="Delete group"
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
            <p>"Its conversation is erased and cannot be recovered. The bots stay."</p>
        </Panel>
    }
}

/// A group, as a card among the bots.
#[component]
pub fn GroupCard(store: Store, frame: Frame, id: u32) -> impl IntoView {
    let title = Signal::derive(move || store.group_name(id));
    let state = Memo::new(move |_| store.read(id, |s| s.state()));
    let open = Callback::new(move |()| frame.open_group(store, id));
    let looks = Signal::derive(move || store.looks(id));

    view! {
        <Panel
            title=title
            subtitle="Group"
            actions=move || view! { <Faces looks=looks large=true /> }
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
            <p class="card__line">{move || store.names(id)}</p>
        </Panel>
    }
}

/// Makes a new group.
#[component]
pub fn NewGroup(store: Store, frame: Frame) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let chosen = RwSignal::new(Vec::<u32>::new());
    let incomplete = Signal::derive(move || !GROUP_SIZE.contains(&chosen.with(Vec::len)));
    let cancel = Callback::new(move |()| frame.go(View::Bots));
    let create = Callback::new(move |()| {
        let id = store.create_group(&name.get_untracked(), chosen.get_untracked());
        frame.open_group(store, id);
    });
    let add_bot = Callback::new(move |()| frame.go(View::NewBot));

    view! {
        <div class="page">
            <PageHead
                title=Signal::stored("New group".to_string())
                subtitle=Signal::stored("Several bots in one conversation".to_string())
            />
            <Panel
                footer=move || view! {
                    <Button label="Cancel" tone=Tone::Quiet size=Size::Small on_press=cancel />
                    <Button
                        label="Create group"
                        tone=Tone::Primary
                        size=Size::Small
                        disabled=incomplete
                        on_press=create
                    />
                }
            >
                <div class="form">
                    <TextField
                        label="Name"
                        value=name
                        placeholder="Lantern release"
                        hint="Leave blank to name it after its bots."
                        autofocus=true
                    />
                    <Members store=store chosen=chosen />
                    <Show when=move || { store.bots.with(Vec::len) < *GROUP_SIZE.start() }>
                        <p>"A group needs two bots."</p>
                        <div class="pointer">
                            <Button label="New bot" size=Size::Small icon=Glyph::Plus on_press=add_bot />
                        </div>
                    </Show>
                </div>
            </Panel>
            <p class="group__more">
                "Pick two to six. Call one with @ and its name, or everyone with @all. Otherwise your primary bot answers."
            </p>
        </div>
    }
}
