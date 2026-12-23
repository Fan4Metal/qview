# CLAUDE.md

Guidance for Claude Code in this repository. The details are in `doc/dev/`; read the part that concerns the task before starting it, and keep it current when the code changes.

## Project

qview is a Windows-only image viewer, written in Rust with egui/eframe 0.36. Priorities: start-up speed, instant browsing, full keyboard control, few settings (in one window, the rest in the menus). `README.md` / `README.ru.md` are the user-facing docs and must be kept in sync (both languages, cross-linked, formal tone). `doc/PERFORMANCE.md` / `doc/PERFORMANCE.ru.md` collect the measurements, estimates and decisions (test machine: i7-13700KF, RTX 4070 Ti SUPER, 3840x2160 at 240 Hz); add new measurements to both.

Plans and notes (`local/ROADMAP.md` and the like) stay out of the repository.

## Where the details are

- `doc/dev/architecture.md`: the core: start-up and the single window (`main`, `instance`), decoding ahead and the texture cache (`loader`, `app`), the view, textures and filtering, animations and the slideshow, the folder watcher, the update check, `win`, the app icon.
- `doc/dev/formats.md`: what is read and how: colour management, WIC, libheif, SVG, JPEG XL, PSD, multi-page files, ZIP/RAR/7z archives, the file associations and type icons. A new format is described here.
- `doc/dev/editing.md`: rotating, cropping and saving, metadata by kind, Save With Options for one image and several, Change Date Taken, marks, Copy Image and Paste, printing and the wallpaper, PDF, external editors, ratings.
- `doc/dev/gallery.md`: the grid, thumbnails and qview's own thumbnail cache, badges, the sub-folders' and comic books' cells, choosing several, listing and sorting, history, duplicates, the filter, favourites and Quick Access, moving and copying.
- `doc/dev/interface.md`: the menus, toolbar and context menus, the settings window, the keys (`keymap`, `input`), the information panel, the start screen and About, the dark caption, the image area's background.
- `doc/dev/conventions.md`: every persisted setting with its values (a new setting is added there), versions and releases, the toolchain in full, GUI checks.
- `doc/dev/testing.md`: the ignored tests and benchmarks run on real files with `QVIEW_*` variables; a new one is added there.

Map: `main`, `instance`, `loader`, `app`, `view`, `texture`, `filter`, `anim`, `watch`, `update`, `win`, `icon`, `i18n`, `format`, `header` (architecture); `colour`, `wic`, `heif`, `svg`, `detail`, `jxl`, `psd`, `pages`, `archive`, `filetypes`, `type_icon`, `assoc` (formats); `crop`, `edit`, `exif`, `metadata`, `dates`, `annotate`, `clipboard`, `print`, `wallpaper`, `pdf`, `editors`, `rating` (editing); `gallery`, `thumbs`, `thumbcache`, `tree`, `selection`, `rename`, `folder`, `history`, `duplicates`, `query`, `favorites` (gallery); `ui/*`, `keymap`, `input`, `info`, `histogram` (interface).

## Commands

```
uv run build.py                  # closes a qview.exe running from target\, then cargo build --release
cargo test                       # unit tests
cargo clippy --release --all-targets   # must stay warning-free
python tools/make_release.py     # tests, release build, dist\qview_<ver>_Setup.exe (Inno Setup 6, tools/setup.iss) and _portable.zip
python tools/make_release.py --no-tests --install   # the same, then installs it silently over the installed copy (closes it first; previous tasks reused)
$env:QVIEW_TRACE=1; .\target\release\qview.exe <file>   # start-up, decode and texture upload timings on stderr
python tools/build_heif.py         # heif.dll (dav1d linked in) + libde265.dll into target\heif\bin (build.py and make_release.py run it, then copy them next to the exe; Meson, Ninja and NASM for dav1d go into target\heif\tools)
python tools/notices.py           # licenses\THIRD_PARTY_NOTICES.txt after the dependencies change (a test and make_release.py fail until then)
python tools/i18n.py              # lang\qview.pot and lang\*.po after a text of tr! changes (a test fails until then); --add <code> starts a catalog
```

Toolchain: stable MSVC Rust plus VS 2022 Build Tools; the C runtime is linked statically (details in `doc/dev/conventions.md`). In the Bash tool, `cargo` is not on PATH; prefix commands with `export PATH="$HOME/.cargo/bin:$PATH"`. The user often has qview open and a running `qview.exe` locks the release binary, so build with `uv run build.py`, not plain cargo. Heredocs containing Rust code break the Bash tool (lifetime apostrophes); write source files with the Write tool or a Python script.

## Conventions

- Every user-visible string goes through `tr!("English")`: a text with a brace formats like `format!` (`tr!("Files renamed: {n}")`, `tr!("{} of {}", a, b)`), `tr!(ctx = "…", "…")` gives an English text used in another sense its own translations. The translations are in `lang/<language>.po` (gettext), compiled in by `build.rs`; after a text changes, `python tools/i18n.py` updates `lang/qview.pot` and the catalogs (a test fails until then) and the Russian is written in `lang/ru.po`, which stays complete (details in `doc/dev/architecture.md`, `i18n.rs`). Numbers and units are formatted per language in `format`. The language follows the Windows UI language (`i18n::system_lang`, set in `main`) unless chosen in the settings (`i18n::LangChoice`; applied in `App::new` from the settings and at once when changed). Strings are built every frame, so nothing caches translated text; the tree's top-level names come from Windows in its own language. Log messages and decoder errors stay English.
- Settings, the favourites and the pinned folders live in `main::settings_dir()` (the exe's folder when portable); never call `eframe::storage_dir` directly. Each persisted key and its values are listed in `doc/dev/conventions.md`; the settings window holds only the choices made once, what is switched while viewing stays in the menus, and a choice is in one place, not both.
- The release profile has `panic = "abort"`: any panic closes the program. `f32::clamp` panics when its bounds cross (a frame rounded a little past the image), so `crop.rs` uses its own `clamp`; sizes from files may be 0 (a GIF's screen), which `loader::read_image` refuses.
- The version comes from `Cargo.toml`, with `-dev` between releases; a release (tag `vX.Y.Z`) is made only when asked, in the order given in `doc/dev/conventions.md`.
- GUI checks: on this machine the OpenGL client area cannot be captured from outside, so the user checks the rendering. A launched qview window takes the focus: warn the user before launching test windows or sending simulated input (details in `doc/dev/conventions.md`).
