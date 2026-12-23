<!-- Moved from CLAUDE.md, which points here. -->

# Testing

The tests and the measurements on real files; add a new ignored test here.

```
cargo test                       # unit tests (view geometry, key map, folder order, decoder, mip levels, formats, SVG, thumbnails, folder tree, gallery grid, crop geometry, EXIF, saving, PDF, marks, duplicates, colour management, JPEG XL, PSD, filter queries, ratings, dates, pages)
$env:QVIEW_BENCH_FILE="<file>"; cargo test --release phase_timings -- --ignored --nocapture   # decode phases of one file
$env:QVIEW_BENCH_FILE="<file>"; cargo test --release dates_file -- --ignored --nocapture   # the dates Change Date Taken finds in a file and moves (read only), timed
$env:QVIEW_BENCH_FILE="<tiff, ico or heic>"; cargo test --release pages_file -- --ignored --nocapture   # every page of a file of several images, its size and time
$env:QVIEW_BENCH_FILE="<file>"; cargo test --release histogram_timings -- --ignored --nocapture   # histogram counting, decoding with and without it (also read_again_timings, graph_timings)
$env:QVIEW_ANIM_FILE="<gif, webp or jxl>"; cargo test --release file_frames -- --ignored --nocapture   # frames and delays of an animation
$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release thumbnail_timings -- --ignored --nocapture   # gallery thumbnails of a folder or an archive, twice: the second pass from qview's own cache
$env:QVIEW_HEIF_FILE="<heic>"; cargo test --release heif_file -- --ignored --nocapture   # libheif against WIC: header, decode times, pixel difference
$env:QVIEW_ARCHIVE_FILE="<cbr, cbz or cb7>"; cargo test --release archive_timings -- --ignored --nocapture   # listing, first/middle/last page, all in order, on 3 threads
$env:QVIEW_SVG_FILE="<svg>"; cargo test --release svg_file -- --ignored --nocapture   # parsing and drawing one SVG, the system fonts' loading
$env:QVIEW_BENCH_FILE="<jxl>"; cargo test --release jxl_timings -- --ignored --nocapture   # a JPEG XL: decoding alone, header, metadata, the loader's whole work
$env:QVIEW_PSD_FILE="<psd>"; $env:QVIEW_PSD_OUT="<png>"; cargo test --release psd_file -- --ignored --nocapture   # a Photoshop document: header, resources, the composite's decoding time (psd_timings: a 24 MP one made by the test)
$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release pdf_timings -- --ignored --nocapture   # a folder saved as one PDF (QVIEW_PDF_OUT keeps it; check it with pypdf strict)
$env:QVIEW_THUMB_DIR="<folder>"; cargo test --release duplicates_folder -- --ignored --nocapture   # duplicates of each kind in a folder, each image's nearest (also group_timings)
$env:QVIEW_BENCH_FILE="<file>"; $env:QVIEW_MARKS_OUT="<png>"; cargo test --release marks_sheet -- --ignored --nocapture   # marks of every kind drawn as saving does, timed
```
