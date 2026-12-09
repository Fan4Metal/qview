//! Colour management: an image with an ICC profile other than sRGB (a
//! phone's Display P3, a camera's Adobe RGB) is shown in the colours its
//! profile says, converted with qcms (Mozilla's, Firefox's colour
//! management) to sRGB or to the profile of the monitor the window is on.
//!
//! The viewer's images are converted on the decoder threads, after the
//! decoding and before the mip levels ([`transform`], [`apply_bgra`]); the
//! thumbnails qview makes itself are converted to sRGB ([`to_srgb`]).
//! What is saved, copied or printed keeps the file's own values and
//! profile, and so do the histogram and the colour under the pointer.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};

use image::DynamicImage;
use qcms::{DataType, Intent, Profile, Transform};

/// What the viewer converts the images to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The values of the file as they are, whatever its profile.
    Off,
    /// Images with a profile other than sRGB converted to sRGB: right on a
    /// monitor near sRGB, which most are.
    Srgb,
    /// Every image converted to the profile of the window's monitor, an
    /// image without a profile taken as sRGB; as `Srgb` when the monitor's
    /// profile is sRGB or there is none.
    Monitor,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::Srgb, Mode::Monitor];

    /// The settings' word for it.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Srgb => "srgb",
            Mode::Monitor => "monitor",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    fn index(self) -> u8 {
        self as u8
    }
}

/// The mode, as `Mode::index`.
static MODE: AtomicU8 = AtomicU8::new(Mode::Monitor as u8);

/// Convert the images decoded from now on as `mode` says.
pub fn set_mode(mode: Mode) {
    MODE.store(mode.index(), Relaxed);
}

pub fn mode() -> Mode {
    Mode::ALL[MODE.load(Relaxed) as usize % Mode::ALL.len()]
}

/// sRGB as qcms makes it, its output tables made once.
static SRGB: LazyLock<Box<Profile>> = LazyLock::new(|| {
    let mut srgb = Profile::new_sRGB();
    srgb.precache_output_transform();
    srgb
});

/// The monitor's profile, read when first wanted.
struct Display {
    /// None when the monitor's profile is sRGB, cannot be read, or there
    /// is none: the images go to sRGB.
    profile: Option<Box<Profile>>,
    /// The profile's file name, for the settings.
    name: Option<String>,
}

/// A transform kept for the next image of the same profile.
struct Kept {
    /// FNV-1a of the image's profile, 0 for none.
    icc: u64,
    ty: u8,
    to_monitor: bool,
    transform: Option<Arc<Transform>>,
}

struct State {
    /// The monitor the window is on (an `HMONITOR`), 0 before it is known:
    /// the primary one.
    monitor: isize,
    /// The monitor's profile, None until read.
    display: Option<Display>,
    /// The latest transforms made, the newest last.
    kept: Vec<Kept>,
}

static STATE: Mutex<State> = Mutex::new(State { monitor: 0, display: None, kept: Vec::new() });

/// How many transforms are kept.
const KEPT: usize = 16;

/// The window is now on `monitor` (an `HMONITOR`): true when that is
/// another monitor and the images are converted to the monitor's profile,
/// so the images decoded should be decoded again.
pub fn set_monitor(monitor: isize) -> bool {
    // A decoder thread reading the profile holds it: the next frame asks.
    let Ok(mut state) = STATE.try_lock() else { return false };
    // Until the window says, the primary monitor's profile is used.
    let current = if state.monitor == 0 { primary_monitor() } else { state.monitor };
    state.monitor = monitor;
    if current == monitor {
        return false;
    }
    // Read again when wanted; the transforms to it go too.
    state.display = None;
    state.kept.retain(|k| !k.to_monitor);
    mode() == Mode::Monitor
}

fn primary_monitor() -> isize {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) as isize }
}

/// Forget the monitor's profile, so that it is read again (after the
/// user chose another in Windows).
pub fn reread_monitor() {
    let mut state = STATE.lock().unwrap();
    state.display = None;
    state.kept.retain(|k| !k.to_monitor);
}

/// The file name of the profile of the window's monitor, when it has one,
/// and whether the images are converted to it (it is not sRGB in effect);
/// read now if it was not yet.
pub fn monitor_profile() -> (Option<String>, bool) {
    let mut state = STATE.lock().unwrap();
    let display = display(&mut state);
    (display.name.clone(), display.profile.is_some())
}

/// The monitor's profile in `state`, read if it was not yet.
fn display(state: &mut State) -> &Display {
    let monitor = state.monitor;
    state.display.get_or_insert_with(|| {
        let path = profile_path(monitor);
        let name = path.as_ref().map(|p| name_of(p.clone()));
        let profile = path.and_then(|p| std::fs::read(p).ok()).and_then(|bytes| rgb_profile(&bytes)).map(|mut p| {
            p.precache_output_transform();
            p
        });
        // A monitor of sRGB needs no conversion of the images without a
        // profile: the usual case, which costs nothing then.
        let profile = profile.filter(|p| !from_srgb_is_identity(p));
        log::debug!("monitor profile {:?}, {}", name, if profile.is_some() { "used" } else { "taken as sRGB" });
        Display { profile, name }
    })
}

fn name_of(path: std::path::PathBuf) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// The transform of an image with the profile `icc` (None: taken as
/// sRGB) to what the mode wants, for pixels of `ty`; None when nothing is
/// to be done (the mode is off, the image is sRGB and so is the target, the
/// profile cannot be read or is not of RGB).
pub fn transform(icc: Option<&[u8]>, ty: DataType) -> Option<Arc<Transform>> {
    let mode = mode();
    if mode == Mode::Off {
        return None;
    }
    let mut state = STATE.lock().unwrap();
    let to_monitor = mode == Mode::Monitor && display(&mut state).profile.is_some();
    if icc.is_none() && !to_monitor {
        return None;
    }
    let hash = icc.map_or(0, fnv);
    let ty_key = ty as u8;
    if let Some(i) = state.kept.iter().position(|k| k.icc == hash && k.ty == ty_key && k.to_monitor == to_monitor) {
        let kept = state.kept.remove(i);
        let transform = kept.transform.clone();
        state.kept.push(kept);
        return transform;
    }
    let input = match icc {
        Some(icc) => rgb_profile(icc),
        None => None,
    };
    let transform = match (&input, to_monitor) {
        // A profile qcms cannot read, or not of RGB: shown as it is.
        (None, false) => None,
        // An image of sRGB, by its profile or for want of one, to sRGB.
        (Some(p), false) if to_srgb_is_identity(p) => None,
        (Some(p), false) => Transform::new(p, &SRGB, ty, Intent::default()),
        (input, true) => {
            let output = state.display.as_ref().and_then(|d| d.profile.as_deref()).expect("monitor profile");
            Transform::new(input.as_deref().unwrap_or(&SRGB), output, ty, Intent::default())
        }
    }
    .map(Arc::new);
    state.kept.push(Kept { icc: hash, ty: ty_key, to_monitor, transform: transform.clone() });
    if state.kept.len() > KEPT {
        state.kept.remove(0);
    }
    transform
}

/// The profile `icc` when it is a readable profile of RGB (a grey or CMYK
/// one is left alone: the pixels qview has are RGB by then).
fn rgb_profile(icc: &[u8]) -> Option<Box<Profile>> {
    // The data colour space, in the header.
    if icc.get(16..20) != Some(b"RGB ") {
        return None;
    }
    Profile::new_from_slice(icc, false)
}

/// Sample colours of the RGB cube, to compare profiles by what they do.
fn samples() -> Vec<u8> {
    const LEVELS: [u8; 6] = [0, 24, 64, 128, 192, 255];
    let mut out = Vec::with_capacity(LEVELS.len().pow(3) * 3);
    for r in LEVELS {
        for g in LEVELS {
            for b in LEVELS {
                out.extend([r, g, b]);
            }
        }
    }
    out
}

/// Whether the transform from `from` to `to` leaves every sample within
/// one level of where it was.
fn is_identity(from: &Profile, to: &Profile) -> bool {
    let Some(t) = Transform::new(from, to, DataType::RGB8, Intent::default()) else { return false };
    let before = samples();
    let mut after = before.clone();
    t.apply(&mut after);
    before.iter().zip(&after).all(|(a, b)| a.abs_diff(*b) <= 1)
}

/// Whether `profile` is sRGB in effect (many files carry a copy of it,
/// under several names).
fn to_srgb_is_identity(profile: &Profile) -> bool {
    is_identity(profile, &SRGB)
}

fn from_srgb_is_identity(profile: &Profile) -> bool {
    let mut srgb = Profile::new_sRGB();
    srgb.precache_output_transform();
    is_identity(&srgb, profile)
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    }
    // 0 means no profile.
    h.max(1)
}

/// Pixels a band of [`apply_bgra`] takes at least: below that, threads
/// cost more than they save.
const BAND_PIXELS: usize = 1 << 18;

/// Convert `bgra` (premultiplied BGRA, as the loader has it) with `t` (a
/// transform of `DataType::BGRA8`), in bands on up to 8 threads. Pixels
/// that are not opaque are unpremultiplied for it and premultiplied again.
pub fn apply_bgra(t: &Transform, bgra: &mut [u8]) {
    let pixels = bgra.len() / 4;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let bands = pixels.div_ceil(BAND_PIXELS).clamp(1, threads);
    let band = pixels.div_ceil(bands) * 4;
    if bands == 1 {
        apply_band(t, bgra);
        return;
    }
    std::thread::scope(|s| {
        for chunk in bgra.chunks_mut(band) {
            s.spawn(move || apply_band(t, chunk));
        }
    });
}

fn apply_band(t: &Transform, bgra: &mut [u8]) {
    let px = bgra.as_chunks_mut::<4>().0;
    let opaque = px.iter().all(|p| p[3] == 255);
    if !opaque {
        for p in px.iter_mut().filter(|p| p[3] != 255 && p[3] != 0) {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    t.apply(bgra);
    if !opaque {
        for p in bgra.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] != 255) {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

/// `img` (straight, as decoded) converted to sRGB when its profile `icc`
/// says it is something else and colour management is on: for the
/// thumbnails qview makes, which do not follow the monitor (they are kept
/// on disk). Images of 16 bits or float come out as 8 bits.
pub fn to_srgb(img: DynamicImage, icc: Option<&[u8]>) -> DynamicImage {
    if mode() == Mode::Off {
        return img;
    }
    let Some(input) = icc.and_then(rgb_profile) else { return img };
    if to_srgb_is_identity(&input) {
        return img;
    }
    let alpha = img.color().has_alpha();
    let ty = if alpha { DataType::RGBA8 } else { DataType::RGB8 };
    let Some(t) = Transform::new(&input, &SRGB, ty, Intent::default()) else { return img };
    if alpha {
        let mut rgba = img.into_rgba8();
        t.apply(&mut rgba);
        DynamicImage::ImageRgba8(rgba)
    } else {
        let mut rgb = img.into_rgb8();
        t.apply(&mut rgb);
        DynamicImage::ImageRgb8(rgb)
    }
}

/// Whether the thumbnails made now are converted (`to_srgb`), which the
/// thumbnail cache keeps with each.
pub fn thumbnails_managed() -> bool {
    mode() != Mode::Off
}

/// The path of the colour profile Windows has for `monitor` (an
/// `HMONITOR`; 0: the primary one).
fn profile_path(monitor: isize) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW};
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetICMProfileW(hdc: HDC, size: *mut u32, name: *mut u16) -> i32;
    }
    unsafe {
        let monitor = if monitor == 0 { primary_monitor() } else { monitor } as HMONITOR;
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) == 0 {
            return None;
        }
        let device = info.szDevice.as_ptr();
        let dc = CreateDCW(device, device, std::ptr::null(), std::ptr::null());
        if dc.is_null() {
            return None;
        }
        let mut name = [0u16; 512];
        let mut size = name.len() as u32;
        let ok = GetICMProfileW(dc, &mut size, name.as_mut_ptr());
        DeleteDC(dc);
        if ok == 0 {
            return None;
        }
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Some(std::path::PathBuf::from(String::from_utf16_lossy(&name[..len])))
    }
}

/// The `HMONITOR` the window `hwnd` is mostly on.
pub fn monitor_of(hwnd: isize) -> isize {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST) as isize }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An ICC v2 profile of the Adobe RGB (1998) primaries with a gamma of
    /// 2.2, written out here (Windows ships no wide-gamut profile): wider
    /// than sRGB, so its saturated colours look faded when not converted.
    pub(crate) fn adobe_like_icc() -> Vec<u8> {
        let s15 = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
        let xyz = |x: f64, y: f64, z: f64| {
            let mut t = b"XYZ ".to_vec();
            t.extend([0; 4]);
            for v in [x, y, z] {
                t.extend(s15(v));
            }
            t
        };
        // 2.2 as u8Fixed8 (563/256), padded to four bytes.
        let curv = || [b"curv".as_slice(), &[0, 0, 0, 0], &1u32.to_be_bytes(), &0x0233u16.to_be_bytes(), &[0, 0]].concat();
        let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"wtpt", xyz(0.9642, 1.0, 0.8249)),
            (b"rXYZ", xyz(0.60974, 0.31111, 0.01947)),
            (b"gXYZ", xyz(0.20528, 0.62567, 0.06087)),
            (b"bXYZ", xyz(0.14919, 0.06322, 0.74457)),
            (b"rTRC", curv()),
            (b"gTRC", curv()),
            (b"bTRC", curv()),
        ];
        let mut data = Vec::new();
        let mut table = (tags.len() as u32).to_be_bytes().to_vec();
        let start = 128 + 4 + 12 * tags.len();
        for (sig, body) in &tags {
            table.extend(*sig);
            table.extend(((start + data.len()) as u32).to_be_bytes());
            table.extend((body.len() as u32).to_be_bytes());
            data.extend(body);
        }
        let mut header = vec![0u8; 128];
        header[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
        header[12..16].copy_from_slice(b"mntr");
        header[16..20].copy_from_slice(b"RGB ");
        header[20..24].copy_from_slice(b"XYZ ");
        header[36..40].copy_from_slice(b"acsp");
        header[68..80].copy_from_slice(&[s15(0.9642), s15(1.0), s15(0.8249)].concat());
        let mut icc = [header, table, data].concat();
        let len = icc.len() as u32;
        icc[..4].copy_from_slice(&len.to_be_bytes());
        icc
    }

    #[test]
    fn the_written_profile_is_read_and_is_not_srgb() {
        let p = rgb_profile(&adobe_like_icc()).expect("profile read");
        assert!(!to_srgb_is_identity(&p));
    }

    /// A profile of the Display P3 primaries (a gamma of 2.2 for the
    /// curve, near enough for the tests).
    fn p3() -> Box<Profile> {
        let xy = |x, y| qcms::CIE_xyY { x, y, Y: 1.0 };
        let primaries = qcms::CIE_xyYTRIPLE { red: xy(0.680, 0.320), green: xy(0.265, 0.690), blue: xy(0.150, 0.060) };
        Profile::new_rgb_with_gamma_set(xy(0.3127, 0.3290), primaries, 2.2, 2.2, 2.2).unwrap()
    }

    #[test]
    fn srgb_is_left_alone_and_p3_is_not() {
        assert!(to_srgb_is_identity(&Profile::new_sRGB()));
        assert!(!to_srgb_is_identity(&p3()));
        assert!(from_srgb_is_identity(&Profile::new_sRGB()));
    }

    #[test]
    fn p3_red_is_more_saturated_than_srgb_can_show() {
        let t = Transform::new(&p3(), &SRGB, DataType::BGRA8, Intent::default()).unwrap();
        // Pure P3 red, premultiplied BGRA, opaque and half transparent.
        let mut px = vec![0, 0, 255, 255, 0, 0, 128, 128, 0, 0, 0, 0];
        apply_bgra(&t, &mut px);
        // Clipped to sRGB red: still red, at full and at half.
        assert_eq!(&px[..4], &[0, 0, 255, 255]);
        assert_eq!(px[6], 128);
        assert_eq!(px[7], 128);
        // Fully transparent stays nothing.
        assert_eq!(&px[8..], &[0, 0, 0, 0]);
        // A P3 orange moves: its green and blue are not what sRGB has.
        let mut orange = vec![40, 140, 230, 255];
        apply_bgra(&t, &mut orange);
        assert_ne!(orange, vec![40, 140, 230, 255]);
    }

    #[test]
    fn grey_and_broken_profiles_are_not_used() {
        let mut grey = vec![0u8; 132];
        grey[16..20].copy_from_slice(b"GRAY");
        assert!(rgb_profile(&grey).is_none());
        let mut junk = vec![0u8; 132];
        junk[16..20].copy_from_slice(b"RGB ");
        assert!(rgb_profile(&junk).is_none());
    }

    #[test]
    fn modes_round_trip() {
        for m in Mode::ALL {
            assert_eq!(Mode::from_name(m.name()), Some(m));
        }
        assert_eq!(Mode::from_name("other"), None);
    }

    /// The time to convert a 14.7 MP image, opaque, on all threads.
    #[test]
    #[ignore]
    fn transform_timings() {
        let t = Transform::new(&p3(), &SRGB, DataType::BGRA8, Intent::default()).unwrap();
        let mut px: Vec<u8> = (0..4700 * 3130 * 4).map(|i| if i % 4 == 3 { 255 } else { (i * 7 % 251) as u8 }).collect();
        for _ in 0..3 {
            let started = std::time::Instant::now();
            apply_bgra(&t, &mut px);
            println!("14.7 MP P3 to sRGB: {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
        }
        let started = std::time::Instant::now();
        t.apply(&mut px);
        println!("on one thread: {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
    }
}
