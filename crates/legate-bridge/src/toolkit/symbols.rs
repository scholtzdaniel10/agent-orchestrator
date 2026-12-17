//! Outlines of source files: the functions, types and their line ranges, without the bodies.
//!
//! ponytail: a lexer that blanks strings and comments, then matches braces (or indentation for
//! Python). Not a parser: odd syntax such as Rust raw strings or PHP heredocs holding braces can
//! shift a range. Swap in tree-sitter per language if outlines prove wrong on real projects.

/// One function, type or block-holding item, with 1-based inclusive lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
    /// How many outlined items hold this one, such as 1 for a method in a class.
    pub depth: usize,
}

/// The items in `text`, a file with extension `ext`, in the order they start.
pub fn outline(text: &str, ext: &str) -> Vec<Symbol> {
    let Some(lang) = Lang::of(ext) else {
        return Vec::new();
    };
    let code = blank(text, lang);
    if lang == Lang::Python {
        indent_outline(&code)
    } else {
        brace_outline(&code, lang)
    }
}

/// One item's lines. `name` may name its holder too: `Type::method` or `Type.method`.
pub fn read_symbol(text: &str, ext: &str, name: &str) -> Option<(usize, usize, String)> {
    let symbols = outline(text, ext);
    let symbol = &symbols[*find(&symbols, name).first()?];
    let lines: Vec<&str> = text.lines().collect();
    let body = lines
        .get(symbol.start - 1..symbol.end.min(lines.len()))?
        .join("\n");
    Some((symbol.start, symbol.end, body))
}

/// Where the items called `name` are in `symbols`. `name` may name its holder too.
pub fn find(symbols: &[Symbol], name: &str) -> Vec<usize> {
    let (parent, child) = match name.rsplit_once("::").or_else(|| name.rsplit_once('.')) {
        Some((parent, child)) => (
            Some(parent.rsplit(['.', ':']).next().unwrap_or(parent)),
            child,
        ),
        None => (None, name),
    };
    (0..symbols.len())
        .filter(|&at| {
            symbols[at].name == child
                && parent.is_none_or(|parent| {
                    holder(symbols, at).is_some_and(|holder| holder.name == parent)
                })
        })
        .collect()
}

/// The item that holds `symbols[at]`: the last one before it a level up.
fn holder(symbols: &[Symbol], at: usize) -> Option<&Symbol> {
    let depth = symbols[at].depth.checked_sub(1)?;
    symbols[..at]
        .iter()
        .rev()
        .find(|symbol| symbol.depth == depth)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    Script,
    Php,
    Go,
    /// Java, C#, Kotlin, Swift, Scala, Dart: methods are `type name(...) {`.
    Curly,
    /// C and C++, where functions at the top level also take that form.
    C,
    Python,
}

impl Lang {
    fn of(ext: &str) -> Option<Lang> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "rs" => Lang::Rust,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => Lang::Script,
            "php" => Lang::Php,
            "go" => Lang::Go,
            "java" | "cs" | "kt" | "kts" | "swift" | "scala" | "dart" => Lang::Curly,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => Lang::C,
            "py" | "pyi" => Lang::Python,
            _ => return None,
        })
    }
}

/// `text` with every string and comment character turned into a space, line for line.
fn blank(text: &str, lang: Lang) -> Vec<String> {
    #[derive(Clone, Copy, PartialEq)]
    enum In {
        Code,
        Block,
        Str(char),
        Triple(char),
    }
    let mut state = In::Code;
    let mut out = Vec::new();
    for line in text.lines() {
        let chars: Vec<char> = line.chars().collect();
        let mut code = String::with_capacity(line.len());
        let mut at = 0;
        while at < chars.len() {
            let ch = chars[at];
            let next = chars.get(at + 1).copied();
            match state {
                In::Block => {
                    if ch == '*' && next == Some('/') {
                        state = In::Code;
                        code.push_str("  ");
                        at += 2;
                        continue;
                    }
                    code.push(' ');
                }
                In::Str(quote) => {
                    if ch == '\\' {
                        code.push_str(if next.is_some() { "  " } else { " " });
                        at += 2;
                        continue;
                    }
                    if ch == quote {
                        state = In::Code;
                        code.push(quote);
                    } else {
                        code.push(' ');
                    }
                }
                In::Triple(quote) => {
                    if ch == quote && next == Some(quote) && chars.get(at + 2) == Some(&quote) {
                        state = In::Code;
                        code.push_str("   ");
                        at += 3;
                        continue;
                    }
                    code.push(' ');
                }
                In::Code => {
                    let hash_comment = ch == '#'
                        && (lang == Lang::Python || (lang == Lang::Php && next != Some('[')));
                    if (ch == '/' && next == Some('/') && lang != Lang::Python) || hash_comment {
                        code.extend(std::iter::repeat_n(' ', chars.len() - at));
                        break;
                    }
                    if ch == '/' && next == Some('*') && lang != Lang::Python {
                        state = In::Block;
                        code.push_str("  ");
                        at += 2;
                        continue;
                    }
                    if lang == Lang::Python
                        && (ch == '"' || ch == '\'')
                        && next == Some(ch)
                        && chars.get(at + 2) == Some(&ch)
                    {
                        state = In::Triple(ch);
                        code.push_str("   ");
                        at += 3;
                        continue;
                    }
                    let opens = match ch {
                        '"' => true,
                        '`' => matches!(lang, Lang::Script | Lang::Go),
                        '\'' => lang != Lang::Rust || is_char_literal(&chars[at..]),
                        _ => false,
                    };
                    if opens {
                        state = In::Str(ch);
                    }
                    code.push(ch);
                }
            }
            at += 1;
        }
        // Strings end with their line, except templates and where the language lets them span
        // lines; a stray quote, such as one in a regex, then only blanks one line.
        if let In::Str(quote) = state
            && quote != '`'
            && !matches!(lang, Lang::Rust | Lang::Php)
        {
            state = In::Code;
        }
        out.push(code);
    }
    out
}

/// Rust: `'x'` or `'\n'` is a char; `'a` is a lifetime.
fn is_char_literal(rest: &[char]) -> bool {
    match rest.get(1) {
        Some('\\') => true,
        Some(_) => rest.get(2) == Some(&'\''),
        None => false,
    }
}

/// Kinds that hold other items; anything else is a body Legate does not outline into.
fn holds_items(kind: &str) -> bool {
    matches!(
        kind,
        "class"
            | "interface"
            | "trait"
            | "impl"
            | "mod"
            | "namespace"
            | "object"
            | "struct"
            | "enum"
            | "type"
    )
}

struct Frame {
    /// Index into the outline when this brace opened an item.
    symbol: Option<usize>,
}

fn brace_outline(code: &[String], lang: Lang) -> Vec<Symbol> {
    let mut symbols: Vec<Symbol> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut pending: Option<(String, &'static str, usize)> = None;
    // Inside the pending header's signature: parentheses, generics, and braces of type literals
    // such as `Promise<A & { b: number }>`, which are not the body.
    let (mut parens, mut angles, mut literals) = (0i32, 0i32, 0i32);
    // The last character before this one that is not a space: a `{` after `:` or `|` is a type.
    let mut last = ' ';
    for (index, line) in code.iter().enumerate() {
        let number = index + 1;
        let holder = frames
            .iter()
            .rev()
            .find_map(|frame| frame.symbol)
            .map(|at| symbols[at].kind);
        if holder.is_none_or(holds_items)
            && let Some((name, kind)) = header(line.trim(), lang, holder.is_some())
        {
            pending = Some((name, kind, number));
            (parens, angles, literals) = (0, 0, 0);
        }
        for ch in line.chars() {
            let in_signature = parens > 0
                || angles > 0
                || literals > 0
                || (ch == '{' && matches!(last, ':' | '|' | '&' | ',' | '<' | '('));
            if !ch.is_whitespace() {
                last = ch;
            }
            match ch {
                '(' => parens += 1,
                ')' => parens -= 1,
                '<' if pending.is_some() => angles += 1,
                '>' if pending.is_some() => angles -= 1,
                ';' if !in_signature => pending = None,
                '{' if pending.is_some() && in_signature => {
                    literals += 1;
                    frames.push(Frame { symbol: None });
                }
                '{' => {
                    let symbol = pending.take().map(|(name, kind, start)| {
                        let depth = frames.iter().filter(|frame| frame.symbol.is_some()).count();
                        symbols.push(Symbol {
                            name,
                            kind,
                            start,
                            end: start,
                            depth,
                        });
                        symbols.len() - 1
                    });
                    frames.push(Frame { symbol });
                }
                '}' => {
                    if pending.is_some() && literals > 0 {
                        literals -= 1;
                    } else {
                        pending = None;
                    }
                    if let Some(Frame { symbol: Some(at) }) = frames.pop() {
                        symbols[at].end = number;
                    }
                }
                _ => {}
            }
        }
    }
    for frame in frames {
        if let Some(at) = frame.symbol {
            symbols[at].end = code.len();
        }
    }
    symbols
}

const MODIFIERS: &[&str] = &[
    "pub",
    "export",
    "default",
    "async",
    "unsafe",
    "static",
    "public",
    "private",
    "protected",
    "abstract",
    "final",
    "override",
    "readonly",
    "internal",
    "virtual",
    "sealed",
    "partial",
    "open",
    "declare",
    "inline",
    "suspend",
    "extern",
    "data",
    "inner",
];

const NOT_NAMES: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "return",
    "new",
    "else",
    "do",
    "try",
    "using",
    "lock",
    "foreach",
    "synchronized",
    "with",
    "function",
    "match",
    "loop",
    "sizeof",
    "typeof",
    "await",
    "yield",
    "throw",
    "elseif",
    "when",
];

/// The item a line starts, as (name, kind), if it starts one.
fn header(line: &str, lang: Lang, in_item: bool) -> Option<(String, &'static str)> {
    let mut rest = line;
    loop {
        let word = first_word(rest);
        let spaced = rest[word.len()..].starts_with(char::is_whitespace);
        if word == "pub" && rest[3..].starts_with('(') {
            rest = rest[rest.find(')')? + 1..].trim_start();
        } else if MODIFIERS.contains(&word) && spaced {
            rest = rest[word.len()..].trim_start();
            if rest.starts_with('"') {
                // extern "C"
                rest = rest[1..].split_once('"')?.1.trim_start();
            }
        } else {
            break;
        }
    }
    let word = first_word(rest);
    let after = rest[word.len()..].trim_start();
    if matches!(word, "const" | "let" | "var") && lang == Lang::Script {
        let name = ident(after)?;
        let value = after[name.len()..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let callable =
            value.contains("=>") || value.starts_with("function") || value.starts_with("async");
        return callable.then(|| (name.to_string(), "const"));
    }
    if word == "const" && lang == Lang::Rust {
        return header(after, lang, in_item);
    }
    let kind = match word {
        "fn" if lang == Lang::Rust => "fn",
        "function" => "function",
        "func" if lang == Lang::Go => {
            let after = if after.starts_with('(') {
                after[after.find(')')? + 1..].trim_start()
            } else {
                after
            };
            return Some((ident(after)?.to_string(), "func"));
        }
        "fun" | "func" | "def" if lang == Lang::Curly => "function",
        "impl" if lang == Lang::Rust => return Some((impl_name(after)?, "impl")),
        "class" => "class",
        "interface" => "interface",
        "trait" => "trait",
        "enum" => "enum",
        "struct" => "struct",
        "namespace" => "namespace",
        "object" => "object",
        "type" => "type",
        "mod" if lang == Lang::Rust => "mod",
        _ => return method(rest, lang, in_item),
    };
    let after = after.trim_start_matches('*').trim_start();
    Some((ident(after)?.to_string(), kind))
}

/// `name(...)` with only a return type and modifiers before it, inside a class (or at the top
/// level in C and C++).
fn method(line: &str, lang: Lang, in_item: bool) -> Option<(String, &'static str)> {
    let allowed = match lang {
        Lang::Script | Lang::Curly => in_item,
        Lang::C => true,
        _ => false,
    };
    if !allowed {
        return None;
    }
    let open = line.find('(')?;
    let before = line[..open].trim_end();
    let name_start = before
        .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .map_or(0, |at| at + 1);
    let name = &before[name_start..];
    let lead = &before[..name_start];
    let plain = lead
        .chars()
        .all(|ch| ch.is_alphanumeric() || " _<>,[]?*&:.".contains(ch));
    let first = name.chars().next()?;
    if !plain || NOT_NAMES.contains(&name) || first.is_ascii_digit() {
        return None;
    }
    if lead
        .split_whitespace()
        .any(|word| NOT_NAMES.contains(&word))
    {
        return None;
    }
    Some((
        name.to_string(),
        if in_item { "method" } else { "function" },
    ))
}

/// The type an `impl` block is for: `impl<T> Display for Point<T>` is `Point`.
fn impl_name(after: &str) -> Option<String> {
    let mut rest = after;
    if rest.starts_with('<') {
        let mut depth = 0;
        for (at, ch) in rest.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                rest = rest[at + 1..].trim_start();
                break;
            }
        }
    }
    let target = rest.split_once(" for ").map_or(rest, |(_, target)| target);
    let path = target
        .split(|ch: char| ch == '<' || ch == '{' || ch.is_whitespace())
        .next()?;
    let name = path.rsplit("::").next()?;
    (!name.is_empty()).then(|| name.to_string())
}

fn first_word(text: &str) -> &str {
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

fn ident(text: &str) -> Option<&str> {
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .unwrap_or(text.len());
    (end > 0).then(|| &text[..end])
}

fn indent_outline(code: &[String]) -> Vec<Symbol> {
    let mut symbols: Vec<Symbol> = Vec::new();
    // Open items: (index into symbols, indent of the header).
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last_code = 0;
    for (index, line) in code.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line.len() - trimmed.len();
        while let Some(&(at, header_indent)) = open.last() {
            if indent > header_indent {
                break;
            }
            symbols[at].end = last_code;
            open.pop();
        }
        last_code = index + 1;
        let in_def = open
            .last()
            .is_some_and(|&(at, _)| symbols[at].kind == "def");
        let text = trimmed.strip_prefix("async ").unwrap_or(trimmed);
        let (kind, rest) = if let Some(rest) = text.strip_prefix("def ") {
            ("def", rest)
        } else if let Some(rest) = text.strip_prefix("class ") {
            ("class", rest)
        } else {
            continue;
        };
        if in_def {
            continue;
        }
        let Some(name) = ident(rest.trim_start()) else {
            continue;
        };
        symbols.push(Symbol {
            name: name.to_string(),
            kind,
            start: index + 1,
            end: index + 1,
            depth: open.len(),
        });
        open.push((symbols.len() - 1, indent));
    }
    for (at, _) in open {
        symbols[at].end = last_code;
    }
    symbols
}

#[cfg(test)]
#[path = "symbols_tests.rs"]
mod tests;
