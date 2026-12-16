//! The texts of `tr!`: their keys in the catalogs, their Rust literals and
//! their format strings. Dependency-free, and shared through `#[path]` by
//! the `tr!` macro (`macros/`), `build.rs` and the program.

// Each of the three uses a part.
#![allow(dead_code)]

/// The key of a text in the catalogs: the FNV-1a hash of its context, the
/// byte 4 and the English text (gettext joins `msgctxt` and `msgid` so), or
/// of the text alone when it has no context (`ctx` empty).
pub const fn key(ctx: &str, text: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    if !ctx.is_empty() {
        h = fnv(h, ctx.as_bytes());
        h = fnv(h, &[4]);
    }
    fnv(h, text.as_bytes())
}

const fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

/// Whether `text` is a format string (`format!`'s syntax) rather than
/// text shown as it is: whether it has a brace.
pub fn is_format(text: &str) -> bool {
    text.contains(['{', '}'])
}

/// A piece of a format string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Text shown as it is; `{{` and `}}` are single braces here.
    Text(&'a str),
    /// A value: `name` a variable's or an argument's name, or empty with
    /// `index` the position of a positional argument; `spec` what follows
    /// the colon (`.1`, `02`), empty without one.
    Arg { name: &'a str, index: usize, spec: &'a str },
}

impl Piece<'_> {
    /// What a value is known by when the pieces of a translation are
    /// matched with those of the English text: `n`, `0`, `x:.1`.
    pub fn id(&self) -> String {
        match *self {
            Piece::Text(_) => String::new(),
            Piece::Arg { name, index, spec } => {
                let mut id = if name.is_empty() { index.to_string() } else { name.to_string() };
                if !spec.is_empty() {
                    id.push(':');
                    id.push_str(spec);
                }
                id
            }
        }
    }
}

/// The pieces of the format string `t`: text and values. Widths and
/// precisions taken from arguments (`{:1$}`, `{:.*}`) are refused.
pub fn parse(t: &str) -> Result<Vec<Piece<'_>>, String> {
    let b = t.as_bytes();
    let mut pieces = Vec::new();
    let (mut i, mut start, mut next) = (0, 0, 0);
    while i < b.len() {
        match b[i] {
            c @ (b'{' | b'}') if b.get(i + 1) == Some(&c) => {
                pieces.push(Piece::Text(&t[start..=i]));
                i += 2;
                start = i;
            }
            b'{' => {
                if start < i {
                    pieces.push(Piece::Text(&t[start..i]));
                }
                let len = t[i..].find('}').ok_or_else(|| format!("an unclosed {{ in {t:?}"))?;
                let inner = &t[i + 1..i + len];
                let (arg, spec) = inner.split_once(':').unwrap_or((inner, ""));
                if spec.contains(['$', '*']) {
                    return Err(format!("a width or precision from an argument in {t:?}"));
                }
                let piece = if arg.is_empty() {
                    next += 1;
                    Piece::Arg { name: "", index: next - 1, spec }
                } else if let Ok(index) = arg.parse() {
                    Piece::Arg { name: "", index, spec }
                } else if arg.chars().all(|c| c == '_' || c.is_alphanumeric()) && !arg.starts_with(|c: char| c.is_ascii_digit()) {
                    Piece::Arg { name: arg, index: 0, spec }
                } else {
                    return Err(format!("{{{inner}}} in {t:?}"));
                };
                pieces.push(piece);
                i += len + 1;
                start = i;
            }
            b'}' => return Err(format!("a single }} in {t:?}")),
            _ => i += 1,
        }
    }
    if start < b.len() {
        pieces.push(Piece::Text(&t[start..]));
    }
    Ok(pieces)
}

/// The ids of the values of a format string, sorted, each once.
pub fn arg_ids(t: &str) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = parse(t)?.iter().filter(|p| matches!(p, Piece::Arg { .. })).map(Piece::id).collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// The value of a Rust string literal as written in the source: `"…"`
/// with its escapes, or raw, `r"…"`, `r#"…"#`.
pub fn unescape_literal(lit: &str) -> Result<String, String> {
    if let Some(raw) = lit.strip_prefix('r') {
        let hashes = raw.len() - raw.trim_start_matches('#').len();
        let body = raw
            .get(hashes + 1..raw.len().saturating_sub(hashes + 1))
            .filter(|_| raw.len() >= 2 * hashes + 2)
            .ok_or_else(|| format!("not a string literal: {lit}"))?;
        return Ok(body.to_string());
    }
    let body = lit
        .strip_prefix('"')
        .and_then(|l| l.strip_suffix('"'))
        .ok_or_else(|| format!("not a string literal: {lit}"))?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some(c @ ('\\' | '"' | '\'')) => out.push(c),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                let v = u8::from_str_radix(&hex, 16).map_err(|_| format!("\\x{hex} in {lit}"))?;
                out.push(char::from(v));
            }
            Some('u') => {
                let hex: String = chars.by_ref().skip(1).take_while(|&c| c != '}').collect();
                let c = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
                out.push(c.ok_or_else(|| format!("\\u{{{hex}}} in {lit}"))?);
            }
            Some('\n') => {
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
            }
            Some('\r') if chars.next_if_eq(&'\n').is_some() => {
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
            }
            other => return Err(format!("the escape \\{} in {lit}", other.map(String::from).unwrap_or_default())),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_format_strings() {
        let p = parse("{{a}} {n} of {} {:02} {1} {x:.1}}}").unwrap();
        let ids: Vec<String> = p.iter().filter(|p| matches!(p, Piece::Arg { .. })).map(Piece::id).collect();
        assert_eq!(ids, ["n", "0", "1:02", "1", "x:.1"]);
        assert_eq!(p[0], Piece::Text("{"));
        assert_eq!(p[1], Piece::Text("a}"));
        assert_eq!(p.last(), Some(&Piece::Text("}")));
        assert!(parse("{:.*}").is_err());
        assert!(parse("a } b").is_err());
        assert!(parse("{a b}").is_err());
        assert_eq!(arg_ids("{b} {a} {b}").unwrap(), ["a", "b"]);
    }

    #[test]
    fn reads_literals() {
        assert_eq!(unescape_literal(r#""a\"b\n\u{a0}\\""#).unwrap(), "a\"b\n\u{a0}\\");
        assert_eq!(unescape_literal("\"one \\\n      two\"").unwrap(), "one two");
        assert_eq!(unescape_literal(r###"r#"a"b"#"###).unwrap(), "a\"b");
        assert_eq!(unescape_literal(r#"r"\n""#).unwrap(), "\\n");
    }

    #[test]
    fn keys_join_the_context() {
        assert_ne!(key("", "Copy"), key("duplicate", "Copy"));
        assert_eq!(key("", "a"), 0xaf63_dc4c_8601_ec8c);
    }
}
