//! A scan of Kotlin source for `inline` functions and properties. A call to one is copied into the caller, so the
//! caller's bytecode does not mention the file that declares it. The scan errs on the side of finding too much:
//! a comment or a string that says `inline fun` counts.

/// The names of the `inline fun` and `inline val`/`var` declarations in `source`, in the order they appear.
pub fn inline_declarations(source: &str) -> Vec<String> {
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
    fn a_file_without_inline_has_none() {
        assert!(inline_declarations("class A { fun b() = 1 }").is_empty());
    }
}
