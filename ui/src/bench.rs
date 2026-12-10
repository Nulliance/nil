//! The component bench: shows each finished component in every variation.

use leptos::prelude::*;

use crate::{
    components::{
        choices, swatch_choices, Avatar, Bubble, Button, Chip, EmojiPicker, Faces, Glyph, Kbd, Logo, Look,
        LookEditor, Note, Panel, Plan, PlanStep, Progress, Quote, Reaction, Size, State, Status,
        Switch, TextField, Tone, Typing,
    },
    theme::{Appearance, PALETTES, SKINS, THEMES},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Button,
    TextField,
    Panel,
    Parts,
}

const PAGES: [(&str, Page); 4] = [
    ("Button", Page::Button),
    ("Text field", Page::TextField),
    ("Panel", Page::Panel),
    ("Parts", Page::Parts),
];

#[component]
pub fn Bench(
    appearance: Appearance,
    on_back: Callback<()>,
    on_home: Callback<()>,
) -> impl IntoView {
    let page = RwSignal::new(Page::Parts);

    view! {
        <div class="bench">
            <header class="bench__bar">
                <Logo on_press=on_home />
                <nav class="bench__choices" aria-label="Component">{choices(&PAGES, page)}</nav>
                <div class="bench__choices" role="group" aria-label="Mode">
                    {choices(&THEMES, appearance.theme)}
                </div>
                <div class="bench__choices" role="group" aria-label="Skin">
                    {choices(&SKINS, appearance.skin)}
                </div>
                <div class="bench__choices" role="group" aria-label="Color">
                    {swatch_choices(&PALETTES, appearance.palette)}
                </div>
                <Button label="Back to the app" size=Size::Small icon=Glyph::Back on_press=on_back />
            </header>
            <main class="bench__stage">
                {move || match page.get() {
                    Page::Button => view! { <ButtonSheet /> }.into_any(),
                    Page::TextField => view! { <TextFieldSheet /> }.into_any(),
                    Page::Panel => view! { <PanelSheet /> }.into_any(),
                    Page::Parts => view! { <PartsSheet /> }.into_any(),
                }}
            </main>
            <p class="bench__note">"Hover, type, or Tab through."</p>
        </div>
    }
}

const ROWS: [(&str, Tone, Glyph, &str); 4] = [
    ("Primary", Tone::Primary, Glyph::Send, "Send"),
    ("Secondary", Tone::Secondary, Glyph::Attach, "Attach"),
    ("Quiet", Tone::Quiet, Glyph::Close, "Dismiss"),
    ("Working", Tone::Working, Glyph::Stop, "Stop"),
];

#[component]
fn ButtonSheet() -> impl IntoView {
    let rows = ROWS
        .into_iter()
        .map(|(name, tone, glyph, label)| {
            view! {
                <tr>
                    <th scope="row">{name}</th>
                    <td><Button label=label tone=tone /></td>
                    <td><Button label=label tone=tone icon=glyph /></td>
                    <td><Button label=label tone=tone icon=glyph icon_only=true /></td>
                    <td><Button label=label tone=tone icon=glyph size=Size::Small /></td>
                    <td><Button label=label tone=tone icon=glyph disabled=true /></td>
                </tr>
            }
        })
        .collect_view();

    view! {
        <table class="sheet">
            <thead>
                <tr>
                    <td></td>
                    <th scope="col">"Label"</th>
                    <th scope="col">"With icon"</th>
                    <th scope="col">"Icon only"</th>
                    <th scope="col">"Small"</th>
                    <th scope="col">"Unavailable"</th>
                </tr>
            </thead>
            <tbody>{rows}</tbody>
        </table>
    }
}

fn sample_plan() -> Vec<PlanStep> {
    [
        ("Reproduce", Progress::Done),
        ("Edit", Progress::Now),
        ("Verify", Progress::Next),
    ]
    .map(|(title, progress)| PlanStep {
        title: title.into(),
        progress,
    })
    .to_vec()
}

fn reactions() -> Vec<Reaction> {
    [("👍", 2, true), ("🎉", 1, false)]
        .map(|(emoji, count, yours)| Reaction {
            emoji: emoji.into(),
            who: if yours { "You" } else { "Chief" }.into(),
            count,
            yours,
        })
        .to_vec()
}

#[component]
fn PartsSheet() -> impl IntoView {
    let states = [
        ("Idle", State::Idle, "Ready", "local"),
        ("Working", State::Working, "Working", "14 s"),
        ("Waiting", State::Waiting, "Waiting for you", "1 question"),
        ("Fault", State::Fault, "No connection", "localhost:11434"),
    ];
    let rows = states
        .into_iter()
        .map(|(name, state, label, detail)| {
            view! {
                <tr>
                    <th scope="row">{name}</th>
                    <td><Status state=state label=label /></td>
                    <td><Status state=state label=label detail=detail.to_string() /></td>
                    <td><Status state=state label=label framed=true /></td>
                </tr>
            }
        })
        .collect_view();

    view! {
        <table class="sheet">
            <thead>
                <tr>
                    <td></td>
                    <th scope="col">"Status"</th>
                    <th scope="col">"With a reading"</th>
                    <th scope="col">"Framed"</th>
                </tr>
            </thead>
            <tbody>
                {rows}
                <tr>
                    <th scope="row">"Switch"</th>
                    <td><Switch label="Off to start" on=RwSignal::new(false) /></td>
                    <td><Switch label="On to start" on=RwSignal::new(true) /></td>
                    <td><Switch label="Unavailable" on=RwSignal::new(false) disabled=true /></td>
                </tr>
                <tr>
                    <th scope="row">"Chip and key"</th>
                    <td><Chip label="notes.md" icon=Glyph::File /></td>
                    <td><Chip label="tests/sync.rs" icon=Glyph::File on_remove=Callback::new(|()| {}) /></td>
                    <td><Kbd>"Enter"</Kbd></td>
                </tr>
                <tr>
                    <th scope="row">"Avatar"</th>
                    <td><Avatar look=Look::suggested("Chief") /></td>
                    <td><Avatar look=Look::suggested("Engineer") large=true state=State::Working /></td>
                    <td>
                        <Faces
                            looks=vec![Look::suggested("Chief"), Look::suggested("Watch")]
                            large=true
                        />
                    </td>
                </tr>
                <tr>
                    <th scope="row">"Choosing one"</th>
                    <td colspan="3"><LookEditor look=RwSignal::new(Look::suggested("Scribe")) /></td>
                </tr>
                <tr>
                    <th scope="row">"Plan"</th>
                    <td colspan="3"><Plan steps=sample_plan() state=State::Working /></td>
                </tr>
                <tr>
                    <th scope="row">"Message"</th>
                    <td><Bubble text="Yours" mine=true last=true reactions=reactions() /></td>
                    <td>
                        <Bubble
                            text="To a bot, in its color"
                            mine=true
                            last=true
                            tint=Some(Signal::stored(Look::suggested("Archivist")))
                            on_quote=None
                            speaker=None
                        />
                    </td>
                    <td><Typing name="Engineer".to_string() look=None /></td>
                </tr>
                <tr>
                    <th scope="row">"Quote"</th>
                    <td colspan="3"><Quote who="Engineer" text="It’s missing the config key rename." /></td>
                </tr>
                <tr>
                    <th scope="row">"Emoji"</th>
                    <td colspan="3"><EmojiPicker on_pick=Callback::new(|_| {}) /></td>
                </tr>
                <tr>
                    <th scope="row">"Line"</th>
                    <td><Note text="Today 9:30" /></td>
                    <td>
                        <Note
                            text="Remembered · Config keys are written in snake_case."
                            icon=Glyph::Memory
                            on_press=Callback::new(|()| {})
                        />
                    </td>
                    <td><Note text="Forgotten" icon=Glyph::Memory /></td>
                </tr>
            </tbody>
        </table>
    }
}

#[component]
fn PanelSheet() -> impl IntoView {
    let indexing = RwSignal::new(true);
    let local = RwSignal::new(true);
    let choose_local = Callback::new(move |()| local.set(true));
    let choose_remote = Callback::new(move |()| local.set(false));

    view! {
        <div class="panels">
            <Panel title="Today’s chat" subtitle="Started 9:14">
                <p>"Twelve messages so far. They stay on this machine."</p>
            </Panel>
            <Panel
                title="Permissions"
                subtitle="Waiting for your answer"
                actions=|| view! {
                    <Button label="Dismiss" tone=Tone::Quiet size=Size::Small icon=Glyph::Close icon_only=true />
                }
                footer=|| view! {
                    <Button label="Review" tone=Tone::Quiet size=Size::Small />
                    <Button label="Allow" tone=Tone::Primary size=Size::Small />
                }
            >
                <p>"The agent is asking to run commands in this workspace."</p>
            </Panel>
            <Panel
                title="Workspace index"
                subtitle="214 files"
                working=indexing
                footer=move || {
                    if indexing.get() {
                        let stop = Callback::new(move |()| indexing.set(false));
                        view! {
                            <Button label="Stop" tone=Tone::Working size=Size::Small icon=Glyph::Stop on_press=stop />
                        }
                    } else {
                        let start = Callback::new(move |()| indexing.set(true));
                        view! { <Button label="Start" tone=Tone::Secondary size=Size::Small icon=Glyph::Send on_press=start /> }
                    }
                }
            >
                <p>
                    {move || if indexing.get() {
                        "The agent is working through your project so it can search it."
                    } else {
                        "Stopped. Start again to finish reading your project."
                    }}
                </p>
            </Panel>
            <Panel title="Local model" subtitle="Runs on this machine" selected=local on_select=choose_local>
                <p>"Private and available offline. Speed depends on your hardware."</p>
            </Panel>
            <Panel
                title="Remote model"
                subtitle="Runs through a provider"
                selected=Signal::derive(move || !local.get())
                on_select=choose_remote
            >
                <p>"Larger models. What you send leaves this machine."</p>
            </Panel>
            <Panel
                title="Connection failed"
                fault=true
                footer=|| view! { <Button label="Try again" size=Size::Small /> }
            >
                <p>"Nothing answered at localhost:11434. Check that your model server is running."</p>
            </Panel>
        </div>
    }
}

#[component]
fn TextFieldSheet() -> impl IntoView {
    let text = |initial: &str| RwSignal::new(initial.to_string());
    let address = text("localhost:11434");
    let address_error = Signal::derive(move || {
        address.with(|a| {
            let ok = a.starts_with("http://") || a.starts_with("https://");
            (!ok).then(|| "Start the address with http:// or https://".to_string())
        })
    });

    view! {
        <div class="fields">
            <TextField label="Name" value=text("") placeholder="Name this agent" />
            <TextField label="Workspace" value=text("nil agent") clearable=true />
            <TextField
                label="Search"
                value=text("")
                placeholder="Search chats"
                icon=Glyph::Search
                clearable=true
            />
            <TextField
                label="Display name"
                value=text("")
                placeholder="Nil Agent"
                hint="Shown at the top of each chat"
            />
            <TextField label="Model address" value=address error=address_error clearable=true />
            <TextField
                label="Filter"
                value=text("tools")
                icon=Glyph::Search
                size=Size::Small
                clearable=true
            />
            <TextField
                label="Instructions"
                value=text("")
                placeholder="What should it always keep in mind?"
                multiline=true
            />
            <TextField
                label="API key"
                value=text("sk-ant-example-key")
                icon=Glyph::Key
                secret=true
                mono=true
                clearable=true
            />
            <TextField label="Session ID" value=text("7f3a-91c2-0b6e") mono=true read_only=true />
            <TextField label="Model" value=text("") placeholder="No model connected" disabled=true />
        </div>
    }
}
