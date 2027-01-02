//! Decode photos and video frames to RGB. macOS uses ImageIO and AVFoundation, so HEIC, RAW
//! and HEVC work without extra tools. Elsewhere the `image` crate reads the common formats.
//! Everything here only reads the original file.

use std::path::Path;

pub struct RgbImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The picture at most `max_px` on its long side, turned the way it is meant to be seen.
pub fn decode_rgb(path: &Path, max_px: u32) -> Option<RgbImage> {
    #[cfg(target_os = "macos")]
    {
        if let Some(img) = objc2::rc::autoreleasepool(|_| mac::to_rgb(&*mac::photo(path, max_px)?)) {
            return Some(img);
        }
    }
    decode_image_crate(path, max_px)
}

/// A frame from near the start of a video.
pub fn video_frame(path: &Path, max_px: u32) -> Option<RgbImage> {
    #[cfg(target_os = "macos")]
    {
        if let Some(img) = objc2::rc::autoreleasepool(|_| mac::to_rgb(&*mac::frame(path, max_px)?)) {
            return Some(img);
        }
    }
    ffmpeg_frame(path, max_px)
}

/// Exactly the frames at these seconds. None unless every one of them could be read.
pub fn video_frames(path: &Path, max_px: u32, at: &[f64]) -> Option<Vec<RgbImage>> {
    #[cfg(target_os = "macos")]
    {
        if let Some(all) = objc2::rc::autoreleasepool(|_| mac::frames(path, max_px, at)) {
            return Some(all);
        }
    }
    at.iter().map(|s| ffmpeg_at(path, max_px, &s.to_string())).collect()
}

/// Width and height as shown, after rotation. Reads only the file header.
pub fn shown_size(path: &Path) -> Option<(i64, i64)> {
    #[cfg(target_os = "macos")]
    {
        if let Some(size) = objc2::rc::autoreleasepool(|_| mac::shown_size(path)) {
            return Some(size);
        }
    }
    image::image_dimensions(path).ok().map(|(w, h)| (w as i64, h as i64))
}

fn decode_image_crate(path: &Path, max_px: u32) -> Option<RgbImage> {
    let img = image::open(path).ok()?;
    let img = if max_px > 0 { img.thumbnail(max_px, max_px) } else { img };
    let rgb = img.to_rgb8();
    Some(RgbImage { width: rgb.width(), height: rgb.height(), pixels: rgb.into_raw() })
}

/// For video formats the system can't open. Uses ffmpeg only if it is installed.
fn ffmpeg_frame(path: &Path, max_px: u32) -> Option<RgbImage> {
    ["0.5", "0"].iter().find_map(|at| ffmpeg_at(path, max_px, at))
}

fn ffmpeg_at(path: &Path, max_px: u32, at: &str) -> Option<RgbImage> {
    let out = std::process::Command::new(crate::media::ffmpeg_bin())
        .args(["-v", "error", "-ss", at, "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf"])
        .arg(format!("scale='min({max_px},iw)':'min({max_px},ih)':force_original_aspect_ratio=decrease"))
        .args(["-f", "image2pipe", "-c:v", "png", "-"])
        .output()
        .ok()?;
    let rgb = image::load_from_memory(&out.stdout).ok()?.to_rgb8();
    Some(RgbImage { width: rgb.width(), height: rgb.height(), pixels: rgb.into_raw() })
}

/// Write to a temporary name first, so a half-written picture is never shown or kept.
pub fn write_jpeg(path: &Path, img: &RgbImage, quality: u8) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{n}.tmp", std::process::id()));
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
            .encode(&img.pixels, img.width, img.height, image::ExtendedColorType::Rgb8)
            .map_err(|e| Error::new(ErrorKind::Other, e))?;
        out.flush()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(target_os = "macos")]
pub mod mac {
    use super::RgbImage;
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_av_foundation::{AVAssetImageGenerator, AVURLAsset};
    use objc2_core_foundation::{
        CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURLPathStyle, CGPoint, CGRect, CGSize, CFURL,
    };
    use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo};
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSString, NSURL};
    use objc2_image_io::{
        kCGImagePropertyOrientation, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
        kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
        kCGImageSourceThumbnailMaxPixelSize, CGImageSource,
    };
    use std::path::Path;

    fn source(path: &Path) -> Option<CFRetained<CGImageSource>> {
        let text = CFString::from_str(path.to_str()?);
        let url = CFURL::with_file_system_path(None, Some(&text), CFURLPathStyle::CFURLPOSIXPathStyle, false)?;
        unsafe { CGImageSource::with_url(&url, None) }
    }

    pub fn photo(path: &Path, max_px: u32) -> Option<CFRetained<CGImage>> {
        let source = source(path)?;
        let max = CFNumber::new_i32(max_px.max(1) as i32);
        let yes = CFBoolean::new(true);
        let keys: [&CFString; 3] = unsafe {
            [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceThumbnailMaxPixelSize,
                kCGImageSourceCreateThumbnailWithTransform,
            ]
        };
        let values: [&CFType; 3] = [yes.as_ref(), max.as_ref(), yes.as_ref()];
        let options = CFDictionary::from_slices(&keys, &values);
        unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }
    }

    pub fn shown_size(path: &Path) -> Option<(i64, i64)> {
        let source = source(path)?;
        let props = unsafe { source.properties_at_index(0, None) }?;
        let props: &CFDictionary<CFString, CFType> = unsafe { props.cast_unchecked() };
        let number = |key: &CFString| props.get(key)?.downcast_ref::<CFNumber>()?.as_i64();
        let (w, h) = unsafe { (number(kCGImagePropertyPixelWidth)?, number(kCGImagePropertyPixelHeight)?) };
        let turned = unsafe { number(kCGImagePropertyOrientation) }.unwrap_or(1) >= 5;
        Some(if turned { (h, w) } else { (w, h) })
    }

    unsafe fn reader(path: &Path, max_px: u32) -> Option<Retained<AVAssetImageGenerator>> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        let asset = AVURLAsset::initWithURL_options(AVURLAsset::alloc(), &url, None);
        let gen = AVAssetImageGenerator::initWithAsset(AVAssetImageGenerator::alloc(), &asset);
        gen.setAppliesPreferredTrackTransform(true);
        gen.setMaximumSize(CGSize::new(max_px as f64, max_px as f64));
        Some(gen)
    }

    unsafe fn read(gen: &AVAssetImageGenerator, at: f64) -> Option<CFRetained<CGImage>> {
        #[allow(deprecated)] // the replacement is callback based; this already runs off the main thread
        let got = gen.copyCGImageAtTime_actualTime_error(CMTime::with_seconds(at, 600), std::ptr::null_mut());
        got.ok().map(Into::into)
    }

    pub fn frame(path: &Path, max_px: u32) -> Option<CFRetained<CGImage>> {
        unsafe {
            let gen = reader(path, max_px)?;
            [0.5, 0.0].iter().find_map(|at| read(&gen, *at))
        }
    }

    pub fn frames(path: &Path, max_px: u32, at: &[f64]) -> Option<Vec<RgbImage>> {
        unsafe {
            let gen = reader(path, max_px)?;
            // Otherwise it takes the nearest frame that is quick to read, which is another one in
            // another copy of the same video.
            let exact = CMTime::with_seconds(0.0, 600);
            gen.setRequestedTimeToleranceBefore(exact);
            gen.setRequestedTimeToleranceAfter(exact);
            at.iter().map(|s| to_rgb(&*read(&gen, *s)?)).collect()
        }
    }

    pub fn to_rgb(image: &CGImage) -> Option<RgbImage> {
        let (width, height) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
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
        CGContext::draw_image(Some(&ctx), rect, Some(image));
        drop(ctx);
        let pixels = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        Some(RgbImage { width: width as u32, height: height as u32, pixels })
    }
}
