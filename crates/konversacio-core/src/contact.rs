// SPDX-License-Identifier: MIT
//! The contacts of a device – the newest card of each person it knows – and the way two people have in common.

use std::fmt;

use kernoid_core::Sha256Hash;
use serde_json::Value;

use crate::card::{Card, CardError};
use crate::room::Sort;

/// What became of a card that was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// Of a person not known before.
    New,
    /// A newer one of a person known already.
    Newer,
    /// The one known already.
    Same,
    /// Of the same address with another key, because the person at this device said so.
    Replaced,
}

/// Why a card was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The card itself.
    Card(CardError),
    /// A newer one is known: number `known`, this is `found`.
    Older {
        /// The number of the card known.
        known: u64,
        /// The number of the one refused.
        found: u64,
    },
    /// Another card with the same number is known, or this one does not follow the one known: the key signed two
    /// histories.
    Forked,
    /// The address is known with another key. Somebody else, or a person who lost theirs: ask them another way.
    OtherKey,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Card(error) => error.fmt(f),
            Self::Older { known, found } => write!(f, "card {found} is older than card {known}, which is known"),
            Self::Forked => write!(f, "this card contradicts the one known: its key signed two histories"),
            Self::OtherKey => write!(f, "this address is known with another key: ask the person in another way"),
        }
    }
}

impl std::error::Error for Refused {}

/// The people a device knows.
#[derive(Debug, Clone, Default)]
pub struct Contacts(Vec<Card>);

impl Contacts {
    /// Reads what [`Contacts::to_value`] wrote.
    pub fn of(value: &Value) -> Result<Contacts, CardError> {
        let cards = value.as_array().ok_or_else(|| CardError::Form("not a list".into()))?;
        cards.iter().map(Card::of).collect::<Result<_, _>>().map(Contacts)
    }

    /// The contacts to be kept.
    pub fn to_value(&self) -> Value {
        self.0.iter().map(Card::to_value).collect()
    }

    /// All of them.
    pub fn iter(&self) -> impl Iterator<Item = &Card> {
        self.0.iter()
    }

    /// The card of an address.
    pub fn at(&self, address: &str) -> Option<&Card> {
        self.0.iter().find(|card| card.address() == address)
    }

    /// The card of a key.
    pub fn person(&self, person: &Sha256Hash) -> Option<&Card> {
        self.0.iter().find(|card| card.person() == *person)
    }

    /// Takes a card at `now`, in seconds since 1970. Another key for an address known is refused, unless the person at
    /// this device said that it is right (`replace`).
    pub fn take(&mut self, card: Card, now: u64, replace: bool) -> Result<Taken, Refused> {
        if card.is_over(now) {
            return Err(Refused::Card(CardError::Expired));
        }
        let other = |known: &Card| known.address() == card.address() && known.person() != card.person();
        let others = self.0.iter().any(other);
        if others && !replace {
            return Err(Refused::OtherKey);
        }
        let mut taken = if others { Taken::Replaced } else { Taken::New };
        if let Some(known) = self.person(&card.person()) {
            if card.id() == known.id() {
                return Ok(Taken::Same);
            }
            if card.number() < known.number() {
                return Err(Refused::Older { known: known.number(), found: card.number() });
            }
            // Of cards in between nobody need have heard; of the next one, it is known what it has to name.
            let follows = card.number() > known.number() + 1 || card.follows(known);
            if card.number() == known.number() || !follows {
                return Err(Refused::Forked);
            }
            if !others {
                taken = Taken::Newer;
            }
        }
        self.0.retain(|known| known.person() != card.person() && known.address() != card.address());
        self.0.push(card);
        Ok(taken)
    }
}

/// Two people have no way in common that keeps what the room promises. It is said, never worked around.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoWay {
    /// What the room is.
    pub sort: Sort,
    /// The kinds of ways the other one has.
    pub theirs: Vec<String>,
}

impl fmt::Display for NoWay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let theirs = if self.theirs.is_empty() { "none".to_owned() } else { self.theirs.join(", ") };
        write!(f, "no way in common that is safe enough for a {} room; theirs: {theirs}", self.sort)
    }
}

impl std::error::Error for NoWay {}

/// Whether what is said in a room of this sort is encrypted all the way over a way of this kind, among all in the room.
/// In edition 0 only a space does that.
fn suits(sort: &Sort, way: &str) -> bool {
    matches!(sort, Sort::Team) && way == "space"
}

/// The relay for a room of `sort` that `mine` founds and `theirs` is to come into: the first of mine, if they can use
/// spaces at all. They need nothing at my relay: it serves whoever is in the room.
pub fn agree<'a>(sort: &Sort, mine: &'a Card, theirs: &Card) -> Result<&'a str, NoWay> {
    let ways = &theirs.content().ways;
    let no_way = || NoWay { sort: sort.clone(), theirs: ways.iter().map(|way| way.kind().to_owned()).collect() };
    if !ways.iter().any(|way| suits(sort, way.kind())) {
        return Err(no_way());
    }
    mine.content().ways.iter().filter(|way| suits(sort, way.kind())).find_map(|way| way.relay()).ok_or_else(no_way)
}
