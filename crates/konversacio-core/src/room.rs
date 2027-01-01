// SPDX-License-Identifier: MIT
//! The events of a room and what they add up to.
//!
//! Every device computes the room from the signed events it holds, in the same order everywhere: by their time, then by
//! their hash. An event that arrives late takes its place among the others, one that arrives twice is one.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use kernoid_core::log::EventHash;
use kernoid_core::{Sha256Hash, SpaceId};
use kernoid_crypt::signed::Signed;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EDITION;
use crate::card::{Card, is_line};
use crate::contact::Contacts;

/// What kind of room it is, and with that what it promises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Sort {
    /// People who work together. End-to-end encrypted; the server may know who is in it.
    Team,
    /// One this program does not know, and does not write in.
    Other(String),
}

impl From<String> for Sort {
    fn from(name: String) -> Self {
        if name == "team" { Self::Team } else { Self::Other(name) }
    }
}

impl From<Sort> for String {
    fn from(sort: Sort) -> Self {
        sort.to_string()
    }
}

impl fmt::Display for Sort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Team => "team",
            Self::Other(name) => name,
        })
    }
}

/// The payload of an event, by its `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Payload {
    /// The first event of the device that founded the room, and of no other.
    Room {
        /// The edition all in the room follow.
        edition: u32,
        /// What kind of room it is.
        sort: Sort,
        /// What it is called.
        name: String,
    },
    /// Who writes from this device: each device says it before anything else.
    Member {
        /// The person's contact card.
        card: Value,
        /// [`crate::card::belongs`], with the card's key.
        proof: Value,
        /// Another device of the same person, if it is not the one that writes: it does not have the person's key.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
    },
    /// Something said.
    Message {
        /// What.
        text: String,
        /// The event it answers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply: Option<EventHash>,
    },
    /// A sign at a message.
    Reaction {
        /// The event it is at.
        to: EventHash,
        /// The sign, mostly an emoji.
        text: String,
        /// Whether it is taken back.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        off: bool,
    },
    /// A file, whose bytes the room's server keeps encrypted.
    File {
        /// Its name.
        name: String,
        /// Its media type, as its sender says.
        media: String,
        /// Its size in bytes.
        size: u64,
        /// Its parts, in order.
        parts: Vec<Sha256Hash>,
        /// What a program shows that does not know files.
        text: String,
    },
}

/// How far ahead of a device's clock an event may be dated, in milliseconds: a day. What is dated later is held back until its
/// time is no further ahead than that.
pub const AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

/// The longest sign of a reaction, in bytes.
pub const MAX_SIGN: usize = 64;

/// Whether a sign can be set at a message: one short line.
pub fn is_sign(text: &str) -> bool {
    is_line(text, MAX_SIGN)
}

/// Whether a room or a file can be called this: one line of at most 200 bytes.
pub fn is_name(text: &str) -> bool {
    is_line(text, 200)
}

/// Who somebody is, as far as this device can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The person at this device.
    Me,
    /// The key is that of a contact.
    Contact,
    /// The card is whole, but nobody here knows its key: the address is no more than what they say.
    Unknown,
    /// A contact has this address with another key: somebody else, or a contact who lost their key.
    OtherKey,
    /// The device has not proved whose it is.
    Unconfirmed,
    /// Came in with an invitation that was made for somebody else, or that no longer holds.
    NotInvited,
}

/// A device in the room and the person it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// The newest card the device showed; none if it proved nothing.
    pub card: Option<Card>,
    /// Who that is.
    pub standing: Standing,
}

/// Whether one can write in a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Yes.
    Open,
    /// The room's first event has not arrived.
    Unopened,
    /// The founder signed two different first events: what others see is not what this device sees.
    Disputed,
    /// An administrator did what only the founder may, or somebody manages the room who was never appointed: it stands
    /// still until the founder has settled it.
    Usurped,
    /// The founder was put out of the room or lost their rights in it: nobody can settle anything here any more.
    Founderless,
    /// It follows an edition this program does not know.
    Edition(u32),
    /// It is of a kind this program does not know.
    Sort(String),
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => write!(f, "open"),
            Self::Unopened => write!(f, "the room's first event has not arrived"),
            Self::Disputed => write!(f, "the founder signed two different beginnings of this room"),
            Self::Usurped => {
                write!(f, "stopped: somebody did what only the founder may, and the founder has to settle it")
            }
            Self::Founderless => write!(f, "ended: the founder was put out of this room, begin a new one"),
            Self::Edition(edition) => write!(f, "the room follows edition {edition}, which this program does not know"),
            Self::Sort(sort) => write!(f, "a room of the kind {sort:?}, which this program does not know"),
        }
    }
}

/// What a message is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// Text.
    Text(String),
    /// A file.
    File {
        /// Its name – somebody else's words, not a path to write to.
        name: String,
        /// Its media type, as its sender says.
        media: String,
        /// Its size in bytes, as its sender says.
        size: u64,
        /// Its parts.
        parts: Vec<Sha256Hash>,
    },
    /// Of a kind this program does not know, or not of that kind's form.
    Other {
        /// The kind.
        kind: String,
        /// What its sender wrote for such programs.
        text: Option<String>,
    },
}

/// A message in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Its event.
    pub id: EventHash,
    /// The device that wrote it.
    pub device: String,
    /// When, by that device's clock, in milliseconds since 1970.
    pub wall_ms: u64,
    /// What it says.
    pub body: Body,
    /// The event it answers, and whether that one is here.
    pub reply: Option<(EventHash, bool)>,
    /// The signs at it, and the devices that set them.
    pub reactions: BTreeMap<String, BTreeSet<String>>,
}

/// What a device knows apart from the events.
#[derive(Debug)]
pub struct Known<'a> {
    /// The room.
    pub room: &'a SpaceId,
    /// The device that founded it.
    pub founder: &'a str,
    /// The key of the person at this device; none if it waits for the person's other device to say whose it is.
    pub me: Option<Sha256Hash>,
    /// Every device that is or was in the room's list of members, and whose the list says it is.
    pub persons: &'a BTreeMap<String, String>,
    /// The people known here.
    pub contacts: &'a Contacts,
    /// The devices that came in with an invitation from here, and the person it was made for; none if that one was
    /// removed after it was made.
    pub invited: &'a BTreeMap<String, Option<Sha256Hash>>,
}

/// A room as a device sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// What it is called; empty until it is opened.
    pub name: String,
    /// Whether one can write.
    pub state: State,
    /// Every device that wrote, or that another one of its person spoke for.
    pub members: BTreeMap<String, Member>,
    /// What was said, in order.
    pub messages: Vec<Message>,
}

impl Room {
    /// The room of these events, whose signatures have been verified.
    pub fn of(events: &[Signed], known: &Known<'_>) -> Room {
        let events: BTreeMap<_, _> =
            events.iter().map(|event| ((event.event().time.clone(), event.id()), event)).collect();
        let mut room =
            Room { name: String::new(), state: State::Unopened, members: BTreeMap::new(), messages: Vec::new() };
        // The device's own signs and who set which when, so that a reaction may come before its message.
        let mut signs: BTreeMap<(EventHash, String, String), bool> = BTreeMap::new();
        for ((time, id), signed) in &events {
            let event = signed.event();
            if event.kind.starts_with("kernoid_") {
                continue;
            }
            let device = event.device().to_string();
            let unconfirmed = Member { card: None, standing: Standing::Unconfirmed };
            room.members.entry(device.clone()).or_insert(unconfirmed);
            let mut reply = None;
            let body = match event.payload::<Payload>() {
                Ok(Payload::Room { edition, sort, name }) => {
                    if device == known.founder && event.seq == 1 {
                        room.begin(edition, sort, name);
                    }
                    continue;
                }
                Ok(Payload::Member { card, proof, device: other }) => {
                    let about = other.unwrap_or_else(|| device.clone());
                    // A device speaks for itself and for others of the same person, as the list of members has it.
                    let person = known.persons.get(&device);
                    if about == device || (person.is_some() && person == known.persons.get(&about)) {
                        room.show(&about, &card, &proof, known);
                    }
                    continue;
                }
                Ok(Payload::Reaction { to, text, off }) => {
                    if is_sign(&text) {
                        signs.insert((to, text, device), off);
                    }
                    continue;
                }
                Ok(Payload::Message { text, reply: to }) => {
                    reply = to;
                    Body::Text(text)
                }
                Ok(Payload::File { name, media, size, parts, .. }) if is_name(&name) => {
                    Body::File { name, media, size, parts }
                }
                _ => {
                    let text = event.members.get("text").and_then(Value::as_str).map(str::to_owned);
                    Body::Other { kind: event.kind.clone(), text }
                }
            };
            let reply = reply.map(|to| (to, false));
            let reactions = BTreeMap::new();
            room.messages.push(Message { id: *id, device, wall_ms: time.wall_ms, body, reply, reactions });
        }
        let places: BTreeMap<EventHash, usize> = room.messages.iter().enumerate().map(|(at, m)| (m.id, at)).collect();
        for message in &mut room.messages {
            if let Some((to, here)) = &mut message.reply {
                *here = places.contains_key(to);
            }
        }
        for ((to, text, device), off) in signs {
            if let (Some(at), false) = (places.get(&to), off) {
                room.messages[*at].reactions.entry(text).or_default().insert(device);
            }
        }
        room
    }

    fn begin(&mut self, edition: u32, sort: Sort, name: String) {
        self.state = match (&self.state, sort) {
            (State::Unopened, _) if edition != EDITION => State::Edition(edition),
            (State::Unopened, Sort::Other(sort)) => State::Sort(sort),
            (State::Unopened, Sort::Team) => State::Open,
            // Two events with one place in the chain; the same one twice is one event.
            _ => State::Disputed,
        };
        if is_name(&name) && self.state != State::Disputed {
            self.name = name;
        }
    }

    fn show(&mut self, device: &str, card: &Value, proof: &Value, known: &Known<'_>) {
        let Ok(card) = Card::of(card) else { return };
        if !card.vouches(proof, known.room, device) {
            return;
        }
        let before = self.members.get(device).and_then(|member| member.card.as_ref());
        // A device stays its person's.
        if before.is_some_and(|before| before.person() != card.person() || before.number() >= card.number()) {
            return;
        }
        let person = card.person();
        let standing = if Some(person) == known.me {
            Standing::Me
        } else if known.invited.get(device).is_some_and(|invited| *invited != Some(person)) {
            Standing::NotInvited
        } else if known.contacts.at(card.address()).is_some_and(|contact| contact.person() != person) {
            Standing::OtherKey
        } else if known.contacts.person(&person).is_some() {
            Standing::Contact
        } else {
            Standing::Unknown
        };
        self.members.insert(device.to_owned(), Member { card: Some(card), standing });
    }
}
