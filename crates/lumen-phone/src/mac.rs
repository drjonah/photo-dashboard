//! A real iPhone, through Apple's ImageCaptureCore.
//!
//! The framework's objects live on the main thread, which must be running its
//! run loop (a Tauri app does; the CLI starts one). Callers wait on a worker
//! thread, and every wait ends if the phone is unplugged.

use crate::{Error, Phone, PhoneFile, PhoneInfo, Result};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass, Message};
use objc2_core_graphics::CGImage;
use objc2_foundation::{
    NSArray, NSData, NSDate, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString, NSThread, NSURL,
};
use objc2_image_capture_core::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SLICE: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Status {
    opened: bool,
    ready: bool,
    error: Option<String>,
}

/// Connected phones by id. A missing id means unplugged.
type Shared = Arc<Mutex<HashMap<String, Status>>>;

#[derive(Default)]
struct Main {
    browser: Option<Retained<ICDeviceBrowser>>,
    delegate: Option<Retained<Delegate>>,
    devices: HashMap<String, Retained<ICCameraDevice>>,
    files: HashMap<String, HashMap<String, Retained<ICCameraFile>>>,
}

thread_local! {
    static MAIN: RefCell<Main> = RefCell::default();
}

/// Framework calls can call the delegate back, so never hold this borrow across one.
fn with_main<T>(f: impl FnOnce(&mut Main) -> T) -> T {
    MAIN.with(|m| f(&mut m.borrow_mut()))
}

fn on_main<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    if NSThread::isMainThread_class() {
        return Err(Error::Refused("Phone calls must run off the main thread.".into()));
    }
    let (tx, rx) = channel();
    DispatchQueue::main().exec_async(move || {
        let _ = tx.send(f());
    });
    rx.recv().map_err(|_| Error::Timeout)
}

fn text(s: Option<Retained<NSString>>) -> Option<String> {
    s.map(|s| s.to_string()).filter(|s| !s.is_empty())
}

fn device_id(d: &ICDevice) -> String {
    unsafe {
        text(d.persistentIDString()).or_else(|| text(d.UUIDString())).unwrap_or_else(|| format!("usb-{}", d.usbLocationID()))
    }
}

fn message(e: *mut NSError) -> Option<String> {
    unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string())
}

fn prefer_originals(d: &ICCameraDevice) {
    unsafe {
        if has(d, ICCameraDeviceSupportsHEIF) {
            d.setMediaPresentation(ICMediaPresentation::OriginalAssets);
        }
    }
}

fn has(d: &ICCameraDevice, cap: &NSString) -> bool {
    unsafe { d.capabilities() }.iter().any(|c| &*c == cap)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "LumenPhoneDelegate"]
    #[ivars = Shared]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl ICDeviceBrowserDelegate for Delegate {
        #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
        unsafe fn added(&self, _b: &ICDeviceBrowser, device: &ICDevice, _more: bool) {
            let kind = text(device.productKind()).unwrap_or_default();
            if kind != "iPhone" && kind != "iPad" {
                return;
            }
            let Ok(camera) = device.retain().downcast::<ICCameraDevice>() else { return };
            let id = device_id(device);
            with_main(|m| m.devices.insert(id.clone(), camera));
            self.ivars().lock().unwrap().insert(id, Status::default());
        }

        #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
        unsafe fn removed(&self, _b: &ICDeviceBrowser, device: &ICDevice, _more: bool) {
            self.forget(device);
        }
    }

    unsafe impl ICDeviceDelegate for Delegate {
        #[unsafe(method(device:didCloseSessionWithError:))]
        unsafe fn closed(&self, device: &ICDevice, _e: Option<&NSError>) {
            self.update(device, |s| *s = Status::default());
        }

        #[unsafe(method(didRemoveDevice:))]
        unsafe fn device_removed(&self, device: &ICDevice) {
            self.forget(device);
        }

        #[unsafe(method(device:didOpenSessionWithError:))]
        unsafe fn opened(&self, device: &ICDevice, e: Option<&NSError>) {
            self.update(device, |s| match e {
                Some(e) => s.error = Some(e.localizedDescription().to_string()),
                None => s.opened = true,
            });
        }
    }

    unsafe impl ICCameraDeviceDelegate for Delegate {
        #[unsafe(method(cameraDevice:didAddItems:))]
        unsafe fn items_added(&self, _c: &ICCameraDevice, _i: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDevice:didRemoveItems:))]
        unsafe fn items_removed(&self, _c: &ICCameraDevice, _i: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDevice:didReceiveThumbnail:forItem:error:))]
        unsafe fn thumb(&self, _c: &ICCameraDevice, _t: Option<&CGImage>, _i: &ICCameraItem, _e: Option<&NSError>) {}

        #[unsafe(method(cameraDevice:didReceiveMetadata:forItem:error:))]
        unsafe fn meta(&self, _c: &ICCameraDevice, _m: Option<&NSDictionary>, _i: &ICCameraItem, _e: Option<&NSError>) {}

        #[unsafe(method(cameraDevice:didRenameItems:))]
        unsafe fn items_renamed(&self, _c: &ICCameraDevice, _i: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDeviceDidChangeCapability:))]
        unsafe fn capability(&self, camera: &ICCameraDevice) {
            prefer_originals(camera);
        }

        #[unsafe(method(cameraDevice:didReceivePTPEvent:))]
        unsafe fn ptp(&self, _c: &ICCameraDevice, _d: &NSData) {}

        #[unsafe(method(deviceDidBecomeReadyWithCompleteContentCatalog:))]
        unsafe fn ready(&self, camera: &ICCameraDevice) {
            self.update(camera, |s| s.ready = true);
        }

        #[unsafe(method(cameraDeviceDidRemoveAccessRestriction:))]
        unsafe fn unlocked(&self, _d: &ICDevice) {}

        #[unsafe(method(cameraDeviceDidEnableAccessRestriction:))]
        unsafe fn locked(&self, _d: &ICDevice) {}
    }
);

impl Delegate {
    fn new(shared: Shared) -> Retained<Self> {
        let this = Self::alloc().set_ivars(shared);
        unsafe { msg_send![super(this), init] }
    }

    fn update(&self, device: &ICDevice, f: impl FnOnce(&mut Status)) {
        if let Some(s) = self.ivars().lock().unwrap().get_mut(&device_id(device)) {
            f(s);
        }
    }

    fn forget(&self, device: &ICDevice) {
        let id = device_id(device);
        let dropped = with_main(|m| (m.devices.remove(&id), m.files.remove(&id)));
        self.ivars().lock().unwrap().remove(&id);
        drop(dropped);
    }
}

/// Watches the USB ports. Keep one for the life of the app.
#[derive(Clone)]
pub struct Phones {
    shared: Shared,
}

impl Phones {
    pub fn start() -> Result<Self> {
        let shared = Shared::default();
        let s = shared.clone();
        on_main(move || {
            if with_main(|m| m.browser.is_some()) {
                return Err(Error::Refused("Already watching for phones.".into()));
            }
            let delegate = Delegate::new(s);
            let browser = unsafe { ICDeviceBrowser::new() };
            with_main(|m| {
                m.browser = Some(browser.clone());
                m.delegate = Some(delegate.clone());
            });
            unsafe {
                browser.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                // Without the location bit, the browser finds nothing.
                browser.setBrowsedDeviceTypeMask(ICDeviceTypeMask(
                    ICDeviceTypeMask::Camera.0 | ICDeviceLocationTypeMask::Local.0,
                ));
                browser.start();
            }
            Ok(())
        })??;
        Ok(Self { shared })
    }

    pub fn list(&self) -> Result<Vec<PhoneInfo>> {
        on_main(|| {
            let devices: Vec<_> = with_main(|m| m.devices.values().cloned().collect());
            devices.iter().map(|d| info(d)).collect()
        })
    }

    /// Opens the phone and waits until it has listed its photos.
    pub fn open(&self, id: &str, timeout: Duration) -> Result<MacPhone> {
        let phone = MacPhone { id: id.to_string(), shared: self.shared.clone() };
        if phone.info()?.locked {
            return Err(Error::Locked);
        }
        if let Some(s) = self.shared.lock().unwrap().get_mut(id) {
            s.error = None;
        }
        phone.device(|d| unsafe {
            let delegate = with_main(|m| m.delegate.clone());
            d.setDelegate(delegate.as_deref().map(ProtocolObject::from_ref));
            prefer_originals(d);
            if !d.hasOpenSession() {
                d.requestOpenSession();
            }
        })?;
        let end = Instant::now() + timeout;
        loop {
            match self.shared.lock().unwrap().get(id) {
                None => return Err(Error::Unplugged),
                Some(Status { error: Some(e), .. }) => return Err(Error::Device(e.clone())),
                Some(s) if s.opened && s.ready => break,
                Some(_) => {}
            }
            if Instant::now() > end {
                return Err(if phone.info()?.locked { Error::Locked } else { Error::Timeout });
            }
            std::thread::sleep(SLICE);
        }
        Ok(phone)
    }
}

pub struct MacPhone {
    id: String,
    shared: Shared,
}

fn info(d: &ICCameraDevice) -> PhoneInfo {
    unsafe {
        PhoneInfo {
            id: device_id(d),
            name: text(d.name()).unwrap_or_else(|| "iPhone".into()),
            kind: text(d.productKind()).unwrap_or_default(),
            locked: d.isAccessRestrictedAppleDevice(),
            icloud_photos: d.iCloudPhotosEnabled(),
            can_delete: has(d, ICCameraDeviceCanDeleteOneFile) || has(d, ICCameraDeviceCanDeleteAllFiles),
            originals: has(d, ICCameraDeviceSupportsHEIF) && d.mediaPresentation() == ICMediaPresentation::OriginalAssets,
        }
    }
}

fn describe(f: &ICCameraFile) -> PhoneFile {
    unsafe {
        let mut folders = Vec::new();
        let mut up = f.parentFolder();
        while let Some(p) = up {
            folders.extend(text(p.name()));
            up = p.parentFolder();
        }
        // The top levels are the storage and DCIM. The nearest one is enough.
        let folder = folders.into_iter().next().unwrap_or_default();
        let name = text(f.name()).unwrap_or_default();
        let date = f.exifCreationDate().or_else(|| f.creationDate()).or_else(|| f.fileCreationDate());
        let (mut width, mut height) = (f.width().max(0) as u32, f.height().max(0) as u32);
        // Known only once a thumbnail was asked for. From 5 on, the picture lies on its side.
        if f.orientation().0 >= 5 {
            (width, height) = (height, width);
        }
        PhoneFile {
            id: if folder.is_empty() { name.clone() } else { format!("{folder}/{name}") },
            folder,
            name,
            size: f.fileSize().max(0) as u64,
            taken: date.map(|d: Retained<NSDate>| d.timeIntervalSince1970()),
            width,
            height,
            duration: f.duration(),
        }
    }
}

impl MacPhone {
    fn device<T: Send + 'static>(&self, f: impl FnOnce(&ICCameraDevice) -> T + Send + 'static) -> Result<T> {
        let id = self.id.clone();
        on_main(move || with_main(|m| m.devices.get(&id).cloned()).map(|d| f(&d)))?.ok_or(Error::Unplugged)
    }

    fn file<T: Send + 'static>(&self, id: &str, f: impl FnOnce(&ICCameraFile) -> T + Send + 'static) -> Result<T> {
        let (dev, id) = (self.id.clone(), id.to_string());
        on_main(move || with_main(|m| m.files.get(&dev).and_then(|t| t.get(&id)).cloned()).map(|x| f(&x)))?
            .ok_or_else(|| if self.connected() { Error::Missing } else { Error::Unplugged })
    }

    fn connected(&self) -> bool {
        self.shared.lock().unwrap().contains_key(&self.id)
    }

    fn wait<T>(&self, rx: Receiver<Result<T>>, limit: Duration) -> Result<T> {
        let end = Instant::now() + limit;
        loop {
            match rx.recv_timeout(SLICE) {
                Ok(r) => return r,
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Timeout),
                Err(RecvTimeoutError::Timeout) if !self.connected() => return Err(Error::Unplugged),
                Err(RecvTimeoutError::Timeout) if Instant::now() > end => return Err(Error::Timeout),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

#[derive(Default)]
struct Listing {
    queue: Vec<Retained<ICCameraItem>>,
    seen: HashSet<usize>,
    table: HashMap<String, Retained<ICCameraFile>>,
    out: Vec<PhoneFile>,
}

thread_local! {
    static LISTING: RefCell<HashMap<String, Listing>> = RefCell::default();
}

const STEP: usize = 500;

fn list_step(dev: String, mut l: Listing, tx: Sender<Result<Vec<PhoneFile>>>) {
    for _ in 0..STEP {
        let Some(item) = l.queue.pop() else {
            let old = with_main(|m| m.files.insert(dev, l.table));
            drop(old);
            let _ = tx.send(Ok(l.out));
            return;
        };
        if !l.seen.insert(Retained::as_ptr(&item) as usize) {
            continue;
        }
        let Ok(f) = item.downcast::<ICCameraFile>() else { continue };
        l.queue.extend(unsafe { f.sidecarFiles() }.map(|a| a.to_vec()).unwrap_or_default());
        let desc = describe(&f);
        // Two files behind one id could delete the wrong photo.
        if l.table.insert(desc.id.clone(), f).is_some() {
            let _ = tx.send(Err(Error::Device(format!("two files are both named {}", desc.id))));
            return;
        }
        l.out.push(desc);
    }
    // The framework's objects can't cross threads, so they wait on this one.
    LISTING.with(|t| t.borrow_mut().insert(dev.clone(), l));
    DispatchQueue::main().exec_async(move || {
        if let Some(l) = LISTING.with(|t| t.borrow_mut().remove(&dev)) {
            list_step(dev, l, tx);
        }
    });
}

fn bytes(d: *mut NSData, e: *mut NSError) -> Result<Vec<u8>> {
    match (message(e), unsafe { d.as_ref() }) {
        (Some(e), _) => Err(Error::Device(e)),
        (None, Some(d)) => Ok(d.to_vec()),
        (None, None) => Err(Error::Device("no data".into())),
    }
}

impl Phone for MacPhone {
    fn info(&self) -> Result<PhoneInfo> {
        self.device(info)
    }

    /// Describes files in short steps, so a large library doesn't freeze the window.
    fn files(&self) -> Result<Vec<PhoneFile>> {
        let (tx, rx) = channel();
        let dev = self.id.clone();
        self.device(move |d| {
            let queue = unsafe { d.mediaFiles() }.map(|a| a.to_vec()).unwrap_or_default();
            list_step(dev, Listing { queue, ..Listing::default() }, tx);
        })?;
        self.wait(rx, Duration::from_secs(300))
    }

    fn thumbnail(&self, id: &str, max_pixels: u32) -> Result<Vec<u8>> {
        let (tx, rx) = channel();
        self.file(id, move |f| unsafe {
            let size = NSNumber::new_u32(max_pixels);
            let opts = NSDictionary::from_slices(&[ICImageSourceThumbnailMaxPixelSize], &[size.as_ref() as &AnyObject]);
            let done = RcBlock::new(move |d: *mut NSData, e: *mut NSError| {
                let _ = tx.send(bytes(d, e));
            });
            f.requestThumbnailDataWithOptions_completion(Some(&opts), &done);
        })?;
        self.wait(rx, Duration::from_secs(30))
    }

    fn read(&self, id: &str, offset: u64, len: u64) -> Result<Vec<u8>> {
        let (tx, rx) = channel();
        self.file(id, move |f| unsafe {
            let done = RcBlock::new(move |d: *mut NSData, e: *mut NSError| {
                let _ = tx.send(bytes(d, e));
            });
            f.requestReadDataAtOffset_length_completion(offset as _, len as _, &done);
        })?;
        self.wait(rx, Duration::from_secs(30))
    }

    fn download(&self, id: &str, dir: &Path, name: &str) -> Result<()> {
        let (tx, rx) = channel();
        let (d, n) = (dir.to_string_lossy().into_owned(), name.to_string());
        let size = self.file(id, move |f| unsafe {
            let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&d), true);
            let name = NSString::from_str(&n);
            // Sidecars are listed and copied on their own. Nothing here deletes.
            let opts = NSDictionary::from_slices(
                &[ICDownloadsDirectoryURL, ICSaveAsFilename],
                &[url.as_ref() as &AnyObject, name.as_ref() as &AnyObject],
            );
            let done = RcBlock::new(move |_: *mut NSString, e: *mut NSError| {
                let _ = tx.send(message(e).map_or(Ok(()), |e| Err(Error::Device(e))));
            });
            f.requestDownloadWithOptions_completion(Some(&opts), &done);
            f.fileSize().max(0) as u64
        })?;
        // Slow cables still manage about 1 MB a second.
        self.wait(rx, Duration::from_secs(60 + size / 1_000_000))?;
        if !dir.join(name).is_file() {
            return Err(Error::Device(format!("{name} did not arrive")));
        }
        Ok(())
    }

    fn delete(&self, ids: &[String]) -> Result<Vec<String>> {
        let (tx, rx) = channel();
        let (dev, want) = (self.id.clone(), ids.to_vec());
        let started = self.device(move |d| unsafe {
            let found: Option<Vec<_>> = with_main(|m| {
                let table = m.files.get(&dev)?;
                want.iter().map(|id| table.get(id).cloned()).collect()
            });
            let Some(found) = found else { return false };
            let items: Vec<Retained<ICCameraItem>> = found.into_iter().map(Retained::into_super).collect();
            let each = RcBlock::new(|_: NonNull<NSDictionary<ICDeleteError, ICCameraItem>>| {});
            let done = RcBlock::new(
                move |r: NonNull<NSDictionary<ICDeleteResult, NSArray<ICCameraItem>>>, e: *mut NSError| {
                    // A partial failure also sets the error, so the confirmed list decides.
                    let gone: Vec<String> = r
                        .as_ref()
                        .objectForKey(ICDeleteSuccessful)
                        .map(|a| a.to_vec())
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|i| i.downcast::<ICCameraFile>().ok())
                        .map(|f| describe(&f).id)
                        .collect();
                    let _ = tx.send(match message(e) {
                        Some(e) if gone.is_empty() => Err(Error::Device(e)),
                        _ => Ok(gone),
                    });
                },
            );
            d.requestDeleteFiles_deleteFailed_completion(&NSArray::from_retained_slice(&items), &each, &done);
            true
        })?;
        if !started {
            return Err(Error::Missing);
        }
        self.wait(rx, Duration::from_secs(60 + ids.len() as u64))
    }
}
