//! Windows' rating of a file, 0 to 5 stars, written through the shell's
//! property system (`System.Rating`), as Explorer's Details tab writes it:
//! the file type's property handler puts it where that format keeps it
//! (EXIF and XMP in a JPEG, TIFF or HEIC), without touching the pixels.
//! Formats whose handler cannot write it (PNG, GIF, BMP, WebP…) are
//! refused with an error. The date modified is kept, so that rating a
//! folder sorted by date does not reorder it.
//!
//! The interfaces are declared by hand, as in `wic`: `windows-sys` has
//! none. Callers keep COM initialised for the thread (`win::com_init`).

use std::ffi::c_void;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::core::{GUID, HRESULT};

use crate::wic::{Com, Unknown};

/// The most stars.
pub const MAX: u8 = 5;

const IID_IPROPERTY_STORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
/// `GPS_READWRITE`.
const READ_WRITE: i32 = 2;
const VT_EMPTY: u16 = 0;
const VT_UI4: u16 = 19;

/// `PROPERTYKEY`.
#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

/// `PKEY_Rating`: 0 to 99.
const RATING: PropertyKey = PropertyKey { fmtid: GUID::from_u128(0x64440492_4c8b_11d1_8b70_080036b11a03), pid: 9 };

/// PROPVARIANT, of which only an empty value and a `VT_UI4` are used.
#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved: [u16; 3],
    data: [u64; 2],
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetPropertyStoreFromParsingName(
        path: *const u16,
        bind: *mut c_void,
        flags: i32,
        iid: *const GUID,
        out: *mut Unknown,
    ) -> HRESULT;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn PropVariantClear(pvar: *mut PropVariant) -> HRESULT;
}

type GetValue = unsafe extern "system" fn(Unknown, *const PropertyKey, *mut PropVariant) -> HRESULT;
type SetValue = unsafe extern "system" fn(Unknown, *const PropertyKey, *const PropVariant) -> HRESULT;
type Commit = unsafe extern "system" fn(Unknown) -> HRESULT;

/// `System.Rating` of `stars`, as Explorer writes it.
fn percent(stars: u8) -> u32 {
    match stars {
        0 => 0,
        1 => 1,
        5.. => 99,
        n => 25 * (n as u32 - 1),
    }
}

/// Stars of a `System.Rating` value, as Explorer shows them.
fn stars(percent: u32) -> u8 {
    match percent {
        0 => 0,
        1..=12 => 1,
        13..=37 => 2,
        38..=62 => 3,
        63..=87 => 4,
        _ => 5,
    }
}

/// The property store of `path`, writable.
fn store(path: &Path) -> Result<Com, String> {
    let wide = crate::win::wide(path);
    let mut out = null_mut();
    let hr = unsafe { SHGetPropertyStoreFromParsingName(wide.as_ptr(), null_mut(), READ_WRITE, &IID_IPROPERTY_STORE, &mut out) };
    if hr < 0 || out.is_null() {
        return Err(message(hr));
    }
    Ok(Com(out))
}

/// Windows' message for `hr`: a Win32 error's text (access denied, a
/// file in use), else the code.
fn message(hr: HRESULT) -> String {
    const FACILITY_WIN32: u32 = 7;
    let code = hr as u32;
    if code >> 16 & 0x1fff == FACILITY_WIN32 {
        return std::io::Error::from_raw_os_error((code & 0xffff) as i32).to_string();
    }
    format!("error {code:#010x}")
}

/// The rating `store` holds, in stars.
fn read_from(store: &Com) -> u8 {
    let mut value = PropVariant { vt: VT_EMPTY, reserved: [0; 3], data: [0; 2] };
    let hr = unsafe { store.method::<GetValue>(5)(store.0, &RATING, &mut value) };
    let found = if hr >= 0 && value.vt == VT_UI4 { stars(value.data[0] as u32) } else { 0 };
    unsafe { PropVariantClear(&mut value) };
    found
}

/// Why a rating was not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The file type's property handler cannot keep one (PNG, WebP…).
    Refused,
    /// The file could not be opened or written: Windows' message.
    Failed(String),
}

/// Give `path` a rating of `stars` (0: none), keeping its date modified;
/// returns the rating it had, in stars.
pub fn write(path: &Path, stars: u8) -> Result<u8, Error> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).map_err(|e| Error::Failed(e.to_string()))?;
    let before = {
        let store = store(path).map_err(Error::Failed)?;
        let before = read_from(&store);
        let value = if stars == 0 {
            PropVariant { vt: VT_EMPTY, reserved: [0; 3], data: [0; 2] }
        } else {
            PropVariant { vt: VT_UI4, reserved: [0; 3], data: [percent(stars.min(MAX)) as u64, 0] }
        };
        let hr = unsafe { store.method::<SetValue>(6)(store.0, &RATING, &value) };
        if hr < 0 {
            // WINCODEC_ERR_PROPERTYNOTSUPPORTED for PNG, GIF and BMP,
            // STG_E_ACCESSDENIED for WebP.
            return Err(Error::Refused);
        }
        let hr = unsafe { store.method::<Commit>(7)(store.0) };
        if hr < 0 {
            return Err(Error::Failed(message(hr)));
        }
        before
        // The store is released here, before the date is set back: it
        // may hold the file open.
    };
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(modified);
    }
    Ok(before)
}

/// The rating of `path` as Windows reads it, in stars (0: none or no
/// properties).
#[cfg(test)]
pub fn read(path: &Path) -> u8 {
    store(path).map_or(0, |s| read_from(&s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_and_percents() {
        for n in 0..=5 {
            assert_eq!(stars(percent(n)), n);
        }
        assert_eq!(percent(3), 50);
        assert_eq!(stars(60), 3);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("qview_rating_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn rates_a_jpeg_and_keeps_its_date() {
        let _com = crate::win::com_init();
        let path = scratch("rated.jpg");
        image::RgbImage::from_pixel(16, 12, image::Rgb([200, 100, 50])).save(&path).unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert_eq!(write(&path, 4), Ok(0));
        assert_eq!(read(&path), 4);
        assert_eq!(crate::info::taken_and_rating(&path).1, Some(4));
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), old);
        assert_eq!(write(&path, 0), Ok(4));
        assert_eq!(read(&path), 0);
        assert!(matches!(crate::info::taken_and_rating(&path).1, None | Some(0)));
        assert!(image::open(&path).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    /// What Windows' handlers make of a rating in each format `image`
    /// writes.
    #[test]
    #[ignore]
    fn formats() {
        let _com = crate::win::com_init();
        for ext in ["jpg", "png", "tif", "webp", "gif", "bmp"] {
            let path = scratch(&format!("format.{ext}"));
            image::RgbImage::from_pixel(16, 12, image::Rgb([200, 100, 50])).save(&path).unwrap();
            let result = write(&path, 3);
            println!("{ext}: {result:?}, read back {}, info {:?}", read(&path), crate::info::taken_and_rating(&path).1);
            let _ = std::fs::remove_file(&path);
        }
    }
}
