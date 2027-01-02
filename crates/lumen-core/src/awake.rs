//! Keeps the computer awake, and the app at full speed in the background, while files are read or
//! moved. Without this a long scan slows to a crawl as soon as the window is hidden.

#[cfg(target_os = "macos")]
pub struct Awake(objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>);

#[cfg(target_os = "macos")]
impl Awake {
    pub fn new(why: &str) -> Self {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
        Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &NSString::from_str(why)))
    }
}

#[cfg(target_os = "macos")]
impl Drop for Awake {
    fn drop(&mut self) {
        unsafe { objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Awake;

#[cfg(not(target_os = "macos"))]
impl Awake {
    pub fn new(_why: &str) -> Self {
        Self
    }
}
