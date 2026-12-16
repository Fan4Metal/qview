"""Bring the catalogs of translations up to date with the sources.

Collects the texts of tr!("…") and tr_noop!("…") in src (with their
contexts, `tr!(ctx = "…", "…")`), writes the template lang/qview.pot, and
updates each lang/<language>.po: translations kept, new texts added
untranslated, texts gone from the sources kept at the end as obsolete
entries (#~), which a translator may reuse and the program ignores. Prints
how much of each catalog is translated.

    python tools/i18n.py              update the template and the catalogs
    python tools/i18n.py --add de     start lang/de.po (then add Lang::De in src/i18n.rs)

The test i18n::tests::catalogs_follow_the_sources fails until this has run
after a text changed. Standard library only.
"""

import argparse
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LANG = os.path.join(ROOT, "lang")
START = re.compile(r"(?<![\w])(tr|tr_noop)!\(")
CTX = re.compile(r"ctx\s*=\s*")
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def rust_literal(s, i):
    """The value of the Rust string literal at s[i] and the index after it."""
    if s[i] == "r":
        j = i + 1
        while s[j] == "#":
            j += 1
        hashes = j - i - 1
        end = s.index('"' + "#" * hashes, j + 1)
        return s[j + 1:end], end + 1 + hashes
    out, j = [], i + 1
    while s[j] != '"':
        c = s[j]
        if c != "\\":
            out.append(c)
            j += 1
            continue
        n = s[j + 1]
        if n in "\r\n":
            j += 2
            while s[j].isspace():
                j += 1
        elif n == "u":
            end = s.index("}", j)
            out.append(chr(int(s[j + 3:end], 16)))
            j = end + 1
        elif n == "x":
            out.append(chr(int(s[j + 2:j + 4], 16)))
            j += 4
        else:
            out.append(ESCAPES[n])
            j += 2
    return "".join(out), j + 1


def scan(src):
    """(context, text) of each tr! and tr_noop! of a file, in order."""
    for m in START.finditer(src):
        line = src[src.rfind("\n", 0, m.start()) + 1:m.start()]
        if "//" in line:
            continue
        i = m.end()
        while src[i].isspace():
            i += 1
        ctx = ""
        c = CTX.match(src, i)
        if c:
            ctx, i = rust_literal(src, c.end())
            i = src.index(",", i) + 1
            while src[i].isspace():
                i += 1
        if not (src[i] == '"' or (src[i] == "r" and src[i + 1] in '"#')):
            continue  # macro_rules! tr_noop itself
        text, _ = rust_literal(src, i)
        yield ctx, text


def source_texts():
    """{(context, text): [files]}, in the order of the sources."""
    texts = {}
    paths = []
    for d, _, files in os.walk(os.path.join(ROOT, "src")):
        paths += [os.path.join(d, f) for f in files if f.endswith(".rs")]
    for path in sorted(paths):
        rel = os.path.relpath(path, ROOT).replace("\\", "/")
        with open(path, encoding="utf-8") as f:
            for key in scan(f.read()):
                files = texts.setdefault(key, [])
                if rel not in files:
                    files.append(rel)
    return texts


def unquote(s):
    s = s.strip()
    assert s.startswith('"') and s.endswith('"'), s
    return re.sub(r'\\(.)', lambda m: {"n": "\n", "t": "\t", "r": "\r"}.get(m.group(1), m.group(1)), s[1:-1])


def quote(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t").replace("\r", "\\r") + '"'


def read_po(path):
    """(header, {(ctx, id): (text, fuzzy)}), obsolete entries left out."""
    entries, header = {}, ""
    cur, field, fuzzy = None, None, False

    def done():
        nonlocal cur
        if cur is not None:
            key = (cur.get("msgctxt", ""), cur.get("msgid", ""))
            if key == ("", ""):
                nonlocal header
                header = cur.get("msgstr", "")
            else:
                entries[key] = (cur.get("msgstr", ""), cur.get("fuzzy", False))
        cur = None

    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#~"):
                continue
            if line.startswith("#,"):
                done()
                fuzzy = "fuzzy" in [x.strip() for x in line[2:].split(",")]
                continue
            if line.startswith("#"):
                continue
            if line.startswith('"'):
                cur[field] += unquote(line)
                continue
            word, rest = line.split(" ", 1)
            if word == "msgctxt" or (word == "msgid" and field != "msgctxt"):
                done()
                cur = {"fuzzy": fuzzy}
                fuzzy = False
            field = word
            cur[word] = unquote(rest)
    done()
    return header, entries


def entry(ctx, msgid, text, refs=(), fuzzy=False, prefix=""):
    lines = []
    if refs:
        lines.append("#: " + " ".join(refs))
    if fuzzy:
        lines.append("#, fuzzy")
    if ctx:
        lines.append(f"{prefix}msgctxt {quote(ctx)}")
    lines.append(f"{prefix}msgid {quote(msgid)}")
    lines.append(f"{prefix}msgstr {quote(text)}")
    return "\n".join(lines) + "\n\n"


def header_text(code):
    return f"Project-Id-Version: qview\nLanguage: {code}\nMIME-Version: 1.0\nContent-Type: text/plain; charset=UTF-8\nContent-Transfer-Encoding: 8bit\n"


def write(path, header, body):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write('msgid ""\nmsgstr ""\n')
        for line in header.splitlines(keepends=True):
            f.write(quote(line) + "\n")
        f.write("\n" + body)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--add", metavar="LANG", help="start the catalog lang/LANG.po")
    args = parser.parse_args()

    texts = source_texts()
    write(os.path.join(LANG, "qview.pot"), header_text(""), "".join(entry(c, t, "", files) for (c, t), files in texts.items()))
    print(f"lang/qview.pot: {len(texts)} texts")

    if args.add:
        path = os.path.join(LANG, args.add + ".po")
        if os.path.exists(path):
            sys.exit(f"{path} exists")
        write(path, header_text(args.add), "")

    for name in sorted(os.listdir(LANG)):
        if not name.endswith(".po"):
            continue
        path = os.path.join(LANG, name)
        header, old = read_po(path)
        body, done = [], 0
        for (c, t), files in texts.items():
            text, fuzzy = old.get((c, t), ("", False))
            done += bool(text) and not fuzzy
            body.append(entry(c, t, text, files, fuzzy))
        gone = [(k, v) for k, v in old.items() if k not in texts and v[0]]
        for (c, t), (text, _) in gone:
            body.append(entry(c, t, text, prefix="#~ "))
        write(path, header or header_text(name[:-3]), "".join(body))
        print(f"lang/{name}: {done} of {len(texts)} translated" + (f", {len(gone)} obsolete" if gone else ""))


if __name__ == "__main__":
    main()
