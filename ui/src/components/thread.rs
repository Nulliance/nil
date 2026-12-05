//! The parts of a conversation. Looks are defined in `thread.css`.

use leptos::prelude::*;

use super::{light::follow_pointer, Button, Chip, Glyph, Icon, Lamp, Markdown, Size, State, Tone};

/// What the person said.
#[component]
pub fn Said(#[prop(into)] text: String, #[prop(optional)] files: Vec<String>) -> impl IntoView {
    view! {
        <div class="said">
            {(!files.is_empty()).then(|| view! {
                <div class="said__files">
                    {files
                        .into_iter()
                        .map(|path| {
                            let label = path
                                .rsplit(['/', '\\'])
                                .next()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&path)
                                .to_string();
                            view! { <Chip label=label icon=Glyph::File /> }
                        })
                        .collect_view()}
                </div>
            })}
            {(!text.is_empty()).then(|| view! { <p class="said__text rimmed">{text}</p> })}
        </div>
    }
}

/// Inline visual style for a streaming token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkStyle {
    Plain,
    Strong,
    Code,
}

/// One arriving streaming piece with its stable key and live inline style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledChunk {
    pub id: u32,
    pub text: String,
    pub style: ChunkStyle,
}

/// A live-streaming reply for chats: chunks arrive in order, each new piece
/// blurs quickly into focus without re-animating what has already landed,
/// and inline `**bold**` / `` `code` `` styles resolve live without raw markers.
#[derive(Clone, Copy)]
pub struct TextStream {
    chunks: RwSignal<Vec<(u32, String)>>,
    streaming: RwSignal<bool>,
    stopped: RwSignal<bool>,
}

impl TextStream {
    pub fn new() -> Self {
        Self {
            chunks: RwSignal::new(Vec::new()),
            streaming: RwSignal::new(true),
            stopped: RwSignal::new(false),
        }
    }

    pub fn push(&self, delta: impl Into<String>) {
        let piece = delta.into();
        if piece.is_empty() {
            return;
        }
        self.chunks.update(|all| {
            let next = all.len() as u32;
            all.push((next, piece));
        });
    }

    pub fn finish(&self) {
        self.streaming.set(false);
    }

    pub fn stop(&self) {
        self.stopped.set(true);
        self.streaming.set(false);
    }

    pub fn is_streaming(&self) -> bool {
        self.streaming.get()
    }

    pub fn is_streaming_untracked(&self) -> bool {
        self.streaming.get_untracked()
    }

    pub fn was_stopped(&self) -> bool {
        self.stopped.get()
    }

    pub fn styled_chunks(&self) -> Vec<StyledChunk> {
        self.chunks.with(|all| style_streaming_chunks(all))
    }

    pub fn text(&self) -> String {
        self.chunks
            .with(|all| all.iter().map(|(_, s)| s.as_str()).collect())
    }

    /// Splits text into smooth 2-4 character pieces for token-style streaming.
    pub fn split_tokens(text: &str) -> Vec<String> {
        let mut pieces = Vec::new();
        let mut current = String::new();
        let mut count = 0usize;

        for ch in text.chars() {
            current.push(ch);
            count += 1;
            let break_after = ch == '\n'
                || (ch.is_whitespace() && count >= 2)
                || (matches!(ch, '.' | ',' | ';' | ':' | '!' | '?') && count >= 2)
                || count >= 3;
            if break_after {
                pieces.push(std::mem::take(&mut current));
                count = 0;
            }
        }
        if !current.is_empty() {
            pieces.push(current);
        }
        pieces
    }
}

/// Live-updating reasoning trace emitted by models with extended thinking.
#[derive(Clone, Copy)]
pub struct ThinkingStream {
    text: RwSignal<String>,
    active: RwSignal<bool>,
    elapsed_ms: RwSignal<Option<u64>>,
}

impl ThinkingStream {
    pub fn new() -> Self {
        Self {
            text: RwSignal::new(String::new()),
            active: RwSignal::new(true),
            elapsed_ms: RwSignal::new(None),
        }
    }

    pub fn push(&self, delta: impl Into<String>) {
        let chunk = delta.into();
        if !chunk.is_empty() {
            self.text.update(|all| all.push_str(&chunk));
        }
    }

    pub fn finish(&self, elapsed_ms: Option<u64>) {
        self.active.set(false);
        if elapsed_ms.is_some() {
            self.elapsed_ms.set(elapsed_ms);
        }
    }

    pub fn stop(&self) {
        self.active.set(false);
    }

    pub fn is_active(&self) -> bool {
        self.active.get()
    }

    pub fn content(&self) -> String {
        self.text.get()
    }

    pub fn elapsed(&self) -> Option<u64> {
        self.elapsed_ms.get()
    }
}

/// Collapsible reasoning trace: live while thinking, tucked away cleanly once finished.
#[component]
pub fn Thinking(block: ThinkingStream) -> impl IntoView {
    let open = RwSignal::new(false);
    let state = Signal::derive(move || {
        if block.is_active() {
            State::Working
        } else {
            State::Idle
        }
    });
    let title = Signal::derive(move || {
        if block.is_active() {
            "Thinking…".to_string()
        } else if let Some(ms) = block.elapsed() {
            format!("Thought for {:.1}s", ms as f64 / 1000.0)
        } else {
            "Reasoning".to_string()
        }
    });
    let has_text = Signal::derive(move || !block.content().trim().is_empty());

    view! {
        <div
            class="thinking rimmed spotted"
            class:is-open=move || open.get()
            on:pointermove=follow_pointer
        >
            <button
                type="button"
                class="step__line"
                disabled=move || !has_text.get()
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|v| *v = !*v)
            >
                <Lamp state=state />
                <span class="step__title">{move || title.get()}</span>
                <span class="step__detail">
                    {move || if open.get() { "Hide" } else { "Show" }}
                </span>
                <span class="step__more">
                    <Icon glyph=Glyph::Chevron />
                </span>
            </button>
            <Show when=move || open.get() && has_text.get()>
                <div class="thinking__body">
                    <p>{move || block.content()}</p>
                </div>
            </Show>
        </div>
    }
}

/// Walks streaming chunks in order, resolving inline `**bold**` and `` `code` ``
/// markers cleanly across chunk boundaries while keeping stable keys per chunk so
/// only newly arriving tokens run the blur-in animation.
pub fn style_streaming_chunks(chunks: &[(u32, String)]) -> Vec<StyledChunk> {
    let mut out = Vec::with_capacity(chunks.len());
    let mut in_bold = false;
    let mut in_code = false;
    let mut in_fence = false;
    let mut pending_star = false;
    let mut backtick_run = 0usize;

    for &(base_id, ref raw) in chunks {
        let mut buf = String::new();
        let mut buf_style = if in_code || in_fence {
            ChunkStyle::Code
        } else if in_bold {
            ChunkStyle::Strong
        } else {
            ChunkStyle::Plain
        };

        let flush = |buf: &mut String,
                     style: ChunkStyle,
                     out: &mut Vec<StyledChunk>,
                     seq: &mut u32| {
            if !buf.is_empty() {
                // Stable key per sub-span derived from base chunk id + sub-index
                let key = base_id.saturating_mul(8).saturating_add(*seq);
                *seq += 1;
                out.push(StyledChunk {
                    id: key,
                    text: std::mem::take(buf),
                    style,
                });
            }
        };

        let mut seq = 0u32;
        for ch in raw.chars() {
            if ch == '`' {
                if pending_star {
                    buf.push('*');
                    pending_star = false;
                }
                backtick_run += 1;
                if backtick_run == 3 {
                    flush(&mut buf, buf_style, &mut out, &mut seq);
                    in_fence = !in_fence;
                    in_code = false;
                    backtick_run = 0;
                    buf_style = if in_fence {
                        ChunkStyle::Code
                    } else if in_bold {
                        ChunkStyle::Strong
                    } else {
                        ChunkStyle::Plain
                    };
                }
                continue;
            }

            if backtick_run > 0 {
                if backtick_run == 1 && !in_fence {
                    flush(&mut buf, buf_style, &mut out, &mut seq);
                    in_code = !in_code;
                    buf_style = if in_code {
                        ChunkStyle::Code
                    } else if in_bold {
                        ChunkStyle::Strong
                    } else {
                        ChunkStyle::Plain
                    };
                } else {
                    for _ in 0..backtick_run {
                        buf.push('`');
                    }
                }
                backtick_run = 0;
            }

            if !in_code && !in_fence && ch == '*' {
                if pending_star {
                    flush(&mut buf, buf_style, &mut out, &mut seq);
                    in_bold = !in_bold;
                    pending_star = false;
                    buf_style = if in_bold {
                        ChunkStyle::Strong
                    } else {
                        ChunkStyle::Plain
                    };
                } else {
                    pending_star = true;
                }
                continue;
            }

            if pending_star {
                buf.push('*');
                pending_star = false;
            }

            buf.push(ch);
        }

        flush(&mut buf, buf_style, &mut out, &mut seq);
    }

    out
}

/// What the agent is actively streaming in a chat. Arriving tokens blur smoothly
/// into focus with live inline formatting, then hand off to full Markdown once finished.
#[component]
pub fn StreamingReply(
    stream: TextStream,
    /// Who is speaking, where it is not the agent itself.
    #[prop(into, optional)]
    by: String,
) -> impl IntoView {
    let by = if by.is_empty() {
        "Null Agent".into()
    } else {
        by
    };

    view! {
        <div class="reply" class:is-streaming=move || stream.is_streaming()>
            <span class="reply__name">
                <span>{by}</span>
                <Show when=move || stream.was_stopped()>
                    <span class="reply__stopped">"· Stopped"</span>
                </Show>
            </span>
            {move || {
                if stream.is_streaming() {
                    view! {
                        <p class="reply__stream">
                            <For
                                each=move || stream.styled_chunks()
                                key=|chunk| chunk.id
                                let:chunk
                            >
                                {match chunk.style {
                                    ChunkStyle::Plain => {
                                        view! { <span class="reply__chunk">{chunk.text}</span> }.into_any()
                                    }
                                    ChunkStyle::Strong => {
                                        view! { <strong class="reply__chunk">{chunk.text}</strong> }.into_any()
                                    }
                                    ChunkStyle::Code => {
                                        view! { <code class="md__code reply__chunk">{chunk.text}</code> }.into_any()
                                    }
                                }}
                            </For>
                        </p>
                    }
                    .into_any()
                } else {
                    view! { <Markdown text=stream.text() /> }.into_any()
                }
            }}
        </div>
    }
}

/// What the agent said. No surface: it is the ground the work happens on.
#[component]
pub fn Reply(
    #[prop(into)] text: String,
    /// Who is speaking, where it is not the agent itself.
    #[prop(into, optional)]
    by: String,
) -> impl IntoView {
    let by = if by.is_empty() {
        "Null Agent".into()
    } else {
        by
    };

    view! {
        <div class="reply">
            <span class="reply__name">{by}</span>
            <Markdown text=text />
        </div>
    }
}

/// One thing the agent did, or is doing.
#[derive(Clone, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    pub detail: String,
    pub state: State,
    /// Structured command or arguments passed into the tool call.
    pub input: String,
    /// What it printed, shown on request.
    pub output: String,
}

#[component]
fn StepLine(step: Step) -> impl IntoView {
    let open = RwSignal::new(false);
    let Step {
        title,
        detail,
        state,
        input,
        output,
    } = step;
    let has_input = !input.is_empty();
    let has_output = !output.is_empty();
    let expandable = has_input || has_output;

    view! {
        <li class="step" class:is-open=move || open.get()>
            <button
                type="button"
                class="step__line"
                disabled=!expandable
                aria-expanded=move || expandable.then(|| open.get().to_string())
                on:click=move |_| open.update(|open| *open = !*open)
            >
                <Lamp state=state />
                <span class="step__title">{title}</span>
                <span class="step__detail">{detail}</span>
                <span class="step__more">
                    {expandable.then(|| view! { <Icon glyph=Glyph::Chevron /> })}
                </span>
            </button>
            {expandable.then(|| view! {
                <Show when=move || open.get()>
                    <div class="step__body">
                        {has_input.then(|| view! {
                            <div class="step__section">
                                <span class="step__label">"Input"</span>
                                <pre class="step__output">{input.clone()}</pre>
                            </div>
                        })}
                        {has_output.then(|| view! {
                            <div class="step__section">
                                {has_input.then(|| view! { <span class="step__label">"Output"</span> })}
                                <pre class="step__output">{output.clone()}</pre>
                            </div>
                        })}
                    </div>
                </Show>
            })}
        </li>
    }
}

/// The agent's activity, in order.
#[component]
pub fn Steps(steps: Vec<Step>) -> impl IntoView {
    view! {
        <ol class="steps rimmed spotted" aria-label="Activity" on:pointermove=follow_pointer>
            {steps.into_iter().map(|step| view! { <StepLine step=step /> }).collect_view()}
        </ol>
    }
}

/// Lines taken out of a file and lines put in, with an optional two-press Revert action.
#[component]
pub fn Change(
    #[prop(into)] file: String,
    removed: Vec<String>,
    added: Vec<String>,
    #[prop(optional)] reverted: bool,
    #[prop(optional)] on_revert: Option<Callback<()>>,
) -> impl IntoView {
    let sure = RwSignal::new(false);
    let lines = |lines: Vec<String>, class: &'static str, sign: &'static str| {
        lines
            .into_iter()
            .map(|line| {
                view! {
                    <div class=class>
                        <span class="change__sign">{sign}</span>
                        <code>{line}</code>
                    </div>
                }
            })
            .collect_view()
    };

    view! {
        <figure class="change rimmed spotted" class:is-reverted=reverted on:pointermove=follow_pointer>
            <figcaption class="change__file">
                <Icon glyph=Glyph::File />
                <span class="change__name">{file}</span>
                {if reverted {
                    view! { <span class="change__badge">"Reverted"</span> }.into_any()
                } else if let Some(revert) = on_revert {
                    view! {
                        <span class="change__actions">
                            {move || {
                                if sure.get() {
                                    view! {
                                        <Button
                                            label="Keep"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| sure.set(false))
                                        />
                                        <Button
                                            label="Revert"
                                            size=Size::Small
                                            on_press=revert
                                        />
                                    }
                                    .into_any()
                                } else {
                                    view! {
                                        <Button
                                            label="Revert…"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| sure.set(true))
                                        />
                                    }
                                    .into_any()
                                }
                            }}
                        </span>
                    }
                    .into_any()
                } else {
                    ().into_any()
                }}
            </figcaption>
            <div class="change__lines">
                {lines(removed, "change__line change__line--removed", "−")}
                {lines(added, "change__line change__line--added", "+")}
            </div>
        </figure>
    }
}

#[cfg(test)]
mod tests {
    use super::{style_streaming_chunks, ChunkStyle, TextStream};

    #[test]
    fn split_tokens_preserves_text_and_unicode() {
        let sample = "Streaming with Claude Sonnet 5.5 — ready.\nSecond line, intact.";
        let pieces = TextStream::split_tokens(sample);
        assert!(pieces.len() > 10);
        assert_eq!(pieces.concat(), sample);
        assert!(pieces.iter().all(|p| p.chars().count() <= 3));
    }

    #[test]
    fn style_streaming_chunks_resolves_bold_and_code_across_boundaries() {
        let raw = "Streaming with **Qwen4 35B** and `cargo test`.";
        let chunks: Vec<(u32, String)> = TextStream::split_tokens(raw)
            .into_iter()
            .enumerate()
            .map(|(i, s)| (i as u32, s))
            .collect();
        let styled = style_streaming_chunks(&chunks);
        let combined: String = styled.iter().map(|c| c.text.as_str()).collect();
        let bold: String = styled
            .iter()
            .filter(|c| c.style == ChunkStyle::Strong)
            .map(|c| c.text.as_str())
            .collect();
        let code: String = styled
            .iter()
            .filter(|c| c.style == ChunkStyle::Code)
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(combined, "Streaming with Qwen4 35B and cargo test.");
        assert_eq!(bold, "Qwen4 35B");
        assert_eq!(code, "cargo test");
    }
}
