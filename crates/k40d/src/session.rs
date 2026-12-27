//! Tells whether the user is the one at the screen, for fast user switching.
//!
//! The daemon runs once per user and is not part of any login session itself, so there is no
//! single session of "ours" to watch. What matters is who gets the output: the virtual input
//! device belongs to `seat0` like every other keyboard, so its events go to the session in
//! front there. That is the session this looks at, and it has to be one of our user's. An SSH
//! login, which logind always calls active, does not count.

use std::{io, time::Duration};

use futures_util::StreamExt;
use tokio::{
    sync::watch,
    time::{sleep, timeout},
};
use zbus::{fdo::PropertiesProxy, zvariant::OwnedObjectPath, Connection};

use crate::dbus::{LogindProxy, SeatProxy, SessionProxy};

const LOGIND: &str = "org.freedesktop.login1";
const SEAT: &str = "seat0";
const FIRST_ANSWER: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);

/// Follow the session in front. True from the start and for good if logind is not available.
pub async fn in_front() -> watch::Receiver<bool> {
    let (state, receiver) = watch::channel(true);
    let result = match timeout(FIRST_ANSWER, Seat0::open()).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::from(io::ErrorKind::TimedOut).into()),
    };
    match result {
        Ok((seat, now)) => {
            if !now {
                log::info!("another session is in front, waiting for this user's");
            }
            state.send_replace(now);
            tokio::spawn(follow(seat, state));
        }
        Err(e) => {
            log::warn!("cannot follow user switching, staying active in the background: {e}");
        }
    }
    receiver
}

async fn follow(mut seat: Seat0, state: watch::Sender<bool>) {
    let mut reported = false;
    loop {
        let e = seat.watch(&state).await;
        if !std::mem::replace(&mut reported, true) {
            log::warn!("lost track of user switching, trying again: {e}");
        }
        // The last known state stays in force meanwhile.
        seat = loop {
            sleep(RETRY).await;
            if let Ok((seat, now)) = Seat0::open().await {
                set(&state, now);
                break seat;
            }
        };
    }
}

fn set(state: &watch::Sender<bool>, now: bool) {
    state.send_if_modified(|s| std::mem::replace(s, now) != now);
}

struct Seat0 {
    bus: Connection,
    seat: SeatProxy<'static>,
    changes: zbus::fdo::PropertiesChangedStream,
}

impl Seat0 {
    /// Also returns whether our user is in front now.
    async fn open() -> zbus::Result<(Self, bool)> {
        let bus = Connection::system().await?;
        let path = LogindProxy::new(&bus).await?.get_seat(SEAT).await?;
        let seat = SeatProxy::builder(&bus).path(path.clone())?.build().await?;
        // Subscribe before looking, so that nothing is missed in between.
        let properties =
            PropertiesProxy::builder(&bus).destination(LOGIND)?.path(path)?.build().await?;
        let changes = properties.receive_properties_changed().await?;
        let this = Seat0 { bus, seat, changes };
        let now = this.in_front().await?;
        Ok((this, now))
    }

    /// Keep `state` up to date until something goes wrong.
    async fn watch(&mut self, state: &watch::Sender<bool>) -> zbus::Error {
        while self.changes.next().await.is_some() {
            match self.in_front().await {
                Ok(now) => set(state, now),
                Err(e) => return e,
            }
        }
        zbus::Error::Failure("the system bus is gone".into())
    }

    async fn in_front(&self) -> zbus::Result<bool> {
        let (id, path) = self.seat.active_session().await?;
        let owner = match is_session(&id) {
            true => self.owner(path).await,
            false => None,
        };
        log::debug!("session in front: {id:?} of user {owner:?}");
        // SAFETY: geteuid has no preconditions and cannot fail.
        Ok(is_ours(owner, unsafe { libc::geteuid() }))
    }

    /// `None` if the session has just ended. The seat changes again in that case.
    async fn owner(&self, session: OwnedObjectPath) -> Option<u32> {
        let session = SessionProxy::builder(&self.bus).path(session).ok()?.build().await.ok()?;
        Some(session.user().await.ok()?.0)
    }
}

/// logind names no session if there is none in front, such as at a text console's login prompt.
fn is_session(id: &str) -> bool {
    !id.is_empty()
}

/// With nobody in front, whoever comes next is not known to be us.
fn is_ours(owner: Option<u32>, us: u32) -> bool {
    owner == Some(us)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_session_counts() {
        assert!(is_ours(Some(1000), 1000));
        assert!(!is_ours(Some(1001), 1000));
        assert!(!is_ours(None, 1000));
        assert!(is_session("5"));
        assert!(!is_session(""));
    }

    #[test]
    fn only_changes_are_announced() {
        let (state, mut receiver) = watch::channel(true);
        set(&state, true);
        assert!(!receiver.has_changed().unwrap());
        set(&state, false);
        assert!(receiver.has_changed().unwrap());
        assert!(!*receiver.borrow_and_update());
    }
}
