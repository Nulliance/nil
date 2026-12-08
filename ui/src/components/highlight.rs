//! Colors the code in a fenced block by what each piece is: keywords, text in
//! quotes, comments, numbers and the names of types. It reads code roughly,
//! a line at a time, as an editor's first pass does, and leaves a language it
//! does not know uncolored. Colors come from the `--code-*` tokens.

/// What a piece of code is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Keyword,
    Text,
    Comment,
    Number,
    Name,
}

impl Kind {
    /// The class that colors it, or none for plain code.
    pub fn class(self) -> Option<&'static str> {
        match self {
            Kind::Plain => None,
            Kind::Keyword => Some("hl-keyword"),
            Kind::Text => Some("hl-text"),
            Kind::Comment => Some("hl-comment"),
            Kind::Number => Some("hl-number"),
            Kind::Name => Some("hl-name"),
        }
    }
}

/// How one language writes comments, text and keywords.
struct Language {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    /// Python's `"""` text, which runs across lines.
    triple_quotes: bool,
    keywords: &'static [&'static str],
    /// Keywords written in any case, as in SQL and PowerShell.
    any_case: bool,
    /// Capitalized words are the names of types.
    capital_names: bool,
    /// Words may hold `-`, as in CSS and PowerShell.
    dashed_words: bool,
    /// The name right after `<` or `</` is a tag, as in HTML.
    tags: bool,
    /// `'a` is a lifetime, not text, unless it closes as `'a'`.
    lifetimes: bool,
}

const C_LIKE: Language = Language {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: &['"', '\''],
    triple_quotes: false,
    keywords: &[],
    any_case: false,
    capital_names: true,
    dashed_words: false,
    tags: false,
    lifetimes: false,
};

const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while",
];
const JS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "default",
    "delete", "do", "else", "export", "extends", "false", "finally", "for", "from", "function",
    "if", "import", "in", "instanceof", "interface", "let", "new", "null", "of", "return",
    "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined",
    "var", "void", "while", "yield", "enum", "implements", "private", "public", "readonly",
];
const C: &[&str] = &[
    "auto", "bool", "break", "case", "char", "class", "const", "continue", "default", "delete",
    "do", "double", "else", "enum", "extern", "false", "float", "for", "if", "include", "inline",
    "int", "long", "namespace", "new", "nullptr", "private", "protected", "public", "return",
    "short", "signed", "sizeof", "static", "struct", "switch", "template", "this", "true",
    "typedef", "typename", "union", "unsigned", "using", "virtual", "void", "while", "define",
];
const JAVA: &[&str] = &[
    "abstract", "boolean", "break", "case", "catch", "class", "const", "continue", "default",
    "do", "double", "else", "enum", "extends", "false", "final", "finally", "float", "for", "if",
    "implements", "import", "instanceof", "int", "interface", "long", "new", "null", "package",
    "private", "protected", "public", "return", "static", "super", "switch", "this", "throw",
    "throws", "true", "try", "void", "while", "var", "val", "fun", "when", "object", "override",
    "string", "using", "namespace", "async", "await", "get", "set", "is", "in", "out",
];
const GO: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "false",
    "fallthrough", "for", "func", "go", "goto", "if", "import", "interface", "map", "nil",
    "package", "range", "return", "select", "struct", "switch", "true", "type", "var",
];
const SWIFT: &[&str] = &[
    "as", "break", "case", "catch", "class", "continue", "default", "defer", "do", "else",
    "enum", "extension", "false", "for", "func", "guard", "if", "import", "in", "init", "is",
    "let", "nil", "private", "protocol", "public", "return", "self", "static", "struct",
    "switch", "throw", "throws", "true", "try", "var", "where", "while", "async", "await",
];
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "self", "True", "try",
    "while", "with", "yield", "match", "case",
];
const RUBY: &[&str] = &[
    "begin", "break", "case", "class", "def", "do", "else", "elsif", "end", "ensure", "false",
    "for", "if", "in", "module", "next", "nil", "require", "rescue", "return", "self", "then",
    "true", "unless", "until", "when", "while", "yield",
];
const SHELL: &[&str] = &[
    "case", "do", "done", "echo", "elif", "else", "esac", "exit", "export", "fi", "for",
    "function", "if", "in", "local", "return", "then", "while", "cd", "source", "sudo",
];
const POWERSHELL: &[&str] = &[
    "begin", "break", "catch", "continue", "do", "else", "elseif", "end", "exit", "filter",
    "finally", "for", "foreach", "function", "if", "in", "param", "process", "return", "switch",
    "throw", "try", "until", "while", "$true", "$false", "$null",
];
const SQL: &[&str] = &[
    "add", "all", "alter", "and", "as", "asc", "between", "by", "case", "create", "delete",
    "desc", "distinct", "drop", "else", "end", "exists", "from", "group", "having", "in",
    "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit", "not",
    "null", "on", "or", "order", "outer", "primary", "references", "right", "select", "set",
    "table", "then", "union", "update", "values", "when", "where", "with", "integer", "text",
    "varchar", "default", "true", "false",
];
const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in",
    "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];
const DATA: &[&str] = &["true", "false", "null", "yes", "no", "on", "off"];
const CSS: &[&str] = &["important", "inherit", "initial", "none", "auto", "unset"];

/// The language a fence names, if it is one this knows.
fn language(name: &str) -> Option<Language> {
    let name = name.trim().to_ascii_lowercase();
    let hash = |keywords| Language {
        line_comments: &["#"],
        block_comment: None,
        keywords,
        capital_names: false,
        ..C_LIKE
    };
    Some(match name.as_str() {
        "rust" | "rs" => Language {
            keywords: RUST,
            quotes: &['"'],
            lifetimes: true,
            ..C_LIKE
        },
        "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "mjs" | "cjs" => Language {
            keywords: JS,
            quotes: &['"', '\'', '`'],
            ..C_LIKE
        },
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "objc" => Language {
            keywords: C,
            line_comments: &["//", "#"],
            ..C_LIKE
        },
        "java" | "kotlin" | "kt" | "cs" | "csharp" | "c#" | "scala" | "dart" => Language {
            keywords: JAVA,
            ..C_LIKE
        },
        "go" | "golang" => Language {
            keywords: GO,
            quotes: &['"', '\'', '`'],
            ..C_LIKE
        },
        "swift" => Language {
            keywords: SWIFT,
            ..C_LIKE
        },
        "py" | "python" | "python3" => Language {
            triple_quotes: true,
            capital_names: true,
            ..hash(PYTHON)
        },
        "rb" | "ruby" => Language {
            capital_names: true,
            ..hash(RUBY)
        },
        "sh" | "bash" | "shell" | "zsh" | "console" | "fish" => hash(SHELL),
        "ps" | "ps1" | "powershell" | "pwsh" => Language {
            block_comment: Some(("<#", "#>")),
            any_case: true,
            dashed_words: true,
            ..hash(POWERSHELL)
        },
        "yaml" | "yml" | "toml" | "ini" | "dockerfile" | "makefile" | "r" => hash(DATA),
        "json" | "jsonc" | "json5" => Language {
            keywords: DATA,
            quotes: &['"'],
            capital_names: false,
            ..C_LIKE
        },
        "sql" | "postgres" | "postgresql" | "mysql" | "sqlite" => Language {
            line_comments: &["--"],
            keywords: SQL,
            any_case: true,
            capital_names: false,
            ..C_LIKE
        },
        "lua" => Language {
            line_comments: &["--"],
            block_comment: Some(("--[[", "]]")),
            keywords: LUA,
            capital_names: false,
            ..C_LIKE
        },
        "css" | "scss" | "less" => Language {
            line_comments: if name == "css" { &[] } else { &["//"] },
            keywords: CSS,
            capital_names: false,
            dashed_words: true,
            ..C_LIKE
        },
        "html" | "xml" | "svg" | "vue" | "svelte" => Language {
            line_comments: &[],
            block_comment: Some(("<!--", "-->")),
            quotes: &['"', '\''],
            keywords: &[],
            capital_names: false,
            tags: true,
            ..C_LIKE
        },
        _ => return None,
    })
}

/// Splits code into pieces, each with what it is. Joined back together the
/// pieces are the code exactly.
pub fn highlight(lang: &str, code: &str) -> Vec<(Kind, String)> {
    let Some(language) = language(lang) else {
        return vec![(Kind::Plain, code.to_string())];
    };
    let mut pieces: Vec<(Kind, String)> = Vec::new();
    let mut push = |kind: Kind, text: &str| {
        if text.is_empty() {
            return;
        }
        match pieces.last_mut() {
            Some((last, words)) if *last == kind => words.push_str(text),
            _ => pieces.push((kind, text.to_string())),
        }
    };

    let mut i = 0;
    let mut after_angle = false;
    // Inside `<...>`, where quotes hold an attribute's value
    let mut in_tag = false;
    while i < code.len() {
        let rest = &code[i..];
        let c = rest.chars().next().unwrap_or_default();

        if let Some((open, close)) = language.block_comment.filter(|(open, _)| rest.starts_with(open)) {
            let end = rest[open.len()..]
                .find(close)
                .map_or(rest.len(), |at| open.len() + at + close.len());
            push(Kind::Comment, &rest[..end]);
            i += end;
            continue;
        }

        if language.line_comments.iter().any(|mark| rest.starts_with(mark)) {
            let end = rest.find('\n').unwrap_or(rest.len());
            push(Kind::Comment, &rest[..end]);
            i += end;
            continue;
        }

        if language.triple_quotes && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) {
            let close = &rest[..3];
            let end = rest[3..].find(close).map_or(rest.len(), |at| 3 + at + 3);
            push(Kind::Text, &rest[..end]);
            i += end;
            continue;
        }

        if language.lifetimes && c == '\'' {
            let mut chars = rest.chars();
            chars.next();
            let second = chars.next();
            let third = chars.next();
            let is_char = second == Some('\\') || third == Some('\'');
            if !is_char {
                // A lifetime or label, read as a plain word
                let end = 1 + word_len(&rest[1..], &language);
                push(Kind::Plain, &rest[..end]);
                i += end;
                continue;
            }
        }

        let quotes_count = !language.tags || in_tag;
        if quotes_count && (language.quotes.contains(&c) || (language.lifetimes && c == '\'')) {
            let end = quoted_len(rest, c);
            push(Kind::Text, &rest[..end]);
            i += end;
            continue;
        }

        let prev_is_word = code[..i]
            .chars()
            .next_back()
            .is_some_and(|p| p.is_alphanumeric() || p == '_');
        if c.is_ascii_digit() && !prev_is_word {
            let end = number_len(rest);
            push(Kind::Number, &rest[..end]);
            i += end;
            continue;
        }

        let starts_word = c.is_alphabetic() || c == '_' || (c == '$' && language.any_case);
        if starts_word && !prev_is_word {
            let end = word_len(rest, &language);
            let word = &rest[..end];
            let kind = if (language.tags && after_angle) || is_keyword(word, &language) {
                Kind::Keyword
            } else if language.capital_names && word.starts_with(|w: char| w.is_uppercase()) {
                Kind::Name
            } else {
                Kind::Plain
            };
            push(kind, word);
            after_angle = false;
            i += end;
            continue;
        }

        if language.tags {
            after_angle = c == '<' || (c == '/' && after_angle);
            if c == '<' {
                in_tag = true;
            } else if c == '>' {
                in_tag = false;
            }
        }
        push(Kind::Plain, &rest[..c.len_utf8()]);
        i += c.len_utf8();
    }
    pieces
}

fn is_keyword(word: &str, language: &Language) -> bool {
    if language.any_case {
        language.keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
    } else {
        language.keywords.contains(&word)
    }
}

/// How long the word at the start of `text` is, in bytes.
fn word_len(text: &str, language: &Language) -> usize {
    text.char_indices()
        .find(|&(at, c)| {
            let fits = c.is_alphanumeric()
                || c == '_'
                || (at == 0 && c == '$')
                || (language.dashed_words && c == '-' && at > 0);
            !fits
        })
        .map_or(text.len(), |(at, _)| at)
}

/// How long the number at the start of `text` is: digits, a point followed
/// by a digit, and letters such as `0x`, `1e9` or `10u8`.
fn number_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut end = 0;
    while end < bytes.len() {
        let b = bytes[end];
        let point = b == b'.' && bytes.get(end + 1).is_some_and(u8::is_ascii_digit);
        if b.is_ascii_alphanumeric() || b == b'_' || point {
            end += 1;
        } else {
            break;
        }
    }
    end
}

/// How long the quoted text at the start of `text` is, closing quote and all.
/// Quotes other than the backtick end with their line if left open.
fn quoted_len(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return at + c.len_utf8();
        } else if c == '\n' && quote != '`' {
            return at;
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lang: &str, code: &str) -> Vec<(Kind, String)> {
        let pieces = highlight(lang, code);
        let joined: String = pieces.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(joined, code, "pieces must join back into the code");
        pieces.into_iter().filter(|(kind, _)| *kind != Kind::Plain).collect()
    }

    fn piece(kind: Kind, text: &str) -> (Kind, String) {
        (kind, text.to_string())
    }

    #[test]
    fn rust_reads_keywords_text_numbers_and_lifetimes() {
        let found = kinds(
            "rust",
            "fn get<'a>(x: &'a str) -> Option<u8> { let c = 'x'; 0x1F + 2.5 } // done",
        );
        assert!(found.contains(&piece(Kind::Keyword, "fn")));
        assert!(found.contains(&piece(Kind::Keyword, "let")));
        assert!(found.contains(&piece(Kind::Name, "Option")));
        assert!(found.contains(&piece(Kind::Text, "'x'")));
        assert!(found.contains(&piece(Kind::Number, "0x1F")));
        assert!(found.contains(&piece(Kind::Number, "2.5")));
        assert!(found.contains(&piece(Kind::Comment, "// done")));
        assert!(!found.iter().any(|(kind, text)| *kind == Kind::Text && text.contains("'a")));
    }

    #[test]
    fn other_languages_read_their_own_comments_and_quotes() {
        let py = kinds("python", "def f():\n    \"\"\"Doc\nmore\"\"\"\n    return None  # nothing");
        assert!(py.contains(&piece(Kind::Keyword, "def")));
        assert!(py.contains(&piece(Kind::Text, "\"\"\"Doc\nmore\"\"\"")));
        assert!(py.contains(&piece(Kind::Comment, "# nothing")));

        let sql = kinds("sql", "SELECT name FROM users -- all of them");
        assert!(sql.contains(&piece(Kind::Keyword, "SELECT")));
        assert!(sql.contains(&piece(Kind::Comment, "-- all of them")));

        let html = kinds("html", "<div class=\"a\"><!-- note --></div>");
        assert!(html.contains(&piece(Kind::Keyword, "div")));
        assert!(html.contains(&piece(Kind::Text, "\"a\"")));
        assert!(html.contains(&piece(Kind::Comment, "<!-- note -->")));

        let js = kinds("ts", "const s = `a\nb`; x2 = 3");
        assert!(js.contains(&piece(Kind::Text, "`a\nb`")));
        assert!(!js.iter().any(|(_, text)| text == "2"));
    }

    #[test]
    fn unknown_languages_and_open_quotes_stay_whole() {
        assert_eq!(highlight("", "a \"b"), vec![piece(Kind::Plain, "a \"b")]);
        let open = kinds("js", "let s = \"open\nnext()");
        assert!(open.contains(&piece(Kind::Text, "\"open")));
    }
}
