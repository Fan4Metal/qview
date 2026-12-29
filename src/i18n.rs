//! Interface language: English, Russian or Simplified Chinese, taken from
//! the language of the Windows interface unless chosen in the settings.
//!
//! The code holds the English texts: `tr!("Delete")`, `tr!("Files renamed:
//! {n}")` (the `tr!` macro, `macros/`). The English text is the key of the
//! translations, which are in gettext's catalogs `lang/<language>.po`,
//! compiled into the program by `build.rs` (`catalogs.rs`, sorted tables of
//! keys and texts); `tools/i18n.py` brings the catalogs and their template
//! `lang/qview.pot` up to date with the code. A text without a translation
//! is shown in English. A text meant in two senses gets a context:
//! `tr!(ctx = "duplicate", "Copy")`.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

pub mod template;

#[cfg(test)]
mod po;

/// The catalogs: `RU`, `ZH_HANS`, a table of `(key, text)` each.
mod catalogs {
    include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Ru,
    /// Simplified Chinese.
    ZhHans,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Ru, Lang::ZhHans];

    /// Its BCP 47 tag, the name of its catalog and of the setting.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::ZhHans => "zh-Hans",
        }
    }

    /// Its name in itself, as the language is listed in the settings: it
    /// can be found whatever the interface shows.
    pub fn own_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
            Lang::ZhHans => "简体中文",
        }
    }

    fn catalog(self) -> &'static [(u64, &'static str)] {
        match self {
            Lang::En => &[],
            Lang::Ru => catalogs::RU,
            Lang::ZhHans => catalogs::ZH_HANS,
        }
    }
}

/// The language as kept in the settings: a fixed one, or the system's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LangChoice {
    #[default]
    System,
    Fixed(Lang),
}

impl LangChoice {
    pub const ALL: [LangChoice; 4] =
        [LangChoice::System, LangChoice::Fixed(Lang::En), LangChoice::Fixed(Lang::Ru), LangChoice::Fixed(Lang::ZhHans)];

    pub fn resolve(self) -> Lang {
        match self {
            LangChoice::System => system_lang(),
            LangChoice::Fixed(lang) => lang,
        }
    }

    /// Name in the settings: `system` or the language's code.
    pub fn name(self) -> &'static str {
        match self {
            LangChoice::System => "system",
            LangChoice::Fixed(lang) => lang.code(),
        }
    }

    pub fn from_name(name: &str) -> Option<LangChoice> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// As listed in the settings: the languages in their own language.
    pub fn label(self) -> String {
        match self {
            LangChoice::System => {
                let own = system_lang().own_name();
                tr!("As in Windows ({own})")
            }
            LangChoice::Fixed(lang) => lang.own_name().into(),
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// The language the interface is shown in now.
pub fn lang() -> Lang {
    Lang::ALL.get(usize::from(LANG.load(Relaxed))).copied().unwrap_or_default()
}

pub fn set_lang(lang: Lang) {
    LANG.store(lang as u8, Relaxed);
}

/// The language of the Windows interface, if qview has it, else English.
/// Chinese of the PRC and Singapore, and Chinese without a region, is
/// Simplified; Traditional Chinese has no catalog yet.
pub fn system_lang() -> Lang {
    lang_of(crate::win::ui_language())
}

fn lang_of(langid: u16) -> Lang {
    const RUSSIAN: u16 = 0x19;
    const CHINESE: u16 = 0x04;
    let (primary, sub) = (langid & 0x3FF, langid >> 10);
    match primary {
        RUSSIAN => Lang::Ru,
        // SUBLANG_NEUTRAL, CHINESE_SIMPLIFIED (PRC), CHINESE_SINGAPORE.
        CHINESE if matches!(sub, 0x00 | 0x02 | 0x04) => Lang::ZhHans,
        _ => Lang::En,
    }
}

/// The translation of the text with `key` (`template::key`) into the
/// language of the interface; `None` in English and when the catalog has
/// none. Called by `tr!`: a binary search of a few comparisons.
pub fn translated(key: u64) -> Option<&'static str> {
    translated_in(lang(), key)
}

fn translated_in(lang: Lang, key: u64) -> Option<&'static str> {
    let catalog = lang.catalog();
    catalog.binary_search_by_key(&key, |e| e.0).ok().map(|i| catalog[i].1)
}

/// A text without values, in the language of the interface (`tr!`).
pub fn text(key: u64, english: &'static str) -> &'static str {
    translated(key).unwrap_or(english)
}

/// The text `english` of a table written for both `build.rs` and the
/// program (`tr_noop!` in `filetypes.rs`), in the language of the
/// interface.
pub fn translate(english: &'static str) -> &'static str {
    text(template::key("", english), english)
}

/// `english` in every language, English first.
pub fn every_translation(english: &'static str) -> impl Iterator<Item = &'static str> {
    let key = template::key("", english);
    Lang::ALL.into_iter().map(move |l| translated_in(l, key).unwrap_or(english))
}

/// The format string `t` of a translation with its `values` put in, each
/// found by its id (`Piece::id`: `n`, `0`, `x:.1`); `None` when `t` is not
/// a format string or names a value there is not, and `tr!` shows the
/// English text instead.
pub fn fill(t: &str, values: &[(&str, String)]) -> Option<String> {
    let pieces = template::parse(t).ok()?;
    let mut out = String::with_capacity(t.len() + 16);
    for piece in &pieces {
        match piece {
            template::Piece::Text(s) => out.push_str(s),
            template::Piece::Arg { .. } => {
                let id = piece.id();
                out.push_str(&values.iter().find(|(k, _)| *k == id)?.1);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn choice_names_round_trip() {
        for c in LangChoice::ALL {
            assert_eq!(LangChoice::from_name(c.name()), Some(c));
        }
        assert_eq!(LangChoice::from_name("de"), None);
        assert_eq!(LangChoice::from_name("zh-Hans"), Some(LangChoice::Fixed(Lang::ZhHans)));
        assert_eq!(LangChoice::Fixed(Lang::Ru).label(), "Русский");
        for (i, l) in Lang::ALL.into_iter().enumerate() {
            assert_eq!(l as usize, i, "Lang::ALL is in the order of the values kept in LANG");
        }
    }

    #[test]
    fn windows_languages() {
        assert_eq!(lang_of(0x0419), Lang::Ru);
        assert_eq!(lang_of(0x0409), Lang::En);
        assert_eq!(lang_of(0x0804), Lang::ZhHans); // zh-CN
        assert_eq!(lang_of(0x1004), Lang::ZhHans); // zh-SG
        assert_eq!(lang_of(0x0404), Lang::En); // zh-TW
        assert_eq!(lang_of(0x0C04), Lang::En); // zh-HK
        assert_eq!(lang_of(0x0407), Lang::En);
    }

    #[test]
    fn translations_are_looked_up() {
        let key = template::key("", "Delete");
        assert_eq!(translated_in(Lang::Ru, key), Some("Удалить"));
        assert_eq!(translated_in(Lang::En, key), None);
        assert_eq!(translated_in(Lang::Ru, template::key("", "No such text")), None);
        // The English texts, when the language is English (as in the tests).
        let n = 3;
        assert_eq!(tr!("Delete"), "Delete");
        assert_eq!(tr!("Files renamed: {n}"), "Files renamed: 3");
        assert_eq!(tr!("Group {}", n + 1), "Group 4");
        assert_eq!(tr!(ctx = "duplicate", "Copy"), "Copy");
    }

    #[test]
    fn values_are_put_in() {
        let v = |pairs: &[(&'static str, &str)]| pairs.iter().map(|(k, s)| (*k, s.to_string())).collect::<Vec<_>>();
        assert_eq!(fill("{b} из {a}, {{x}}", &v(&[("a", "1"), ("b", "2")])).as_deref(), Some("2 из 1, {x}"));
        assert_eq!(fill("{1}-{0}", &v(&[("0", "a"), ("1", "b")])).as_deref(), Some("b-a"));
        assert_eq!(fill("{} {}", &v(&[("0", "a"), ("1", "b")])).as_deref(), Some("a b"));
        assert_eq!(fill("{x:.1}", &v(&[("x:.1", "2.5")])).as_deref(), Some("2.5"));
        assert_eq!(fill("{c}", &v(&[("a", "1")])), None);
        assert_eq!(fill("{", &[]), None);
    }

    /// A text of the sources and where it is.
    type Texts = BTreeMap<(String, String), BTreeSet<String>>;

    /// The texts of `tr!` and `tr_noop!` in `src`: (context, English) and
    /// the files.
    fn source_texts() -> Texts {
        fn walk(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, files);
                } else if p.extension().is_some_and(|e| e == "rs") {
                    files.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        let mut texts = Texts::new();
        for file in files {
            // As the compiler reads them: Git may check the sources out with
            // CRLF, which would get into a literal that spans lines.
            let src = std::fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
            let name = file.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            for (ctx, text) in scan(&src) {
                texts.entry((ctx, text)).or_default().insert(name.clone());
            }
        }
        texts
    }

    /// The texts of one file: `tr!(` or `tr_noop!(`, an optional
    /// `ctx = "…",`, then a string literal. Lines commented out are skipped.
    fn scan(src: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (at, _) in src.match_indices("tr") {
            let before = &src[..at];
            if before.ends_with(|c: char| c == '_' || c.is_alphanumeric()) {
                continue;
            }
            let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
            if line.contains("//") {
                continue;
            }
            let rest = &src[at..];
            // Spelt apart, or this line would be found as one.
            let Some(rest) = rest.strip_prefix(concat!("tr", "!(")).or_else(|| rest.strip_prefix(concat!("tr_noop", "!("))) else {
                continue;
            };
            let mut rest = rest.trim_start();
            let mut ctx = String::new();
            if let Some(r) = rest.strip_prefix("ctx") {
                let r = r.trim_start().strip_prefix('=').expect("ctx =").trim_start();
                let (c, r) = literal(r);
                ctx = c;
                rest = r.trim_start().strip_prefix(',').expect("a comma after the context").trim_start();
            }
            // `macro_rules! tr_noop` itself, and the like.
            if !rest.starts_with(['"', 'r']) || (rest.starts_with('r') && !rest[1..].starts_with(['"', '#'])) {
                continue;
            }
            out.push((ctx, literal(rest).0));
        }
        out
    }

    /// The value of the string literal `s` starts with, and what follows it.
    fn literal(s: &str) -> (String, &str) {
        let end = if let Some(raw) = s.strip_prefix('r') {
            let hashes = raw.len() - raw.trim_start_matches('#').len();
            let close = format!("\"{}", "#".repeat(hashes));
            1 + hashes + 1 + raw[hashes + 1..].find(&close).unwrap() + close.len()
        } else {
            let b = s.as_bytes();
            let mut i = 1;
            while b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i + 1
        };
        (template::unescape_literal(&s[..end]).unwrap(), &s[end..])
    }

    fn catalog(name: &str) -> Vec<po::Entry> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lang").join(name);
        po::parse(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    /// `lang/qview.pot` lists the texts of the sources, and the catalogs
    /// nothing else; Russian translates every one; every translation names
    /// the values its English text has. `python tools/i18n.py` updates the
    /// template and the catalogs.
    #[test]
    fn catalogs_follow_the_sources() {
        let texts = source_texts();
        assert!(texts.len() > 900, "{} texts found", texts.len());
        for (ctx, text) in texts.keys() {
            if template::is_format(text) {
                template::parse(text).unwrap_or_else(|e| panic!("{ctx:?} {text:?}: {e}"));
            }
        }
        let template: BTreeSet<_> = catalog("qview.pot").into_iter().map(|e| (e.ctx, e.id)).collect();
        let source: BTreeSet<_> = texts.keys().cloned().collect();
        let stale = |a: &BTreeSet<(String, String)>, b: &BTreeSet<(String, String)>| a.difference(b).take(5).cloned().collect::<Vec<_>>();
        assert!(template == source, "run python tools/i18n.py: new {:?}, gone {:?}", stale(&source, &template), stale(&template, &source));
        for lang in Lang::ALL.into_iter().filter(|&l| l != Lang::En) {
            let name = format!("{}.po", lang.code());
            let entries = catalog(&name);
            let mut seen = BTreeSet::new();
            for e in &entries {
                let id = (e.ctx.clone(), e.id.clone());
                assert!(source.contains(&id), "{name}: {id:?} is in no source; run python tools/i18n.py");
                assert!(seen.insert(id.clone()), "{name}: {id:?} twice");
                if e.text.is_empty() {
                    continue;
                }
                if template::is_format(&e.id) {
                    let want = template::arg_ids(&e.id).unwrap();
                    let got = template::arg_ids(&e.text).unwrap_or_else(|err| panic!("{name}: {id:?}: {err}"));
                    assert_eq!(got, want, "{name}: the values of {id:?}");
                }
            }
            if lang == Lang::Ru {
                let missing: Vec<_> =
                    source.iter().filter(|id| !entries.iter().any(|e| (&e.ctx, &e.id) == (&id.0, &id.1) && !e.text.is_empty() && !e.fuzzy)).take(5).collect();
                assert!(missing.is_empty(), "ru.po translates every text; missing {missing:?}");
            }
        }
    }
}
