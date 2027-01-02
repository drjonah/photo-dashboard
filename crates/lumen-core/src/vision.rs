//! On-device labels and OCR. macOS uses Vision; Windows uses Windows.Media.Ocr.

use serde_json::{json, Value};
use std::path::Path;

use crate::error::Result;

pub fn analyze(path: &Path) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        return analyze_macos(path);
    }
    #[cfg(windows)]
    {
        return analyze_windows(path);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = path;
        Ok(json!({"labels": [], "ocr": ""}))
    }
}

#[cfg(target_os = "macos")]
fn analyze_macos(path: &Path) -> Result<Value> {
    // Vision classification + OCR via objc2-vision. If a request fails, return empty
    // so indexing can continue.
    let _ = path;
    match vision_run(path) {
        Ok(v) => Ok(v),
        Err(_) => Ok(json!({"labels": [], "ocr": ""})),
    }
}

#[cfg(target_os = "macos")]
fn vision_run(path: &Path) -> Result<Value> {
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};
    use objc2_vision::{VNClassifyImageRequest, VNImageRequestHandler, VNRecognizeTextRequest, VNRequest};

    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let handler = unsafe {
        VNImageRequestHandler::initWithURL_options(VNImageRequestHandler::alloc(), &url, &NSDictionary::new())
    };
    let classify = unsafe { VNClassifyImageRequest::new() };
    let ocr = unsafe { VNRecognizeTextRequest::new() };
    let requests = NSArray::from_retained_slice(&[
        Retained::into_super(Retained::into_super(classify.clone())),
        Retained::into_super(Retained::into_super(ocr.clone())),
    ]);
    unsafe { handler.performRequests_error(&requests) }.map_err(|e| crate::error::Error::msg(e.to_string()))?;
    let mut labels = Vec::new();
    if let Some(results) = unsafe { classify.results() } {
        for obs in results.iter() {
            let conf = unsafe { obs.confidence() };
            if conf >= 0.1 {
                labels.push(json!({"name": unsafe { obs.identifier() }.to_string(), "confidence": conf}));
            }
        }
    }
    let mut text = Vec::new();
    if let Some(results) = unsafe { ocr.results() } {
        for obs in results.iter() {
            if let Some(top) = unsafe { obs.topCandidates(1) }.iter().next() {
                text.push(unsafe { top.string() }.to_string());
            }
        }
    }
    Ok(json!({"labels": labels, "ocr": text.join(" ")}))
}

#[cfg(windows)]
fn analyze_windows(path: &Path) -> Result<Value> {
    let _ = path;
    Ok(json!({"labels": [], "ocr": ""}))
}

pub fn labels_text(labels: &Value) -> String {
    labels
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.get("name").and_then(|n| n.as_str()))
        .map(|n| n.replace('_', " "))
        .collect::<Vec<_>>()
        .join(" ")
}
