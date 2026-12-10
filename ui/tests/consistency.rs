//! Consistency is a rule of this kit, so it is checked rather than trusted:
//! only the token files, one for the default skin, one for each other and one
//! for the color palettes, may invent colors, type, radii or timing.

use std::{fs, path::Path};

const SOURCES_OF_TRUTH: [&str; 3] = ["tokens.css", "tokens-modern.css", "tokens-palettes.css"];

/// Returns why a CSS line breaks the rules, if it does.
fn violation(line: &str) -> Option<&'static str> {
    let line = line.trim();

    let hex_color = line.split('#').skip(1).any(|rest| {
        let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
        matches!(digits, 3 | 4 | 6 | 8)
    });
    if hex_color {
        return Some("raw hex color");
    }

    let literal_rgb = ["rgb(", "rgba(", "hsl(", "hsla("].iter().any(|function| {
        line.split(function)
            .skip(1)
            .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    });
    if literal_rgb {
        return Some("raw color channels");
    }

    let (property, value) = line.split_once(':')?;
    let value = value.trim().trim_end_matches(';');
    let from_token = value.contains("var(") || value == "inherit";

    match property {
        "font-family" | "font-size" | "font-weight" if !from_token => {
            Some("type must come from a token")
        }
        "border-radius" | "rx" if !from_token => Some("radius must come from a token"),
        "transition" | "animation" | "transition-duration" if has_duration(value) => {
            // The reduced motion override is the one fixed duration allowed
            (value != "1ms !important").then_some("timing must come from a token")
        }
        _ => None,
    }
}

fn has_duration(value: &str) -> bool {
    value.split([' ', ',', '(', ')']).any(|word| {
        word.strip_suffix("ms")
            .or_else(|| word.strip_suffix('s'))
            .is_some_and(|number| number.parse::<f32>().is_ok())
    })
}

#[test]
fn styles_only_use_tokens() {
    let styles = Path::new(env!("CARGO_MANIFEST_DIR")).join("styles");
    let mut problems = Vec::new();
    let mut checked = 0;

    for entry in fs::read_dir(&styles).expect("styles directory") {
        let path = entry.expect("style entry").path();
        if path
            .file_name()
            .is_some_and(|name| SOURCES_OF_TRUTH.iter().any(|source| name == *source))
        {
            continue;
        }
        let css = fs::read_to_string(&path).expect("readable stylesheet");
        checked += 1;
        for (number, line) in css.lines().enumerate() {
            if let Some(why) = violation(line) {
                problems.push(format!(
                    "{}:{}: {why}: {}",
                    path.display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }

    assert!(checked > 0, "no stylesheets were checked");
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_check_catches_violations() {
    for bad in [
        "color: #fff;",
        "background: rgb(0 0 0 / 0.5);",
        "font-size: 13px;",
        "border-radius: 6px;",
        "transition: opacity 200ms ease;",
    ] {
        assert!(violation(bad).is_some(), "missed: {bad}");
    }
    for good in [
        "color: var(--ink);",
        "background: rgb(var(--key) / 0.5);",
        "border-radius: inherit;",
        "transition: opacity var(--calm) var(--ease);",
    ] {
        assert!(violation(good).is_none(), "false alarm: {good}");
    }
}
