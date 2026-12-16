//! `tr!`, the texts of qview's interface: the English text, which is also
//! its key in the catalogs of the other languages (`lang/*.po`), and the
//! values of a format string. See `src/i18n.rs`.
//!
//! - `tr!("Delete")` gives a `&'static str`: the text in the language of
//!   the interface, the English one when the catalog has none.
//! - `tr!("Files renamed: {n}")`, `tr!("{} of {}", a, b)`,
//!   `tr!("{y:04}-{m:02}", y = t.year, m = t.month)`: a text with a brace
//!   is a format string, as in `format!`, and gives a `String`. A
//!   translation names the same values (`{n}`, `{}`, `{1}`, `{x:.1}`) in
//!   any order; each is formatted as the English text formats it.
//! - `tr!(ctx = "duplicate", "Copy")`: the same English text in another
//!   sense, translated apart (gettext's `msgctxt`).
//!
//! In English nothing is looked up: the text, or `format!` with it. In
//! another language the key, computed here, is looked up by
//! `i18n::translated`; a translation that does not fit the values gives the
//! English text.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

#[path = "../../src/i18n/template.rs"]
mod template;

#[proc_macro]
pub fn tr(input: TokenStream) -> TokenStream {
    match expand(input) {
        Ok(ts) => ts,
        Err((msg, span)) => error(&msg, span),
    }
}

type Error = (String, Span);

/// An argument after the text: `expr` or `name = expr`.
struct Arg {
    name: Option<String>,
    tokens: TokenStream,
}

fn expand(input: TokenStream) -> Result<TokenStream, Error> {
    let mut parts = split(input).into_iter();
    let mut first = parts.next().filter(|p| !p.is_empty()).ok_or(("tr! wants a text".to_string(), Span::call_site()))?;
    let mut ctx = String::new();
    if let Some((name, value)) = named(&first)
        && name == "ctx"
    {
        let (text, span) = string(&value)?;
        if text.is_empty() {
            return Err(("an empty context".into(), span));
        }
        ctx = text;
        first = parts.next().filter(|p| !p.is_empty()).ok_or(("tr! wants a text after the context".to_string(), span))?;
    }
    let (text, span) = string(&first.into_iter().collect())?;
    let args: Vec<Arg> = parts
        .filter(|p| !p.is_empty())
        .map(|p| match named(&p) {
            Some((name, value)) => Arg { name: Some(name), tokens: value },
            None => Arg { name: None, tokens: p.into_iter().collect() },
        })
        .collect();
    let key = format!("0x{:016x}u64", template::key(&ctx, &text));
    // The code is written as text with marks, `__TR_LIT_<n>` for the
    // literals (which keep the span of the text, so that `format!` finds
    // the variables it captures where `tr!` is called) and `__TR_ARG_<n>`
    // for the arguments' tokens, put in once it is parsed.
    let mut lits = Vec::new();
    let mut lit = |s: String| {
        lits.push(literal(&s, span));
        format!("__TR_LIT_{}", lits.len() - 1)
    };

    if !template::is_format(&text) {
        if let Some(a) = args.first() {
            let span = a.tokens.clone().into_iter().next().map_or(span, |t| t.span());
            return Err(("a text without {} takes no arguments".into(), span));
        }
        let code = format!("crate::i18n::text({key}, {})", lit(text));
        return Ok(fill_marks(&code, &lits, &[]));
    }

    let pieces = template::parse(&text).map_err(|e| (e, span))?;
    let positional: Vec<usize> = (0..args.len()).filter(|&i| args[i].name.is_none()).collect();
    // A value of each id: formatted from its argument's binding, or, for a
    // name that is no argument, from the variable captured by `format!`.
    let mut values = String::new();
    let mut seen = Vec::new();
    for piece in &pieces {
        let template::Piece::Arg { name, index, spec } = *piece else { continue };
        let id = piece.id();
        if seen.contains(&id) {
            continue;
        }
        seen.push(id.clone());
        let colon = if spec.is_empty() { String::new() } else { format!(":{spec}") };
        let binding = if name.is_empty() {
            Some(*positional.get(index).ok_or_else(|| (format!("no argument {index} for {{{id}}}"), span))?)
        } else {
            args.iter().position(|a| a.name.as_deref() == Some(name))
        };
        let value = match binding {
            Some(i) => format!("::std::format!({}, __tr_{i})", lit(format!("{{{colon}}}"))),
            None => format!("::std::format!({})", lit(format!("{{{name}{colon}}}"))),
        };
        values.push_str(&format!("({:?}, {value}),", id));
    }

    // format!(text, __tr_0, name = __tr_1): the English text.
    let mut english = format!("::std::format!({}", lit(text.clone()));
    for (i, a) in args.iter().enumerate() {
        match &a.name {
            Some(name) => english.push_str(&format!(", {name} = __tr_{i}")),
            None => english.push_str(&format!(", __tr_{i}")),
        }
    }
    english.push(')');
    let body = format!(
        "crate::i18n::translated({key}).and_then(|__tr_t| crate::i18n::fill(__tr_t, &[{values}])).unwrap_or_else(|| {english})"
    );
    if args.is_empty() {
        return Ok(fill_marks(&body, &lits, &[]));
    }

    // match (&(a), &(b),) { (__tr_0, __tr_1,) => body }: each argument
    // evaluated once, its temporaries alive meanwhile, as in format_args!.
    let scrutinee: String = (0..args.len()).map(|i| format!("&(__TR_ARG_{i}),")).collect();
    let pattern: String = (0..args.len()).map(|i| format!("__tr_{i},")).collect();
    let code = format!("match ({scrutinee}) {{ ({pattern}) => {{ {body} }} }}");
    let tokens: Vec<TokenStream> = args.iter().map(|a| a.tokens.clone()).collect();
    Ok(fill_marks(&code, &lits, &tokens))
}

/// `code` parsed, its marks `__TR_LIT_<n>` replaced by `lits[n]` and
/// `__TR_ARG_<n>` by `args[n]`.
fn fill_marks(code: &str, lits: &[Literal], args: &[TokenStream]) -> TokenStream {
    fn walk(ts: TokenStream, lits: &[Literal], args: &[TokenStream]) -> TokenStream {
        let mut out = TokenStream::new();
        for tt in ts {
            match tt {
                TokenTree::Ident(ref i) => {
                    let name = i.to_string();
                    if let Some(n) = name.strip_prefix("__TR_LIT_") {
                        out.extend([TokenTree::Literal(lits[n.parse::<usize>().expect("a mark")].clone())]);
                    } else if let Some(n) = name.strip_prefix("__TR_ARG_") {
                        out.extend(args[n.parse::<usize>().expect("a mark")].clone());
                    } else {
                        out.extend([tt]);
                    }
                }
                TokenTree::Group(g) => {
                    let mut new = Group::new(g.delimiter(), walk(g.stream(), lits, args));
                    new.set_span(g.span());
                    out.extend([TokenTree::Group(new)]);
                }
                tt => out.extend([tt]),
            }
        }
        out
    }
    walk(code.parse().expect("generated code"), lits, args)
}

/// The input split at its top-level commas.
fn split(input: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut parts = vec![Vec::new()];
    for tt in input {
        match &tt {
            TokenTree::Punct(p) if p.as_char() == ',' => parts.push(Vec::new()),
            _ => parts.last_mut().expect("one at least").push(tt),
        }
    }
    parts
}

/// `name = value`, not `a == b`.
fn named(part: &[TokenTree]) -> Option<(String, TokenStream)> {
    match part {
        [TokenTree::Ident(name), TokenTree::Punct(eq), rest @ ..]
            if eq.as_char() == '=' && eq.spacing() == Spacing::Alone && !rest.is_empty() =>
        {
            Some((name.to_string(), rest.iter().cloned().collect()))
        }
        _ => None,
    }
}

/// The value of a string literal, alone in `ts` (a literal passed on by a
/// `macro_rules!` comes wrapped in an invisible group).
fn string(ts: &TokenStream) -> Result<(String, Span), Error> {
    let tokens: Vec<TokenTree> = ts.clone().into_iter().collect();
    match tokens.as_slice() {
        [TokenTree::Literal(l)] => {
            let text = template::unescape_literal(&l.to_string()).map_err(|_| ("tr! wants a string literal".to_string(), l.span()))?;
            Ok((text, l.span()))
        }
        [TokenTree::Group(g)] if g.delimiter() == Delimiter::None => string(&g.stream()),
        _ => Err(("tr! wants a string literal".into(), tokens.first().map_or(Span::call_site(), |t| t.span()))),
    }
}

fn literal(text: &str, span: Span) -> Literal {
    let mut l = Literal::string(text);
    l.set_span(span);
    l
}

fn error(msg: &str, span: Span) -> TokenStream {
    let args = TokenStream::from(TokenTree::Literal(literal(msg, span)));
    let mut out = TokenStream::new();
    out.extend([
        TokenTree::Ident(Ident::new("compile_error", span)),
        TokenTree::Punct({
            let mut p = Punct::new('!', Spacing::Alone);
            p.set_span(span);
            p
        }),
        TokenTree::Group({
            let mut g = Group::new(Delimiter::Parenthesis, args);
            g.set_span(span);
            g
        }),
    ]);
    out
}
