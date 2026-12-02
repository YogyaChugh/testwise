//! A scan of Kotlin source for `inline` functions and properties. A call to one is copied into the caller, so the
//! caller's bytecode does not mention the file that declares it. Comments and string literals are left out, so a comment
//! that says "do not inline" above a `fun` is not taken for an inline function. Where the file cannot be read as Kotlin
//! (a comment or a string that never ends), the whole text is scanned: the scan errs on the side of finding too much.

/// The names of the `inline fun` and `inline val`/`var` declarations in `source`, in the order they appear.
pub fn inline_declarations(source: &str) -> Vec<String> {
    let code = code_only(source).unwrap_or_else(|| source.to_string());
    let source = code.as_str();
    let words = words(source);
    let mut found = Vec::new();
    for (i, word) in words.iter().enumerate() {
        if word.text != "inline" {
            continue;
        }
        // Skip the modifiers that may sit between `inline` and `fun`, then expect the keyword.
        let keyword = words[i + 1..].iter().take(8).find(|w| !MODIFIERS.contains(&w.text));
        let Some(keyword) = keyword else { continue };
        match keyword.text {
            "fun" | "val" | "var" => found.push(declared_name(&source[keyword.end..])),
            _ => {}
        }
    }
    found
}

/// `source` with every comment and the text of every string and character literal turned into spaces (line breaks kept), or
/// none if a comment or a literal does not end. The code inside a string template (`"${...}"`) stays code.
fn code_only(source: &str) -> Option<String> {
    enum Mode {
        Code,
        LineComment,
        /// Kotlin block comments nest.
        BlockComment(usize),
        Text { raw: bool },
    }
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut mode = Mode::Code;
    // For each string template being read: how many braces were open in it. Its closing brace returns to the string.
    let mut templates: Vec<(bool, usize)> = Vec::new();
    let mut i = 0;
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match mode {
            Mode::Code => {
                if c == '/' && next == Some('/') {
                    mode = Mode::LineComment;
                    out.push_str("  ");
                    i += 2;
                    continue;
                }
                if c == '/' && next == Some('*') {
                    mode = Mode::BlockComment(1);
                    out.push_str("  ");
                    i += 2;
                    continue;
                }
                if c == '"' {
                    let raw = next == Some('"') && chars.get(i + 2) == Some(&'"');
                    let width = if raw { 3 } else { 1 };
                    out.push_str(&" ".repeat(width));
                    i += width;
                    mode = Mode::Text { raw };
                    continue;
                }
                if c == '\'' {
                    // A character literal: 'a', '\'', '\u0041'.
                    let mut end = i + 1;
                    while end < chars.len() && chars[end] != '\'' {
                        end += if chars[end] == '\\' { 2 } else { 1 };
                    }
                    if end >= chars.len() {
                        return None;
                    }
                    out.extend(chars[i..=end].iter().map(|c| blank(*c)));
                    i = end + 1;
                    continue;
                }
                if let Some((raw, depth)) = templates.last_mut() {
                    if c == '{' {
                        *depth += 1;
                    } else if c == '}' {
                        if *depth == 0 {
                            let raw = *raw;
                            templates.pop();
                            out.push(' ');
                            i += 1;
                            mode = Mode::Text { raw };
                            continue;
                        }
                        *depth -= 1;
                    }
                }
                out.push(c);
                i += 1;
            }
            Mode::LineComment => {
                if c == '\n' {
                    mode = Mode::Code;
                }
                out.push(blank(c));
                i += 1;
            }
            Mode::BlockComment(depth) => {
                if c == '*' && next == Some('/') {
                    out.push_str("  ");
                    i += 2;
                    mode = if depth == 1 { Mode::Code } else { Mode::BlockComment(depth - 1) };
                } else if c == '/' && next == Some('*') {
                    out.push_str("  ");
                    i += 2;
                    mode = Mode::BlockComment(depth + 1);
                } else {
                    out.push(blank(c));
                    i += 1;
                }
            }
            Mode::Text { raw } => {
                if !raw && c == '\\' {
                    out.push(' ');
                    if let Some(escaped) = next {
                        out.push(blank(escaped));
                    }
                    i += 2;
                } else if c == '$' && next == Some('{') {
                    out.push_str("  ");
                    i += 2;
                    templates.push((raw, 0));
                    mode = Mode::Code;
                } else if c == '"' && (!raw || (next == Some('"') && chars.get(i + 2) == Some(&'"'))) {
                    // A raw string may end in more than three quotes: the last three close it.
                    let mut width = if raw { 3 } else { 1 };
                    while raw && chars.get(i + width) == Some(&'"') {
                        width += 1;
                    }
                    out.push_str(&" ".repeat(width));
                    i += width;
                    mode = Mode::Code;
                } else {
                    out.push(blank(c));
                    i += 1;
                }
            }
        }
    }
    matches!(mode, Mode::Code | Mode::LineComment).then_some(out).filter(|_| templates.is_empty())
}

const MODIFIERS: [&str; 14] = [
    "public", "private", "internal", "protected", "operator", "infix", "tailrec", "suspend", "external", "override", "open", "final", "inline", "actual",
];

struct Word<'a> {
    text: &'a str,
    end: usize,
}

fn words(source: &str) -> Vec<Word<'_>> {
    let mut words = Vec::new();
    let mut start = None;
    for (index, ch) in source.char_indices() {
        let part_of_word = ch.is_alphanumeric() || ch == '_' || ch == '$';
        match (part_of_word, start) {
            (true, None) => start = Some(index),
            (false, Some(from)) => {
                words.push(Word { text: &source[from..index], end: index });
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        words.push(Word { text: &source[from..], end: source.len() });
    }
    words
}

/// The name in what follows `fun` (or `val`): skips type parameters and a receiver, as in `<T> List<T>.last(`.
fn declared_name(after_keyword: &str) -> String {
    let mut depth = 0;
    let mut cleaned = String::new();
    for ch in after_keyword.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            '(' | '=' | ':' | '{' | '\n' if depth == 0 && !cleaned.trim().is_empty() => break,
            _ if depth == 0 => cleaned.push(ch),
            _ => {}
        }
    }
    let first_token = cleaned.split_whitespace().next().unwrap_or("");
    first_token.rsplit('.').next().unwrap_or("").trim_matches('`').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_plain_and_generic_inline_functions() {
        let source = "inline fun money(cents: Int): String = \"\"\npublic inline fun <T> List<T>.second(): T = this[1]\n";
        assert_eq!(inline_declarations(source), vec!["money", "second"]);
    }

    #[test]
    fn finds_inline_properties_and_functions_with_other_modifiers() {
        let source = "private inline val twice get() = 2\nsuspend inline fun run() {}\n";
        assert_eq!(inline_declarations(source), vec!["twice", "run"]);
    }

    #[test]
    fn ignores_noinline_crossinline_and_inline_classes() {
        let source = "fun a(noinline f: () -> Unit, crossinline g: () -> Unit) {}\ninline class Id(val v: Int)\n@JvmInline value class Name(val s: String)\n";
        assert!(inline_declarations(source).is_empty());
    }

    #[test]
    fn comments_and_strings_that_say_inline_are_not_declarations() {
        let source = "// do not inline\nfun a() = 1\n/* inline\n   val b = 2 /* nested inline */ fun c() */\nval d = \"inline fun e\"\nval f = \"\"\"\ninline val g\n\"\"\"\nval h = '\"'\nval i = \"${\"inline\".length} inline val j\"\n";
        assert!(inline_declarations(source).is_empty(), "{:?}", inline_declarations(source));
    }

    #[test]
    fn code_after_strings_comments_and_templates_is_still_scanned() {
        let source = "val a = \"quote \\\" and ${b(\"nested\")} and $c\" // inline fun not\ninline fun real() = 1\nval raw = \"\"\"x\"\"\"\" \n/* a /* b */ c */ inline val alsoReal get() = 2\n";
        assert_eq!(inline_declarations(source), vec!["real", "alsoReal"]);
    }

    #[test]
    fn a_file_that_cannot_be_read_as_kotlin_is_scanned_whole() {
        // The string never ends: rather than drop the rest, every word counts, as before.
        assert_eq!(inline_declarations("val s = \"never ends\ninline fun hidden() = 1\n"), vec!["hidden"]);
    }

    #[test]
    fn a_file_without_inline_has_none() {
        assert!(inline_declarations("class A { fun b() = 1 }").is_empty());
    }
}
