//! Playing animated GIF, WebP and JPEG XL images.
//!
//! The first frame is shown like any image (decoded ahead, `loader`).
//! While an animated image is on screen, a thread decodes its frames one
//! after another, ready for the GPU (`loader::Pixels`), into a channel a
//! few frames deep, so a long animation never sits in memory whole; the UI
//! takes each frame when the previous one's delay is over and uploads it
//! into the image's texture ([`crate::texture::Texture::replace`]). The
//! thread starts over for every loop and stops when the player is dropped
//! (the channel is closed) or after the file's number of loops.
//!
//! P pauses and resumes; `.` and `,` step a frame forward and back, paused.
//! Frames are not kept, so a step back starts a new thread at the frame
//! wanted: the frames before it are only composited by the decoder, not
//! converted for the GPU.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::{LoopCount, Orientation};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat};

use crate::loader::{self, Pixels};

/// Frames decoded ahead of the one on screen.
const AHEAD: usize = 2;
/// `from` for [`play`]: the last frame, the frames counted first.
const LAST: usize = usize::MAX;
/// Delays shorter than this are taken as `DEFAULT_DELAY`, as browsers do:
/// many GIFs say 0 and mean "as browsers show it".
const MIN_DELAY: Duration = Duration::from_millis(20);
const DEFAULT_DELAY: Duration = Duration::from_millis(100);

/// A frame, ready for the texture, how long it stays on screen and its
/// place in the animation.
pub struct Frame {
    pub pixels: Pixels,
    pub delay: Duration,
    pub index: usize,
}

/// The animation of `path` being played.
pub struct Player {
    pub path: PathBuf,
    max_side: usize,
    ctx: egui::Context,
    rx: mpsc::Receiver<Frame>,
    /// The frame received, waiting for its time.
    next: Option<Frame>,
    /// The thread is done: the last loop is played, or the file is broken.
    ended: bool,
    /// When the frame on screen ends; `None` before the first one.
    due: Option<Instant>,
    /// Paused (P, or a step): with how long the frame on screen had left.
    paused: Option<Option<Duration>>,
    /// A step forward waits for the next frame.
    step: bool,
    /// The frame on screen, from 0; the first is the loader's.
    pub index: usize,
    /// The number of frames, once a loop has been played.
    pub count: Option<usize>,
}

impl Player {
    /// Start decoding the frames of `path` (larger than `max_side`
    /// shrunk); `ctx` is repainted when one is ready.
    pub fn start(path: PathBuf, max_side: usize, ctx: egui::Context) -> Self {
        let rx = spawn(path.clone(), max_side, 0, ctx.clone());
        Self {
            path,
            max_side,
            ctx,
            rx,
            next: None,
            ended: false,
            due: None,
            paused: None,
            step: false,
            index: 0,
            count: None,
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.is_some()
    }

    /// Pause, or play on from the frame on screen; an animation whose
    /// loops are over plays again from the start.
    pub fn toggle_pause(&mut self, now: Instant) {
        match self.paused.take() {
            None => self.paused = Some(self.due.map(|d| d.saturating_duration_since(now))),
            Some(_) if self.ended && self.next.is_none() => {
                self.restart(0);
                self.due = None;
            }
            Some(left) => self.due = left.map(|l| now + l),
        }
    }

    /// Pause and show the next frame, or the previous one (the last before
    /// the first).
    pub fn step(&mut self, forward: bool) {
        if self.paused.is_none() {
            self.paused = Some(None);
        }
        let wanted = if forward {
            if !self.ended || self.next.is_some() {
                self.step = true;
                return;
            }
            // The thread is done: from the next frame, or the first.
            self.count.map(|n| (self.index + 1) % n.max(1))
        } else if self.index > 0 {
            Some(self.index - 1)
        } else {
            Some(self.count.map_or(LAST, |n| n.saturating_sub(1)))
        };
        if let Some(from) = wanted {
            self.restart(from);
            self.step = true;
        }
    }

    /// Decode anew from frame `from`.
    fn restart(&mut self, from: usize) {
        // Dropping the receiver stops the old thread at its next frame.
        self.rx = spawn(self.path.clone(), self.max_side, from, self.ctx.clone());
        self.next = None;
        self.ended = false;
    }

    /// The frame to show now, if its time has come, and how long until the
    /// next one is due (`None`: when the decoder sends it, which repaints,
    /// or never, after the last loop or while paused).
    pub fn poll(&mut self, now: Instant) -> (Option<Pixels>, Option<Duration>) {
        if self.next.is_none() {
            match self.rx.try_recv() {
                Ok(frame) => self.next = Some(frame),
                Err(mpsc::TryRecvError::Disconnected) => {
                    if !self.ended && self.count.is_none() && self.index > 0 {
                        // The last loop ended on the last frame.
                        self.count = Some(self.index + 1);
                    }
                    self.ended = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.next.is_none() {
            return (None, None);
        }
        if self.paused.is_some() {
            if !self.step {
                return (None, None);
            }
            self.step = false;
            let frame = self.take();
            self.paused = Some(Some(frame.delay));
            return (Some(frame.pixels), None);
        }
        if let Some(due) = self.due
            && now < due
        {
            return (None, Some(due - now));
        }
        let frame = self.take();
        // On time: the next frame follows this one's delay exactly, so the
        // animation does not drift; late by more than a frame: from now.
        self.due = Some(match self.due {
            Some(due) if now - due < frame.delay => due + frame.delay,
            _ => now + frame.delay,
        });
        (Some(frame.pixels), self.due.map(|d| d.saturating_duration_since(now)))
    }

    /// The next frame, now on screen.
    fn take(&mut self) -> Frame {
        let frame = self.next.take().expect("checked by the caller");
        if frame.index == 0 && self.index > 0 && self.count.is_none() {
            // A new loop: the frame before was the last.
            self.count = Some(self.index + 1);
        }
        self.index = frame.index;
        frame
    }
}

/// A thread decoding the frames of `path` from frame `from` into the
/// channel returned; `ctx` is repainted when one is ready.
fn spawn(path: PathBuf, max_side: usize, from: usize, ctx: egui::Context) -> mpsc::Receiver<Frame> {
    let (tx, rx) = mpsc::sync_channel(AHEAD);
    let spawned = std::thread::Builder::new().name("animation".into()).spawn(move || {
        if let Err(e) = play(&path, max_side, from, &tx, &ctx) {
            log::warn!("cannot play {}: {e}", path.display());
        }
    });
    if let Err(e) = spawned {
        log::warn!("cannot start a thread for the animation: {e}");
    }
    rx
}

/// The delay of a frame as shown (see `MIN_DELAY`).
fn shown_delay(delay: image::Delay) -> Duration {
    shown(Duration::from(delay))
}

fn shown(delay: Duration) -> Duration {
    if delay < MIN_DELAY { DEFAULT_DELAY } else { delay }
}

/// What the information panel says of an animation.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub frames: usize,
    /// One loop, with the delays as shown (`MIN_DELAY`).
    pub duration: Duration,
    /// How many times it plays; None: endlessly.
    pub loops: Option<u32>,
}

/// The frames of the GIF, WebP or JPEG XL `path` (a file, or an image in
/// an archive), counted from the file's blocks or frame headers without
/// decoding them; None for one frame or another format.
pub fn summary_of(path: &Path) -> Option<Summary> {
    if crate::jxl::takes(path) {
        let bytes = crate::archive::read(path).ok()?;
        let (times, loops) = crate::jxl::frame_times(&bytes)?;
        let duration = times.iter().map(|&ms| shown(Duration::from_secs_f64(ms.max(0.0) / 1e3))).sum();
        return (times.len() > 1).then_some(Summary { frames: times.len(), duration, loops });
    }
    let format = ImageFormat::from_path(path).ok().filter(|f| matches!(f, ImageFormat::Gif | ImageFormat::WebP))?;
    let bytes = crate::archive::read(path).ok()?;
    let format = image::guess_format(&bytes).ok().filter(|&f| f == format)?;
    summary(&bytes, format)
}

fn summary(bytes: &[u8], format: ImageFormat) -> Option<Summary> {
    let delays = match format {
        ImageFormat::Gif => gif_delays(bytes)?,
        ImageFormat::WebP => webp_delays(bytes)?,
        _ => return None,
    };
    if delays.len() < 2 {
        return None;
    }
    // As the player takes them (`play`).
    let loops = match frames(bytes, format).ok()?.2 {
        LoopCount::Infinite => None,
        LoopCount::Finite(n) => Some(n.get()),
    };
    let duration = delays.iter().map(|&ms| shown(Duration::from_millis(ms))).sum();
    Some(Summary { frames: delays.len(), duration, loops })
}

/// The delay of every frame of a GIF, in milliseconds, from its blocks:
/// a Graphic Control Extension before an image gives its delay. A file cut
/// short gives the frames before the cut.
fn gif_delays(b: &[u8]) -> Option<Vec<u64>> {
    if !b.starts_with(b"GIF8") {
        return None;
    }
    // A colour table after a descriptor whose flags say so.
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    // Past a run of sub-blocks, each its length and then that many bytes.
    let past_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let n = *b.get(at)? as usize;
            at += 1 + n;
            if n == 0 {
                return Some(at);
            }
        }
    };
    let mut at = 13 + table(*b.get(10)?);
    let (mut delays, mut delay) = (Vec::new(), 0);
    while let Some(&block) = b.get(at) {
        let next = match block {
            0x21 => {
                if b.get(at + 1) == Some(&0xf9) && b.get(at + 2) == Some(&4) {
                    let Some(d) = b.get(at + 4..at + 6) else { break };
                    delay = u16::from_le_bytes([d[0], d[1]]) as u64 * 10;
                }
                past_blocks(at + 2)
            }
            0x2c => {
                delays.push(delay);
                delay = 0;
                let Some(&flags) = b.get(at + 9) else { break };
                // The descriptor, its colour table, the LZW code size.
                past_blocks(at + 10 + table(flags) + 1)
            }
            // The trailer, or something else.
            _ => break,
        };
        let Some(next) = next else { break };
        at = next;
    }
    Some(delays)
}

/// The duration of every frame (ANMF chunk) of a WebP, in milliseconds.
fn webp_delays(b: &[u8]) -> Option<Vec<u64>> {
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WEBP" {
        return None;
    }
    let mut at = 12usize;
    let mut delays = Vec::new();
    while let Some(head) = b.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        // ANMF: X, Y, width and height (three bytes each), then the
        // duration (three bytes).
        if &head[..4] == b"ANMF"
            && let Some(d) = b.get(at + 20..at + 23)
        {
            delays.push(u32::from_le_bytes([d[0], d[1], d[2], 0]) as u64);
        }
        // Chunks are padded to an even length.
        at = at.saturating_add(8).saturating_add(size).saturating_add(size & 1);
    }
    Some(delays)
}

/// Whether the GIF or WebP `bytes` has more than one frame.
pub fn is_animated(bytes: &[u8], format: ImageFormat) -> bool {
    match format {
        ImageFormat::WebP => WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|d| d.has_animation()),
        // GIF says nothing about its frames up front: a second one is
        // looked for (frames are small and quick to decode).
        ImageFormat::Gif => GifDecoder::new(Cursor::new(bytes)).is_ok_and(|d| d.into_frames().take(2).count() == 2),
        _ => false,
    }
}

/// The frames of the GIF or WebP `bytes`, the orientation to turn them by
/// and how many times to play them.
fn frames(bytes: &[u8], format: ImageFormat) -> image::ImageResult<(image::Frames<'_>, Orientation, LoopCount)> {
    match format {
        ImageFormat::WebP => {
            let mut d = WebPDecoder::new(Cursor::new(bytes))?;
            let orientation = d.orientation().unwrap_or(Orientation::NoTransforms);
            let loops = d.loop_count();
            Ok((d.into_frames(), orientation, loops))
        }
        _ => {
            let d = GifDecoder::new(Cursor::new(bytes))?;
            let loops = d.loop_count();
            Ok((d.into_frames(), Orientation::NoTransforms, loops))
        }
    }
}

/// Decode the frames of `path` into `tx` from frame `from` (or the last,
/// `LAST`), loop after loop, until the player is gone or the file's loops
/// are played.
fn play(path: &Path, max_side: usize, from: usize, tx: &mpsc::SyncSender<Frame>, ctx: &egui::Context) -> Result<(), String> {
    let bytes = crate::archive::read(path).map_err(|e| e.to_string())?;
    if crate::jxl::is_jxl(&bytes) {
        return play_jxl(&bytes, max_side, from, tx, ctx);
    }
    let format = image::guess_format(&bytes).map_err(|e| e.to_string())?;
    // The frames in the colours of the first, which the loader converted.
    let colour = crate::colour::transform(crate::info::print_metadata(&bytes).1.as_deref(), qcms::DataType::BGRA8);
    let mut loops_played = 0u32;
    let mut skip = match from {
        // Composited, not converted: about as quick as reading the file.
        LAST => frames(&bytes, format).map_err(|e| e.to_string())?.0.take_while(Result::is_ok).count().saturating_sub(1),
        from => from,
    };
    loop {
        let (frames, orientation, loops) = frames(&bytes, format).map_err(|e| e.to_string())?;
        let mut count = 0;
        for frame in frames {
            // A broken frame ends the animation on the last good one.
            let frame = frame.map_err(|e| e.to_string())?;
            let index = count;
            count += 1;
            // Composited by the decoder (the next frame is drawn over it),
            // but not wanted.
            if index < skip {
                continue;
            }
            let delay = shown_delay(frame.delay());
            let mut img = DynamicImage::ImageRgba8(frame.into_buffer());
            img.apply_orientation(orientation);
            if img.width() as usize > max_side || img.height() as usize > max_side {
                img = img.thumbnail(max_side as u32, max_side as u32);
            }
            if tx.send(Frame { pixels: loader::to_pixels_with(img, colour.as_deref()), delay, index }).is_err() {
                // The player is gone.
                return Ok(());
            }
            ctx.request_repaint();
        }
        skip = 0;
        loops_played += 1;
        let done = match loops {
            LoopCount::Infinite => false,
            LoopCount::Finite(n) => loops_played >= n.get(),
        };
        if count < 2 || done {
            return Ok(());
        }
    }
}

/// `play` for a JPEG XL: its decoder gives each frame composited, upright
/// and in premultiplied BGRA; the frames skipped are read but not drawn.
fn play_jxl(bytes: &[u8], max_side: usize, from: usize, tx: &mpsc::SyncSender<Frame>, ctx: &egui::Context) -> Result<(), String> {
    let mut skip = match from {
        LAST => crate::jxl::frame_times(bytes).map_or(0, |(times, _)| times.len().saturating_sub(1)),
        from => from,
    };
    let mut colour = None;
    let mut loops_played = 0u32;
    loop {
        let mut frames = crate::jxl::Frames::new(bytes, true)?;
        // The frames in the colours of the first, which the loader converted.
        let transform = colour.get_or_insert_with(|| crate::colour::transform(frames.icc.as_deref(), qcms::DataType::BGRA8));
        let (width, height) = (frames.width, frames.height);
        let mut count = 0;
        while let Some(frame) = frames.next(count >= skip) {
            // A broken frame ends the animation on the last good one.
            let (pixels, ms) = frame?;
            let index = count;
            count += 1;
            let Some(mut base) = pixels else { continue };
            let (mut w, mut h) = (width, height);
            if w as usize > max_side || h as usize > max_side {
                // Premultiplied BGRA, in an RGBA image only by name.
                let img = image::RgbaImage::from_raw(w, h, base).ok_or("bad frame size")?;
                let img = DynamicImage::ImageRgba8(img).thumbnail(max_side as u32, max_side as u32);
                (w, h) = (img.width(), img.height());
                base = img.into_rgba8().into_raw();
            }
            if let Some(t) = transform.as_deref() {
                crate::colour::apply_bgra(t, &mut base);
            }
            let pixels = Pixels { width: w, height: h, levels: loader::mip_levels(base, w as usize, h as usize) };
            let delay = shown(Duration::from_secs_f64(ms.max(0.0) / 1e3));
            if tx.send(Frame { pixels, delay, index }).is_err() {
                // The player is gone.
                return Ok(());
            }
            ctx.request_repaint();
        }
        skip = 0;
        loops_played += 1;
        if count < 2 || frames.loops.is_some_and(|n| loops_played >= n) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Rgba, RgbaImage};

    /// A GIF of three 8x6 frames, red, green and blue, shown for 50, 10
    /// (too short: 100) and 70 ms, played `repeat` times.
    pub fn three_frames(repeat: Repeat) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(repeat).unwrap();
            let frames = [([255, 0, 0], 50), ([0, 255, 0], 10), ([0, 0, 255], 70)].map(|([r, g, b], ms)| {
                image::Frame::from_parts(RgbaImage::from_pixel(8, 6, Rgba([r, g, b, 255])), 0, 0, Delay::from_numer_denom_ms(ms, 1))
            });
            encoder.encode_frames(frames).unwrap();
        }
        bytes
    }

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qview_anim_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn detects_animation() {
        assert!(is_animated(&three_frames(Repeat::Infinite), ImageFormat::Gif));
        let mut still = Vec::new();
        RgbaImage::new(4, 4).write_to(&mut Cursor::new(&mut still), ImageFormat::Gif).unwrap();
        assert!(!is_animated(&still, ImageFormat::Gif));
        let mut webp = Vec::new();
        RgbaImage::new(4, 4).write_to(&mut Cursor::new(&mut webp), ImageFormat::WebP).unwrap();
        assert!(!is_animated(&webp, ImageFormat::WebP));
    }

    /// The frames of a GIF played twice come in order, as BGRA, with their
    /// delays, and then the channel closes.
    #[test]
    fn plays_the_frames_and_the_loops() {
        let path = temp_file("twice.gif", &three_frames(Repeat::Finite(2)));
        let played = |from| {
            let (tx, rx) = mpsc::sync_channel(AHEAD);
            let ctx = egui::Context::default();
            let file = path.clone();
            let thread = std::thread::spawn(move || play(&file, 16384, from, &tx, &ctx));
            let got: Vec<Frame> = rx.iter().collect();
            thread.join().unwrap().unwrap();
            got
        };
        let got = played(0);
        let summary: Vec<([u8; 4], u128, usize)> = got
            .iter()
            .map(|f| (f.pixels.levels[0][..4].try_into().unwrap(), f.delay.as_millis(), f.index))
            .collect();
        let once = [([0, 0, 255, 255], 50, 0), ([0, 255, 0, 255], 100, 1), ([255, 0, 0, 255], 70, 2)];
        assert_eq!(summary, [once, once].concat());
        assert_eq!((got[0].pixels.width, got[0].pixels.height), (8, 6));
        // From the second frame: the rest of that loop, then the next.
        let got = played(1);
        let summary: Vec<([u8; 4], usize)> = got.iter().map(|f| (f.pixels.levels[0][..4].try_into().unwrap(), f.index)).collect();
        assert_eq!(summary, [&once[1..], &once[..]].concat().iter().map(|&(c, _, i)| (c, i)).collect::<Vec<_>>());
        // Counted without decoding: three frames of 50, 100 and 70 ms,
        // played twice.
        let bytes = std::fs::read(&path).unwrap();
        let expected = Summary { frames: 3, duration: Duration::from_millis(220), loops: Some(2) };
        assert_eq!(super::summary(&bytes, ImageFormat::Gif), Some(expected.clone()));
        assert_eq!(summary_of(&path), Some(expected));
        // Cut short anywhere: the frames before the cut, and no panic.
        for n in 11..bytes.len() {
            assert!(gif_delays(&bytes[..n]).is_some_and(|d| d.len() <= 3));
        }
        assert_eq!(super::summary(b"GIF89a", ImageFormat::Gif), None);
        // From the last.
        let got = played(LAST);
        assert_eq!(got.iter().map(|f| f.index).collect::<Vec<_>>(), [2, 0, 1, 2]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// A JPEG XL's frames come in order and loop; from the last, the
    /// frames before it are skipped. Its summary is read from the frame
    /// headers.
    #[test]
    fn plays_a_jpeg_xl() {
        // Not in `temp_file`'s folder, which another test removes.
        let path = std::env::temp_dir().join(format!("qview_anim_{}.jxl", std::process::id()));
        std::fs::write(&path, include_bytes!("../testdata/jxl/anim.jxl")).unwrap();
        let played = |from, n| {
            let (tx, rx) = mpsc::sync_channel(AHEAD);
            let ctx = egui::Context::default();
            let file = path.clone();
            let thread = std::thread::spawn(move || play(&file, 16384, from, &tx, &ctx));
            // It loops endlessly: the receiver dropped stops it.
            let got: Vec<([u8; 4], u128, usize)> =
                rx.iter().take(n).map(|f| (f.pixels.levels[0][..4].try_into().unwrap(), f.delay.as_millis(), f.index)).collect();
            drop(rx);
            thread.join().unwrap().unwrap();
            got
        };
        let once = [([0, 0, 255, 255], 100, 0), ([0, 255, 0, 255], 100, 1), ([255, 0, 0, 255], 100, 2)];
        assert_eq!(played(0, 6), [once, once].concat());
        assert_eq!(played(LAST, 2), [once[2], once[0]]);
        assert_eq!((played(1, 1)[0].2, played(1, 1)[0].0), (1, [0, 255, 0, 255]));
        assert_eq!(summary_of(&path), Some(Summary { frames: 3, duration: Duration::from_millis(300), loops: None }));
        std::fs::remove_file(&path).unwrap();
    }

    /// The frames of the GIF, WebP or JPEG XL named by `QVIEW_ANIM_FILE`: decoding
    /// times and delays, printed with `--nocapture`.
    #[test]
    #[ignore]
    fn file_frames() {
        let path = PathBuf::from(std::env::var("QVIEW_ANIM_FILE").expect("QVIEW_ANIM_FILE"));
        let (pixels, meta) = loader::decode(&path, 16384, false).unwrap();
        println!("{}x{} {} animated: {}", pixels.width, pixels.height, meta.format, meta.animated);
        let (tx, rx) = mpsc::sync_channel(AHEAD);
        let ctx = egui::Context::default();
        let thread = std::thread::spawn(move || play(&path, 16384, 0, &tx, &ctx));
        let started = Instant::now();
        let mut total = Duration::ZERO;
        // One loop at most of a looping animation.
        for (i, f) in rx.iter().enumerate().take(500) {
            total += f.delay;
            println!("frame {i}: {}x{}, {} ms, ready at {:.1} ms", f.pixels.width, f.pixels.height, f.delay.as_millis(), started.elapsed().as_secs_f64() * 1e3);
            if i > 0 && f.pixels.levels[0] == pixels.levels[0] {
                println!("(the first frame again)");
                break;
            }
        }
        println!("{:.0} ms of animation", total.as_secs_f64() * 1e3);
        drop(thread);
    }

    /// A player of the frames sent into the channel returned.
    fn test_player() -> (Player, mpsc::SyncSender<Frame>) {
        let (tx, rx) = mpsc::sync_channel(8);
        let player = Player {
            path: PathBuf::new(),
            max_side: 16384,
            ctx: egui::Context::default(),
            rx,
            next: None,
            ended: false,
            due: None,
            paused: None,
            step: false,
            index: 0,
            count: None,
        };
        (player, tx)
    }

    fn frame(ms: u64, index: usize) -> Frame {
        Frame { pixels: Pixels { width: 1, height: 1, levels: vec![vec![index as u8; 4]] }, delay: Duration::from_millis(ms), index }
    }

    /// Frames are taken when the previous one's delay is over.
    #[test]
    fn frames_wait_for_their_time() {
        let (mut player, tx) = test_player();
        let t0 = Instant::now();
        assert!(matches!(player.poll(t0), (None, None)));
        tx.send(frame(50, 0)).unwrap();
        tx.send(frame(70, 1)).unwrap();
        // The first frame at once, the next in 50 ms.
        let (shown, wait) = player.poll(t0);
        assert!(shown.is_some());
        assert_eq!(wait, Some(Duration::from_millis(50)));
        let (shown, wait) = player.poll(t0 + Duration::from_millis(20));
        assert!(shown.is_none());
        assert_eq!(wait, Some(Duration::from_millis(30)));
        // A little late: the next one keeps to the schedule.
        let (shown, wait) = player.poll(t0 + Duration::from_millis(55));
        assert!(shown.is_some());
        assert_eq!(wait, Some(Duration::from_millis(65)));
        // Nothing more: nothing to wait for.
        drop(tx);
        assert!(matches!(player.poll(t0 + Duration::from_millis(200)), (None, None)));
    }

    /// Paused, nothing is shown but the frames stepped to; playing on, the
    /// frame on screen keeps the time it had left.
    #[test]
    fn pauses_and_steps() {
        let (mut player, tx) = test_player();
        let t0 = Instant::now();
        for (i, ms) in [50, 60, 70, 50].into_iter().enumerate() {
            tx.send(frame(ms, i % 3)).unwrap();
        }
        assert!(player.poll(t0).0.is_some());
        player.toggle_pause(t0 + Duration::from_millis(20));
        assert!(player.paused());
        assert!(matches!(player.poll(t0 + Duration::from_millis(500)), (None, None)));
        // A step shows the next frame at once and stays paused.
        player.step(true);
        let (shown, wait) = player.poll(t0 + Duration::from_millis(500));
        assert_eq!(shown.unwrap().levels[0][0], 1);
        assert_eq!((wait, player.index, player.paused()), (None, 1, true));
        // Played on: the stepped frame's whole delay.
        let t1 = t0 + Duration::from_millis(600);
        player.toggle_pause(t1);
        assert!(!player.paused());
        assert!(player.poll(t1 + Duration::from_millis(59)).0.is_none());
        assert_eq!(player.poll(t1 + Duration::from_millis(60)).0.unwrap().levels[0][0], 2);
        // The first frame again: there are three.
        assert!(player.poll(t1 + Duration::from_millis(130)).0.is_some());
        assert_eq!((player.index, player.count), (0, Some(3)));
    }
}
