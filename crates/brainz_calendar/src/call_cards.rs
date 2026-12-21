//! Receives short, display-only MyMan matches. Never dispatch paths or URLs from a packet.
use anyhow::{Result, ensure};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        net::UnixDatagram,
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Card {
    pub id: Uuid,
    pub title: String,
    pub excerpt: String,
    // Socket packets are display-only. Only the native recorder can provide a draft.
    #[serde(skip)]
    pub draft: Option<String>,
}

#[derive(Deserialize, Default)]
struct Packet {
    brain: String,
    session: Uuid,
    cards: Vec<Card>,
}

#[derive(Default)]
pub struct Stack {
    packet: Packet,
    local: bool,
    last: Option<Instant>,
    snooze: Option<Instant>,
    dismissed: HashSet<Uuid>,
    selected: Option<Uuid>,
}

pub fn key(brain: &Path) -> Option<String> {
    let path = brain.canonicalize().ok()?;
    Some(format!("{:x}", Sha256::digest(path.to_str()?.as_bytes()))[..32].to_owned())
}

impl Stack {
    pub(crate) fn push_local(&mut self, session: Uuid, brain: String, card: Card, now: Instant) {
        if self.packet.session != session || self.packet.brain != brain {
            *self = Self::default();
            self.packet.session = session;
            self.packet.brain = brain;
        }
        if self
            .packet
            .cards
            .iter()
            .any(|previous| previous.excerpt == card.excerpt)
        {
            return;
        }
        self.local = true;
        self.packet.cards.insert(0, card);
        self.packet.cards.truncate(3);
        self.selected = None;
        self.last = Some(now);
    }

    pub fn clear_local(&mut self) {
        if self.local {
            *self = Self::default();
        }
    }

    pub fn receive(&mut self, data: &[u8], brain: &str, now: Instant) {
        let Ok(packet) = serde_json::from_slice::<Packet>(data) else {
            return;
        };
        if packet.brain != brain
            || packet.cards.len() > 3
            || packet.cards.iter().any(|card| {
                card.title.chars().count() > 80
                    || card.excerpt.chars().count() > 160
                    || card.excerpt.trim().is_empty()
            })
        {
            return;
        }
        if packet.session != self.packet.session || packet.brain != self.packet.brain {
            *self = Self::default();
        }
        if packet.cards.first() != self.packet.cards.first() {
            self.selected = None
        }
        self.local = false;
        self.packet = packet;
        self.last = Some(now);
    }

    pub fn expire(&mut self, brain: Option<&str>, now: Instant) {
        if self.last.is_some_and(|last| {
            now.duration_since(last) > Duration::from_secs(15)
                || Some(self.packet.brain.as_str()) != brain
        }) {
            let snoozed = self.snooze.is_some_and(|until| until > now);
            if snoozed && Some(self.packet.brain.as_str()) == brain {
                self.packet.cards.clear();
                self.last = None;
            } else {
                *self = Self::default();
            }
        }
    }

    pub fn current(&self, now: Instant) -> Option<(Card, usize, usize)> {
        if self.snooze.is_some_and(|until| until > now) {
            return None;
        }
        let visible: Vec<_> = self
            .packet
            .cards
            .iter()
            .filter(|card| !self.dismissed.contains(&card.id))
            .collect();
        let index = visible
            .iter()
            .position(|card| Some(card.id) == self.selected)
            .unwrap_or(0);
        Some(((*visible.get(index)?).clone(), index + 1, visible.len()))
    }

    pub fn next(&mut self) {
        let mut cards = self
            .packet
            .cards
            .iter()
            .filter(|card| !self.dismissed.contains(&card.id))
            .cycle();
        if let Some(id) = self.selected {
            for _ in 0..self.packet.cards.len() {
                if cards.next().is_some_and(|card| card.id == id) {
                    break;
                }
            }
        } else {
            cards.next();
        }
        self.selected = cards.next().map(|card| card.id);
    }

    pub fn dismiss(&mut self, id: Uuid) {
        self.dismissed.insert(id);
        self.selected = None;
    }
    pub fn snooze(&mut self, now: Instant) {
        self.snooze = Some(now + Duration::from_secs(300));
    }
}

pub struct Receiver {
    socket: UnixDatagram,
    path: PathBuf,
    inode: u64,
}

impl Receiver {
    pub fn bind(dir: &Path) -> Result<Self> {
        let directory = fs::metadata(dir)?;
        ensure!(
            directory.uid() == unsafe { libc::getuid() } && directory.mode() & 0o077 == 0,
            "Requires private temporary directory"
        );
        let path = dir.join("brainz-call-v1.sock");
        if let Ok(info) = fs::symlink_metadata(&path) {
            ensure!(
                info.file_type().is_socket() && info.uid() == directory.uid(),
                "Unexpected socket path"
            );
            // A crashed app may have left an unbound socket behind.
            let probe = UnixDatagram::unbound()?;
            if let Err(error) = probe.connect(&path)
                && error.kind() == ErrorKind::ConnectionRefused
            {
                fs::remove_file(&path)?;
            }
        }
        let socket = UnixDatagram::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            inode: fs::symlink_metadata(&path)?.ino(),
            path,
        })
    }

    pub fn poll(&self, stack: &mut Stack, brain: Option<&str>, now: Instant) {
        stack.expire(brain, now);
        let mut data = [0u8; 4097];
        for _ in 0..12 {
            let Ok(size) = self.socket.recv(&mut data) else {
                break;
            };
            if size <= 4096
                && let Some(brain) = brain
            {
                stack.receive(&data[..size], brain, now);
            }
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|info| info.ino() == self.inode)
            && fs::remove_file(&self.path).is_err()
        {
            log::warn!("Could not clean up call socket");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_cards_cannot_populate_a_task_and_snooze_survives_silence() {
        let mut stack = Stack::default();
        let now = Instant::now();
        let session = Uuid::new_v4();
        let packet = serde_json::json!({"brain":"b", "session":session,"cards":[
            {"id":Uuid::new_v4(),"title":"Check","excerpt":"Example","draft":"Untrusted"}
        ]});
        stack.receive(packet.to_string().as_bytes(), "b", now);
        assert!(
            stack
                .current(now)
                .is_some_and(|(card, _, _)| card.draft.is_none())
        );
        stack.snooze(now);
        stack.expire(Some("b"), now + Duration::from_secs(20));
        stack.receive(
            packet.to_string().as_bytes(),
            "b",
            now + Duration::from_secs(21),
        );
        assert!(stack.current(now + Duration::from_secs(22)).is_none());
    }

    #[test]
    fn private_datagrams_stack_snooze_and_expire() -> Result<()> {
        let temp = tempfile::tempdir()?;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700))?;
        let receiver = Receiver::bind(temp.path())?;
        assert!(Receiver::bind(temp.path()).is_err());
        let client = UnixDatagram::unbound()?;
        let mut stack = Stack::default();
        let now = Instant::now();
        let packet = serde_json::to_vec(
            &serde_json::json!({"brain":"sample","session":Uuid::new_v4(),"cards":[
                {"id":Uuid::new_v4(),"title":"One","excerpt":"First match"},
                {"id":Uuid::new_v4(),"title":"Two","excerpt":"Second match"}
            ]}),
        )?;
        client.send_to(&packet, &receiver.path)?;
        receiver.poll(&mut stack, Some("other"), now);
        assert!(stack.current(now).is_none());
        client.send_to(&packet, &receiver.path)?;
        receiver.poll(&mut stack, Some("sample"), now);
        assert_eq!(stack.current(now).unwrap().2, 2);
        stack.next();
        let second = stack.current(now).unwrap().0;
        assert_eq!(second.title, "Two");
        stack.dismiss(second.id);
        stack.receive(&packet, "sample", now);
        assert_eq!(stack.current(now).unwrap().2, 1);
        stack.snooze(now);
        for seconds in (5..=300).step_by(5) {
            let time = now + Duration::from_secs(seconds);
            stack.expire(Some("sample"), time);
            stack.receive(&packet, "sample", time);
            assert_eq!(stack.current(time).is_some(), seconds == 300);
        }
        stack.expire(Some("sample"), now + Duration::from_secs(316));
        assert!(stack.current(now).is_none());
        Ok(())
    }
}
