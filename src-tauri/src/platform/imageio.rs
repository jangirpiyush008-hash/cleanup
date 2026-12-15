// Phase 8c: macOS ImageIO thumbnail decoder (HEIC / HEIF / WebP / AVIF / RAW).
//
// Raw FFI to the system frameworks — no extra crates. Used only for formats
// the pure-Rust `image` crate can't decode. Read-only: ImageIO opens the
// file, produces a bounded thumbnail in memory, and everything is released.
//
//   - `kCGImageSourceCreateThumbnailFromImageAlways` — always decode the
//     real image, never a stale embedded preview.
//   - `kCGImageSourceCreateThumbnailWithTransform` — EXIF orientation applied,
//     matching `image::DynamicImage::apply_orientation` on the Rust path.
//   - `kCGImageSourceThumbnailMaxPixelSize` — bounds memory regardless of
//     the source resolution.
//   - `kCGImageSourceShouldCache = false` — no decoded-image cache left behind.
//
// The thumbnail is drawn into an RGBX bitmap context we own, then copied into
// an `image::RgbImage` so the caller runs the exact same dHash code as for
// JPEG / PNG.

#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::c_void;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

type CFTypeRef = *const c_void;
type CFIndex = isize;

#[repr(C)]
struct Opaque {
    _p: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

const kCFNumberSInt32Type: CFIndex = 3;
const kCFNumberSInt64Type: CFIndex = 4;
const kCGImageAlphaNoneSkipLast: u32 = 5;
const kCGInterpolationHigh: i32 = 3;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: CFTypeRef;
    static kCFBooleanFalse: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: Opaque;
    static kCFTypeDictionaryValueCallBacks: Opaque;
    fn CFURLCreateFromFileSystemRepresentation(
        alloc: CFTypeRef,
        buffer: *const u8,
        len: CFIndex,
        is_directory: u8,
    ) -> CFTypeRef;
    fn CFDictionaryCreate(
        alloc: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        key_callbacks: *const Opaque,
        value_callbacks: *const Opaque,
    ) -> CFTypeRef;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberCreate(alloc: CFTypeRef, the_type: CFIndex, value_ptr: *const c_void) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, the_type: CFIndex, value_ptr: *mut c_void) -> u8;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    static kCGImageSourceCreateThumbnailFromImageAlways: CFTypeRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFTypeRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFTypeRef;
    static kCGImageSourceShouldCache: CFTypeRef;
    static kCGImagePropertyPixelWidth: CFTypeRef;
    static kCGImagePropertyPixelHeight: CFTypeRef;
    static kCGImagePropertyOrientation: CFTypeRef;
    fn CGImageSourceCreateWithURL(url: CFTypeRef, options: CFTypeRef) -> CFTypeRef;
    fn CGImageSourceGetCount(src: CFTypeRef) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(src: CFTypeRef, index: usize, options: CFTypeRef) -> CFTypeRef;
    fn CGImageSourceCreateThumbnailAtIndex(src: CFTypeRef, index: usize, options: CFTypeRef) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGImageGetWidth(image: CFTypeRef) -> usize;
    fn CGImageGetHeight(image: CFTypeRef) -> usize;
    fn CGImageRelease(image: CFTypeRef);
    fn CGColorSpaceCreateDeviceRGB() -> CFTypeRef;
    fn CGColorSpaceRelease(space: CFTypeRef);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CFTypeRef,
        bitmap_info: u32,
    ) -> CFTypeRef;
    fn CGContextSetInterpolationQuality(ctx: CFTypeRef, quality: i32);
    fn CGContextDrawImage(ctx: CFTypeRef, rect: CGRect, image: CFTypeRef);
    fn CGContextRelease(ctx: CFTypeRef);
}

/// Releases a Core Foundation / Core Graphics object on drop.
struct Owned(CFTypeRef, unsafe extern "C" fn(CFTypeRef));

impl Owned {
    fn new(p: CFTypeRef, release: unsafe extern "C" fn(CFTypeRef)) -> Option<Self> {
        if p.is_null() { None } else { Some(Owned(p, release)) }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}

fn number_i64(dict: CFTypeRef, key: CFTypeRef) -> Option<i64> {
    unsafe {
        let n = CFDictionaryGetValue(dict, key);
        if n.is_null() {
            return None;
        }
        let mut v: i64 = 0;
        if CFNumberGetValue(n, kCFNumberSInt64Type, &mut v as *mut i64 as *mut c_void) == 0 {
            return None;
        }
        Some(v)
    }
}

/// A decoded, orientation-corrected thumbnail plus the ORIGINAL image's
/// displayed dimensions (after orientation).
pub struct Thumbnail {
    pub image: image::RgbImage,
    pub width: u32,
    pub height: u32,
}

/// Decode `path` with ImageIO into a thumbnail whose longest side is at most
/// `max_px`. Returns None for anything ImageIO can't read.
/// Largest source image ImageIO is asked to decode (150 megapixels —
/// above every current camera, far below a decompression bomb).
pub const MAX_SOURCE_PIXELS: i64 = 150_000_000;

pub fn thumbnail(path: &Path, max_px: u32) -> Option<Thumbnail> {
    let bytes = path.as_os_str().as_bytes();
    unsafe {
        let url = Owned::new(
            CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as CFIndex,
                0,
            ),
            CFRelease,
        )?;

        // Source options: don't cache decoded data.
        let src_keys = [kCGImageSourceShouldCache];
        let src_vals = [kCFBooleanFalse];
        let src_opts = Owned::new(
            CFDictionaryCreate(
                std::ptr::null(),
                src_keys.as_ptr(),
                src_vals.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            ),
            CFRelease,
        )?;
        let src = Owned::new(CGImageSourceCreateWithURL(url.0, src_opts.0), CFRelease)?;
        if CGImageSourceGetCount(src.0) == 0 {
            return None;
        }

        // Original dimensions, swapped for 90° EXIF orientations (5–8).
        let props = Owned::new(CGImageSourceCopyPropertiesAtIndex(src.0, 0, std::ptr::null()), CFRelease)?;
        let pw = number_i64(props.0, kCGImagePropertyPixelWidth)?;
        let ph = number_i64(props.0, kCGImagePropertyPixelHeight)?;
        // Phase 14: refuse absurd sources before ImageIO decodes anything.
        // RAW/HEIC are fully decoded to build the thumbnail, so a crafted
        // 60 000 × 60 000 header would otherwise allocate gigabytes.
        if pw <= 0 || ph <= 0 || pw.saturating_mul(ph) > MAX_SOURCE_PIXELS {
            return None;
        }
        let orient = number_i64(props.0, kCGImagePropertyOrientation).unwrap_or(1);
        let (width, height) = if (5..=8).contains(&orient) { (ph, pw) } else { (pw, ph) };

        // Thumbnail options.
        let max = max_px as i32;
        let max_num = Owned::new(
            CFNumberCreate(std::ptr::null(), kCFNumberSInt32Type, &max as *const i32 as *const c_void),
            CFRelease,
        )?;
        let keys = [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceThumbnailMaxPixelSize,
            kCGImageSourceShouldCache,
        ];
        let vals = [kCFBooleanTrue, kCFBooleanTrue, max_num.0, kCFBooleanFalse];
        let opts = Owned::new(
            CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                keys.len() as CFIndex,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            ),
            CFRelease,
        )?;
        let cg = Owned::new(CGImageSourceCreateThumbnailAtIndex(src.0, 0, opts.0), CGImageRelease)?;
        let (tw, th) = (CGImageGetWidth(cg.0), CGImageGetHeight(cg.0));
        if tw == 0 || th == 0 || tw > 16_384 || th > 16_384 {
            return None;
        }

        // Draw into an RGBX buffer we own (row 0 = top of the image).
        let mut buf = vec![0u8; tw * th * 4];
        let space = Owned::new(CGColorSpaceCreateDeviceRGB(), CGColorSpaceRelease)?;
        let ctx = Owned::new(
            CGBitmapContextCreate(
                buf.as_mut_ptr() as *mut c_void,
                tw,
                th,
                8,
                tw * 4,
                space.0,
                kCGImageAlphaNoneSkipLast,
            ),
            CGContextRelease,
        )?;
        CGContextSetInterpolationQuality(ctx.0, kCGInterpolationHigh);
        CGContextDrawImage(
            ctx.0,
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: tw as f64, height: th as f64 },
            },
            cg.0,
        );
        drop(ctx);

        let mut rgb = Vec::with_capacity(tw * th * 3);
        for px in buf.chunks_exact(4) {
            rgb.extend_from_slice(&px[..3]);
        }
        let image = image::RgbImage::from_raw(tw as u32, th as u32, rgb)?;
        Some(Thumbnail { image, width: width as u32, height: height as u32 })
    }
}
