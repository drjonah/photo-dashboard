//! What is in a picture and what is written in it, read on this computer. Nothing is uploaded.

use serde_json::{json, Value};
use std::path::Path;

use crate::decode::RgbImage;
use crate::error::{Error, Result};
use crate::facenet::Point;
use crate::recommend::Quality;

/// Most of a picture's labels are guesses. Keep the likely ones.
#[cfg(target_os = "macos")]
const LABELS: usize = 15;

pub struct Seen {
    pub labels: Value,
    pub ocr: String,
    /// Only for photos, and only where the system can score them.
    pub quality: Option<Quality>,
}

/// Scoring arrived in macOS 15. Asking for it on an older one would stop the app.
pub fn can_score() -> bool {
    #[cfg(target_os = "macos")]
    return objc2::runtime::AnyClass::get(c"VNCalculateImageAestheticsScoresRequest").is_some();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Only the scores, for photos whose labels and text are already known.
pub fn score(path: &Path) -> Result<Quality> {
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| match crate::decode::mac::photo(path, 2048) {
        Some(image) => scores(&image),
        None => {
            std::fs::File::open(path)?;
            Ok(Quality::default())
        }
    });
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Ok(Quality::default())
    }
}

#[cfg(target_os = "macos")]
fn scores(image: &objc2_core_graphics::CGImage) -> Result<Quality> {
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{VNCalculateImageAestheticsScoresRequest, VNDetectFaceCaptureQualityRequest, VNDetectHumanRectanglesRequest, VNImageRequestHandler};

    unsafe {
        let handler = VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), image, &NSDictionary::new());
        let looks = VNCalculateImageAestheticsScoresRequest::new();
        let faces = VNDetectFaceCaptureQualityRequest::new();
        let people = VNDetectHumanRectanglesRequest::new();
        people.setUpperBodyOnly(false);
        let requests = NSArray::from_retained_slice(&[
            Retained::into_super(Retained::into_super(looks.clone())),
            Retained::into_super(Retained::into_super(faces.clone())),
            Retained::into_super(Retained::into_super(people.clone())),
        ]);
        handler.performRequests_error(&requests).map_err(|e| Error::msg(e.to_string()))?;
        let Some(seen) = looks.results().and_then(|r| r.firstObject()) else {
            return Err(Error::msg("The picture wasn't scored."));
        };
        // People far in the background don't decide which shot is best.
        let clear: Vec<f64> = faces
            .results()
            .iter()
            .flat_map(|r| r.iter())
            .filter(|f| f.boundingBox().size.height >= 0.05)
            .filter_map(|f| Some(f.faceCaptureQuality()?.doubleValue()))
            .collect();
        Ok(Quality {
            score: Some(seen.overallScore() as f64),
            utility: seen.isUtility(),
            people: people.results().map_or(0, |r| r.len() as i64),
            faces: clear.len() as i64,
            face: (!clear.is_empty()).then(|| clear.iter().sum::<f64>() / clear.len() as f64),
            sharp: crate::decode::mac::to_rgb(image).as_ref().and_then(crate::recommend::sharpness),
        })
    }
}

/// An error means try again later. A file that can't be opened as a picture is not an error:
/// there is nothing to see in it, and looking again won't help.
pub fn analyze(path: &Path, kind: &str) -> Result<Seen> {
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| macos(path, kind));
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, kind, Error::msg(""));
        Ok(Seen { labels: json!([]), ocr: String::new(), quality: None })
    }
}

#[cfg(target_os = "macos")]
fn macos(path: &Path, kind: &str) -> Result<Seen> {
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{VNClassifyImageRequest, VNImageRequestHandler, VNRecognizeTextRequest};

    let scored = kind == "photo" && can_score();
    let image = if kind == "video" { crate::decode::mac::frame(path, 1280) } else { crate::decode::mac::photo(path, 2048) };
    let Some(image) = image else {
        std::fs::File::open(path)?; // the drive going away is worth another try
        return Ok(Seen { labels: json!([]), ocr: String::new(), quality: scored.then(Quality::default) });
    };
    unsafe {
        let handler = VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &image, &NSDictionary::new());
        let classify = VNClassifyImageRequest::new();
        let text = VNRecognizeTextRequest::new();
        text.setUsesLanguageCorrection(true);
        let requests = NSArray::from_retained_slice(&[
            Retained::into_super(Retained::into_super(classify.clone())),
            Retained::into_super(Retained::into_super(text.clone())),
        ]);
        handler.performRequests_error(&requests).map_err(|e| Error::msg(e.to_string()))?;
        let mut labels: Vec<(f32, String)> = classify
            .results()
            .iter()
            .flat_map(|r| r.iter())
            .filter(|o| o.confidence() >= 0.1)
            .map(|o| (o.confidence(), o.identifier().to_string()))
            .collect();
        labels.sort_by(|a, b| b.0.total_cmp(&a.0));
        labels.truncate(LABELS);
        let words: Vec<String> = text
            .results()
            .iter()
            .flat_map(|r| r.iter())
            .filter_map(|o| o.topCandidates(1).iter().next().map(|t| t.string().to_string()))
            .collect();
        Ok(Seen {
            labels: labels.into_iter().map(|(c, n)| json!({"name": n, "confidence": (c * 100.0).round() / 100.0})).collect(),
            ocr: words.join(" "),
            quality: if scored { Some(scores(&image)?) } else { None },
        })
    }
}

/// A face, and where its parts are in the picture.
pub struct Found {
    /// Left, top, width and height, as shares of the picture's.
    pub place: [f64; 4],
    /// Eyes, nose and corners of the mouth, in pixels, from the left of the picture to the right.
    pub points: [Point; 5],
    /// How clear it is, from 0 to 1.
    pub clear: f64,
    /// How far each eye is open: its height as a share of its width.
    pub open: [f64; 2],
}

/// Whether faces can be found on this system.
pub const FINDS_FACES: bool = cfg!(target_os = "macos");

/// Only where the faces in a photo are. None are found in a file that isn't a picture.
pub fn find(path: &Path) -> Result<Vec<Found>> {
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| match crate::decode::mac::photo(path, 2048) {
        Some(image) => find_faces(&image),
        None => {
            std::fs::File::open(path)?;
            Ok(vec![])
        }
    });
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Ok(vec![])
    }
}

/// The faces in a photo, with the picture they were found in. None when it can't be opened.
pub fn faces(path: &Path) -> Result<Option<(RgbImage, Vec<Found>)>> {
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| {
        let Some(image) = crate::decode::mac::photo(path, 2048) else {
            std::fs::File::open(path)?;
            return Ok(None);
        };
        let found = find_faces(&image)?;
        // Most of the work is saved when there is nobody.
        let pixels = if found.is_empty() { None } else { crate::decode::mac::to_rgb(&image) };
        Ok(pixels.map(|p| (p, found)))
    });
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Ok(None)
    }
}

#[cfg(target_os = "macos")]
fn find_faces(image: &objc2_core_graphics::CGImage) -> Result<Vec<Found>> {
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_core_foundation::CGSize;
    use objc2_core_graphics::CGImage;
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{VNDetectFaceCaptureQualityRequest, VNDetectFaceLandmarksRequest, VNFaceLandmarkRegion2D, VNFaceObservationAccepting, VNImageRequestHandler};

    let size = CGSize::new(CGImage::width(Some(image)) as f64, CGImage::height(Some(image)) as f64);
    // Vision counts from the bottom of the picture up.
    let points = |region: Retained<VNFaceLandmarkRegion2D>| -> Vec<Point> {
        let (n, first) = unsafe { (region.pointCount(), region.pointsInImageOfSize(size)) };
        // The points belong to the region, which is still here.
        (0..n).map(|i| unsafe { first.add(i).read() }).map(|p| [p.x as f32, (size.height - p.y) as f32]).collect()
    };
    unsafe {
        let handler = VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), image, &NSDictionary::new());
        let parts = VNDetectFaceLandmarksRequest::new();
        handler
            .performRequests_error(&NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(parts.clone()))]))
            .map_err(|e| Error::msg(e.to_string()))?;
        let Some(seen) = parts.results().filter(|r| !r.is_empty()) else { return Ok(vec![]) };
        let clear = VNDetectFaceCaptureQualityRequest::new();
        clear.setInputFaceObservations(Some(&seen));
        handler
            .performRequests_error(&NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(clear.clone()))]))
            .map_err(|e| Error::msg(e.to_string()))?;
        let rated = clear.results();
        Ok(seen
            .iter()
            .filter_map(|face| {
                let marks = face.landmarks()?;
                let eyes = [points(marks.leftEye()?), points(marks.rightEye()?)];
                let open = [openness(&eyes[0]), openness(&eyes[1])];
                let points = five(eyes, &points(marks.noseCrest()?), &points(marks.outerLips()?))?;
                let id = face.uuid();
                let same = rated.iter().flat_map(|r| r.iter()).find(|r| r.uuid() == id);
                let b = face.boundingBox();
                Some(Found {
                    place: [b.origin.x, 1.0 - b.origin.y - b.size.height, b.size.width, b.size.height],
                    points,
                    clear: same.and_then(|r| Some(r.faceCaptureQuality()?.doubleValue())).unwrap_or(0.0),
                    open,
                })
            })
            .collect())
    }
}

/// How high the outline of an eye is, as a share of its width. Works whichever way it is turned.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn openness(eye: &[Point]) -> f64 {
    let far = |a: &Point, b: &Point| (b[0] - a[0]).hypot(b[1] - a[1]);
    let corners = eye.iter().enumerate().flat_map(|(i, a)| eye[i + 1..].iter().map(move |b| (*a, *b))).max_by(|x, y| far(&x.0, &x.1).total_cmp(&far(&y.0, &y.1)));
    let Some((a, b)) = corners.filter(|(a, b)| far(a, b) > 0.0) else { return 0.0 };
    let wide = far(&a, &b);
    let high = |p: &Point| ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])) / wide;
    let (low, top) = eye.iter().map(high).fold((0.0f32, 0.0f32), |(l, t), h| (l.min(h), t.max(h)));
    f64::from((top - low) / wide)
}

/// The five points the face model goes by, from the outlines of the eyes, nose and mouth. Works
/// whichever way the head is turned.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn five(eyes: [Vec<Point>; 2], nose: &[Point], lips: &[Point]) -> Option<[Point; 5]> {
    let middle = |p: &[Point]| -> Option<Point> { (!p.is_empty()).then(|| [0, 1].map(|i| p.iter().map(|p| p[i]).sum::<f32>() / p.len() as f32)) };
    let (a, b, mouth) = (middle(&eyes[0])?, middle(&eyes[1])?, middle(lips)?);
    let down = [mouth[0] - (a[0] + b[0]) / 2.0, mouth[1] - (a[1] + b[1]) / 2.0];
    // From the face's left side to its right side, as seen in the picture.
    let right = [down[1], -down[0]];
    let along = |p: &Point, way: Point| p[0] * way[0] + p[1] * way[1];
    let (left_eye, right_eye) = if along(&a, right) <= along(&b, right) { (a, b) } else { (b, a) };
    let far = |p: &[Point], way: Point| p.iter().copied().max_by(|a, b| along(a, way).total_cmp(&along(b, way)));
    Some([left_eye, right_eye, far(nose, down)?, far(lips, right.map(|v| -v))?, far(lips, right)?])
}

pub fn labels_text(labels: &Value) -> String {
    labels
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.get("name").and_then(|n| n.as_str()))
        .map(|n| n.replace('_', " "))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_eye_is_as_open_as_it_is_high_however_it_is_turned() {
        let eye = |high: f32| [[0.0, 0.0], [10.0, -high], [20.0, -high], [30.0, 0.0], [20.0, high], [10.0, high]];
        for turn in [0.0f32, 0.7, 3.1] {
            let (sin, cos) = turn.sin_cos();
            let at = |p: Point| [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos];
            assert!((openness(&eye(4.5).map(at)) - 0.3).abs() < 0.01);
            assert!(openness(&eye(0.0).map(at)) < 0.01);
        }
        assert_eq!(openness(&[]), 0.0);
        assert_eq!(openness(&[[1.0, 1.0]; 3]), 0.0);
    }

    #[test]
    fn the_parts_of_a_face_are_told_apart_whichever_way_it_is_turned() {
        let upright = [[30.0, 30.0], [70.0, 30.0], [50.0, 50.0], [35.0, 75.0], [65.0, 75.0]];
        for turn in [0.0f32, 1.5, 3.1, -1.5] {
            let (sin, cos) = turn.sin_cos();
            let at = |p: Point| [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos];
            let want = upright.map(at);
            let eye = |p: Point| vec![at([p[0] - 5.0, p[1]]), at([p[0] + 5.0, p[1]])];
            let nose = [at([50.0, 35.0]), want[2]];
            let lips = [want[4], at([50.0, 80.0]), want[3], at([50.0, 70.0])];
            // Given in either order.
            for eyes in [[eye(upright[0]), eye(upright[1])], [eye(upright[1]), eye(upright[0])]] {
                let got = five(eyes, &nose, &lips).unwrap();
                assert!(got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.01), "{got:?}");
            }
        }
    }
}
