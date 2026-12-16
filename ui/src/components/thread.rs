//! The parts of a conversation. Looks are defined in `thread.css`.

use leptos::{leptos_dom::helpers::set_timeout, prelude::*};

use super::{light::follow_pointer, Button, Disclose, Chip, Glyph, Icon, Lamp, Markdown, Size, State, Tone};

/// What the person said.
#[component]
pub fn Said(
    #[prop(into)] text: String,
    #[prop(optional)] files: Vec<String>,
    #[prop(optional)] on_show_files: Option<Callback<()>>,
) -> impl IntoView {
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
                            match on_show_files {
                                Some(open) => view! {
                                    <Button label=label size=Size::Small icon=Glyph::File tone=Tone::Quiet on_press=open />
                                }.into_any(),
                                None => view! { <Chip label=label icon=Glyph::File /> }.into_any(),
                            }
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
///
/// Models send text in uneven bursts, so what arrives waits in a short queue
/// and is let out a few characters each frame, faster the more is waiting. The
/// words then come in at an even pace and never fall far behind.
#[derive(Clone, Copy)]
pub struct TextStream {
    settled_blocks: RwSignal<Vec<(usize, String)>>,
    tail_chunks: RwSignal<Vec<(u32, String)>>,
    streaming: RwSignal<bool>,
    stopped: RwSignal<bool>,
    pace: StoredValue<Pace>,
}

/// Text waiting to be shown, incremental streaming state, and completion callbacks.
#[derive(Default)]
struct Pace {
    waiting: String,
    waiting_head: usize,
    waiting_chars: usize,
    /// Full shown text accumulated so far (for O(1) `text()`).
    shown_text: String,
    /// Only the unsettled tail block currently being written (for O(1) amortized boundary checks).
    tail_buf: String,
    settled_offset: usize,
    next_chunk_id: u32,
    /// Characters that may be let out, built up over time.
    budget: f64,
    /// When the queue was last let out from (milliseconds).
    last: f64,
    running: bool,
    done: bool,
    then: Vec<Box<dyn FnOnce() + Send + Sync>>,
}

/// The slowest the queue is let out, in characters a second.
const PACE_FLOOR: f64 = 60.0;
/// However much is waiting, it is all shown within about this many seconds.
const PACE_CATCH_UP: f64 = 0.35;

impl TextStream {
    pub fn new() -> Self {
        Self {
            settled_blocks: RwSignal::new(Vec::new()),
            tail_chunks: RwSignal::new(Vec::new()),
            streaming: RwSignal::new(true),
            stopped: RwSignal::new(false),
            pace: StoredValue::new(Pace::default()),
        }
    }

    pub fn push(&self, delta: impl Into<String>) {
        let piece = delta.into();
        if piece.is_empty() {
            return;
        }
        let added_chars = piece.chars().count();
        let start = self
            .pace
            .try_update_value(|pace| {
                pace.waiting.push_str(&piece);
                pace.waiting_chars += added_chars;
                !std::mem::replace(&mut pace.running, true)
            })
            .unwrap_or(false);
        if start {
            self.pace.update_value(|pace| pace.last = now_ms());
            self.next_frame();
        }
    }

    /// Ends the stream once everything that arrived has been shown.
    pub fn finish(&self) {
        self.finish_then(|| {});
    }

    /// Ends the stream once everything that arrived has been shown, then runs
    /// `then` (as when the finished reply takes the stream's place).
    pub fn finish_then(&self, then: impl FnOnce() + Send + Sync + 'static) {
        // Resting with a word half-arrived: what is left can now all go out
        let wake = self.pace.try_update_value(|pace| {
            pace.done = true;
            pace.then.push(Box::new(then));
            let empty = pace.waiting_head >= pace.waiting.len();
            if pace.running || empty {
                return Some(pace.running);
            }
            pace.running = true;
            pace.last = now_ms();
            None
        });
        match wake {
            Some(Some(false)) | None => self.settle(),
            Some(Some(true)) => {}
            Some(None) => self.next_frame(),
        }
    }

    /// Stops at once: whatever has arrived is shown, and nothing more comes.
    pub fn stop(&self) {
        let rest = self
            .pace
            .try_update_value(|pace| {
                pace.done = true;
                pace.running = false;
                let tail = pace.waiting[pace.waiting_head..].to_string();
                pace.waiting.clear();
                pace.waiting_head = 0;
                pace.waiting_chars = 0;
                tail
            })
            .unwrap_or_default();
        self.show(rest);
        self.stopped.set(true);
        self.settle();
    }

    fn settle(&self) {
        self.streaming.try_set(false);
        let then = self
            .pace
            .try_update_value(|pace| std::mem::take(&mut pace.then))
            .unwrap_or_default();
        if then.is_empty() {
            return;
        }
        // Never inside the change that finished the stream, which may still
        // hold what these go on to change
        set_timeout(
            move || {
                for run in then {
                    run();
                }
            },
            std::time::Duration::ZERO,
        );
    }

    fn show(&self, text: String) {
        if text.is_empty() {
            return;
        }
        let has_newline = text.contains('\n');
        let Some((chunk_id, newly_settled, trim_boundary)) = self.pace.try_update_value(|pace| {
            let id = pace.next_chunk_id;
            pace.next_chunk_id = pace.next_chunk_id.wrapping_add(1);
            pace.shown_text.push_str(&text);
            pace.tail_buf.push_str(&text);

            if has_newline {
                let boundary = settled_boundary(&pace.tail_buf);
                if boundary > 0 {
                    let base = pace.settled_offset;
                    let blocks: Vec<(usize, String)> = settled_blocks(&pace.tail_buf[..boundary])
                        .into_iter()
                        .map(|(s, b)| (base + s, b))
                        .collect();
                    pace.settled_offset += boundary;
                    pace.tail_buf.drain(..boundary);
                    return (id, blocks, boundary);
                }
            }
            (id, Vec::new(), 0)
        }) else {
            return;
        };

        if !newly_settled.is_empty() {
            self.settled_blocks.try_update(|all| all.extend(newly_settled));
        }
        self.tail_chunks.try_update(|tail| {
            tail.push((chunk_id, text));
            if trim_boundary > 0 {
                let mut kept = Vec::new();
                let mut at = 0usize;
                for (id, piece) in tail.drain(..) {
                    let end = at + piece.len();
                    if end > trim_boundary {
                        let from = trim_boundary.saturating_sub(at);
                        kept.push((id, piece[from..].to_string()));
                    }
                    at = end;
                }
                *tail = kept;
            }
        });
    }

    fn next_frame(self) {
        // A hidden window draws no frames, so it is let out on a timer instead
        if document().hidden() {
            set_timeout(move || self.tick(), std::time::Duration::from_millis(100));
        } else {
            request_animation_frame(move || self.tick());
        }
    }

    /// Lets out what this frame may show, ending on a piece boundary.
    fn tick(self) {
        let now = now_ms();
        let Some((out, more, drained)) = self.pace.try_update_value(|pace| {
            let seconds = ((now - pace.last) / 1000.0).clamp(0.0, 1.0);
            pace.last = now;
            let waiting = pace.waiting_chars as f64;
            let rate = (waiting / PACE_CATCH_UP).max(PACE_FLOOR);
            pace.budget = (pace.budget + rate * seconds).min(waiting);
            let slice = &pace.waiting[pace.waiting_head..];
            let mut cut = 0usize;
            let mut taken_chars = 0usize;
            while let Some(len) = next_piece(&slice[cut..], pace.done) {
                let chars = slice[cut..cut + len].chars().count();
                if chars as f64 > pace.budget {
                    break;
                }
                pace.budget -= chars as f64;
                cut += len;
                taken_chars += chars;
            }
            let out = if cut > 0 {
                let s = slice[..cut].to_string();
                pace.waiting_head += cut;
                pace.waiting_chars = pace.waiting_chars.saturating_sub(taken_chars);
                if pace.waiting_head >= pace.waiting.len() {
                    pace.waiting.clear();
                    pace.waiting_head = 0;
                    pace.waiting_chars = 0;
                    pace.budget = 0.0;
                } else if pace.waiting_head > 4096 {
                    pace.waiting.drain(..pace.waiting_head);
                    pace.waiting_head = 0;
                }
                s
            } else {
                String::new()
            };
            let rest = &pace.waiting[pace.waiting_head..];
            let more = next_piece(rest, pace.done).is_some();
            let drained = pace.done && rest.is_empty();
            pace.running = more;
            (out, more, drained)
        }) else {
            return;
        };
        self.show(out);
        if more {
            self.next_frame();
        } else if drained {
            self.settle();
        }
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

    /// Everything that has arrived, shown yet or not.
    pub fn text(&self) -> String {
        self.pace
            .try_with_value(|pace| {
                let mut text = pace.shown_text.clone();
                if pace.waiting_head < pace.waiting.len() {
                    text.push_str(&pace.waiting[pace.waiting_head..]);
                }
                text
            })
            .unwrap_or_default()
    }

    /// Splits text into smooth 2-4 character pieces for token-style streaming.
    pub fn split_tokens(text: &str) -> Vec<String> {
        let mut pieces = Vec::new();
        let mut rest = text;
        while let Some(len) = next_piece(rest, true) {
            pieces.push(rest[..len].to_string());
            rest = &rest[len..];
        }
        pieces
    }
}

/// The length in bytes of the first 1-3 character piece of `text`, cut after a
/// line break, a space or a stop. Without such an end the piece is only taken
/// when `last` says nothing more will follow it.
fn next_piece(text: &str, last: bool) -> Option<usize> {
    let mut count = 0usize;
    for (at, ch) in text.char_indices() {
        count += 1;
        let ends = ch == '\n'
            || (ch.is_whitespace() && count >= 2)
            || (matches!(ch, '.' | ',' | ';' | ':' | '!' | '?') && count >= 2)
            || count >= 3;
        if ends {
            return Some(at + ch.len_utf8());
        }
    }
    (last && !text.is_empty()).then_some(text.len())
}

fn now_ms() -> f64 {
    web_sys::js_sys::Date::now()
}

/// Live-updating reasoning trace emitted by models with extended thinking.
#[derive(Clone, Copy)]
pub struct ThinkingStream {
    text: RwSignal<String>,
    has_text: RwSignal<bool>,
    active: RwSignal<bool>,
    elapsed_ms: RwSignal<Option<u64>>,
}

impl ThinkingStream {
    pub fn new() -> Self {
        Self {
            text: RwSignal::new(String::new()),
            has_text: RwSignal::new(false),
            active: RwSignal::new(true),
            elapsed_ms: RwSignal::new(None),
        }
    }

    pub fn push(&self, delta: impl Into<String>) {
        let chunk = delta.into();
        if !chunk.is_empty() {
            if !self.has_text.get_untracked() && !chunk.trim().is_empty() {
                self.has_text.set(true);
            }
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

    pub fn has_text(&self) -> bool {
        self.has_text.get()
    }

    pub fn content(&self) -> String {
        self.text.get()
    }

    pub fn elapsed(&self) -> Option<u64> {
        self.elapsed_ms.get()
    }
}

/// Whether a thought is still going.
fn thought_state(block: ThinkingStream) -> Signal<State> {
    Signal::derive(move || {
        if block.is_active() {
            State::Working
        } else {
            State::Idle
        }
    })
}

/// "Thinking…" while it goes, then how long it took.
fn thought_title(block: ThinkingStream) -> String {
    if block.is_active() {
        "Thinking…".to_string()
    } else if let Some(ms) = block.elapsed() {
        format!("Thought for {:.1}s", ms as f64 / 1000.0)
    } else {
        "Reasoning".to_string()
    }
}

/// Collapsible reasoning trace: live while thinking, tucked away cleanly once finished.
#[component]
pub fn Thinking(block: ThinkingStream) -> impl IntoView {
    let open = RwSignal::new(false);
    let has_text = Signal::derive(move || block.has_text());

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
                <Lamp state=thought_state(block) />
                <span class="step__title">{move || thought_title(block)}</span>
                <span class="step__detail">
                    {move || if open.get() { "Hide" } else { "Show" }}
                </span>
                <span class="step__more">
                    <Icon glyph=Glyph::Chevron />
                </span>
            </button>
            <Disclose when=Signal::derive(move || open.get() && has_text.get())>
                <div class="thinking__body">
                    <p>{move || block.content()}</p>
                </div>
            </Disclose>
        </div>
    }
}

/// The thought before the first word of it has come: the same line a thought
/// starts as, so the real one takes its place without a change.
#[component]
pub fn ThinkingSoon() -> impl IntoView {
    view! {
        <div class="thinking thinking--soon rimmed spotted" on:pointermove=follow_pointer>
            <button type="button" class="step__line" disabled=true aria-expanded="false">
                <Lamp state=State::Working />
                <span class="step__title">"Thinking…"</span>
                <span class="step__detail">"Show"</span>
                <span class="step__more">
                    <Icon glyph=Glyph::Chevron />
                </span>
            </button>
        </div>
    }
}

/// A thought as one line among the steps of a group.
#[component]
fn ThoughtLine(block: ThinkingStream) -> impl IntoView {
    let open = RwSignal::new(false);
    let has_text = Signal::derive(move || block.has_text());

    view! {
        <li class="step" class:is-open=move || open.get()>
            <button
                type="button"
                class="step__line"
                disabled=move || !has_text.get()
                aria-expanded=move || has_text.get().then(|| open.get().to_string())
                on:click=move |_| open.update(|v| *v = !*v)
            >
                <Lamp state=thought_state(block) />
                <span class="step__title">{move || thought_title(block)}</span>
                <span class="step__detail">
                    {move || if open.get() { "Hide" } else { "Show" }}
                </span>
                <span class="step__more">
                    {move || has_text.get().then(|| view! { <Icon glyph=Glyph::Chevron /> })}
                </span>
            </button>
            <Disclose when=Signal::derive(move || open.get() && has_text.get())>
                <div class="thinking__body">
                    <p>{move || block.content()}</p>
                </div>
            </Disclose>
        </li>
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

        let flush =
            |buf: &mut String, style: ChunkStyle, out: &mut Vec<StyledChunk>, seq: &mut u32| {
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

/// Where the complete blocks of `text` end: after the last blank line, or the
/// last closing code fence, that is not inside a code block. Only whole lines
/// count, so a block still being written is never cut.
pub fn settled_boundary(text: &str) -> usize {
    let mut in_fence = false;
    let mut boundary = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if !line.ends_with('\n') {
            break;
        }
        offset += line.len();
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            if !in_fence {
                boundary = offset;
            }
        } else if !in_fence && trimmed.is_empty() {
            boundary = offset;
        }
    }
    boundary
}

/// The settled text cut into its blocks, each with the place it starts. Text
/// only grows, so a block keeps its start, and its key, for the whole reply.
pub fn settled_blocks(text: &str) -> Vec<(usize, String)> {
    let mut blocks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = start + settled_boundary_after(&text[start..]);
        if end == start {
            break;
        }
        let block = &text[start..end];
        if !block.trim().is_empty() {
            blocks.push((start, block.to_string()));
        }
        start = end;
    }
    blocks
}

/// Where the first finished block of `text` ends: after its first blank line,
/// or after a closing code fence, whichever comes first.
fn settled_boundary_after(text: &str) -> usize {
    let mut in_fence = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if !line.ends_with('\n') {
            break;
        }
        offset += line.len();
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            if !in_fence {
                return offset;
            }
        } else if !in_fence && trimmed.is_empty() {
            return offset;
        }
    }
    0
}

/// Splits streamed chunks into the settled text and the chunks after it. A
/// chunk that straddles the boundary keeps its id for the part after it.
#[allow(dead_code)]
pub fn split_settled(chunks: &[(u32, String)]) -> (String, Vec<(u32, String)>) {
    let text: String = chunks.iter().map(|(_, piece)| piece.as_str()).collect();
    let boundary = settled_boundary(&text);
    let mut tail = Vec::new();
    let mut at = 0;
    for (id, piece) in chunks {
        let end = at + piece.len();
        if end > boundary {
            let from = boundary.saturating_sub(at);
            tail.push((*id, piece[from..].to_string()));
        }
        at = end;
    }
    (text[..boundary].to_string(), tail)
}

/// Whether a block being written is one that only reads right once laid out:
/// a table, list, heading, quote or code block.
fn is_structured_block(text: &str) -> bool {
    let t = text.trim_start();
    let ordered = {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        digits > 0 && t[digits..].starts_with(". ")
    };
    t.starts_with('|')
        || t.starts_with('#')
        || t.starts_with("```")
        || t.starts_with('>')
        || t.starts_with("- ")
        || t.starts_with("* ")
        || t.starts_with("+ ")
        || ordered
}

/// Text that is still arriving. Complete blocks are laid out as Markdown at
/// once, so tables, lists and headings show properly while the reply streams.
/// The block being written blurs in token by token, unless it is a table, list,
/// heading, quote or code block, which is laid out as it grows.
#[component]
pub fn StreamingText(stream: TextStream) -> impl IntoView {
    let tail_text = Memo::new(move |_| {
        stream.tail_chunks.with(|tail| {
            let total: usize = tail.iter().map(|(_, p)| p.len()).sum();
            let mut out = String::with_capacity(total);
            for (_, p) in tail {
                out.push_str(p);
            }
            out
        })
    });
    let structured = Memo::new(move |_| tail_text.with(|t| is_structured_block(t)));

    // Throttle structured block Markdown re-renders (~64ms) so streaming a large
    // code block or table doesn't re-highlight 60 times/sec while staying crisp.
    let throttled_tail = RwSignal::new(String::new());
    let last_paint = StoredValue::new(0.0f64);
    let pending_timer = StoredValue::new(None::<TimeoutHandle>);
    Effect::new(move |_| {
        if !structured.get() {
            return;
        }
        let text = tail_text.get();
        let now = now_ms();
        if now - last_paint.get_value() >= 64.0 || !stream.is_streaming_untracked() {
            if let Some(h) = pending_timer.try_update_value(Option::take).flatten() {
                h.clear();
            }
            last_paint.set_value(now);
            throttled_tail.set(text);
        } else if pending_timer.with_value(Option::is_none) {
            let delay = (64.0 - (now - last_paint.get_value())).max(16.0) as u64;
            if let Ok(h) = leptos::leptos_dom::helpers::set_timeout_with_handle(
                move || {
                    let _ = pending_timer.try_set_value(None);
                    let _ = last_paint.try_set_value(now_ms());
                    if let Some(latest) = tail_text.try_get_untracked() {
                        let _ = throttled_tail.try_set(latest);
                    }
                },
                std::time::Duration::from_millis(delay),
            ) {
                let _ = pending_timer.try_set_value(Some(h));
            }
        }
    });

    view! {
        <div class="stream">
            // Each finished block is appended incrementally; zero rescanning per frame
            <For
                each=move || stream.settled_blocks.get()
                key=|(start, _)| *start
                let:block
            >
                <Markdown text=block.1 />
            </For>
            {move || {
                if structured.get() {
                    view! { <Markdown text=throttled_tail.get() /> }.into_any()
                } else {
                    view! {
                        <p class="reply__stream">
                            <For
                                each=move || stream.tail_chunks.with(|tail| style_streaming_chunks(tail))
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
                }
            }}
        </div>
    }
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
        "Nil Agent".into()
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
                    view! { <StreamingText stream=stream /> }.into_any()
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
        "Nil Agent".into()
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
    /// The tool that ran, such as `run_command` or `web_search`. Empty where
    /// it is not known.
    pub tool: String,
}

impl Step {
    /// Whether this is a command whose printed output belongs in the Output
    /// tab. Web searches, page fetches and file reads are not.
    pub fn prints(&self) -> bool {
        if self.tool.is_empty() {
            self.title.starts_with("Run ")
        } else {
            self.tool == "run_command"
        }
    }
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
        ..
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
                <Disclose when=open>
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
                </Disclose>
            })}
        </li>
    }
}

thread_local! {
    /// The step groups opened by hand, by entry. A group is drawn afresh each
    /// time one of its steps changes, so whether it is open is kept here.
    static OPEN_STEPS: std::cell::RefCell<std::collections::HashSet<u32>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// What a step does, without what it does it to: "Search web" from
/// "Search web · Grok news", "Fetch" from "Fetch https://…".
fn step_kind(title: &str) -> &str {
    match title.split_once(" · ") {
        Some((kind, _)) => kind,
        None => title.split_whitespace().next().unwrap_or(title),
    }
}

/// One line for a group of steps: each kind of step once, with how many.
fn steps_summary(steps: &[Step]) -> String {
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for step in steps {
        let kind = step_kind(&step.title);
        match kinds.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((kind, 1)),
        }
    }
    kinds
        .into_iter()
        .map(|(kind, n)| {
            if n > 1 {
                format!("{kind} ×{n}")
            } else {
                kind.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// One thing done on the way to a reply: a step, or a thought.
#[derive(Clone)]
pub enum Act {
    Step(Step),
    Thought(ThinkingStream),
}

/// The agent's steps, in order. More than one is folded into a single line.
#[component]
pub fn Steps(
    steps: Vec<Step>,
    /// The entry these steps belong to, so the group stays open or closed when
    /// it is drawn again.
    #[prop(optional_no_strip)]
    entry: Option<u32>,
) -> impl IntoView {
    view! { <Activity acts=steps.into_iter().map(Act::Step).collect() entry=entry /> }
}

/// What the group says it holds: "3 steps", or "2 thoughts" where it is only
/// thinking.
fn acts_count(steps: usize, thoughts: usize) -> String {
    let (n, one, many) = if steps > 0 {
        (steps, "step", "steps")
    } else {
        (thoughts, "thought", "thoughts")
    };
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The agent's activity, steps and thoughts, in order. More than one thing is
/// folded into a single line, like a finished thought: it names what is going
/// on now, or once done, what was done. Opening it lists everything.
#[component]
pub fn Activity(
    acts: Vec<Act>,
    /// The first entry this activity belongs to, so the group stays open or
    /// closed when it is drawn again.
    #[prop(optional_no_strip)]
    entry: Option<u32>,
) -> impl IntoView {
    if acts.len() <= 1 {
        return match acts.into_iter().next() {
            Some(Act::Thought(block)) => view! { <Thinking block=block /> }.into_any(),
            step => view! {
                <ol class="steps rimmed spotted" aria-label="Activity" on:pointermove=follow_pointer>
                    {step.map(|step| match step {
                        Act::Step(step) => view! { <StepLine step=step /> }.into_any(),
                        Act::Thought(block) => view! { <ThoughtLine block=block /> }.into_any(),
                    })}
                </ol>
            }
            .into_any(),
        };
    }

    let was_open = entry.is_some_and(|id| OPEN_STEPS.with(|open| open.borrow().contains(&id)));
    let open = RwSignal::new(was_open);
    let toggle = move |_| {
        open.update(|v| *v = !*v);
        if let Some(id) = entry {
            let now = open.get_untracked();
            OPEN_STEPS.with(|all| {
                let mut all = all.borrow_mut();
                if now {
                    all.insert(id);
                } else {
                    all.remove(&id);
                }
            });
        }
    };

    let steps: Vec<Step> = acts
        .iter()
        .filter_map(|act| match act {
            Act::Step(step) => Some(step.clone()),
            Act::Thought(_) => None,
        })
        .collect();
    let thoughts: Vec<ThinkingStream> = acts
        .iter()
        .filter_map(|act| match act {
            Act::Thought(block) => Some(*block),
            Act::Step(_) => None,
        })
        .collect();
    let running = steps
        .iter()
        .rev()
        .find(|s| s.state == State::Working)
        .map(|s| s.title.clone());
    let fault = steps.iter().any(|s| s.state == State::Fault);
    let summary = if steps.is_empty() {
        "Thought".to_string()
    } else {
        steps_summary(&steps)
    };
    let detail = acts_count(steps.len(), thoughts.len());

    // A thought going on now is named first, then a step running, then all of it
    let thinking = {
        let thoughts = thoughts.clone();
        Signal::derive(move || thoughts.iter().any(|block| block.is_active()))
    };
    let live = running.is_some();
    let state = Signal::derive(move || {
        if thinking.get() || live {
            State::Working
        } else if fault {
            State::Fault
        } else {
            State::Idle
        }
    });
    let title = move || {
        if thinking.get() {
            "Thinking…".to_string()
        } else {
            running.clone().unwrap_or_else(|| summary.clone())
        }
    };

    view! {
        <div
            class="steps steps--group rimmed spotted"
            class:is-open=move || open.get()
            on:pointermove=follow_pointer
        >
            <button
                type="button"
                class="step__line"
                aria-expanded=move || open.get().to_string()
                on:click=toggle
            >
                <Lamp state=state />
                <span class="step__title">{title}</span>
                <span class="step__detail">{detail}</span>
                <span class="step__more">
                    <Icon glyph=Glyph::Chevron />
                </span>
            </button>
            <Disclose when=open>
                <ol class="steps__list" aria-label="Activity">
                    {acts
                        .clone()
                        .into_iter()
                        .map(|act| match act {
                            Act::Step(step) => view! { <StepLine step=step /> }.into_any(),
                            Act::Thought(block) => view! { <ThoughtLine block=block /> }.into_any(),
                        })
                        .collect_view()}
                </ol>
            </Disclose>
        </div>
    }
    .into_any()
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
    let wrap = RwSignal::new(true);
    let caption = format!("Changes in {file}");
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
                <span class="change__name" title=file>{file.clone()}</span>
                <Button
                    label="Wrap lines"
                    size=Size::Small
                    icon=Glyph::Wrap
                    icon_only=true
                    pressed=wrap.into()
                    tone=Signal::derive(move || if wrap.get() { Tone::Secondary } else { Tone::Quiet })
                    on_press=Callback::new(move |()| wrap.update(|on| *on = !*on))
                />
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
            <div
                class="change__lines"
                class:is-wrapped=move || wrap.get()
                role="region"
                tabindex="0"
                aria-label=caption
            >
                {lines(removed, "change__line change__line--removed", "−")}
                {lines(added, "change__line change__line--added", "+")}
            </div>
        </figure>
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_structured_block, next_piece, settled_blocks, settled_boundary, split_settled,
        steps_summary,
        style_streaming_chunks, ChunkStyle, State, Step, TextStream,
    };

    #[test]
    fn settled_blocks_keep_their_place_as_the_text_grows() {
        let early = "One.\n\nTwo.\n\n";
        let later = "One.\n\nTwo.\n\n```rs\nlet a = 1;\n\nlet b = 2;\n```\nThree.\n\n";
        let a = settled_blocks(early);
        let b = settled_blocks(later);
        assert_eq!(a, vec![(0, "One.\n\n".into()), (6, "Two.\n\n".into())]);
        assert_eq!(&b[..2], &a[..]);
        // A blank line inside a code block does not end it
        assert_eq!(b[2].1, "```rs\nlet a = 1;\n\nlet b = 2;\n```\n");
        assert_eq!(b[3].1, "Three.\n\n");
        // Joined back, the blocks are the settled text itself
        let joined: String = b.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(joined, later);
    }

    #[test]
    fn a_half_arrived_word_waits_until_the_stream_ends() {
        // Whole pieces go out; the trailing "w" may still be the start of a word
        assert_eq!(next_piece("Hello", false), Some(3));
        assert_eq!(next_piece("o w", false), Some(2));
        assert_eq!(next_piece("w", false), None);
        assert_eq!(next_piece("w", true), Some(1));
        assert_eq!(next_piece("", true), None);
        // Cuts land on character boundaries, never inside one
        assert_eq!(next_piece("é漢字x", false), Some("é漢字".len()));
    }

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

    #[test]
    fn complete_blocks_settle_while_the_last_one_streams() {
        let chunks: Vec<(u32, String)> = vec![
            (
                0,
                "Intro line.

| A | B |
|---|---|
"
                .into(),
            ),
            (
                1,
                "| 1 | 2 |

So the"
                    .into(),
            ),
            (2, " gap is".into()),
        ];
        let (settled, tail) = split_settled(&chunks);
        assert_eq!(
            settled,
            "Intro line.

| A | B |
|---|---|
| 1 | 2 |

"
        );
        // The straddling chunk keeps its id for the part still being written
        assert_eq!(
            tail,
            vec![(1, "So the".to_string()), (2, " gap is".to_string())]
        );
    }

    #[test]
    fn a_blank_line_inside_an_open_code_block_does_not_settle_it() {
        let text = "Here:

```rust
fn a() {}

fn b() {}
";
        assert_eq!(
            settled_boundary(text),
            "Here:

"
            .len()
        );
        let closed = format!(
            "{text}```
"
        );
        assert_eq!(settled_boundary(&closed), closed.len());
    }

    #[test]
    fn tables_lists_and_headings_are_laid_out_while_streaming() {
        assert!(is_structured_block("| Grok 4.5 | Jul"));
        assert!(is_structured_block("- Oct 27 — custom"));
        assert!(is_structured_block("12. Twelfth"));
        assert!(is_structured_block("## Heading"));
        assert!(!is_structured_block("So 4.5 came roughly monthly"));
        assert!(!is_structured_block("2026 was busy"));
    }

    #[test]
    fn step_groups_summarise_each_kind_once() {
        let s = |title: &str| Step {
            title: title.into(),
            detail: String::new(),
            state: State::Idle,
            input: String::new(),
            output: String::new(),
            tool: String::new(),
        };
        let steps = vec![
            s("Search web · Grok 4.8 xAI release news"),
            s("Search web · xAI Grok latest"),
            s("Fetch https://x.ai/news"),
            s("Fetch https://docs.x.ai/docs/models"),
            s("Run cargo test"),
        ];
        assert_eq!(steps_summary(&steps), "Search web ×2 · Fetch ×2 · Run");
        assert!(steps[4].prints());
        assert!(!steps[0].prints());
    }
}
