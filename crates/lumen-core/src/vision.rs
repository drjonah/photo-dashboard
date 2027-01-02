//! What is in a picture and what is written in it, read on this computer. Nothing is uploaded.

use serde_json::{json, Value};
use std::path::Path;

use crate::error::{Error, Result};

/// Most of a picture's labels are guesses. Keep the likely ones.
#[cfg(target_os = "macos")]
const LABELS: usize = 15;

pub struct Seen {
    pub labels: Value,
    pub ocr: String,
}

/// An error means try again later. A file that can't be opened as a picture is not an error:
/// there is nothing to see in it, and looking again won't help.
pub fn analyze(path: &Path, kind: &str) -> Result<Seen> {
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| macos(path, kind));
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, kind, Error::msg(""));
        Ok(Seen { labels: json!([]), ocr: String::new() })
    }
}

#[cfg(target_os = "macos")]
fn macos(path: &Path, kind: &str) -> Result<Seen> {
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{VNClassifyImageRequest, VNImageRequestHandler, VNRecognizeTextRequest};

    let image = if kind == "video" { crate::decode::mac::frame(path, 1280) } else { crate::decode::mac::photo(path, 2048) };
    let Some(image) = image else {
        std::fs::File::open(path)?; // the drive going away is worth another try
        return Ok(Seen { labels: json!([]), ocr: String::new() });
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
        })
    }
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
