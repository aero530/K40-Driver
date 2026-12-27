//! Wired USB transport: hidraw for events and labels, usbfs for string descriptors.
//!
//! No kernel driver is detached. String descriptors are read with control transfers to the
//! device itself, which usbfs allows without claiming an interface.

use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io, mem,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use k40_proto::{
    parse_input, set_group_name, set_key_label, string_index, Event, FEATURE_LEN, LANGID_EN_US,
    PRODUCT_ID_USB, VENDOR_ID, VENDOR_INTERFACE,
};
use tokio::{
    io::{unix::AsyncFd, Interest},
    sync::Mutex,
    time::{sleep, timeout},
};

use crate::transport::{unknown_index, Connector, Transport};

/// Retry interval for a device that is present but cannot be opened. Permission changes (for
/// instance after switching users) do not always come with a udev event.
const OPEN_RETRY: Duration = Duration::from_secs(5);

/// Device nodes of one K40.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPaths {
    pub usb: PathBuf,
    pub hidraw: PathBuf,
}

/// Look for a wired K40 in sysfs.
pub fn find() -> Option<UsbPaths> {
    find_in(Path::new("/sys/bus/usb/devices"))
}

fn find_in(sysfs: &Path) -> Option<UsbPaths> {
    fs::read_dir(sysfs).ok()?.flatten().find_map(|entry| paths(&entry.path()))
}

fn paths(device: &Path) -> Option<UsbPaths> {
    let attribute = |name| fs::read_to_string(device.join(name)).ok();
    let hex = |name| u16::from_str_radix(attribute(name)?.trim(), 16).ok();
    let decimal = |name| attribute(name)?.trim().parse::<u32>().ok();
    if hex("idVendor")? != VENDOR_ID || hex("idProduct")? != PRODUCT_ID_USB {
        return None;
    }
    let usb = format!("/dev/bus/usb/{:03}/{:03}", decimal("busnum")?, decimal("devnum")?);
    let suffix = format!(".{VENDOR_INTERFACE}");
    let interface = subdirectories(device).find(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains(':') && n.ends_with(&suffix))
    })?;
    // <interface>/<hid device>/hidraw/hidrawN
    let hidraw =
        subdirectories(&interface).find_map(|hid| subdirectories(&hid.join("hidraw")).next())?;
    Some(UsbPaths { usb: usb.into(), hidraw: Path::new("/dev").join(hidraw.file_name()?) })
}

fn subdirectories(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())
}

pub struct UsbTransport {
    hidraw: Arc<AsyncFd<OwnedFd>>,
    usb: Arc<OwnedFd>,
    /// Held during each request, so that requests reach the device in order.
    requests: Mutex<()>,
}

impl UsbTransport {
    /// Open the device nodes. Must be called within a tokio runtime.
    pub fn open(paths: &UsbPaths) -> io::Result<Self> {
        let open = |path: &Path| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path)
                .map(OwnedFd::from)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
        };
        Ok(UsbTransport {
            hidraw: Arc::new(readable(open(&paths.hidraw)?)?),
            usb: Arc::new(open(&paths.usb)?),
            requests: Mutex::new(()),
        })
    }

    async fn send_feature(&self, mut report: [u8; FEATURE_LEN]) -> io::Result<()> {
        let _turn = self.requests.lock().await;
        let fd = self.hidraw.clone();
        blocking(move || {
            // SAFETY: HIDIOCSFEATURE(64) reads 64 bytes from the pointer.
            check(unsafe {
                libc::ioctl(fd.as_raw_fd(), hidiocsfeature(FEATURE_LEN), report.as_mut_ptr())
            })
        })
        .await?;
        Ok(())
    }
}

#[async_trait]
impl Transport for UsbTransport {
    async fn next_event(&self) -> io::Result<Event> {
        loop {
            let mut report = [0u8; 64];
            let n = self.hidraw.async_io(Interest::READABLE, |fd| read(fd, &mut report)).await?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            match parse_input(&report[..n]) {
                Ok(event) => return Ok(event),
                Err(e) => log::debug!("ignoring report {:02x?}: {e:?}", &report[..n]),
            }
        }
    }

    async fn set_group_name(&self, group: u8, name: &str) -> io::Result<()> {
        self.send_feature(set_group_name(group, name)).await
    }

    async fn set_key_label(&self, group: u8, key: u8, label: &str) -> io::Result<()> {
        self.send_feature(set_key_label(group, key, label)).await
    }

    async fn query(&self, index: u8) -> io::Result<Vec<u8>> {
        if !string_index::is_known(index) {
            return Err(unknown_index(index));
        }
        let _turn = self.requests.lock().await;
        let fd = self.usb.clone();
        blocking(move || get_string_descriptor(&fd, index)).await
    }
}

/// Register a descriptor for read readiness.
fn readable(fd: OwnedFd) -> io::Result<AsyncFd<OwnedFd>> {
    // SAFETY: an OwnedFd is an open descriptor, returns the same one every time and stays open
    // until the AsyncFd that owns it is dropped.
    unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }.map_err(io::Error::from)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(io::Error::other)?
}

fn check(result: libc::c_int) -> io::Result<usize> {
    usize::try_from(result).map_err(|_| io::Error::last_os_error())
}

fn read(fd: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the pointer and length describe `buf`.
    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    usize::try_from(n).map_err(|_| io::Error::last_os_error())
}

/// `HIDIOCSFEATURE(len)` from linux/hidraw.h.
const fn hidiocsfeature(len: usize) -> libc::Ioctl {
    (3 << 30 | (len as u32) << 16 | (b'H' as u32) << 8 | 0x06) as libc::Ioctl
}

/// `struct usbdevfs_ctrltransfer` from linux/usbdevice_fs.h.
#[repr(C)]
struct ControlTransfer {
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
    timeout_ms: u32,
    data: *mut c_void,
}

/// `USBDEVFS_CONTROL` from linux/usbdevice_fs.h.
const USBDEVFS_CONTROL: libc::Ioctl =
    (3 << 30 | (mem::size_of::<ControlTransfer>() as u32) << 16 | (b'U' as u32) << 8)
        as libc::Ioctl;

fn get_string_descriptor(fd: &OwnedFd, index: u8) -> io::Result<Vec<u8>> {
    let mut data = vec![0u8; 130];
    let mut transfer = ControlTransfer {
        request_type: 0x80, // device to host, standard, device
        request: 0x06,      // GET_DESCRIPTOR
        value: 0x0300 | u16::from(index),
        index: LANGID_EN_US,
        length: data.len() as u16,
        timeout_ms: 1000,
        data: data.as_mut_ptr().cast(),
    };
    // SAFETY: `transfer` has the layout the kernel expects and points at `length` writable
    // bytes that outlive the call.
    let n = check(unsafe { libc::ioctl(fd.as_raw_fd(), USBDEVFS_CONTROL, &mut transfer) })?;
    data.truncate(n);
    Ok(data)
}

/// Waits for a wired K40 to appear.
pub struct UsbConnector {
    events: Option<UdevEvents>,
}

impl UsbConnector {
    /// Must be called within a tokio runtime.
    pub fn new() -> Self {
        let events = UdevEvents::new()
            .inspect_err(|e| log::warn!("cannot listen for udev events, polling instead: {e}"))
            .ok();
        UsbConnector { events }
    }

    async fn device_event(&self) {
        match &self.events {
            Some(events) => {
                if let Err(e) = events.wait().await {
                    log::warn!("reading udev events: {e}");
                    sleep(OPEN_RETRY).await;
                }
            }
            None => sleep(OPEN_RETRY).await,
        }
    }
}

impl Default for UsbConnector {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Connector for UsbConnector {
    async fn connect(&self) -> Arc<dyn Transport> {
        let mut last_error = String::new();
        let mut announced = false;
        loop {
            // The event socket is already open, so a device plugged in after this check still
            // wakes us up.
            let Some(paths) = find() else {
                if !std::mem::replace(&mut announced, true) {
                    log::info!("waiting for a K40 to be plugged in");
                }
                self.device_event().await;
                continue;
            };
            match UsbTransport::open(&paths) {
                Ok(transport) => return Arc::new(transport),
                Err(e) => {
                    let e = e.to_string();
                    if e != last_error {
                        log::warn!("cannot open the K40, is 70-k40.rules installed? {e}");
                        last_error = e;
                    }
                    let _ = timeout(OPEN_RETRY, self.device_event()).await;
                }
            }
        }
    }
}

/// Netlink socket that receives events after udev has processed them, meaning permissions on
/// the device node are already set.
struct UdevEvents(AsyncFd<OwnedFd>);

impl UdevEvents {
    fn new() -> io::Result<Self> {
        const UDEV_GROUP: u32 = 2;
        // SAFETY: plain socket creation; the result is checked before use.
        let fd = check(unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                libc::NETLINK_KOBJECT_UEVENT,
            )
        })?;
        // SAFETY: `fd` was just created and is owned by nobody else.
        let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        // SAFETY: sockaddr_nl is plain data for which all zeroes is valid.
        let mut address: libc::sockaddr_nl = unsafe { mem::zeroed() };
        address.nl_family = libc::AF_NETLINK as u16;
        address.nl_groups = UDEV_GROUP;
        // SAFETY: the pointer and length describe `address`.
        check(unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&raw const address).cast(),
                mem::size_of_val(&address) as libc::socklen_t,
            )
        })?;
        Ok(UdevEvents(readable(fd)?))
    }

    /// Wait until something happened to a hidraw device. The caller looks at sysfs for the
    /// details, so the message content is only used as a filter.
    async fn wait(&self) -> io::Result<()> {
        const WANTED: &[u8] = b"SUBSYSTEM=hidraw";
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match self.0.async_io(Interest::READABLE, |fd| read(fd, &mut buf)).await {
                Ok(n) if buf[..n].windows(WANTED.len()).any(|w| w == WANTED) => return Ok(()),
                Ok(_) => {}
                // Messages were lost, one of which may have been ours.
                Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers() {
        assert_eq!(hidiocsfeature(64) as u32, 0xC040_4806);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(USBDEVFS_CONTROL as u32, 0xC018_5500);
    }

    #[test]
    fn finds_interface_zero_in_sysfs() {
        let root = std::env::temp_dir().join(format!("k40-sysfs-{}", std::process::id()));
        let device = root.join("1-1");
        for (interface, hidraw) in [("1-1:1.1", "hidraw4"), ("1-1:1.0", "hidraw3")] {
            fs::create_dir_all(device.join(interface).join("0003:256C:2002.0001/hidraw").join(hidraw))
                .unwrap();
        }
        for (name, value) in
            [("idVendor", "256c\n"), ("idProduct", "2002\n"), ("busnum", "1\n"), ("devnum", "12\n")]
        {
            fs::write(device.join(name), value).unwrap();
        }
        let found = find_in(&root);
        fs::write(device.join("idProduct"), "2003\n").unwrap();
        let other = find_in(&root);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            found,
            Some(UsbPaths { usb: "/dev/bus/usb/001/012".into(), hidraw: "/dev/hidraw3".into() })
        );
        assert_eq!(other, None);
    }
}
