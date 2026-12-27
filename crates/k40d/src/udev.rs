//! Device events from udev, and the descriptor helpers shared by the Linux modules.

use std::{
    io, mem,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::Duration,
};

use tokio::io::{unix::AsyncFd, Interest};

/// Retry interval for a device that is present but cannot be opened. Permission changes (for
/// instance after switching users) do not always come with a udev event.
pub const OPEN_RETRY: Duration = Duration::from_secs(5);

/// Register a descriptor for read readiness.
pub fn readable(fd: OwnedFd) -> io::Result<AsyncFd<OwnedFd>> {
    // SAFETY: an OwnedFd is an open descriptor, returns the same one every time and stays open
    // until the AsyncFd that owns it is dropped.
    unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }.map_err(io::Error::from)
}

pub fn check(result: libc::c_int) -> io::Result<usize> {
    usize::try_from(result).map_err(|_| io::Error::last_os_error())
}

pub fn read(fd: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the pointer and length describe `buf`.
    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    usize::try_from(n).map_err(|_| io::Error::last_os_error())
}

/// Netlink socket that receives events after udev has processed them, meaning permissions on
/// the device node are already set.
pub struct UdevEvents {
    socket: AsyncFd<OwnedFd>,
    wanted: String,
}

impl UdevEvents {
    /// Listen for events of one subsystem. Must be called within a tokio runtime.
    pub fn new(subsystem: &str) -> io::Result<Self> {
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
        Ok(UdevEvents { socket: readable(fd)?, wanted: format!("SUBSYSTEM={subsystem}\0") })
    }

    /// Wait until something happened in the subsystem. The caller looks at sysfs for the
    /// details, so the message content is only used as a filter.
    pub async fn wait(&self) -> io::Result<()> {
        let wanted = self.wanted.as_bytes();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match self.socket.async_io(Interest::READABLE, |fd| read(fd, &mut buf)).await {
                Ok(n) if buf[..n].windows(wanted.len()).any(|w| w == wanted) => return Ok(()),
                Ok(_) => {}
                // Messages were lost, one of which may have been ours.
                Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}
