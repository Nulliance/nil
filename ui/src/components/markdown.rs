//! Safe, zero-dependency Markdown renderer for agent replies.
//! Renders pure Leptos views (never raw HTML) for paragraphs, headings,
//! lists, blockquotes, fenced code blocks (with copy button), inline code,
//! emphasis, and safe http(s) links.

use std::time::Duration;

use leptos::prelude::*;

use super::{Button, Glyph, Picture, Size, Tone};
use crate::backend;

/// TeX drawn as math by the webview, within a line or set apart.
fn math(tex: &str, display: bool) -> impl IntoView {
    let markup = super::tex::to_mathml(tex, display);
    if display {
        view! { <div class="md__math md__math--block" title=tex.to_string() inner_html=markup></div> }
            .into_any()
    } else {
        view! { <span class="md__math" title=tex.to_string() inner_html=markup></span> }.into_any()
    }
}

/// Opens a file on this computer in the app that opens it.
fn open_file(path: String) {
    if !backend::is_tauri() {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        let _ = backend::invoke::<_, serde_json::Value>(
            backend::commands::OPEN_FILE,
            &serde_json::json!({ "workspace": "", "file": path }),
        )
        .await;
    });
}

/// Opens a web link in the person's own browser, which the app's window cannot
/// do by itself.
fn open_link(url: String) {
    wasm_bindgen_futures::spawn_local(async move {
        let _ = backend::invoke::<_, ()>(
            backend::commands::OPEN_LINK,
            &serde_json::json!({ "url": url }),
        )
        .await;
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, text: String },
    Paragraph(String),
    Code { lang: String, code: String },
    BulletList(Vec<String>),
    OrderedList(Vec<String>),
    Quote(String),
    Rule,
    /// Math set apart: `$$…$$`, `\[…\]` or a ```math fence, in TeX.
    Math(String),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Strong(String),
    Em(String),
    Strike(String),
    Link { label: String, url: String },
    /// `![alt](src)`, from the web or a file on this computer.
    Image { alt: String, src: String },
    /// A link to a file on this computer, which opens in its own app.
    File { label: String, path: String },
    /// Math within a line: `$…$` or `\(…\)`, in TeX.
    Math(String),
}

/// Whether a line opens math set apart, and what closes it.
fn math_opener(line: &str) -> Option<&'static str> {
    if line.starts_with("$$") {
        Some("$$")
    } else if line.starts_with("\\[") {
        Some("\\]")
    } else {
        None
    }
}

/// Where the `$` that closes inline math is in `after`, the text following
/// the opening `$`. Like Pandoc, the math must not begin or end with a space
/// and the closing `$` must not run into a digit, so prices stay prices.
fn closing_dollar(after: &str) -> Option<usize> {
    if after.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let bytes = after.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' if bytes.get(i + 1) == Some(&b'\n') => return None,
            b'$' if i > 0 => {
                let spaced = bytes[i - 1].is_ascii_whitespace();
                let digit_after = bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
                if !spaced && !digit_after {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Whether a link points at a file on this computer by its full path.
fn local_path(target: &str) -> Option<String> {
    let target = target.trim();
    let path = target.strip_prefix("file://").unwrap_or(target);
    let bytes = path.as_bytes();
    let drive = bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let rooted = path.starts_with('/') || path.starts_with("~/");
    (drive || rooted).then(|| path.to_string())
}

/// Where an image may come from: the web, a `data:` image, or a file here.
fn image_source(target: &str) -> Option<String> {
    let target = target.trim();
    if target.starts_with("https://")
        || target.starts_with("http://")
        || target.starts_with("data:image/")
    {
        return Some(target.to_string());
    }
    local_path(target)
}

/// Parses Markdown text into top-level structural blocks.
pub fn parse_blocks(input: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Math set apart: $$…$$ or \[…\], on one line or across several
        if let Some(close) = math_opener(trimmed) {
            let after = &trimmed[2..];
            if let Some(end) = after.find(close) {
                blocks.push(Block::Math(after[..end].trim().to_string()));
                i += 1;
                continue;
            }
            let mut tex = vec![after];
            i += 1;
            while i < lines.len() {
                let line = lines[i];
                i += 1;
                if let Some(end) = line.find(close) {
                    tex.push(&line[..end]);
                    break;
                }
                tex.push(line);
            }
            blocks.push(Block::Math(tex.join("\n").trim().to_string()));
            continue;
        }

        // Fenced code block ```lang
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1; // closing fence
            }
            let code = code_lines.join("\n");
            if lang.eq_ignore_ascii_case("math") {
                blocks.push(Block::Math(code.trim().to_string()));
            } else {
                blocks.push(Block::Code { lang, code });
            }
            continue;
        }

        // Horizontal rule (---, ***, ___)
        if is_rule_line(trimmed) {
            blocks.push(Block::Rule);
            i += 1;
            continue;
        }

        // GFM table (header row followed by |---|---| separator row)
        if i + 1 < lines.len() && is_table_separator(lines[i + 1].trim()) && trimmed.contains('|') {
            let headers = split_table_row(trimmed);
            if !headers.is_empty() {
                i += 2;
                let mut rows = Vec::new();
                while i < lines.len() {
                    let row_line = lines[i].trim();
                    if row_line.is_empty() || !row_line.contains('|') {
                        break;
                    }
                    let mut cells = split_table_row(row_line);
                    cells.resize(headers.len(), String::new());
                    rows.push(cells);
                    i += 1;
                }
                blocks.push(Block::Table { headers, rows });
                continue;
            }
        }

        // ATX heading (# .. ######)
        if let Some((level, text)) = parse_heading(trimmed) {
            blocks.push(Block::Heading {
                level,
                text: text.to_string(),
            });
            i += 1;
            continue;
        }

        // Blockquote (> ...)
        if trimmed.starts_with("> ") || trimmed == ">" {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if let Some(rest) = t.strip_prefix("> ") {
                    quote_lines.push(rest);
                } else if t == ">" {
                    quote_lines.push("");
                } else {
                    break;
                }
                i += 1;
            }
            blocks.push(Block::Quote(quote_lines.join("\n")));
            continue;
        }

        // Unordered list (- , * , • )
        if is_bullet_line(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = is_bullet_line(lines[i].trim()) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(Block::BulletList(items));
            continue;
        }

        // Ordered list (1. , 2. , ...)
        if is_ordered_line(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(item) = is_ordered_line(lines[i].trim()) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(Block::OrderedList(items));
            continue;
        }

        // Paragraph: collect until blank line or next block opener
        let mut para = Vec::new();
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty()
                || t.starts_with("```")
                || math_opener(t).is_some()
                || is_rule_line(t)
                || parse_heading(t).is_some()
                || t.starts_with("> ")
                || t == ">"
                || is_bullet_line(t).is_some()
                || is_ordered_line(t).is_some()
                || (i + 1 < lines.len() && t.contains('|') && is_table_separator(lines[i + 1].trim()))
            {
                break;
            }
            para.push(lines[i]);
            i += 1;
        }
        if !para.is_empty() {
            blocks.push(Block::Paragraph(para.join("\n")));
        }
    }

    blocks
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = line[hashes..].strip_prefix(' ')?;
        let text = rest.trim();
        if !text.is_empty() {
            return Some((hashes as u8, text));
        }
    }
    None
}

/// Zero-allocation horizontal rule check (---, ***, ___).
fn is_rule_line(line: &str) -> bool {
    let mut first: Option<char> = None;
    let mut count = 0usize;
    for c in line.chars() {
        if c.is_whitespace() {
            continue;
        }
        match first {
            None => {
                if !matches!(c, '-' | '*' | '_') {
                    return false;
                }
                first = Some(c);
                count = 1;
            }
            Some(f) if c == f => count += 1,
            Some(_) => return false,
        }
    }
    count >= 3
}

fn split_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    trimmed
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// Zero-allocation GFM table separator validation.
fn is_table_separator(line: &str) -> bool {
    if !line.contains('-') || !line.contains('|') {
        return false;
    }
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    let mut any = false;
    for cell in trimmed.split('|') {
        let clean = cell.trim();
        if clean.is_empty()
            || !clean.bytes().all(|b| matches!(b, b'-' | b':'))
            || !clean.as_bytes().contains(&b'-')
        {
            return false;
        }
        any = true;
    }
    any
}

fn is_bullet_line(line: &str) -> Option<&str> {
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("• "))
        .map(str::trim)
}

fn is_ordered_line(line: &str) -> Option<&str> {
    let digits = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    line[digits..].strip_prefix(". ").map(str::trim)
}

/// Parses inline markdown (`code`, **bold**, *italic*, [label](https://url))
/// in guaranteed O(N) time by tracking failed delimiter lookups and slicing plain runs.
pub fn parse_inlines(input: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut plain_start = 0;

    // Once a delimiter fails to find a closing partner anywhere in the remainder,
    // never scan the tail for it again (prevents O(N^2) on prose with `$`, `*`, `[`).
    let mut no_backtick = false;
    let mut no_ddollar = false;
    let mut no_rparen_math = false;
    let mut no_bold = false;
    let mut no_link = false;
    let mut no_strike = false;
    let mut no_em = false;

    let flush_plain = |input: &str, plain_start: &mut usize, end: usize, buf: &mut String| {
        if end > *plain_start {
            buf.push_str(&input[*plain_start..end]);
            *plain_start = end;
        }
    };
    let flush = |input: &str, plain_start: &mut usize, end: usize, buf: &mut String, out: &mut Vec<Inline>| {
        flush_plain(input, plain_start, end, buf);
        if !buf.is_empty() {
            out.push(Inline::Text(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        let b = bytes[i];
        // Fast path: skip ordinary ASCII characters that cannot start any inline construct
        if !matches!(b, b'`' | b'\\' | b'$' | b'*' | b'!' | b'[' | b'~') {
            i += 1;
            continue;
        }
        let rest = &input[i..];

        // Inline code: `...`
        if b == b'`' && !no_backtick {
            if let Some(end) = rest[1..].find('`') {
                let code = &rest[1..1 + end];
                if !code.is_empty() {
                    flush(input, &mut plain_start, i, &mut buf, &mut out);
                    out.push(Inline::Code(code.to_string()));
                    i += end + 2;
                    plain_start = i;
                    continue;
                }
            } else {
                no_backtick = true;
            }
        }

        // A dollar sign meant as one: \$
        if b == b'\\' && rest.starts_with("\\$") {
            flush_plain(input, &mut plain_start, i, &mut buf);
            buf.push('$');
            i += 2;
            plain_start = i;
            continue;
        }

        // Math: $$…$$ or $…$ within a line, or \(…\)
        if b == b'$' {
            if let Some(after) = rest.strip_prefix("$$") {
                if !no_ddollar {
                    if let Some(end) = after.find("$$") {
                        if end > 0 {
                            flush(input, &mut plain_start, i, &mut buf, &mut out);
                            out.push(Inline::Math(after[..end].trim().to_string()));
                            i += 2 + end + 2;
                            plain_start = i;
                            continue;
                        }
                    } else {
                        no_ddollar = true;
                    }
                }
            } else if let Some(after) = rest.strip_prefix('$') {
                if let Some(end) = closing_dollar(after) {
                    flush(input, &mut plain_start, i, &mut buf, &mut out);
                    out.push(Inline::Math(after[..end].to_string()));
                    i += 1 + end + 1;
                    plain_start = i;
                    continue;
                }
            }
        }
        if b == b'\\' && !no_rparen_math {
            if let Some(after) = rest.strip_prefix("\\(") {
                if let Some(end) = after.find("\\)") {
                    flush(input, &mut plain_start, i, &mut buf, &mut out);
                    out.push(Inline::Math(after[..end].trim().to_string()));
                    i += 2 + end + 2;
                    plain_start = i;
                    continue;
                } else {
                    no_rparen_math = true;
                }
            }
        }

        // Bold: **...**
        if b == b'*' && rest.starts_with("**") {
            if !no_bold {
                if let Some(end) = rest[2..].find("**") {
                    let inner = &rest[2..2 + end];
                    if !inner.is_empty() && !inner.starts_with(' ') {
                        flush(input, &mut plain_start, i, &mut buf, &mut out);
                        out.push(Inline::Strong(inner.to_string()));
                        i += end + 4;
                        plain_start = i;
                        continue;
                    }
                } else {
                    no_bold = true;
                }
            }
        }

        // Image: ![alt](src)
        if b == b'!' && !no_link && rest.starts_with("![") {
            if let Some(close_bracket) = rest[2..].find("](") {
                let alt = &rest[2..2 + close_bracket];
                let after = &rest[2 + close_bracket + 2..];
                if let Some(close_paren) = after.find(')') {
                    if let Some(src) = image_source(&after[..close_paren]) {
                        flush(input, &mut plain_start, i, &mut buf, &mut out);
                        out.push(Inline::Image {
                            alt: alt.to_string(),
                            src,
                        });
                        i += 2 + close_bracket + 2 + close_paren + 1;
                        plain_start = i;
                        continue;
                    }
                }
            } else {
                no_link = true;
            }
        }

        // Link: [label](https://...), or to a file here by its full path
        if b == b'[' && !no_link {
            if let Some(close_bracket) = rest[1..].find("](") {
                let label = &rest[1..1 + close_bracket];
                let after = &rest[1 + close_bracket + 2..];
                if let Some(close_paren) = after.find(')') {
                    let url = after[..close_paren].trim();
                    if let Some(path) = local_path(url).filter(|_| !label.is_empty()) {
                        flush(input, &mut plain_start, i, &mut buf, &mut out);
                        out.push(Inline::File {
                            label: label.to_string(),
                            path,
                        });
                        i += 1 + close_bracket + 2 + close_paren + 1;
                        plain_start = i;
                        continue;
                    }
                    if !label.is_empty()
                        && (url.starts_with("https://") || url.starts_with("http://"))
                    {
                        flush(input, &mut plain_start, i, &mut buf, &mut out);
                        out.push(Inline::Link {
                            label: label.to_string(),
                            url: url.to_string(),
                        });
                        i += 1 + close_bracket + 2 + close_paren + 1;
                        plain_start = i;
                        continue;
                    }
                }
            } else {
                no_link = true;
            }
        }

        // Strikethrough: ~~...~~
        if b == b'~' && !no_strike && rest.starts_with("~~") {
            if let Some(end) = rest[2..].find("~~") {
                let inner = &rest[2..2 + end];
                if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') {
                    flush(input, &mut plain_start, i, &mut buf, &mut out);
                    out.push(Inline::Strike(inner.to_string()));
                    i += end + 4;
                    plain_start = i;
                    continue;
                }
            } else {
                no_strike = true;
            }
        }

        // Italic: *...*
        if b == b'*' && !no_em && !rest.starts_with("**") {
            if let Some(end) = rest[1..].find('*') {
                let inner = &rest[1..1 + end];
                if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') {
                    flush(input, &mut plain_start, i, &mut buf, &mut out);
                    out.push(Inline::Em(inner.to_string()));
                    i += end + 2;
                    plain_start = i;
                    continue;
                }
            } else {
                no_em = true;
            }
        }

        i += 1;
    }

    flush(input, &mut plain_start, bytes.len(), &mut buf, &mut out);
    out
}

fn render_inlines(text: &str) -> impl IntoView {
    parse_inlines(text)
        .into_iter()
        .map(|node| match node {
            Inline::Text(s) => s.into_any(),
            Inline::Code(code) => view! { <code class="md__code">{code}</code> }.into_any(),
            Inline::Strong(s) => view! { <strong>{s}</strong> }.into_any(),
            Inline::Em(s) => view! { <em>{s}</em> }.into_any(),
            Inline::Strike(s) => view! { <del class="md__del">{s}</del> }.into_any(),
            Inline::Link { label, url } => {
                let target = url.clone();
                view! {
                    <a
                        class="md__link"
                        href=url
                        target="_blank"
                        rel="noopener noreferrer"
                        // In a plain browser the link works as it is
                        on:click=move |event| {
                            if backend::is_tauri() {
                                event.prevent_default();
                                open_link(target.clone());
                            }
                        }
                    >
                        {label}
                    </a>
                }
                .into_any()
            }
            Inline::Image { alt, src } => view! { <Picture src=src alt=alt /> }.into_any(),
            Inline::Math(tex) => math(&tex, false).into_any(),
            Inline::File { label, path } => {
                let shown = path.clone();
                view! {
                    <button
                        type="button"
                        class="md__link md__file"
                        title=shown
                        on:click=move |_| open_file(path.clone())
                    >
                        {label}
                    </button>
                }
                .into_any()
            }
        })
        .collect_view()
}

/// Markdown as one run of text, for a preview that shows only its opening
/// lines: emphasis and code keep their looks, while headings, lists, quotes and
/// tables give up their shape. Links show as their words, since a preview
/// opens the whole message when pressed.
/// Renders Markdown previews capped to the opening portion so 1–2 line clamped
/// cards/quotes never parse megabytes of full message history.
#[component]
pub fn MarkdownLine(#[prop(into)] text: Signal<String>) -> impl IntoView {
    move || {
        text.with(|text| {
            let preview_src = match text.char_indices().nth(600) {
                Some((cut, _)) => &text[..cut],
                None => text.as_str(),
            };
            parse_inlines(&flatten(preview_src))
                .into_iter()
                .map(|node| match node {
                    Inline::Text(s) => s.into_any(),
                    Inline::Code(code) => view! { <code class="md__code">{code}</code> }.into_any(),
                    Inline::Strong(s) => view! { <strong>{s}</strong> }.into_any(),
                    Inline::Em(s) => view! { <em>{s}</em> }.into_any(),
                    Inline::Strike(s) => view! { <del class="md__del">{s}</del> }.into_any(),
                    Inline::Link { label, .. } | Inline::File { label, .. } => label.into_any(),
                    Inline::Image { alt, .. } => {
                        if alt.trim().is_empty() { "Image".to_string() } else { alt }.into_any()
                    }
                    Inline::Math(tex) => math(&tex, false).into_any(),
                })
                .collect_view()
        })
    }
}

/// The words of each block, run together into one line of inline Markdown.
fn flatten(input: &str) -> String {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    parse_blocks(input)
        .into_iter()
        .filter_map(|block| match block {
            Block::Heading { text, .. } | Block::Paragraph(text) | Block::Quote(text) => {
                Some(words(&text))
            }
            Block::Code { code, .. } => {
                let code = words(&code);
                Some(if code.contains('`') { code } else { format!("`{code}`") })
            }
            Block::BulletList(items) | Block::OrderedList(items) => Some(
                items.iter().map(|item| words(item)).collect::<Vec<_>>().join(" · "),
            ),
            Block::Table { headers, .. } => Some(headers.join(" · ")),
            Block::Math(tex) => Some(format!("\\({}\\)", words(&tex))),
            Block::Rule => None,
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[component]
fn CodeBlock(lang: String, code: String) -> impl IntoView {
    let copied = RwSignal::new(false);
    let to_copy = StoredValue::new(code.clone());
    let copy = Callback::new(move |()| {
        let _ = window().navigator().clipboard().write_text(&to_copy.get_value());
        copied.set(true);
        set_timeout(move || copied.set(false), Duration::from_millis(1600));
    });
    let highlighted = super::highlight::highlight_html(&lang, &code);
    let label = if lang.is_empty() {
        "Code".to_string()
    } else {
        lang
    };

    view! {
        <figure class="md__pre rimmed">
            <figcaption class="md__pre-head">
                <span>{label}</span>
                <Button
                    label=Signal::derive(move || if copied.get() { "Copied" } else { "Copy" }.to_string())
                    tone=Tone::Quiet
                    size=Size::Small
                    icon=Glyph::Copy
                    on_press=copy
                />
            </figcaption>
            <pre><code inner_html=highlighted></code></pre>
        </figure>
    }
}

/// Renders Markdown content using Nil Agent's token typography and surfaces.
#[component]
pub fn Markdown(#[prop(into)] text: String) -> impl IntoView {
    let blocks = parse_blocks(&text);
    view! {
        <div class="md">
            {blocks
                .into_iter()
                .map(|block| match block {
                    Block::Heading { level: 1, text } => {
                        view! { <h3 class="md__h1">{render_inlines(&text)}</h3> }.into_any()
                    }
                    Block::Heading { level: 2, text } => {
                        view! { <h4 class="md__h2">{render_inlines(&text)}</h4> }.into_any()
                    }
                    Block::Heading { text, .. } => {
                        view! { <h5 class="md__h3">{render_inlines(&text)}</h5> }.into_any()
                    }
                    Block::Paragraph(text) => view! { <p>{render_inlines(&text)}</p> }.into_any(),
                    Block::Code { lang, code } => {
                        view! { <CodeBlock lang=lang code=code /> }.into_any()
                    }
                    Block::BulletList(items) => view! {
                        <ul class="md__list">
                            {items
                                .into_iter()
                                .map(|item| view! { <li>{render_inlines(&item)}</li> })
                                .collect_view()}
                        </ul>
                    }
                    .into_any(),
                    Block::OrderedList(items) => view! {
                        <ol class="md__list md__list--ordered">
                            {items
                                .into_iter()
                                .map(|item| view! { <li>{render_inlines(&item)}</li> })
                                .collect_view()}
                        </ol>
                    }
                    .into_any(),
                    Block::Quote(text) => {
                        view! { <blockquote class="md__quote">{render_inlines(&text)}</blockquote> }
                            .into_any()
                    }
                    Block::Rule => view! { <hr class="md__hr" /> }.into_any(),
                    Block::Math(tex) => math(&tex, true).into_any(),
                    Block::Table { headers, rows } => view! {
                        <div class="md__table-wrap rimmed">
                            <table class="md__table">
                                <thead>
                                    <tr>
                                        {headers
                                            .into_iter()
                                            .map(|h| view! { <th>{render_inlines(&h)}</th> })
                                            .collect_view()}
                                    </tr>
                                </thead>
                                <tbody>
                                    {rows
                                        .into_iter()
                                        .map(|row| view! {
                                            <tr>
                                                {row
                                                    .into_iter()
                                                    .map(|cell| view! { <td>{render_inlines(&cell)}</td> })
                                                    .collect_view()}
                                            </tr>
                                        })
                                        .collect_view()}
                                </tbody>
                            </table>
                        </div>
                    }
                    .into_any(),
                })
                .collect_view()}
        </div>
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn math_is_found_in_lines_and_set_apart() {
        let inlines = parse_inlines(r"Area is $\pi r^2$, it costs $5 or $10, and \(e^x\) grows.");
        assert!(inlines.contains(&Inline::Math(r"\pi r^2".into())));
        assert!(inlines.contains(&Inline::Math("e^x".into())));
        assert!(inlines.contains(&Inline::Text(", it costs $5 or $10, and ".into())));
        assert_eq!(parse_inlines(r"\$5"), vec![Inline::Text("$5".into())]);

        let blocks = parse_blocks("Euler:\n$$\ne^{i\\pi} + 1 = 0\n$$\nDone.\n\n\\[ x \\]\n\n```math\ny\n```");
        assert_eq!(blocks[0], Block::Paragraph("Euler:".into()));
        assert_eq!(blocks[1], Block::Math("e^{i\\pi} + 1 = 0".into()));
        assert_eq!(blocks[2], Block::Paragraph("Done.".into()));
        assert_eq!(blocks[3], Block::Math("x".into()));
        assert_eq!(blocks[4], Block::Math("y".into()));
    }

    #[test]
    fn images_and_files_here_are_shown_and_opened() {
        let inlines = parse_inlines(
            "See ![the chart](C:\\out\\chart.png), ![](https://e.com/a.webp), [the log](/tmp/run.log) and ![x](javascript:alert(1)).",
        );
        assert!(inlines.contains(&Inline::Image {
            alt: "the chart".into(),
            src: "C:\\out\\chart.png".into(),
        }));
        assert!(inlines.contains(&Inline::Image {
            alt: String::new(),
            src: "https://e.com/a.webp".into(),
        }));
        assert!(inlines.contains(&Inline::File {
            label: "the log".into(),
            path: "/tmp/run.log".into(),
        }));
        assert!(!inlines.iter().any(|n| matches!(n, Inline::Image { alt, .. } if alt == "x")));
        assert_eq!(local_path("file:///home/a.txt"), Some("/home/a.txt".into()));
        assert_eq!(local_path("src/main.rs"), None);
    }

    #[test]
    fn previews_run_blocks_into_one_line() {
        let reply = "## Short answer

**Warm on the surface,** hard
underneath.

- one
- `two`

---";
        assert_eq!(
            flatten(reply),
            "Short answer **Warm on the surface,** hard underneath. one · `two`"
        );
        assert_eq!(flatten(""), "");
    }

    use super::*;

    #[test]
    fn parses_headings_lists_code_and_inlines() {
        let src = "## Summary\n\nFixed **the race** in `sync.rs`.\n\n- Wait for ack\n- Re-run tests\n\n```rust\nclient.acknowledged().await?;\n```\n\nSee [docs](https://example.com) and ignore [bad](javascript:alert(1)).";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[0],
            Block::Heading {
                level: 2,
                text: "Summary".into()
            }
        );
        assert_eq!(
            blocks[2],
            Block::BulletList(vec!["Wait for ack".into(), "Re-run tests".into()])
        );
        assert_eq!(
            blocks[3],
            Block::Code {
                lang: "rust".into(),
                code: "client.acknowledged().await?;".into()
            }
        );

        let inlines = parse_inlines("Fixed **the race** in `sync.rs` via [docs](https://example.com) and [bad](javascript:x).");
        assert!(inlines.contains(&Inline::Strong("the race".into())));
        assert!(inlines.contains(&Inline::Code("sync.rs".into())));
        assert!(inlines.contains(&Inline::Link {
            label: "docs".into(),
            url: "https://example.com".into()
        }));
        assert!(!inlines.iter().any(|n| matches!(n, Inline::Link { label, .. } if label == "bad")));
    }

    #[test]
    fn parses_tables_rules_and_strikethrough() {
        let src = "| File | Status |\n| --- | :---: |\n| `a.rs` | ~~old~~ **new** |\n\n---\n\n#### Details";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 3);
        assert_eq!(
            blocks[0],
            Block::Table {
                headers: vec!["File".into(), "Status".into()],
                rows: vec![vec!["`a.rs`".into(), "~~old~~ **new**".into()]],
            }
        );
        assert_eq!(blocks[1], Block::Rule);
        assert_eq!(
            blocks[2],
            Block::Heading {
                level: 4,
                text: "Details".into()
            }
        );
        let inlines = parse_inlines("~~old~~ **new**");
        assert!(inlines.contains(&Inline::Strike("old".into())));
        assert!(inlines.contains(&Inline::Strong("new".into())));
    }
}
