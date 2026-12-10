//! Turns the TeX that models write for math (`$x^2$`, `\frac{a}{b}`,
//! `\begin{pmatrix}…`) into MathML, which the webview draws itself with its own
//! math font, so nothing has to be fetched. It covers the TeX that answers use,
//! not all of LaTeX: a command it does not know is shown as written.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
};

const MATHML_CACHE_CAP: usize = 64;

thread_local! {
    static MATHML_CACHE: RefCell<(HashMap<(String, bool), String>, VecDeque<(String, bool)>)> =
        RefCell::new((HashMap::new(), VecDeque::new()));
}

/// MathML for `tex`, set apart on its own lines when `display` is true.
/// Cached per `(tex, display)` so repeated or re-rendered formulas cost O(1).
pub fn to_mathml(tex: &str, display: bool) -> String {
    let key = (tex.to_string(), display);
    if let Some(hit) = MATHML_CACHE.with(|c| c.borrow().0.get(&key).cloned()) {
        return hit;
    }
    let mut reader = Reader {
        chars: tex.chars().collect(),
        at: 0,
        display,
    };
    let inner = reader.expr(Stop::End);
    let attr = if display { " display=\"block\"" } else { "" };
    let out = format!("<math{attr}><mrow>{inner}</mrow></math>");
    MATHML_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if !c.0.contains_key(&key) {
            if c.0.len() >= MATHML_CACHE_CAP {
                if let Some(oldest) = c.1.pop_front() {
                    c.0.remove(&oldest);
                }
            }
            c.1.push_back(key.clone());
        }
        c.0.insert(key, out.clone());
    });
    out
}

/// What ends a run of math being read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    End,
    Brace,
    Bracket,
    Right,
    Cell,
}

/// One piece of math, with how what follows it is set.
struct Atom {
    markup: String,
    /// Its limits go above and below it when set apart, as a sum's do.
    limits: bool,
    /// A function such as sin, set a little apart from what it is applied to.
    applied: bool,
}

impl Atom {
    fn plain(markup: String) -> Self {
        Self {
            markup,
            limits: false,
            applied: false,
        }
    }
}

struct Reader {
    chars: Vec<char>,
    at: usize,
    display: bool,
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn mo(text: &str) -> String {
    format!("<mo>{}</mo>", esc(text))
}

fn mi(text: &str) -> String {
    format!("<mi>{}</mi>", esc(text))
}

/// A name set upright, as functions and units are.
fn upright(text: &str) -> String {
    format!("<mi mathvariant=\"normal\">{}</mi>", esc(text))
}

/// A bracket that keeps its size, as TeX's do unless `\left` and `\right` ask
/// otherwise.
fn sign(text: &str) -> String {
    const FENCES: [&str; 14] = [
        "(", ")", "[", "]", "|", "{", "}", "⟨", "⟩", "⌊", "⌋", "⌈", "⌉", "‖",
    ];
    if FENCES.contains(&text) {
        format!("<mo stretchy=\"false\">{}</mo>", esc(text))
    } else {
        mo(text)
    }
}

fn space(width: &str) -> String {
    format!("<mspace width=\"{width}\"></mspace>")
}

/// Greek letters, upright when capital as TeX sets them.
fn greek(name: &str) -> Option<String> {
    const LOWER: [(&str, char); 30] = [
        ("alpha", 'α'), ("beta", 'β'), ("gamma", 'γ'), ("delta", 'δ'), ("epsilon", 'ϵ'),
        ("varepsilon", 'ε'), ("zeta", 'ζ'), ("eta", 'η'), ("theta", 'θ'), ("vartheta", 'ϑ'),
        ("iota", 'ι'), ("kappa", 'κ'), ("lambda", 'λ'), ("mu", 'μ'), ("nu", 'ν'), ("xi", 'ξ'),
        ("pi", 'π'), ("varpi", 'ϖ'), ("rho", 'ρ'), ("varrho", 'ϱ'), ("sigma", 'σ'),
        ("varsigma", 'ς'), ("tau", 'τ'), ("upsilon", 'υ'), ("phi", 'ϕ'), ("varphi", 'φ'),
        ("chi", 'χ'), ("psi", 'ψ'), ("omega", 'ω'), ("omicron", 'ο'),
    ];
    const UPPER: [(&str, char); 11] = [
        ("Gamma", 'Γ'), ("Delta", 'Δ'), ("Theta", 'Θ'), ("Lambda", 'Λ'), ("Xi", 'Ξ'),
        ("Pi", 'Π'), ("Sigma", 'Σ'), ("Upsilon", 'Υ'), ("Phi", 'Φ'), ("Psi", 'Ψ'),
        ("Omega", 'Ω'),
    ];
    if let Some(&(_, c)) = LOWER.iter().find(|(n, _)| *n == name) {
        return Some(mi(&c.to_string()));
    }
    UPPER
        .iter()
        .find(|(n, _)| *n == name)
        .map(|&(_, c)| upright(&c.to_string()))
}

/// Operators and relations, drawn as `<mo>`.
fn operator(name: &str) -> Option<&'static str> {
    Some(match name {
        "times" => "×", "cdot" => "⋅", "div" => "÷", "pm" => "±", "mp" => "∓",
        "ast" => "∗", "star" => "⋆", "circ" => "∘", "bullet" => "∙",
        "leq" | "le" => "≤", "geq" | "ge" => "≥", "neq" | "ne" => "≠",
        "leqslant" => "⩽", "geqslant" => "⩾",
        "approx" => "≈", "equiv" => "≡", "sim" => "∼", "simeq" => "≃", "cong" => "≅",
        "propto" => "∝", "ll" => "≪", "gg" => "≫", "doteq" => "≐",
        "in" => "∈", "notin" => "∉", "ni" => "∋", "subset" => "⊂", "subseteq" => "⊆",
        "supset" => "⊃", "supseteq" => "⊇", "cup" => "∪", "cap" => "∩",
        "setminus" => "∖", "wedge" | "land" => "∧", "vee" | "lor" => "∨",
        "neg" | "lnot" => "¬", "forall" => "∀", "exists" => "∃", "nexists" => "∄",
        "to" | "rightarrow" => "→", "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔", "Rightarrow" => "⇒", "Leftarrow" => "⇐",
        "Leftrightarrow" => "⇔", "iff" => "⟺", "implies" => "⟹", "impliedby" => "⟸",
        "mapsto" => "↦", "uparrow" => "↑", "downarrow" => "↓",
        "longrightarrow" => "⟶", "longleftarrow" => "⟵", "longmapsto" => "⟼",
        "hookrightarrow" => "↪", "rightleftharpoons" => "⇌",
        "perp" => "⊥", "parallel" => "∥", "mid" => "∣", "nmid" => "∤",
        "angle" => "∠", "triangle" => "△", "oplus" => "⊕", "otimes" => "⊗", "odot" => "⊙",
        "cdots" => "⋯", "ldots" | "dots" => "…", "vdots" => "⋮", "ddots" => "⋱",
        "langle" => "⟨", "rangle" => "⟩", "lfloor" => "⌊", "rfloor" => "⌋",
        "lceil" => "⌈", "rceil" => "⌉", "vert" | "lvert" | "rvert" => "|",
        "Vert" | "lVert" | "rVert" | "|" => "‖", "colon" => ":", "prime" => "′",
        "{" | "lbrace" => "{", "}" | "rbrace" => "}", "backslash" => "\\",
        "%" => "%", "$" => "$", "&" => "&", "#" => "#", "_" => "_",
        "therefore" => "∴", "because" => "∵", "models" => "⊨", "vdash" => "⊢",
        "dagger" => "†", "ddagger" => "‡", "wr" => "≀", "amalg" => "⨿",
        _ => return None,
    })
}

/// Big operators, and whether their limits go above and below them when set
/// apart: a sum's do, an integral's stay beside it.
fn big_operator(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        "int" => ("∫", false),
        "iint" => ("∬", false),
        "iiint" => ("∭", false),
        "oint" => ("∮", false),
        "sum" => ("∑", true),
        "prod" => ("∏", true),
        "coprod" => ("∐", true),
        "bigcup" => ("⋃", true),
        "bigcap" => ("⋂", true),
        "bigoplus" => ("⨁", true),
        "bigotimes" => ("⨂", true),
        "bigvee" => ("⋁", true),
        "bigwedge" => ("⋀", true),
        "bigsqcup" => ("⨆", true),
        _ => return None,
    })
}

/// Symbols that stand for a thing rather than act on one.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "infty" => "∞", "partial" => "∂", "nabla" => "∇", "emptyset" | "varnothing" => "∅",
        "hbar" => "ℏ", "ell" => "ℓ", "Re" => "ℜ", "Im" => "ℑ", "aleph" => "ℵ",
        "wp" => "℘", "top" => "⊤", "bot" => "⊥", "imath" => "ı", "jmath" => "ȷ",
        "degree" => "°", "checkmark" => "✓", "square" => "□", "Box" => "□",
        _ => return None,
    })
}

/// Functions set upright; those marked take limits below them when set apart.
fn function(name: &str) -> Option<bool> {
    const PLAIN: [&str; 26] = [
        "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh",
        "tanh", "coth", "log", "ln", "lg", "exp", "dim", "ker", "hom", "arg", "deg", "Pr",
        "sgn", "tr", "rank",
    ];
    const LIMITS: [&str; 10] = [
        "lim", "max", "min", "sup", "inf", "limsup", "liminf", "det", "gcd", "argmax",
    ];
    if PLAIN.contains(&name) {
        Some(false)
    } else if LIMITS.contains(&name) || name == "argmin" || name == "lcm" {
        Some(true)
    } else {
        None
    }
}

/// An accent over (or a line under) what follows.
fn accent(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        "hat" | "widehat" => ("^", true),
        "bar" | "overline" => ("¯", true),
        "vec" | "overrightarrow" => ("→", true),
        "dot" => ("˙", true),
        "ddot" => ("¨", true),
        "tilde" | "widetilde" => ("~", true),
        "check" => ("ˇ", true),
        "breve" => ("˘", true),
        "acute" => ("´", true),
        "grave" => ("`", true),
        "underline" => ("_", false),
        "overbrace" => ("⏞", true),
        "underbrace" => ("⏟", false),
        _ => return None,
    })
}

/// A letter in one of the styled alphabets, such as ℝ for `\mathbb{R}`.
fn styled_letter(style: &str, c: char) -> char {
    let offset = |base: u32, from: char| char::from_u32(base + (c as u32 - from as u32));
    let special = match (style, c) {
        ("mathbb", 'C') => Some('ℂ'),
        ("mathbb", 'H') => Some('ℍ'),
        ("mathbb", 'N') => Some('ℕ'),
        ("mathbb", 'P') => Some('ℙ'),
        ("mathbb", 'Q') => Some('ℚ'),
        ("mathbb", 'R') => Some('ℝ'),
        ("mathbb", 'Z') => Some('ℤ'),
        ("mathcal", 'B') => Some('ℬ'),
        ("mathcal", 'E') => Some('ℰ'),
        ("mathcal", 'F') => Some('ℱ'),
        ("mathcal", 'H') => Some('ℋ'),
        ("mathcal", 'I') => Some('ℐ'),
        ("mathcal", 'L') => Some('ℒ'),
        ("mathcal", 'M') => Some('ℳ'),
        ("mathcal", 'R') => Some('ℛ'),
        ("mathfrak", 'C') => Some('ℭ'),
        ("mathfrak", 'H') => Some('ℌ'),
        ("mathfrak", 'I') => Some('ℑ'),
        ("mathfrak", 'R') => Some('ℜ'),
        ("mathfrak", 'Z') => Some('ℨ'),
        _ => None,
    };
    if let Some(s) = special {
        return s;
    }
    let (upper, lower, digit) = match style {
        "mathbf" | "boldsymbol" | "bm" => (0x1D400, Some(0x1D41A), Some(0x1D7CE)),
        "mathbb" => (0x1D538, Some(0x1D552), Some(0x1D7D8)),
        "mathcal" | "mathscr" => (0x1D49C, None, None),
        "mathfrak" => (0x1D504, Some(0x1D51E), None),
        "mathsf" => (0x1D5A0, Some(0x1D5BA), Some(0x1D7E2)),
        "mathtt" => (0x1D670, Some(0x1D68A), Some(0x1D7F6)),
        _ => return c,
    };
    let mapped = match c {
        'A'..='Z' => offset(upper, 'A'),
        'a'..='z' => lower.and_then(|base| offset(base, 'a')),
        '0'..='9' => digit.and_then(|base| offset(base, '0')),
        _ => None,
    };
    mapped.unwrap_or(c)
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, text: &str) -> bool {
        let n = text.chars().count();
        let here: String = self.chars.iter().skip(self.at).take(n).collect();
        if here == text {
            self.at += n;
            true
        } else {
            false
        }
    }

    /// Whether `\name` is next, as a whole command.
    fn at_command(&self, name: &str) -> bool {
        let n = name.chars().count();
        self.peek() == Some('\\')
            && self.chars.iter().skip(self.at + 1).take(n).copied().eq(name.chars())
            && !self.peek_at(n + 1).is_some_and(|c| c.is_ascii_alphabetic())
    }

    /// The name after a backslash: letters, or one other character.
    fn command_name(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
        }
        if self.at == start {
            if let Some(c) = self.peek() {
                self.at += 1;
                return c.to_string();
            }
        }
        self.chars[start..self.at].iter().collect()
    }

    /// The text inside the braces that come next, as written.
    fn raw_group(&mut self) -> String {
        self.skip_space();
        if self.peek() != Some('{') {
            return self.peek().map(|c| {
                self.at += 1;
                c.to_string()
            }).unwrap_or_default();
        }
        self.at += 1;
        let start = self.at;
        let mut depth = 1;
        while let Some(c) = self.peek() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let text = self.chars[start..self.at].iter().collect();
                        self.at += 1;
                        return text;
                    }
                }
                '\\' => self.at += 1,
                _ => {}
            }
            self.at += 1;
        }
        self.chars[start..].iter().collect()
    }

    /// The argument that comes next: a braced group or one piece.
    fn argument(&mut self) -> String {
        self.skip_space();
        if self.peek() == Some('{') {
            self.at += 1;
            format!("<mrow>{}</mrow>", self.expr(Stop::Brace))
        } else {
            self.atom().map(|a| a.markup).unwrap_or_default()
        }
    }

    /// Reads math until `stop`, returning its MathML.
    fn expr(&mut self, stop: Stop) -> String {
        let mut out = String::new();
        loop {
            self.skip_space();
            let Some(c) = self.peek() else { break };
            match c {
                '}' => {
                    self.at += 1;
                    if stop == Stop::Brace {
                        break;
                    }
                    continue;
                }
                ']' if stop == Stop::Bracket => {
                    self.at += 1;
                    break;
                }
                '&' => {
                    if stop == Stop::Cell {
                        break;
                    }
                    self.at += 1;
                    continue;
                }
                '\\' if self.peek_at(1) == Some('\\') => {
                    if stop == Stop::Cell {
                        break;
                    }
                    self.at += 2;
                    continue;
                }
                '\\' if stop == Stop::Cell && self.at_command("end") => break,
                '\\' if stop == Stop::Right && self.at_command("right") => break,
                _ => {}
            }
            let Some(base) = self.atom() else { continue };
            out.push_str(&self.scripts(base));
        }
        out
    }

    /// Subscripts, superscripts and primes after a piece of math.
    fn scripts(&mut self, base: Atom) -> String {
        let mut sub = None;
        let mut sup = None;
        loop {
            self.skip_space();
            match self.peek() {
                Some('_') if sub.is_none() => {
                    self.at += 1;
                    sub = Some(self.argument());
                }
                Some('^') if sup.is_none() => {
                    self.at += 1;
                    sup = Some(self.argument());
                }
                Some('\'') if sup.is_none() => {
                    let mut primes = 0;
                    while self.peek() == Some('\'') {
                        primes += 1;
                        self.at += 1;
                    }
                    sup = Some(mo(match primes {
                        1 => "′",
                        2 => "″",
                        _ => "‴",
                    }));
                }
                _ => break,
            }
        }
        let limits = base.limits && self.display;
        let b = base.markup;
        // A function stands a little apart from what it is applied to
        self.skip_space();
        let apart = if base.applied && self.peek().is_some_and(|c| !matches!(c, '(' | '[' | '}' | '&')) {
            space("0.1667em")
        } else {
            String::new()
        };
        let scripted = match (sub, sup) {
            (None, None) => b,
            (Some(s), None) if limits => format!("<munder>{b}{s}</munder>"),
            (Some(s), None) => format!("<msub>{b}{s}</msub>"),
            (None, Some(p)) if limits => format!("<mover>{b}{p}</mover>"),
            (None, Some(p)) => format!("<msup>{b}{p}</msup>"),
            (Some(s), Some(p)) if limits => format!("<munderover>{b}{s}{p}</munderover>"),
            (Some(s), Some(p)) => format!("<msubsup>{b}{s}{p}</msubsup>"),
        };
        scripted + &apart
    }

    /// One piece of math: a letter, a number, a sign, a group or a command.
    fn atom(&mut self) -> Option<Atom> {
        self.skip_space();
        let c = self.peek()?;
        if c == '{' {
            self.at += 1;
            return Some(Atom::plain(format!("<mrow>{}</mrow>", self.expr(Stop::Brace))));
        }
        if c == '\\' {
            self.at += 1;
            return Some(self.command());
        }
        self.at += 1;
        if c.is_ascii_digit() || (c == '.' && self.peek().is_some_and(|n| n.is_ascii_digit())) {
            let mut number = c.to_string();
            while let Some(n) = self.peek() {
                let point = n == '.' && self.peek_at(1).is_some_and(|d| d.is_ascii_digit());
                if n.is_ascii_digit() || point {
                    number.push(n);
                    self.at += 1;
                } else {
                    break;
                }
            }
            return Some(Atom::plain(format!("<mn>{number}</mn>")));
        }
        if c.is_alphabetic() {
            return Some(Atom::plain(mi(&c.to_string())));
        }
        let markup = match c {
            '(' | ')' | '[' | ']' | '|' => sign(&c.to_string()),
            '-' => mo("−"),
            '*' => mo("∗"),
            '~' => space("0.3333em"),
            '\'' => mo("′"),
            _ => mo(&c.to_string()),
        };
        Some(Atom::plain(markup))
    }

    /// What follows a backslash.
    fn command(&mut self) -> Atom {
        let name = self.command_name();
        let plain = Atom::plain;
        if let Some(markup) = greek(&name) {
            return plain(markup);
        }
        if let Some((op, limits)) = big_operator(&name) {
            return Atom {
                limits,
                ..plain(mo(op))
            };
        }
        if let Some(op) = operator(&name) {
            return plain(sign(op));
        }
        if let Some(sign) = symbol(&name) {
            return plain(mi(sign));
        }
        if let Some(limits) = function(&name) {
            let shown = match name.as_str() {
                "limsup" => "lim sup",
                "liminf" => "lim inf",
                "argmax" => "arg max",
                "argmin" => "arg min",
                other => other,
            };
            return Atom {
                limits,
                applied: true,
                ..plain(upright(shown))
            };
        }
        if let Some((mark, over)) = accent(&name) {
            let body = self.argument();
            let mark = mo(mark);
            return plain(if over {
                format!("<mover accent=\"true\">{body}{mark}</mover>")
            } else {
                format!("<munder accentunder=\"true\">{body}{mark}</munder>")
            });
        }
        match name.as_str() {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let top = self.argument();
                let bottom = self.argument();
                plain(format!("<mfrac>{top}{bottom}</mfrac>"))
            }
            "binom" | "dbinom" | "tbinom" => {
                let top = self.argument();
                let bottom = self.argument();
                plain(format!(
                    "<mrow><mo>(</mo><mfrac linethickness=\"0\">{top}{bottom}</mfrac><mo>)</mo></mrow>"
                ))
            }
            "sqrt" => {
                self.skip_space();
                if self.peek() == Some('[') {
                    self.at += 1;
                    let index = format!("<mrow>{}</mrow>", self.expr(Stop::Bracket));
                    let body = self.argument();
                    plain(format!("<mroot>{body}{index}</mroot>"))
                } else {
                    plain(format!("<msqrt>{}</msqrt>", self.argument()))
                }
            }
            "text" | "textrm" | "textnormal" | "mbox" | "textit" | "textbf" | "texttt" | "textsf" => {
                plain(format!("<mtext>{}</mtext>", esc(&self.raw_group())))
            }
            "operatorname" | "mathrm" | "rm" => {
                let words = self.raw_group();
                plain(upright(words.trim()))
            }
            "mathbb" | "mathbf" | "boldsymbol" | "bm" | "mathcal" | "mathscr" | "mathfrak"
            | "mathsf" | "mathtt" => {
                let words = self.raw_group();
                let simple = words.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
                if simple {
                    let styled: String = words
                        .chars()
                        .filter(|c| *c != ' ')
                        .map(|c| styled_letter(&name, c))
                        .collect();
                    plain(mi(&styled))
                } else {
                    plain(to_inner(&words, self.display))
                }
            }
            "mathit" | "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits"
            | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr"
            | "biggl" | "biggr" | "Biggl" | "Biggr" | "middle" => {
                // Sizes and styles the math font settles by itself
                plain(String::new())
            }
            "left" => {
                let open = self.delimiter();
                let body = self.expr(Stop::Right);
                let close = if self.at_command("right") {
                    self.at += "right".len() + 1;
                    self.delimiter()
                } else {
                    String::new()
                };
                plain(format!("<mrow>{open}{body}{close}</mrow>"))
            }
            "right" => plain(self.delimiter()),
            "begin" => {
                let env = self.raw_group();
                plain(self.environment(env.trim()))
            }
            "end" => {
                self.raw_group();
                plain(String::new())
            }
            "color" | "textcolor" => {
                // Colors are left to the theme
                self.raw_group();
                plain(self.argument())
            }
            "boxed" | "fbox" => plain(self.argument()),
            "not" => {
                let next = self.atom().map(|a| a.markup).unwrap_or_default();
                plain(match next.as_str() {
                    "<mo>=</mo>" => mo("≠"),
                    "<mo>∈</mo>" => mo("∉"),
                    "<mo>⊂</mo>" => mo("⊄"),
                    _ => next,
                })
            }
            "mod" | "bmod" => plain(format!("{}{}", space("0.2222em"), upright("mod"))),
            "pmod" => {
                let body = self.argument();
                plain(format!("<mrow><mo>(</mo>{}{body}<mo>)</mo></mrow>", upright("mod")))
            }
            "," | "thinspace" => plain(space("0.1667em")),
            ":" | ">" | "medspace" => plain(space("0.2222em")),
            ";" | "thickspace" => plain(space("0.2778em")),
            " " => plain(space("0.3333em")),
            "quad" => plain(space("1em")),
            "qquad" => plain(space("2em")),
            "!" | "negthinspace" => plain(String::new()),
            "" => plain(String::new()),
            other => plain(format!("<mtext>\\{}</mtext>", esc(other))),
        }
    }

    /// The delimiter after `\left`, `\right` or a size such as `\big`.
    fn delimiter(&mut self) -> String {
        self.skip_space();
        match self.peek() {
            Some('.') => {
                self.at += 1;
                String::new()
            }
            Some('\\') => {
                self.at += 1;
                let name = self.command_name();
                operator(&name).map(mo).unwrap_or_default()
            }
            Some(c) => {
                self.at += 1;
                mo(&c.to_string())
            }
            None => String::new(),
        }
    }

    /// `\begin{…}` … `\end{…}`: matrices, cases and aligned equations.
    fn environment(&mut self, env: &str) -> String {
        if env == "array" || env == "alignat" || env == "alignat*" {
            // The column layout
            self.raw_group();
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut row = Vec::new();
        loop {
            let cell = self.expr(Stop::Cell);
            row.push(cell);
            if self.eat("&") {
                continue;
            }
            if self.eat("\\\\") {
                // A line's spacing, as in \\[2pt]
                self.skip_space();
                if self.peek() == Some('[') {
                    while self.peek().is_some_and(|c| c != ']') {
                        self.at += 1;
                    }
                    self.at += 1;
                }
                rows.push(std::mem::take(&mut row));
                continue;
            }
            if self.at_command("end") {
                self.at += "end".len() + 1;
                self.raw_group();
            }
            if !(row.len() == 1 && row[0].is_empty()) {
                rows.push(row);
            }
            break;
        }

        let aligned = matches!(
            env,
            "aligned" | "align" | "align*" | "split" | "alignat" | "alignat*" | "eqnarray"
        );
        let cases = matches!(env, "cases" | "dcases" | "rcases");
        let table_attrs = if aligned {
            " columnalign=\"right left right left\" columnspacing=\"0em 1em\""
        } else if cases {
            " columnalign=\"left left\" columnspacing=\"1em\""
        } else {
            ""
        };
        let body: String = rows
            .into_iter()
            .map(|cells| {
                let cells: String = cells
                    .into_iter()
                    .map(|cell| format!("<mtd><mrow>{cell}</mrow></mtd>"))
                    .collect();
                format!("<mtr>{cells}</mtr>")
            })
            .collect();
        let table = format!("<mtable{table_attrs}>{body}</mtable>");
        let (open, close) = match env {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "cases" | "dcases" => ("{", ""),
            "rcases" => ("", "}"),
            _ => ("", ""),
        };
        let fence = |sign: &str| if sign.is_empty() { String::new() } else { mo(sign) };
        format!("<mrow>{}{table}{}</mrow>", fence(open), fence(close))
    }
}

/// MathML for TeX read inside another command, without its own `<math>`.
fn to_inner(tex: &str, display: bool) -> String {
    let mut reader = Reader {
        chars: tex.chars().collect(),
        at: 0,
        display,
    };
    format!("<mrow>{}</mrow>", reader.expr(Stop::End))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_fractions_roots_and_scripts() {
        let m = to_mathml(r"\frac{a+1}{\sqrt{x^2_i}} - \sqrt[3]{y}", false);
        assert!(m.starts_with("<math><mrow>"));
        assert!(m.contains("<mfrac><mrow><mi>a</mi><mo>+</mo><mn>1</mn></mrow>"));
        assert!(m.contains("<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>"));
        assert!(m.contains("<mo>−</mo>"));
        assert!(m.contains("<mroot><mrow><mi>y</mi></mrow><mrow><mn>3</mn></mrow></mroot>"));
    }

    #[test]
    fn big_operators_take_limits_above_and_below_when_set_apart() {
        let shown = to_mathml(r"\sum_{n=1}^{\infty} \frac{1}{n^2} = \frac{\pi^2}{6}", true);
        assert!(shown.starts_with("<math display=\"block\">"));
        assert!(shown.contains("<munderover><mo>∑</mo>"));
        assert!(shown.contains("<mi>∞</mi>"));
        assert!(shown.contains("<mi>π</mi>"));
        let inline = to_mathml(r"\sum_{n=1}^{N} n", false);
        assert!(inline.contains("<msubsup><mo>∑</mo>"));
        let limit = to_mathml(r"\lim_{x \to 0} \sin x", true);
        assert!(limit.contains("<munder><mi mathvariant=\"normal\">lim</mi>"));
        assert!(limit.contains("<mo>→</mo>"));
    }

    #[test]
    fn matrices_cases_and_alphabets() {
        let m = to_mathml(r"\begin{pmatrix} 1 & 0 \\ 0 & 1 \end{pmatrix}", true);
        assert!(m.contains("<mo>(</mo><mtable><mtr><mtd><mrow><mn>1</mn></mrow></mtd>"));
        assert_eq!(m.matches("<mtr>").count(), 2);
        assert!(m.contains("</mtable><mo>)</mo>"));
        let c = to_mathml(r"f(x) = \begin{cases} x & x \ge 0 \\ -x & \text{otherwise} \end{cases}", true);
        assert!(c.contains("<mo>{</mo><mtable columnalign=\"left left\""));
        assert!(c.contains("<mtext>otherwise</mtext>"));
        assert!(to_mathml(r"x \in \mathbb{R}", false).contains("<mi>ℝ</mi>"));
        assert!(to_mathml(r"\mathbf{v}", false).contains("<mi>𝐯</mi>"));
    }

    #[test]
    fn text_is_escaped_and_unknown_commands_are_shown() {
        let m = to_mathml(r"a < b \text{<script>} \weird", false);
        assert!(m.contains("<mo>&lt;</mo>"));
        assert!(m.contains("<mtext>&lt;script&gt;</mtext>"));
        assert!(m.contains("<mtext>\\weird</mtext>"));
        assert!(!m.contains("<script"));
        // Unclosed groups and stray braces still end
        let _ = to_mathml(r"\frac{a}{", false);
        let _ = to_mathml(r"}}\left( x", true);
        let _ = to_mathml(r"\begin{matrix} a & b", true);
    }

    #[test]
    fn brackets_keep_their_size_and_integrals_keep_limits_beside() {
        let m = to_mathml(r"f(x) + \int_0^1 \sin x \, dx", true);
        assert!(m.contains("<mo stretchy=\"false\">(</mo>"));
        assert!(m.contains("<msubsup><mo>∫</mo>"));
        assert!(m.contains("<mi mathvariant=\"normal\">sin</mi><mspace width=\"0.1667em\">"));
        assert!(!to_mathml(r"\sin(x)", false).contains("mspace"));
    }

    #[test]
    fn accents_and_left_right() {
        let m = to_mathml(r"\hat{x} + \left( \frac{a}{b} \right]", false);
        assert!(m.contains("<mover accent=\"true\"><mrow><mi>x</mi></mrow><mo>^</mo></mover>"));
        assert!(m.contains("<mrow><mo>(</mo><mfrac>"));
        assert!(m.contains("</mfrac><mo>]</mo></mrow>"));
    }
}
