// SPDX-License-Identifier: MIT
//! The contact card: who somebody is and which ways lead to them, signed with their own key.
//!
//! A card is a signed event of the kind `card`. Its position in the chain of the key is the card's number and it names
//! the hash of the card before, so an old card is told from a new one, and two cards with one number are seen.

use std::fmt;

use kernoid_core::log::{Event, EventHash, Hlc};
use kernoid_core::{Sha256Hash, SpaceId, base64url, from_base64url};
use kernoid_crypt::pq::{HybridKeys, HybridVerifyingKey};
use kernoid_crypt::signed::{Signed, device_of};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{DOMAIN, EDITION};

/// The largest card that is read, in bytes. One with a single way has about 7,500.
pub const MAX_CARD: usize = 64 * 1024;

/// Why a card, or a proof made with its key, is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardError {
    /// It is not a card, or not one of this form.
    Form(String),
    /// Its signature is not that of the key it carries.
    Signature,
    /// It is of an edition this program does not know.
    Edition(u32),
    /// It has expired.
    Expired,
    /// What it says cannot be put on a card.
    Content(&'static str),
}

impl fmt::Display for CardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Form(why) => write!(f, "not a contact card: {why}"),
            Self::Signature => write!(f, "the contact card is not signed by the key it carries"),
            Self::Edition(edition) => {
                write!(f, "a contact card of edition {edition}, which this program does not know")
            }
            Self::Expired => write!(f, "the contact card has expired: ask for a new one"),
            Self::Content(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for CardError {}

fn form(why: impl fmt::Display) -> CardError {
    CardError::Form(why.to_string())
}

/// A way to a person: `way` names its kind, the other members belong to the kind. One of a kind this program does not
/// know is kept as it is and never chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Way(pub Map<String, Value>);

impl Way {
    /// The way over an encrypted space (kernoid's KPR 0012) at `relay`, where its owner founds rooms.
    pub fn space(relay: &str) -> Result<Way, CardError> {
        let relay = relay.trim_end_matches('/');
        if !is_safe(relay) {
            return Err(CardError::Content("a relay is reached over https://, or http:// on this machine alone"));
        }
        let Value::Object(way) = json!({ "way": "space", "relay": relay }) else { unreachable!("an object") };
        Ok(Way(way))
    }

    /// Its kind; empty if it has none.
    pub fn kind(&self) -> &str {
        self.0.get("way").and_then(Value::as_str).unwrap_or_default()
    }

    /// The relay of a way over a space; none for every other way, and for an address that is not safe.
    pub fn relay(&self) -> Option<&str> {
        let relay = self.0.get("relay").and_then(Value::as_str)?;
        (self.kind() == "space" && is_safe(relay)).then_some(relay)
    }
}

/// Whether nobody on the way to this address can read along.
pub fn is_safe(address: &str) -> bool {
    let here = |rest: &str| {
        let host = rest.split('/').next().unwrap_or_default();
        let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
        ["127.0.0.1", "localhost", "[::1]"].contains(&name)
    };
    let plain = !address.contains(|c: char| c.is_whitespace() || c.is_control() || c == '#' || c == '@');
    plain
        && (address.strip_prefix("https://").is_some_and(|rest| !rest.is_empty())
            || address.strip_prefix("http://").is_some_and(here))
}

/// What a person puts on their card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    /// `name@domain`. What the card says; nothing here proves that the domain gave the person the name.
    pub address: String,
    /// What the person calls themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The ways to the person, the one they like best first.
    pub ways: Vec<Way>,
    /// When the card expires, in seconds since 1970.
    pub until: u64,
}

/// Whether text can be shown in one line without disguising what stands around it.
pub(crate) fn is_line(text: &str, most: usize) -> bool {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    !text.is_empty() && text.len() <= most && !text.contains(hidden) && text.trim() == text
}

impl Content {
    fn check(&self) -> Result<(), CardError> {
        let parts = self.address.split_once('@');
        let whole = parts.is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty() && !domain.contains('@'));
        if !whole || !is_line(&self.address, 254) || self.address.contains(char::is_whitespace) {
            return Err(CardError::Content("an address is name@domain"));
        }
        if self.name.as_deref().is_some_and(|name| !is_line(name, 200)) {
            return Err(CardError::Content("a name is one line of at most 200 bytes"));
        }
        if self.ways.len() > 32 {
            return Err(CardError::Content("a card has at most 32 ways"));
        }
        Ok(())
    }
}

/// A contact card whose signature holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    key: HybridVerifyingKey,
    signed: Signed,
    content: Content,
}

impl Card {
    /// Signs a new card with the person's `keys`, following the one `before`.
    pub fn issue(keys: &HybridKeys, before: Option<&Card>, content: Content, now_ms: u64) -> Result<Card, CardError> {
        content.check()?;
        if before.is_some_and(|card| card.key != *keys.verifying()) {
            return Err(CardError::Content("the card before is another person's"));
        }
        let wall_ms = before.map_or(now_ms, |card| now_ms.max(card.signed.event().time.wall_ms + 1));
        let time = Hlc { wall_ms, counter: 0, device: device_of(keys.verifying()) };
        let mut payload = serde_json::to_value(&content).map_err(form)?;
        payload["kind"] = "card".into();
        payload["edition"] = EDITION.into();
        let event = Event::new(time, before.map_or(1, |card| card.number() + 1), before.map(Card::id), &payload);
        let signed = Signed::sign(event.map_err(form)?, keys).map_err(form)?;
        Ok(Card { key: keys.verifying().clone(), signed, content })
    }

    /// Reads a card and checks its form and signature – not whether it has expired ([`Card::is_over`]), nor whether it is
    /// the newest ([`crate::contact::Contacts::take`]).
    pub fn read(json: &[u8]) -> Result<Card, CardError> {
        if json.len() > MAX_CARD {
            return Err(form("too large"));
        }
        Self::of(&serde_json::from_slice(json).map_err(form)?)
    }

    /// The same, of a card inside something else.
    pub fn of(value: &Value) -> Result<Card, CardError> {
        let members = value.as_object().ok_or_else(|| form("not an object"))?;
        // Whatever else stood here would not be signed.
        if members.len() != 3 || members.get("type").and_then(Value::as_str) != Some("card") {
            return Err(form("a card has the members type, key and signed"));
        }
        let key = members.get("key").and_then(Value::as_str).and_then(from_base64url).ok_or_else(|| form("no key"))?;
        let key = HybridVerifyingKey(key);
        let signed = members.get("signed").ok_or_else(|| form("not signed"))?;
        let signed = Signed::read(signed.to_string().as_bytes()).map_err(form)?;
        let event = signed.verify(DOMAIN, &key).map_err(|_| CardError::Signature)?;
        if event.kind != "card" {
            return Err(form(format!("a signed {:?}", event.kind)));
        }
        let edition = event.members.get("edition").and_then(Value::as_u64).ok_or_else(|| form("no edition"))?;
        if edition != u64::from(EDITION) {
            return Err(CardError::Edition(edition.try_into().unwrap_or(u32::MAX)));
        }
        let content: Content = event.payload().map_err(form)?;
        content.check()?;
        Ok(Card { key, signed, content })
    }

    /// The card as it is handed on.
    pub fn to_value(&self) -> Value {
        let signed: Value = serde_json::from_slice(&self.signed.to_canonical()).expect("canonical JSON");
        json!({ "type": "card", "key": base64url(&self.key.0), "signed": signed })
    }

    /// What it says.
    pub fn content(&self) -> &Content {
        &self.content
    }

    /// The person's address.
    pub fn address(&self) -> &str {
        &self.content.address
    }

    /// The card's number: 1 for a key's first.
    pub fn number(&self) -> u64 {
        self.signed.event().seq
    }

    /// The hash that names the card.
    pub fn id(&self) -> EventHash {
        self.signed.id()
    }

    /// Whether it names `before` as the card before it.
    pub fn follows(&self, before: &Card) -> bool {
        self.signed.event().prev == Some(before.id())
    }

    /// The hash of the person's key: who they are, whatever their address.
    pub fn person(&self) -> Sha256Hash {
        self.key.id()
    }

    /// The hash of the person's key for two people to compare – all of it, in groups of four.
    pub fn fingerprint(&self) -> String {
        let hex = self.person().hex();
        hex.as_bytes().chunks(4).map(|four| std::str::from_utf8(four).expect("digits")).collect::<Vec<_>>().join(" ")
    }

    /// Whether it has expired at `now`, in seconds since 1970.
    pub fn is_over(&self, now: u64) -> bool {
        self.content.until <= now
    }

    /// Whether `proof` says, with this card's key, that `device` is the person's in `room` ([`belongs`]).
    pub fn vouches(&self, proof: &Value, room: &SpaceId, device: &str) -> bool {
        let Ok(proof) = Signed::read(proof.to_string().as_bytes()) else { return false };
        let Ok(event) = proof.verify(DOMAIN, &self.key) else { return false };
        let says = |member: &str, what: &str| event.members.get(member).and_then(Value::as_str) == Some(what);
        event.kind == "belongs" && says("room", room.as_str()) && says("device", device)
    }
}

/// A person's proof that `device` – the hash of its key, 64 hexadecimal digits – is theirs in `room`. It is worth nothing
/// in another room or for another device. It stands alone: it is not one of the chain of cards.
pub fn belongs(keys: &HybridKeys, room: &SpaceId, device: &str, now_ms: u64) -> Result<Value, CardError> {
    let time = Hlc { wall_ms: now_ms, counter: 0, device: device_of(keys.verifying()) };
    let payload = json!({ "kind": "belongs", "room": room, "device": device });
    let signed = Signed::sign(Event::new(time, 1, None, &payload).map_err(form)?, keys).map_err(form)?;
    serde_json::from_slice(&signed.to_canonical()).map_err(form)
}
