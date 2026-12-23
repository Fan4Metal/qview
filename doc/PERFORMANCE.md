# qview performance

[Русская версия](PERFORMANCE.ru.md) · [README](../README.md)

This document collects the measurements behind qview's design: where the time goes from start-up to a browsed image, the estimates made before a change, and the decisions taken from them. Every figure comes from the test machine below unless stated otherwise; figures from other hardware are estimates and are marked as such.

## Test machine

| | |
|---|---|
| CPU | Intel Core i7-13700KF |
| GPU | NVIDIA GeForce RTX 4070 Ti SUPER (driver 32.0.16.1074, NVIDIA 610) |
| Display | 3840×2160 at 240 Hz, 150% Windows scaling |
| Memory | 32 GB |
| OS | Windows 10 Pro 22H2 |

At 240 Hz a frame lasts 4.2 ms; at 60 Hz, 16.7 ms. GPU timings below are compared with both budgets.

Some later measurements were made on a second machine, an Intel Core i7-12700K with an NVIDIA GeForce RTX 4070 Ti and 32 GB; they are marked as such and are not compared with the figures above.

## Start-up

| Moment | Time after process creation |
|---|---|
| `main` entered | ~20 ms |
| Window created | ~145 ms |
| First frame | ~160 ms |
| 14.7 MP JPEG decoded (in parallel) | ~80 ms of decoding (with the `image` crate's decoder; a JPEG on disk now goes through Windows' decoder, see [Decoding](#decoding)) |

- The loader is created and the file from the command line is requested before `eframe::run_native`, so decoding overlaps window creation; window creation, not decoding, is the limit.
- The renderer is glow, not wgpu, and eframe's default features (accesskit, wgpu) are off.
- The window icon is rasterised by `build.rs` at build time; rasterising it at start-up took 6 ms.
- The window is cloaked at start-up and shown once it has painted three frames (a window saved maximized is created normal, maximized while cloaked and shown once maximized), which avoids a white flash rather than saving time: Windows showed the window before its first frame reached the screen. It is seen about three refresh periods later than before (an estimate: 12.5 ms at 240 Hz, 50 ms at 60 Hz; not measured).
- The WIC decoder list (`wic::extensions`) is warmed by a thread in `main`.
- A filter shader (see [Filtering](#filtering)) is never built before the first image is on screen.
- The icons (the app's and 16 file types', 8 sizes each) were stored as 32-bit BMP layers: 306 KB each, 264 KB of it the 256 px layer, 5.2 MB of an 18 MB exe. The 256 px layer is now a PNG (Windows reads PNG layers in icons since Vista; checked with `PrivateExtractIconsW` from the exe): ~50 KB an icon, 0.85 MB in all, the exe 13.2 MB. The smaller layers stay BMP, which Windows draws without decoding.
- The C runtime is linked statically (`crt-static`, `.cargo/config.toml`), so that qview needs no Visual C++ Redistributable; it adds ~180 KB to the exe. For start-up it is slightly in favour: an empty program started and ended in 6.31 ms (median of 300 runs) against 6.70 ms with `VCRUNTIME140.dll` and the `api-ms-win-crt-*` DLLs loaded, ~0.4 ms less.
- The licence texts shown by About → **Licenses…** are embedded as they are (`include_str!`): `licenses/THIRD_PARTY_NOTICES.txt` 198 KB (158 crates and the fonts; 211 KB before proc-macro crates such as `syn` were left out, which run in the compiler and are not in the exe), the LGPL 43 KB, qview's licence, `THIRD_PARTY_LICENSES.md` and UnRAR's licence 5 KB: ~245 KB of the exe. They are read only when the window is shown.
- The fonts of Windows for Chinese, Japanese and Korean (Microsoft YaHei UI from the 19 MB `msyh.ttc`, Malgun Gothic, 13 MB), which egui's fonts lack, are mapped into memory rather than read (`win::windows_font`): 0.1 ms for both, and only the pages of the tables and glyphs drawn are loaded. egui reads a font's tables when it needs them. First frame with them and without (6 starts each, alternated, the first discarded): 186 and 191 ms median, no difference beyond the scatter. The texts of the interface are looked up in tables compiled into the exe (`i18n`), so no catalog is read either.

## Decoding

### Paths

Which decoder a file goes to (`loader::decode`):

| File | Decoder |
|---|---|
| JPEG on disk (told by its first bytes, whatever the extension) | Windows' (WIC), see [JPEG through Windows' decoder](#jpeg-through-windows-decoder); the `image` crate if that fails |
| HEIC/HEIF, AVIF | libheif with 8 threads (dav1d for AV1), see [HEIC and HEIF](#heic-and-heif) and [AVIF](#avif); WIC if that fails |
| Camera RAW, JPEG XR, DDS and any other format Windows has a codec for | WIC |
| Everything else (PNG, GIF, WebP, TIFF, BMP, …), and every image in an archive | the `image` crate, the format guessed from the content |

`loader::read`, which the histogram's reading again, the colour under the pointer, saving and the thumbnails of formats Windows cannot make use, tries the `image` crate first for every file on disk, so their figures below are the `image` crate's.

The status bar's "Decoded in N ms" is the worker thread's time for the file: reading, decoding, the orientation, premultiplied BGRA, the mip levels and the histogram when the section is open; not the texture upload. With two or three workers busy, it runs above a thread's own time measured alone.

### Phases

Measured for a 14.7 MP JPEG on a decoder thread, with the `image` crate's decoder (the path of every format but JPEG on disk, and JPEG's fallback):

| Phase | Time |
|---|---|
| Decoding | ~80 ms |
| Conversion to premultiplied BGRA | ~14 ms |
| All mip levels, in linear light (sRGB decoded through a table, averaged, encoded again; the default) | ~12 ms |
| All mip levels, of the stored values (2x2 box, packed-byte averages; Reduce in linear light off on the settings' Viewing page) | ~4 ms |

- Two or three worker threads take files from a priority queue that the UI replaces as a whole, so files the user has skipped are never decoded.
- Everything the GPU needs (BGRA in the driver's native order and every mip level) is prepared on the worker; the UI thread converts nothing.
- A level of a million pixels or more (the first two of a 14.7 MP photo) is made in bands of rows on up to four threads: in one thread the levels took 5 ms of the stored values and 20 ms in linear light. `cargo test --release mip_timings -- --ignored --nocapture` measures both ways on a synthetic 14.7 MP image.
- `cargo test --release phase_timings -- --ignored --nocapture` with `QVIEW_BENCH_FILE` measures these phases for any file.

### JPEG through Windows' decoder

A JPEG on disk is decoded by Windows (WIC) first, `image`'s zune-jpeg only when that fails or in an archive. WIC's decoder is as fast as zune-jpeg and gives premultiplied BGRA itself, so the conversion is saved; on heavy files it is faster too. Measured on the second machine (i7-12700K) on a decoder thread (reading, decoding, orientation, premultiplied BGRA; mip levels not counted):

| File | `image` + conversion | WIC |
|---|---|---|
| 17.5 MP photo, 4:2:0, 5.2 MB | 66 + 21 ms | 63 ms |
| 10.2 MP poster, 4:4:4, 1.7 MB | 30 + 12 ms | 32 ms |
| 14.5 MP grey scan, 6.3 MB | 53 + 132 ms (before `to_bgra`'s grey path, now 13) | 55 ms |
| 31.7 MP scan, 4:4:4, 34 MB (8.6 bits per pixel, Photoshop quality 12) | 300–340 + 33–44 ms | 250 ms |

- The 31.7 MP scan showed "Decoded in 422 ms" in the status bar: the two other workers decoding its neighbours and a thread landing on an E-core add to the thread's own 370 ms. At its bitrate the time is the Huffman decoding, which no decoder splits over threads; DCT-scaled decoding (libjpeg-turbo) would not help much either, since the entropy decoding stays whole.
- `phase_timings` prints WIC's time after `image`'s phases.

DCT-scaled decoding was measured too (`wic_scaled`, second machine): Windows' JPEG decoder implements `IWICBitmapSourceTransform`, whose `CopyPixels` at half, a quarter or an eighth of the size skips most of the inverse DCT, the upsampling and the colour conversion, and gives premultiplied BGRA directly.

| File | Full size | 1/2 | 1/4 | 1/8 |
|---|---|---|---|---|
| 14.7 MP photo, quality 90, 4:2:0, 3.0 MB | 42 ms | 30 ms | 26 ms | 22 ms |
| 17.5 MP photo, 4:2:0, 5.2 MB | 60 ms | 46 ms | 41 ms | 37 ms |
| 31.7 MP scan, 4:4:4, 34 MB | 250 ms | 230 ms | 220–230 ms | 200–220 ms |

- Not used: the entropy decoding, which scaling cannot skip, is most of the time even for an ordinary photo (an eighth of the pixels still costs half the time), and on the heavy scan nearly all of it. The gain at the half size that would be shown, 10–25%, would be paid for with a second, full decoding when the image is zoomed to 100% and a texture that could not be completed from the pixels already decoded. libjpeg-turbo's scaled decoding is the same trade.

### HEIC and HEIF

| Path | 12 MP iPhone HEIC |
|---|---|
| WIC, decoder released after each file | ~280 ms header, ~500 ms decode |
| WIC, decoder kept per thread (`wic::keep_codec`) | ~5 ms header, ~160 ms decode |
| libheif, 4 threads (its default) | ~120 ms decode |
| libheif, 8 threads | ~95 ms decode |
| libheif header, unbuffered reads | ~25 ms (~30,000 small reads) |
| libheif header through a 64 KB `BufReader` | ~1 ms |

- Releasing the last HEIF decoder of WIC shut its HEVC pipeline down (~260 ms), so each thread keeps one decoder of every container it has used.
- libheif with 8 decoding threads is preferred for HEIC/HEIF; WIC remains the fallback.

### AVIF

AVIF went to WIC, which needs the AV1 Video Extension from the Microsoft Store; without it (as on the test machine) nothing was shown. dav1d 1.5.4 (VideoLAN's AV1 decoder, with its NASM assembly: AVX2 and AVX-512) is now linked into `heif.dll`, and `heif::takes` sends AVIF to libheif when the DLL reports an AV1 decoder (`heif_have_decoder_for_format`). dav1d picks its thread count itself (all logical processors).

| File | libheif with dav1d | WIC without the AV1 extension |
|---|---|---|
| libheif's `example.avif`, 800x533 | ~1 ms header, ~8.5 ms decode | error (0xc00d5212) |
| 12 MP (4032x3024, 8 bits, Pillow quality 75, 4.8 MB) | ~0.2 ms header, ~90-95 ms decode | error |

The 12 MP AVIF decodes about as fast as a 12 MP iPhone HEIC (~95 ms).

Gallery thumbnails: Windows has none for AVIF and HEIC without the Store extensions (`GetImage` fails in ~1 ms), so they are decoded. Three AVIF photos of 1920x1280 from the web (8 bits, 4:2:0, no thumbnail item) took 16-40 ms each, most of it dav1d's (forest-path: 32 of 39 ms; libheif's conversion to RGBA the rest): a still frame without tiles decodes on few threads. A folder of 21 images (3 of them AVIF) through the pool of 4 thumbnail workers: every thumbnail in ~170-200 ms, the AVIFs at 107-168 ms among the others.

| Thumbnails | Time |
|---|---|
| libheif's example HEIC (1280x854), side 256, its own 320 px thumbnail (`heif::decode_within`) | ~4-5 ms |
| The same decoded whole (side 768) | ~35-50 ms |
| 14 AVIF/HEIC files, 4 workers, dav1d on all processors | 232-248 ms |
| The same, dav1d limited to 4, 6 or 8 threads (`num_codec_threads`) | 207-229 ms |

- A HEIF's or AVIF's own thumbnail (an iPhone's HEIC has one of 320 px) is taken when it is at least as large as the side asked for.
- Limiting dav1d's threads for thumbnails gained ~8% and would have needed `heif_decoding_options` laid out by hand: not done.

| Size | Before | With dav1d |
|---|---|---|
| `heif.dll` | 1686 KB | 3495 KB (+1.8 MB) |
| Installer (LZMA) | 7.34 MB (0.8.0) | 7.89 MB (+0.53 MB) |
| Portable zip | 7.68 MB (0.8.0) | 8.41 MB (+0.71 MB) |

Linked into `heif.dll` rather than shipped as `dav1d.dll` (BSD-2-Clause permits it), so the files beside the exe stay the same. Only 8-bit decoding would save roughly 0.8 MB (an estimate, not built), but AVIF photos are often 10-bit (HDR from phones), so 10/12 bits stay. `image`'s `avif-native` feature (dav1d-sys, the same decoder linked into the exe) would have cost about as much and needed pkg-config and a prebuilt dav1d.

### RAR archives

Measured with `archive_timings` on a real comic book (RAR 1.5-4, stored, 68 pages of ~0.7 MB) and on 120 pages of 2.9 MB packed by WinRAR 7 as RAR 5, ordinary and solid.

| Archive | List | Page 1 | Middle page | Last page | All in order | All, 3 threads |
|---|---|---|---|---|---|---|
| Comic book, 68 pages | 0.9 ms | 3.5 ms | 2.7 ms | 2.9 ms | 165 ms | 84 ms |
| RAR 5, 120 pages | 0.5 ms | 10 ms | 8.4 ms | 8.1 ms | 1067 ms | 409 ms |
| RAR 5 solid, 120 pages, without the cursor | 0.6 ms | 8.8 ms | 300 ms | 571 ms | ~35 s (estimate) | |
| RAR 5 solid, 120 pages | 0.5 ms | 9.2 ms | 311 ms | 303 ms (after the middle one) | 778 ms | 757 ms |

- An entry is found by reading the headers before it; in an ordinary archive their data is skipped, so any page costs about the same. The format is told by the first 6 bytes (~0.07 ms).
- In a solid archive every page before the one wanted is unpacked, so without help the last page cost ~570 ms and the gallery's thumbnails about half a minute. The archive read last keeps an UnRAR cursor after the page read last and the pages unpacked on the way (up to 256 MB): reading on costs only the pages between, the thumbnails of the whole book about one unpacking, and threads wait for the one that unpacks instead of each starting over. The archive stays open only while it is the one shown: UnRAR opens it without sharing deletion, so a cover read for its cell in the parent folder used to leave it locked, and renaming or deleting it failed. Showing another folder lets go of it without waiting for a thread in the middle of a pass (which could take seconds and froze the UI thread); that thread lets go when done.
- UnRAR adds ~290 KB to the exe (with the static C runtime it needs no `MSVCP140.dll`), the CBR file type's icon ~50 KB more (306 KB before the icons' 256 px layers were stored as PNG, see [Start-up](#start-up)). The `unrar-ng` wrapper was tried first: it depends on `regex` with its default features, which put `regex`'s Unicode tables into the exe (~360 KB), so UnRAR's C API is called directly through `unrar-ng-sys`.

### 7z archives

Measured with `archive_timings` on 120 pages of 2.1 MB (JPEG) packed by py7zr: LZMA2 with a 32 MB dictionary, a block for each file and solid (all in one block, 7-Zip's default), and stored in one block.

| Archive | List | Page 1 | Middle page | Last page | All in order | All, 3 threads |
|---|---|---|---|---|---|---|
| LZMA2, a block for each file | 0.4 ms | 4.1 ms | 4.2 ms | 3.9 ms | 462 ms | 199 ms |
| LZMA2, solid | 0.3 ms | 6.3 ms | 3613 ms | 3624 ms (after the middle one) | 54 ms (all kept) | 7183 ms |
| Stored, one block | 0.3 ms | 1.8 ms | 43 ms | 41 ms (after the middle one) | 53 ms (all kept) | 104 ms |

- In the solid LZMA2 archive a page costs ~60 ms to unpack (~35 MB/s), about ten times RAR's. The pages passed are kept and the pass goes on from its place, as in a solid RAR (one code, `archive::solid`), so the book is unpacked once, but a jump to its end waits for all of it. The pass runs on a thread of its own, up to two pages ahead of those asked for, so the next page is ready when browsing in order.
- LZMA2 is unpacked on one thread. The library's reader on several threads only helps with archives packed in independent runs, and gives nothing until a whole run (tens of megabytes) is unpacked, which would delay the first page.
- `sevenz-rust2` and the CB7 type's icon add ~290 KB to the exe. Only LZMA, LZMA2 and stored data are compiled in: the crate's `deflate` feature would switch `flate2` to `zlib-rs` for the whole program.

### SVG

Measured with `svg_file` on a 2560x1440 screen: the classic tiger (513x525, 99 KB) and a 48x48 icon of 40 KB with gradients.

| Drawing | Parsed | Drawn at its size | Drawn for the viewer | A part of 3200x1800 at 4x that |
|---|---|---|---|---|
| Tiger, 513x525 | 1.3 ms | 5.1 ms | 13.7 ms (1440x1474) | 26 ms |
| Icon, 48x48 | 0.5 ms | 0.3 ms | 25 ms (1440x1440) | 180 ms |

- The drawing's own size (width and height, else the `viewBox`) is the image's size for the zoom, the panels, cropping and saving, and the viewer's texture is drawn larger, large enough to fill the screen either way up (`svg::view_scale`, at most 40 MP), so that an icon stays sharp at Fill. Zoomed in past that texture, the visible part with a margin of an eighth of the area on each side (the last column of the table, for this screen) is drawn on a thread at one pixel per screen pixel (`detail`) and painted over the image, instead of it once it covers the area at the zoom shown; the part of the previous zoom is painted, scaled, until then, and one part is drawn at a time, the latest wanted next. The cost grows with the pixels and with blur filters (the icon's), not with the zoom. Making the drawn size the image's size was the alternative: a 24 px icon would then fit the window at Fit and be 1440 px at 100%, with its dimensions misstated.
- The system fonts (398 here) are loaded once, in ~19 ms, and only for a drawing that has text; the size read for the gallery parses without them.
- resvg (with text, SVGZ and embedded raster images) and the SVG file type's icon added ~1.5 MB to the exe (13.39 to 14.93 MB).

### JPEG XL

Two pure Rust decoders were measured on a 24 MP photo (6000x4000, Sony) made into four files by libjxl 0.13 (through imagecodecs), each decoder in an exe of its own (in one exe, jxl-oxide's rayon threads slowed jxl-rs: the recompressed JPEG took 188 ms instead of 67), 8-bit output, the best of four runs; libjxl itself for reference:

| File | Size | jxl-rs, 1 thread | jxl-rs, 8 threads | jxl-oxide, 1 thread | jxl-oxide, 8 threads | libjxl, 8 threads |
|---|---|---|---|---|---|---|
| Lossy (distance 1) | 4.5 MB | 403 ms | 81 ms | 1121 ms | 584 ms | 84 ms |
| Recompressed JPEG | 8.7 MB | 323 ms | 67 ms | 1633 ms | 1083 ms | 66 ms |
| Lossy, with alpha | 4.5 MB | 530 ms | 100 ms | 2498 ms | 1338 ms | 115 ms |
| Lossless | 25 MB | 2821 ms | 754 ms | 4347 ms | 1698 ms | 300 ms |

- **jxl-rs** (the `jxl` crate, the decoder of Chrome and Firefox) was taken: as fast as libjxl except without loss, where it is 2.5 times slower; its output and jxl-oxide's differ by a level at most. It gives premultiplied BGRA itself, runs on threads the caller hands it (`jxl::Threads`, scoped threads taking pieces in turn, the calling thread among them), and gives the profile of its output as ICC, which `colour` takes.
- In qview (`jxl_timings`, `QVIEW_BENCH_FILE`): decoding 78 ms (lossy), 58 (recompressed JPEG), 105 (alpha), 250 (lossless); the loader's whole work with the mip levels 99, 93, 152 and 298 ms. The header alone (size, orientation, profile) ~0.2 ms, read from the first kilobytes, for the gallery and the information panel.
- An animation is decoded frame by frame by one decoder, as GIF and WebP are (`file_frames`, `QVIEW_ANIM_FILE`): a lossy 1920x1080 animation of 30 frames, one frame ready every ~13.5 ms with its mip levels, so up to about 70 frames a second.
- The exe grew by 2.25 MB (16.18 to 18.43 MB) with the SSE4.2 and AVX code only; the AVX-512 code would add 0.35 MB and was no faster here (the i7-13700KF has none). jxl-oxide would have added 1.7 MB.

### Photoshop documents

The composite image of a 24 MP RGB document with transparency (6000x4000, four channels of 8 bits, made by the test itself), decoded into straight RGBA on 8 threads (`psd_timings`): 57 ms raw (91 MB), 59 ms with PackBits (26 MB), most of it the conversion of the planes to RGBA. Only the header, the resources and the image data are read from the disk: the layers before the composite are skipped with their section's length, so a document of many layers costs no more than its composite. The exe grew by about 90 KB with the type's icon.

## Texture upload

| Method | UI thread time per 15 MP photo |
|---|---|
| egui's `load_texture` (RGBA `glTexImage2D` + `glGenerateMipmap`) | 70–150 ms |
| Direct glow upload, BGRA `UNSIGNED_INT_8_8_8_8_REV`, levels from the worker | 3–10 ms (warm driver memory pool) |

- The driver's first pass over new memory costs about 25 ms plus 1 ms per MB, whatever is done; a warm-up only moves the cost.
- A texture therefore starts at the mip level the image is shown at (`GL_TEXTURE_BASE_LEVEL`) and the levels below are uploaded in a later idle frame, or at once when the view needs them: the first 14.7 MP photo is on screen about 85 ms sooner.
- One texture is made per frame (the current image first), because a large upload stalls the frame.
- `glGetError` waits for the driver thread (20–60 ms), so release builds never call it.

## Browsing cache

- Textures are kept for the current image, the next one in the direction of travel, the previous one, and up to three more ahead within 100 million pixels (four 24 MP photos, about half a gigabyte of texture memory).
- Every image is counted as large as the current one, so the set does not change while neighbours decode.
- The previous picture stays on screen until the current one is decoded: there are no blank frames.

## Gallery thumbnails

| Source | 12 MP JPEG |
|---|---|
| Windows' thumbnail cache, cached | ~3 ms |
| Windows' thumbnail cache, not cached | ~30 ms |

- Thumbnails come from `IShellItemImageFactory` at Windows' cache sizes (96, 256, 768, 1280); qview decodes them itself only for formats Windows cannot (QOI, TGA, PNM) and for images in archives.

| qview's own cache (`thumbcache.rs`), a CBZ of 40 PNG pages of 1.5-2 MB (3840x2160 screenshots), side 256 | Time |
|---|---|
| First pass: unpacked and decoded, the entries written after each thumbnail is handed over | 863 ms (21.6 ms a page, the slowest 25 ms) |
| Second pass: from the cache | 20 ms (0.5 ms a page, the slowest 0.8 ms) |
| An AVIF of 1920x1280 (the three of the Thumbnails table above) with the HEIF Store extension installed but not the AV1 one: `GetImage` first, the cache after it | ~300 ms each, cached or not (`GetImage` fails after ~280 ms: WIC's HEIF decoder loaded and torn down) |
| The same, the cache first and the shell skipped for what libheif reads | 24-46 ms cold (libheif), 0.7-0.9 ms from the cache |

- What qview decodes itself goes into `%LOCALAPPDATA%\qview\thumbs` (`thumbs` beside a portable exe), one file per thumbnail and side, JPEG q90 for opaque thumbnails (14.5 KB each here) and PNG for those with alpha, as Windows stores its own; a hit costs a read, a JPEG decode of 256² and the mip levels. The entry is validated against the size and date of the file (or the archive), so nothing is invalidated by hand. Thumbnails from the shell are not stored: Windows keeps those itself.
- A thumbnail may be enlarged up to 1.5 times before a larger size is requested, because 768 is rarely in Windows' cache and is made anew with nine times the pixels.
- Image sizes are read from file headers; for JPEG qview parses segments up to SOFn itself, because the `image` crate's JPEG decoder reads the whole file even for its dimensions.
- Uploads are limited per frame, and thumbnails beyond a pixel budget are evicted least recently used first, never those drawn in the last frame.
- `cargo test --release thumbnail_timings -- --ignored --nocapture` with `QVIEW_THUMB_DIR` measures a folder.

## Duplicates

View → Find Duplicates (`duplicates.rs`) hashes each image's thumbnail (`thumbs::make` at 96 px: Windows' cache, ~3 ms; decoded where Windows has none) into a difference hash of a 9x9 grey grid, 144 bits, in its eight turned and mirrored forms; images within `SIMILAR` bits form a group, within `SAME` bits a set of the same picture with its original and copies. Every pair is compared, on all processors (`group_timings`, random prints):

| Prints | One thread | All threads |
|---|---|---|
| 1 000 | 12 ms | 4 ms |
| 5 000 | 299 ms | 34 ms |
| 20 000 | 4 853 ms | 453 ms |

A folder of 21 images (`duplicates_folder`, D:\Downloads): ~150-170 ms, three pairs of the same picture at 0-1 bits (a photo as JPEG and AVIF, two pictures saved under other names); the nearest unrelated images were 37-56 bits apart, so `SAME` (6) and `SIMILAR` (22, ~15%) leave a wide margin. The photo of a book cover joined the group of its two edited versions (each saved twice) at 12 bits, only alike. A JPEG converted from an AVIF of the same size became its copy by the dates (the AVIF had been taken first for its larger file).

The difference hash alone made one group of 27 images in the same folder with its sub-folders (310 images): stripes 1 pixel wide and plain images have few bits set and matched everything, a centred object on a plain ground gave one pattern whatever its shape and colour (a set of icons, tiles of another icon set), and the transitive joining chained them. Two images now have to be near in one form by the bits, by the proportions (the image's, upright: `SAME` 3%, `SIMILAR` 15%) and by the colours of 3x3 zones (the largest gap of a zone, per channel: `SAME` 8, `SIMILAR` 48; their mean let a middle of another colour pass, and 16 still made icon sprites of other colours copies). The same folder then gave 36 groups in ~0.9 s, the icons of one picture at eight sizes together, the stripes and the tiles apart, and every copy found before.

## Filtering

View → Filtering chooses how an image not shown at 100% is filtered. Bilinear is the texture's own filtering and is drawn as an egui mesh; Bicubic and Pixelated are fragment shaders of qview's own (`src/filter.rs`), drawn through egui_glow paint callbacks.

### Estimates made beforehand

| Filter | Texture reads per screen pixel | RTX-class GPU, 2560×1440 image area | Integrated Intel UHD 620, same (estimate) |
|---|---|---|---|
| Bilinear | 1–2 (trilinear) | ~0.02 ms | ~0.3 ms |
| Pixelated | 1 | ~0.02 ms | ~0.3 ms |
| Bicubic, enlarged | 16 | ~0.1–0.2 ms | ~2–3 ms |
| Bicubic, reduced | 16–64, by zoom | ~0.1–0.5 ms | ~3–10 ms |

### Measured

A 6000×4000 test image on a 2827×1652 image area (4.7 million screen pixels), timed on the GPU with `GL_TIME_ELAPSED` queries under `QVIEW_TRACE`:

| Filter | Reduced (41%) | 100% | Enlarged (125–1600%) | Program built in |
|---|---|---|---|---|
| Bilinear | ~0.05 ms | ~0.03 ms | 0.06–0.08 ms | — (none needed) |
| Bicubic | 1.0–1.4 ms | 0.8–1.7 ms (now drawn as a mesh) | 0.43–0.9 ms | 17.6 ms |
| Pixelated | as Bilinear | as Bilinear | 0.13–0.48 ms | 8.1 ms |

- The first program built in a run took 85 ms (the driver's shader compiler starting); later ones 8–18 ms.
- Bilinear showed 1–8 ms in the first seconds after the image was opened while the full-resolution levels were still being uploaded; once they were, it was steady at 0.03–0.05 ms.
- Single frames after idle run at reduced GPU clocks, so these figures are on the high side.
- Bicubic costs 20–30 times as much as Bilinear, but at 1–1.7 ms it takes 6–10% of a 60 Hz frame and 25–40% of a 240 Hz frame. The worst case, reduction to just above 50% (up to 64 reads per pixel), is expected at about 3 ms on this GPU, still within a 240 Hz frame.
- On a weak integrated GPU Bicubic is expected at 20–40 ms per frame on a large window: panning and animations would stutter.

### Decisions

- **Bilinear stays the default.** It costs nothing on any GPU and is what earlier versions showed; Bicubic is a choice for those who want sharper images and have the GPU for it.
- **Pixelated uses a "sharp bilinear" shader, not `GL_NEAREST`.** With `GL_NEAREST` alone, pixels at a zoom that is not whole have unequal widths (at 250% some are 2 screen pixels wide, some 3) and shimmer while panning; the shader keeps every pixel flat and equally wide, blending over one screen pixel at its edges, and is exactly `GL_NEAREST` at whole zooms. `GL_NEAREST` remains the fallback if the shader cannot be built.
- **Bicubic reduction samples one mip level, not two.** Trilinear filtering blends a level with one of half its size, which softens images shown between 50% and 100%. Bicubic instead takes the largest level with at most two image pixels per screen pixel and stretches a Catmull-Rom kernel over the screen pixel's footprint (up to 8×8 reads).
- **At 100% Bicubic is drawn as a mesh.** Its result there equals the image's pixels, and the mesh does it for a sixteenth of the work.
- **A program is built in the frame after the one that first wants it.** The image is drawn as a mesh in that first frame, so a start-up with Bicubic chosen shows the image as soon as before; the 8–85 ms of building follow once it is on screen.
- **The mip levels are averaged in linear light.** Averaging sRGB values as stored darkens a reduced image wherever bright and dark pixels meet: thin bright lines, fine texture and halftones lose weight at 25–70%, where levels 1 and 2 are shown. Each level is now made from the one above with its bytes decoded to linear light through a table, averaged and encoded again (opaque pixels take the short way; a half-transparent pixel is unpremultiplied first, so its colour is weighted by its alpha). It costs ~7 ms more per 14.7 MP photo on the worker, and can be turned off in View → Filtering (the decoded images are decoded again) to compare, or for the old look.
- **Nothing is repainted without a reason.** egui draws a frame only on input, animation or loading, so a filter's cost is paid while panning, zooming, browsing or playing an animation, not while an image is merely shown.

### Possible further work

- Bicubic enlargement with 9 bilinear reads instead of 16 point reads, and reduction with part of its reads through hardware filtering: about half the cost. Worthwhile only for weak GPUs.
- Pixel-art scalers (xBR, ScaleFX, MMPX) and Lanczos were considered: the former are long shaders for a niche use, the latter is barely distinguishable from Catmull-Rom for enlargement and rings more.
- A better kernel for the mip levels (Lanczos or Kaiser instead of the 2×2 box) would sharpen Bilinear's reduction too, at an estimated 15–30 ms more decoding time per 15 MP photo on the worker (the linear-light averaging already takes 7 ms of it).
- A negative `GL_TEXTURE_LOD_BIAS` (about −0.3…−0.5) would make Bilinear's trilinear blend between 50% and 100% favour the larger level, sharper at no decoding cost, with some aliasing on regular textures.
- The integrated-GPU figures above are estimates, not measurements; the test machine has no integrated GPU.

## Histogram

The information panel's Histogram section counts the levels of red, green, blue and luma of the current image (`src/histogram.rs`). Folded, it costs nothing: no pixel is counted and nothing is kept, only a flag is stored once per frame. Open, the decoder threads count every image they decode (`Meta::histogram`, 4 KB per image), and an image decoded before the section was opened is read again and counted on a thread of its own.

### Measured

Two 5120×2880 (14.7 MP) images, a photo (JPEG) and a smooth gradient (PNG), counted from the decoder's premultiplied BGRA:

| Counting | Photo | Gradient |
|---|---|---|
| One set of counts, any channel at 0 or 255 counted per pixel | 23–26 ms | — |
| One set of counts, clipping read from the end levels | 15–23 ms | 65 ms |
| Four sets of counts for alternate pixels, one thread | 18–20 ms | 19–20 ms |
| The same in up to four parts on threads (as used) | 7–9.6 ms | 6–9.5 ms |

What the panel adds to opening an image:

| | Photo | Gradient | 49.8 MP JPEG (1520×32768, shrunk to 12.5 MP) |
|---|---|---|---|
| Decoding, folded | 104–107 ms | 56–58 ms | 325–338 ms |
| Decoding, open (counted beside the mip levels) | 109–113 ms | 61–67 ms | 330–337 ms |
| Read again and counted, when opened on an image already decoded | 80 + 6 ms | 34–41 + 6–7 ms | 135 + 17–22 ms |
| Building the graph (three translucent areas of 512 vertices and three lines), per painted frame | 6–9 µs | | |

- Open, decoding takes 3–10 ms longer, about 5%; in the 49.8 MP case the difference is within the noise. The image appears that much later; neighbours are decoded ahead anyway.
- The figures of one run of the same test vary by about 20%, since the processor's cores differ (performance and efficiency cores) and run at changing clocks.
- The decoding rows are of the `image` crate's JPEG decoder, measured before a JPEG on disk went to Windows' decoder; what matters is the difference between the rows, which the decoder does not change. The reading again goes through `loader::read`, still the `image` crate's.

### Decisions

- **Counted on the decoder thread, not on the UI thread, and not from the texture.** Reading pixels back from the GPU would wait for the driver; the decoder has them at hand.
- **Counted while the mip levels are made.** The histogram is counted on other threads while the decoder thread makes the levels (~5 ms for 14.7 MP), so only the difference delays the image; counted after them, it would add all of its 7–10 ms.
- **Four sets of counts.** Neighbouring pixels of a smooth area are often equal, and adding to the count just written waits for that write: a gradient took 65 ms with one set, 20 ms with four.
- **Clipping per channel.** Counting the pixels with any channel at 0 or 255 took half as long again as the four histograms; the share of each channel at 0 and 255 is read from the end levels instead.
- **From the full image, not from a mip level.** A level of 512 pixels would be counted in well under a millisecond, but averaging smooths the peaks, those at 0 and 255 in particular, which are what a histogram is looked at for.
- **One reading again at a time.** As for the panel's other data, while browsing fast with the section open only the image stopped at is read again; images decoded with the section open need no reading.

## Colour under the pointer

The information panel's Colour section shows the pixel under the pointer. Folded, it costs nothing. Open, the current image is read again from its file on a thread and kept decoded at full size; the pixel is then looked up on every pointer move.

| | 14.7 MP photo (JPEG) | 14.7 MP gradient (PNG) | 49.8 MP JPEG |
|---|---|---|---|
| Reading again, on a thread, per image browsed to | 81 ms | 38 ms | 134 ms |
| Kept in memory (RGB, 3 bytes a pixel) | ~44 MB | ~44 MB | ~149 MB |
| Finding the pixel under the pointer | ~8 ns | ~8 ns | ~8 ns |

- **The file is read again rather than the decoder's pixels kept.** The neighbours of the current image are decoded ahead, so by the time one becomes current its pixels have been uploaded and dropped; keeping them for every cached image would cost several times the memory. Reading again also gives the full image when the GPU shows it shrunk.
- **One reading at a time.** While browsing fast with the section open, only the image stopped at is read; the image read before is dropped when the next reading starts.
- The reading again goes through `loader::read`, the `image` crate's decoder, so these figures hold since a JPEG on disk went to Windows' decoder.

## Colour management

An image with a profile other than sRGB (or every image, when the monitor's profile is not sRGB) is converted by qcms on the decoder thread, after it is shrunk to the texture's size and before the mip levels, in bands on up to 8 threads (`colour::apply_bgra`; `cargo test --release transform_timings -- --ignored --nocapture`):

| 14.7 MP, Display P3 to sRGB, premultiplied BGRA | Time |
|---|---|
| On up to 8 threads | ~7 ms |
| On one thread | 17 ms |

- **Only where it changes something.** An image without a profile, or with a copy of sRGB under any name (found by converting 216 sample colours and seeing none move by more than a level), is not touched while the monitor is taken as sRGB, the usual case: such images cost nothing.
- **The transforms are kept.** Up to 16, by the profile's hash, so the photos of one camera share one; making a transform builds qcms' tables and compares the samples.
- **The histogram is of the file's values**, counted before the conversion; with the section open and a profile to convert, the counting then delays the image by its own time (~8 ms for 14.7 MP) instead of running beside the mip levels.

## Navigator

The navigator over a zoomed image is the image's own texture drawn a second time, about 180 points across: the GPU reads one of its small mip levels, which every texture already has, so nothing is decoded, converted or uploaded for it and no memory is added. A frame gets one textured quad and a few rectangles more, and frames are painted only when they are anyway (zooming, panning). Not measured: the bilinear painting of the whole image area takes ~0.05 ms of GPU per frame on the test machine, and this is a small fraction of its pixels. Hiding when idle repaints only while it fades (0.3 s).

## Saving as PDF

File → Save as PDF writes the PDF itself (`src/pdf.rs`, no crate): a page per image, the objects of each page written as it comes, one image in memory at a time. A JPEG (baseline or progressive, 8 bits, grey or colour, upright or turned by its EXIF orientation) is the PDF's `DCTDecode` stream byte for byte, and a PNG without transparency gives its `IDAT` data as a `FlateDecode` stream with the PNG predictors; only other images are decoded and encoded (lossy sources as JPEG at quality 92, the others as fast PNG data). Measured with `pdf_timings` on the test machine, the files cached:

| Folder | Pages | Files | PDF | Time |
|---|---|---|---|---|
| Screenshots and photos, 31 PNG and 8 JPEG | 39 | 164 MB | 164 MB | 185–270 ms (5–7 ms a page) |
| Wallpapers, 26 PNG, 8 JPEG, 1 WebP | 35 | 178 MB | 175 MB | 890–970 ms (25–28 ms a page) |
| A test set of every kind, 800x600, 12 of 18 decoded | 18 | 3.1 MB | 0.3 MB | 294 ms (16 ms a page) |

- A page taken as it is costs about as much as reading and writing its file; the time goes on the pages that are decoded (transparent PNG, GIF, BMP, TIFF, WebP, HEIC, SVG, a mirrored or CMYK JPEG).
- The PDF is checked by `pypdf` in strict mode: the cross-reference table, every image decoded, the page sizes and turns.
- The exe grew by ~64 KB (15 352 320 to 15 418 368 bytes): the encoders, `flate2` and the JPEG and PNG readers were already in it.

## Marks

Marking (A, `src/annotate.rs`) costs nothing until it is started: no font is loaded and no state is kept. Started, the image is read again on a thread, as saving reads it (`edit::render`), and the averages of its blocks are counted once for every block side the block size can give, powers of two from 4 to 1024 (`annotate::mosaic`, `annotate::blocks`): a pixelated area on screen is that mosaic, a pixel per block, enlarged with nearest filtering and cut to the area, so dragging it costs nothing; saving averages the same blocks of the same pixels. Text is drawn by resvg into a small image, for the screen when it changes and again when saving, in any of the system fonts: their database (the one SVG text uses) and the list of families are loaded on the thread that reads the mosaics, so the UI thread does not wait for them. Frames, ellipses, lines, arrows and freehand lines are egui shapes on screen and tiny-skia paths in the file. Measured with `marks_sheet` on a 3840x2160 JPEG:

| Step | Time |
|---|---|
| The image read again (thread) | 65–67 ms |
| Its mosaics for blocks of 4 to 1024 (thread; 14 ms for three sizes before the size became continuous) | 43 ms |
| The system fonts loaded (thread; ~300 files' headers) | 17 ms |
| Another text (for the screen, on each change) | 2.4 ms |
| 17 marks drawn into the image when saving (2 pixelated areas, 10 texts in four fonts, a freehand line of 200 points) | 58 ms |

- The exe grew by ~95 KB (15 418 368 to 15 515 136 bytes): resvg, usvg, tiny-skia and the encoders were already in it for SVG and saving.

## Saving smaller

Save With Options shrinks the image on the saving thread after it is turned, cropped and marked (`edit::resized`, the `image` crate's Lanczos 3; an image with alpha premultiplied first, so that transparent pixels' colours do not bleed). Measured with `resize_timings` on a 6000x4000 RGB image:

| To | Time |
|---|---|
| 75% (4500x3000) | 505 ms |
| 50% (3000x2000) | 381 ms |
| 1920x1280 | 285 ms |
| 10% (600x400) | 194 ms |

- Fast enough for one image saved on a thread: no box pre-shrinking or another crate.
- The exe grew by ~66 KB (15 643 648 to 15 711 232 bytes), mostly the `image` crate's resampling.

## Changing dates

Change Date Taken writes each date over in place, so the work is reading and writing the file (`dates::changed`, `dates_file` with `QVIEW_BENCH_FILE`): an 8 MB Sony JPEG, its four EXIF dates (with the thumbnail IFD's) and an appended preview without dates found and moved in 3.6 ms, the file's length unchanged. The dialog reads only the date taken (`info::taken_and_rating`), not whole files. The exe grew by ~133 KB (18 800 128 to 18 936 320 bytes).

## Pages of a file

Counting the pages costs nothing measurable: a TIFF's IFD chain is walked in the bytes the decoder read anyway, an icon's directory is 16 bytes an entry, a HEIF file's top-level images come with the context libheif makes for the first. Each other page is decoded on a thread when asked for (`pages_file` with `QVIEW_BENCH_FILE`): of a 10-image icon (48, 32 and 16 px at 32, 24, 8 and 4 bits) the first took 3.0 ms with the file read, every other ~0.1 ms; of a 7-image one up to 256 px (PNG) 26 ms and ~0.1-0.3 ms. A TIFF's other pages go through Windows' decoder (`wic::decode_frame`), a HEIF file's through libheif, each at about that decoder's time for an image of its size. The exe grew by ~78 KB (18 936 320 to 19 015 680 bytes, with the layout changes to Change Date Taken between).

## Measuring

| What | How |
|---|---|
| Start-up, decoding and upload timings; filter build and GPU times | `$env:QVIEW_TRACE=1; .\target\release\qview.exe <file>` (stderr) |
| Decoding phases of one file | `$env:QVIEW_BENCH_FILE="<file>"; cargo test --release phase_timings -- --ignored --nocapture` |
| Gallery thumbnails of a folder | `$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release thumbnail_timings -- --ignored --nocapture` |
| One file through WIC | `$env:QVIEW_WIC_FILE="<file>"; cargo test --release wic_file -- --ignored --nocapture` |
| A JPEG through WIC at full, half, quarter and eighth size (DCT scaling) | `$env:QVIEW_WIC_FILE="<jpeg>"; cargo test --release wic_scaled -- --ignored --nocapture` |
| Duplicates among a folder's images, each image's nearest | `$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release duplicates_folder -- --ignored --nocapture` |
| Grouping N random prints | `cargo test --release group_timings -- --ignored --nocapture` |
| HEIC or AVIF through libheif and WIC | `$env:QVIEW_HEIF_FILE="<heic or avif>"; cargo test --release heif_file -- --ignored --nocapture` |
| Histogram counting of one file, and decoding with and without it | `$env:QVIEW_BENCH_FILE="<file>"; cargo test --release histogram_timings -- --ignored --nocapture` |
| A histogram read again (the section opened on a decoded image) | `$env:QVIEW_BENCH_FILE="<file>"; cargo test --release read_again_timings -- --ignored --nocapture` |
| Finding the pixel under the pointer | `cargo test --release pick_timings -- --ignored --nocapture` |
| Building the histogram's graph | `$env:QVIEW_BENCH_FILE="<file>"; cargo test --release graph_timings -- --ignored --nocapture` |
| Header reading of a folder, qview's against the `image` crate's | `$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release header_timings -- --ignored --nocapture` |
| The mip levels of a 14.7 MP image, in linear light and of the stored values | `cargo test --release mip_timings -- --ignored --nocapture` |
| A file's histogram levels, largest counts and scale | `$env:QVIEW_BENCH_FILE="<file>"; cargo test --release print_levels -- --ignored --nocapture` |
| A comic book archive: listing, first, middle and last page, all in order, on 3 threads | `$env:QVIEW_ARCHIVE_FILE="<cbr, cbz or cb7>"; cargo test --release archive_timings -- --ignored --nocapture` |
| The information panel's statistics of a folder | `$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release stats_timings -- --ignored --nocapture` |
| The frames and delays of an animation | `$env:QVIEW_ANIM_FILE="<gif or webp>"; cargo test --release file_frames -- --ignored --nocapture` |
| The information panel's reading of one file | `$env:QVIEW_INFO_FILE="<file>"; cargo test --release info_file -- --ignored --nocapture` |
| The installed WIC decoders | `cargo test codec_list -- --ignored --nocapture` |
| A folder saved as one PDF: time per page, size against the files (`QVIEW_PDF_OUT` keeps it) | `$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release pdf_timings -- --ignored --nocapture` |
| Marks of every kind drawn on a file, timed (with the mosaics and the text), into a PNG | `$env:QVIEW_BENCH_FILE="<file>"; $env:QVIEW_MARKS_OUT="<png>"; cargo test --release marks_sheet -- --ignored --nocapture` |
| Shrinking a 24 MP image to some sizes | `cargo test --release resize_timings -- --ignored --nocapture` |
| Windows' Print Pictures dialog opened for a file, and its `Drop` timed | `$env:QVIEW_PRINT_FILE="<file>"; cargo test print_dialog -- --ignored --nocapture` |

A GUI program started from PowerShell gets no console; with `Start-Process -RedirectStandardError <log>` the trace goes to a file.
