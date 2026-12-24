use sha2::{Digest as _, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: Uuid,
    pub title: String,
    pub excerpt: String,
    pub draft: Option<String>,
    pub live: Option<Live>,
}

/// The crew working on something said in the call.
#[derive(Clone, Debug, PartialEq)]
pub enum Live {
    Working {
        root: PathBuf,
        key: String,
    },
    Answer {
        root: PathBuf,
        work: Uuid,
        key: String,
    },
    Suggestion {
        root: PathBuf,
        key: String,
        meeting: crate::dot_work::MeetingRef,
        note: Option<String>,
    },
}

impl Live {
    fn key(&self) -> &str {
        match self {
            Self::Answer { key, .. } | Self::Working { key, .. } | Self::Suggestion { key, .. } => {
                key
            }
        }
    }
}

#[derive(Default)]
struct Packet {
    brain: String,
    session: Uuid,
    cards: Vec<Card>,
}

#[derive(Default)]
pub struct Stack {
    packet: Packet,
    last: Option<Instant>,
    snooze: Option<Instant>,
    dismissed: HashSet<Uuid>,
    rejected: HashSet<String>,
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
        // A worker may have finished just before the click, with an answer
        // already on its way to this window. Never put that card back.
        if card
            .live
            .as_ref()
            .is_some_and(|live| self.rejected.contains(live.key()))
        {
            return;
        }
        if let Some(Live::Answer { key, root, work }) = &card.live {
            self.packet.cards.retain(|previous| match &previous.live {
                Some(Live::Working { key: other, .. }) => key != other,
                Some(Live::Answer {
                    root: path,
                    work: other,
                    ..
                }) => path != root || work != other,
                _ => true,
            });
        }
        if self
            .packet
            .cards
            .iter()
            .any(|previous| previous.excerpt == card.excerpt)
        {
            return;
        }
        self.packet.cards.insert(0, card);
        self.packet.cards.truncate(3);
        self.selected = None;
        self.last = Some(now);
    }

    // An improved question keeps the original visibility, selection and expiry.
    pub(crate) fn refine(&mut self, session: Uuid, id: Uuid, question: String) {
        if self.packet.session == session
            && !self.dismissed.contains(&id)
            && let Some(card) = self.packet.cards.iter_mut().find(|card| card.id == id)
        {
            card.excerpt = question;
        }
    }

    pub fn reject(&mut self, key: &str) {
        if self
            .packet
            .cards
            .iter()
            .any(|card| card.live.as_ref().is_some_and(|live| live.key() == key))
        {
            self.rejected.insert(key.to_owned());
            self.packet
                .cards
                .retain(|card| card.live.as_ref().is_none_or(|live| live.key() != key));
            self.selected = None;
        }
    }

    pub fn remove_work(&mut self, root: &Path, id: Uuid) {
        self.packet.cards.retain(|card| {
            !matches!(&card.live, Some(Live::Answer {root: path, work, ..}) if path == root && *work == id)
        });
    }

    pub fn clear_local(&mut self) {
        *self = Self::default();
    }

    pub fn expire(&mut self, brain: Option<&str>, now: Instant) {
        if Some(self.packet.brain.as_str()) != brain {
            *self = Self::default();
        } else if self
            .last
            .is_some_and(|last| now.duration_since(last) > Duration::from_secs(15))
        {
            // A rejected job can finish long after its working card has expired.
            self.packet.cards.clear();
            self.selected = None;
            self.dismissed.clear();
            self.last = None;
        }
    }

    pub(crate) fn current_for(&self, session: Uuid, now: Instant) -> Option<Card> {
        if self.packet.session != session {
            return None;
        }
        self.current(now).map(|(card, _, _)| card)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejecting_in_flight_work_blocks_an_already_queued_answer() {
        let mut stack = Stack::default();
        let session = Uuid::new_v4();
        let key = "live:ticket:abc".to_string();
        let root = PathBuf::from("/example");
        let card = |live| Card {
            id: Uuid::new_v4(),
            title: "Draft".into(),
            excerpt: "A".into(),
            draft: None,
            live: Some(live),
        };
        stack.push_local(
            session,
            "brain".into(),
            card(Live::Working {
                root: root.clone(),
                key: key.clone(),
            }),
            Instant::now(),
        );
        stack.reject(&key);
        stack.expire(Some("brain"), Instant::now() + Duration::from_secs(30));
        stack.push_local(
            session,
            "brain".into(),
            card(Live::Answer {
                root,
                key,
                work: Uuid::new_v4(),
            }),
            Instant::now(),
        );
        assert!(stack.packet.cards.is_empty());
    }

    #[test]
    fn local_cards_stack_snooze_and_clear_on_switch() {
        let mut stack = Stack::default();
        let now = Instant::now();
        let session = Uuid::new_v4();
        let push = |stack: &mut Stack, now, text: &str| {
            stack.push_local(
                session,
                "sample".into(),
                Card {
                    id: Uuid::new_v4(),
                    title: text.into(),
                    excerpt: text.into(),
                    draft: None,
                    live: None,
                },
                now,
            )
        };
        push(&mut stack, now, "First");
        push(&mut stack, now, "Second");
        assert_eq!(stack.current(now).map(|(_, _, count)| count), Some(2));
        stack.next();
        assert!(
            stack
                .current(now)
                .is_some_and(|(card, _, _)| card.title == "First")
        );
        stack.snooze(now);
        stack.expire(Some("sample"), now + Duration::from_secs(20));
        push(&mut stack, now + Duration::from_secs(25), "Third");
        assert!(stack.current(now + Duration::from_secs(26)).is_none());
        let later = now + Duration::from_secs(301);
        stack.expire(Some("sample"), later);
        push(&mut stack, later, "Fourth");
        assert!(stack.current(later).is_some());
        stack.expire(Some("other"), later);
        assert!(stack.current(later).is_none());
    }
}
