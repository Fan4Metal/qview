//! The catalogs of translations, `lang/<language>.po`: gettext's PO files,
//! which Poedit, Weblate and Crowdin edit. Read by `build.rs`, which
//! compiles them into the program, and by the tests. Dependency-free.
//!
//! What is read: `msgctxt`, `msgid`, `msgstr`, strings continued on the
//! next lines, the `fuzzy` flag; comments and obsolete entries (`#~`) are
//! skipped. Plural forms are not used.

// build.rs and the tests use different parts.
#![allow(dead_code)]

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Empty without a context.
    pub ctx: String,
    pub id: String,
    /// Empty when not translated yet.
    pub text: String,
    /// Marked as needing a look: not used until the mark is removed.
    pub fuzzy: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    None,
    Ctx,
    Id,
    Text,
}

/// The entries of a catalog, the header (the empty `msgid`) left out.
pub fn parse(src: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    let mut entry = Entry::default();
    let mut field = Field::None;
    let mut started = false;
    let mut finish = |entry: &mut Entry, started: &mut bool| {
        let e = std::mem::take(entry);
        if *started && !e.id.is_empty() {
            entries.push(e);
        }
        *started = false;
    };
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        let at = |e: String| format!("line {}: {e}", n + 1);
        if line.is_empty() || line.starts_with("#~") {
            continue;
        }
        if let Some(flags) = line.strip_prefix("#,") {
            if started {
                finish(&mut entry, &mut started);
            }
            entry.fuzzy = flags.split(',').any(|f| f.trim() == "fuzzy");
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let (keyword, rest) = match line.split_once(' ') {
            Some((k, r)) if !line.starts_with('"') => (k, r.trim()),
            _ => ("", line),
        };
        let value = unquote(rest).map_err(at)?;
        let next = match keyword {
            "msgctxt" => Field::Ctx,
            "msgid" => Field::Id,
            "msgstr" => Field::Text,
            "" if field != Field::None => {
                match field {
                    Field::Ctx => entry.ctx.push_str(&value),
                    Field::Id => entry.id.push_str(&value),
                    Field::Text => entry.text.push_str(&value),
                    Field::None => {}
                }
                continue;
            }
            other => return Err(at(format!("unexpected {other:?}"))),
        };
        // A new entry starts with its msgctxt, or its msgid when it has
        // none (its flags, before it, have finished the one before).
        if (next == Field::Ctx || (next == Field::Id && field != Field::Ctx)) && started {
            finish(&mut entry, &mut started);
        }
        started = true;
        field = next;
        match next {
            Field::Ctx => entry.ctx = value,
            Field::Id => entry.id = value,
            Field::Text => entry.text = value,
            Field::None => {}
        }
    }
    finish(&mut entry, &mut started);
    Ok(entries)
}

/// The value of a quoted PO string.
fn unquote(s: &str) -> Result<String, String> {
    let body = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or_else(|| format!("not a quoted string: {s}"))?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(c @ ('\\' | '"')) => out.push(c),
            other => return Err(format!("the escape \\{}", other.map(String::from).unwrap_or_default())),
        }
    }
    Ok(out)
}

/// `s` as a quoted PO string.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_entries() {
        let src = r#"# header
msgid ""
msgstr ""
"Language: ru\n"

#: src/app.rs
msgid "Delete"
msgstr "Удалить"

msgctxt "duplicate"
msgid "Copy"
msgstr "Копия"

#, fuzzy
msgid "Two\n"
"lines"
msgstr "Две\n"
"строки \"в\" кавычках"

msgid "Not yet"
msgstr ""

#~ msgid "Gone"
#~ msgstr "Нет"
"#;
        let e = parse(src).unwrap();
        assert_eq!(e.len(), 4);
        assert_eq!((e[0].ctx.as_str(), e[0].id.as_str(), e[0].text.as_str(), e[0].fuzzy), ("", "Delete", "Удалить", false));
        assert_eq!((e[1].ctx.as_str(), e[1].text.as_str()), ("duplicate", "Копия"));
        assert_eq!((e[2].id.as_str(), e[2].text.as_str(), e[2].fuzzy), ("Two\nlines", "Две\nстроки \"в\" кавычках", true));
        assert_eq!((e[3].id.as_str(), e[3].text.as_str(), e[3].fuzzy), ("Not yet", "", false));
        assert_eq!(quote("a\"b\\\n"), r#""a\"b\\\n""#);
        assert!(parse("msgid \"a\"\nmsgstr \"\\q\"").is_err());
    }
}
