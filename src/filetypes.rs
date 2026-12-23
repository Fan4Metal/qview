//! The file types qview registers in Windows (images, and comic book
//! archives): one ProgID per format, its extensions, its name in
//! Explorer's Type column and the colours of its icon. Dependency-free: `build.rs` includes this file (with
//! `type_icon.rs`) to draw the icons embedded in the executable.

// build.rs uses the table only for the icons.
#![allow(dead_code)]

/// An English text to translate where it is shown (`i18n::translate`),
/// gettext's `N_`: the catalogs find it (`tools/i18n.py`), `tr!` is not
/// available in `build.rs`.
macro_rules! tr_noop {
    ($text:literal) => {
        $text
    };
}

pub struct FileType {
    /// ProgID suffix: the type is registered as `qview.<id>`.
    pub id: &'static str,
    /// Text on the icon.
    pub label: &'static str,
    /// Extensions, lowercase, without the dot.
    pub extensions: &'static [&'static str],
    /// Name in Explorer's Type column, in English: `i18n::translate` gives
    /// it in the language of the interface.
    pub name: &'static str,
    /// Colour of the icon's label band and of its letters, from the classic
    /// 16-colour palette.
    pub band: [u8; 3],
    pub ink: [u8; 3],
    pub kind: Kind,
}

/// What a type's files are and what reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Images the `image` crate decodes, and SVG (`folder::EXTENSIONS`).
    Image,
    /// Images Windows' codecs decode (`wic`).
    Wic,
    /// Archives of images opened as folders (`archive`).
    Archive,
}

/// Camera RAW formats, the most common first (the first is the one whose
/// default program the associations dialog shows).
pub const RAW_EXTENSIONS: &[&str] = &[
    "cr2", "cr3", "nef", "arw", "dng", "raf", "orf", "rw2", "pef", "srw", "3fr", "ari", "bay", "cap", "crw", "dcr",
    "dcs", "drf", "eip", "erf", "fff", "iiq", "k25", "kdc", "mef", "mos", "mrw", "nrw", "ori", "ptx", "raw", "rwl",
    "sr2", "srf", "x3f",
];

pub const FILE_TYPES: &[FileType] = &[
    FileType {
        id: "jpeg",
        label: "JPG",
        extensions: &["jpg", "jpeg", "jpe", "jfif"],
        name: tr_noop!("JPEG Image"),
        // olive, yellow letters
        band: [0x5c, 0x64, 0x10],
        ink: [0xf0, 0xe8, 0x60],
        kind: Kind::Image,
    },
    FileType {
        id: "png",
        label: "PNG",
        extensions: &["png"],
        name: tr_noop!("PNG Image"),
        // maroon, pink letters
        band: [0x80, 0x04, 0x06],
        ink: [0xfc, 0xd9, 0xe4],
        kind: Kind::Image,
    },
    FileType {
        id: "gif",
        label: "GIF",
        extensions: &["gif"],
        name: tr_noop!("GIF Image"),
        // green
        band: [0x04, 0x86, 0x04],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "bmp",
        label: "BMP",
        extensions: &["bmp", "dib"],
        name: tr_noop!("Bitmap Image"),
        // blue
        band: [0x04, 0x04, 0xe0],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "tiff",
        label: "TIF",
        extensions: &["tif", "tiff"],
        name: tr_noop!("TIFF Image"),
        // navy
        band: [0x00, 0x00, 0x80],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "webp",
        label: "WEBP",
        extensions: &["webp"],
        name: tr_noop!("WebP Image"),
        // teal
        band: [0x00, 0x80, 0x80],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "ico",
        label: "ICO",
        extensions: &["ico"],
        name: tr_noop!("Icon"),
        // purple
        band: [0x80, 0x00, 0x80],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "tga",
        label: "TGA",
        extensions: &["tga"],
        name: tr_noop!("Targa Image"),
        // grey
        band: [0x50, 0x50, 0x50],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "qoi",
        label: "QOI",
        extensions: &["qoi"],
        name: tr_noop!("QOI Image"),
        // orange
        band: [0xc0, 0x60, 0x00],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Image,
    },
    FileType {
        id: "pnm",
        label: "PNM",
        extensions: &["pnm", "pbm", "pgm", "ppm", "pam"],
        name: tr_noop!("Netpbm Image"),
        // light grey
        band: [0xd8, 0xd8, 0xd8],
        ink: [0x30, 0x30, 0x30],
        kind: Kind::Image,
    },
    FileType {
        id: "heif",
        label: "HEIC",
        extensions: &["heic", "heif", "hif"],
        name: tr_noop!("HEIF Image"),
        // black
        band: [0x20, 0x20, 0x20],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Wic,
    },
    FileType {
        id: "avif",
        label: "AVIF",
        extensions: &["avif"],
        name: tr_noop!("AVIF Image"),
        // fuchsia
        band: [0xc0, 0x00, 0xc0],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Wic,
    },
    FileType {
        id: "raw",
        label: "RAW",
        extensions: RAW_EXTENSIONS,
        name: tr_noop!("Camera RAW Image"),
        // yellow, black letters
        band: [0xe8, 0xc8, 0x00],
        ink: [0x20, 0x20, 0x20],
        kind: Kind::Wic,
    },
    FileType {
        id: "jxr",
        label: "JXR",
        extensions: &["jxr", "wdp", "hdp"],
        name: tr_noop!("JPEG XR Image"),
        // aqua, dark letters
        band: [0x00, 0xc0, 0xe0],
        ink: [0x10, 0x20, 0x40],
        kind: Kind::Wic,
    },
    FileType {
        id: "cbz",
        label: "CBZ",
        extensions: &["cbz"],
        name: tr_noop!("Comic Book Archive"),
        // red
        band: [0xd8, 0x18, 0x18],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Archive,
    },
    FileType {
        id: "cbr",
        label: "CBR",
        extensions: &["cbr"],
        name: tr_noop!("Comic Book Archive (RAR)"),
        // violet, apart from ICO's purple
        band: [0x60, 0x30, 0xd0],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Archive,
    },
    // Last, so that the icon IDs of the types before it stay those registered.
    FileType {
        id: "svg",
        label: "SVG",
        extensions: &["svg", "svgz"],
        name: tr_noop!("SVG Image"),
        // amber, dark letters
        band: [0xff, 0xa8, 0x20],
        ink: [0x40, 0x20, 0x00],
        kind: Kind::Image,
    },
    // After SVG for the same reason.
    FileType {
        id: "jxl",
        label: "JXL",
        extensions: &["jxl"],
        name: tr_noop!("JPEG XL Image"),
        // lime, dark letters
        band: [0x60, 0xd0, 0x30],
        ink: [0x10, 0x30, 0x10],
        kind: Kind::Image,
    },
    // After JPEG XL for the same reason.
    FileType {
        id: "psd",
        label: "PSD",
        extensions: &["psd", "psb"],
        name: tr_noop!("Photoshop Document"),
        // Photoshop's blue, dark letters
        band: [0x31, 0xa8, 0xff],
        ink: [0x00, 0x1e, 0x36],
        kind: Kind::Image,
    },
    // After PSD for the same reason.
    FileType {
        id: "cb7",
        label: "CB7",
        extensions: &["cb7"],
        name: tr_noop!("Comic Book Archive (7z)"),
        // brown, apart from QOI's orange
        band: [0x7a, 0x48, 0x20],
        ink: [0xff, 0xff, 0xff],
        kind: Kind::Archive,
    },
];

/// Resource ID of the icon of `FILE_TYPES[i]` in the executable (the app
/// icon is 1).
pub const fn icon_id(i: usize) -> u16 {
    101 + i as u16
}
