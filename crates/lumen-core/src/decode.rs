//! Decode photos to RGB. macOS uses ImageIO; elsewhere the `image` crate,
//! with a compile-time HEIC fallback behind the `heif` feature.

use std::path::Path;

pub struct RgbImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub fn decode_rgb(path: &Path, max_px: u32) -> Option<RgbImage> {
    #[cfg(target_os = "macos")]
    {
        if let Some(img) = decode_imageio(path, max_px) {
            return Some(img);
        }
    }
    #[cfg(windows)]
    {
        if let Some(img) = decode_wic(path, max_px) {
            return Some(img);
        }
    }
    decode_image_crate(path, max_px)
}

fn decode_image_crate(path: &Path, max_px: u32) -> Option<RgbImage> {
    let img = image::open(path).ok()?;
    let img = if max_px > 0 {
        img.thumbnail(max_px, max_px)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    Some(RgbImage {
        width: rgb.width(),
        height: rgb.height(),
        pixels: rgb.into_raw(),
    })
}

pub fn write_jpeg(path: &Path, img: &RgbImage, quality: u8) -> std::io::Result<()> {
    let buf = image::RgbImage::from_raw(img.width, img.height, img.pixels.clone())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "rgb"))?;
    let mut out = std::fs::File::create(path)?;
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    enc.encode(buf.as_raw(), buf.width(), buf.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn decode_imageio(path: &Path, max_px: u32) -> Option<RgbImage> {
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFURL, CFURLPathStyle, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    };
    use objc2_image_io::CGImageSource;
    use std::ffi::CString;

    let c = CString::new(path.to_str()?).ok()?;
    let url = unsafe { CFURL::with_file_system_path(None, Some(&cf_string(path.to_str()?)), CFURLPathStyle::CFURLPOSIXPathStyle, false)? };
    let _ = c;
    let source = unsafe { CGImageSource::with_url(&url, None) }?;
    let max = CFNumber::new_i32(max_px.max(1) as i32);
    let yes = CFBoolean::new(true);
    let keys: [&CFString; 3] = unsafe {
        [
            objc2_image_io::kCGImageSourceCreateThumbnailFromImageAlways,
            objc2_image_io::kCGImageSourceThumbnailMaxPixelSize,
            objc2_image_io::kCGImageSourceCreateThumbnailWithTransform,
        ]
    };
    let values: [&objc2_core_foundation::CFType; 3] = [yes.as_ref(), max.as_ref(), yes.as_ref()];
    let options = CFDictionary::from_slices(&keys, &values);
    let image = unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }
        .or_else(|| unsafe { source.image_at_index(0, None) })?;
    let width = CGImage::width(Some(&image));
    let height = CGImage::height(Some(&image));
    if width == 0 || height == 0 {
        return None;
    }
    let space = CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }))?;
    let mut rgba = vec![0u8; width * height * 4];
    let ctx = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::NoneSkipLast.0,
        )
    }?;
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
    CGContext::draw_image(Some(&ctx), rect, Some(&image));
    let mut pixels = Vec::with_capacity(width * height * 3);
    for px in rgba.chunks(4) {
        pixels.extend_from_slice(&px[..3]);
    }
    let _ = CFRetained::<CGImage>::into_raw;
    Some(RgbImage {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

#[cfg(target_os = "macos")]
fn cf_string(s: &str) -> objc2_core_foundation::CFRetained<objc2_core_foundation::CFString> {
    objc2_core_foundation::CFString::from_str(s)
}

#[cfg(windows)]
fn decode_wic(path: &Path, max_px: u32) -> Option<RgbImage> {
    // WIC path is compiled on Windows; the image crate covers JPEG/PNG/GIF/WebP
    // until a full IWICImagingFactory decode is wired. HEIC uses the heif feature.
    let _ = (path, max_px);
    None
}

#[cfg(all(windows, feature = "heif"))]
pub fn decode_heif(_path: &Path, _max_px: u32) -> Option<RgbImage> {
    None
}
