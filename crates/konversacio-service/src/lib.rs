// SPDX-License-Identifier: MIT
//! Everything a person does with konversacio on one device: their card, their contacts and their rooms, over
//! end-to-end encrypted spaces ([`kernoid_spaces`]). An interface calls [`Device`] and shows what it answers.
//!
//! What is written without a network waits on the device; [`Device::sync`] sends it and fetches what others wrote.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kernoid_blob::{BlobError, FolderBlobs};
use kernoid_core::log::{ChainProblem, DeviceId, EventHash};
use kernoid_core::{Sha256Hash, SpaceId, base64url, from_base64url, random};
use kernoid_crypt::RecoveryCode;
use kernoid_crypt::pq::HybridKeys;
use kernoid_crypt::stream::{DeviceKeyId, Permission, PersonId, Roster, RosterRecord};
use kernoid_spaces::SyncError;
use kernoid_spaces::store::{Backend as _, Store, StoreError};
use kernoid_spaces::streams::{Inviting, Streams, StreamsReport, invitation_id};
use kernoid_spaces::transport::{Transport, default_transport};
use konversacio_core::DOMAIN;
use konversacio_core::card::{Card, CardError, Content, Way, belongs, is_safe};
use konversacio_core::contact::{Contacts, NoWay, Refused, Taken, agree};
use konversacio_core::rights::Rights;
use konversacio_core::room::{AHEAD_MS, Body, Known, Payload, Room, Sort, Standing, State, is_name, is_sign};

/// How long a card is good for, in seconds: a year.
const CARD_LASTS: u64 = 365 * 24 * 60 * 60;

/// Why something was not done.
#[derive(Debug)]
pub enum Error {
    /// The spaces: the relay, the store or the encryption.
    Spaces(SyncError),
    /// A contact card.
    Card(CardError),
    /// A card that was not taken.
    Refused(Refused),
    /// There is no way to somebody that is safe enough.
    NoWay(NoWay),
    /// The room cannot be written in.
    Room(State),
    /// This device was removed from the room; it keeps what it had.
    Removed,
    /// Somebody is in the room with another person's invitation: remove them first.
    Stranger(String),
    /// What was asked does not fit.
    State(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spaces(error) => error.fmt(f),
            Self::Card(error) => error.fmt(f),
            Self::Refused(error) => error.fmt(f),
            Self::NoWay(error) => error.fmt(f),
            Self::Room(state) => write!(f, "cannot write here: {state}"),
            Self::Removed => write!(f, "this device was removed from the room; it keeps what it had"),
            Self::Stranger(who) => {
                write!(
                    f,
                    "{who} came in with an invitation that was not theirs or no longer holds: remove them before writing on"
                )
            }
            Self::State(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<SyncError> for Error {
    fn from(error: SyncError) -> Self {
        if Streams::<Store>::is_removed(&error) { Self::Removed } else { Self::Spaces(error) }
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Spaces(error.into())
    }
}

impl From<BlobError> for Error {
    fn from(error: BlobError) -> Self {
        Self::Spaces(error.into())
    }
}

impl From<CardError> for Error {
    fn from(error: CardError) -> Self {
        Self::Card(error)
    }
}

impl From<Refused> for Error {
    fn from(error: Refused) -> Self {
        Self::Refused(error)
    }
}

impl From<NoWay> for Error {
    fn from(error: NoWay) -> Self {
        Self::NoWay(error)
    }
}

fn state(why: impl Into<String>) -> Error {
    Error::State(why.into())
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis().try_into().unwrap_or(u64::MAX)
}

/// What one device wrote that is not shown yet: it is dated more than a day ahead, mostly by a clock that was wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBack {
    /// The device, by its hash.
    pub device: String,
    /// How many events.
    pub events: usize,
    /// When the last of them will be shown, in milliseconds since 1970.
    pub until_ms: u64,
}

/// Devices that ask to come into a room with the same invitation or link from here ([`Device::asking`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    /// The address of the contact the invitation is for; none for a link, which is for a device of the person at this one.
    pub address: Option<String>,
    /// How many: only one of them can be the right one.
    pub devices: usize,
}

/// A person's konversacio on one device.
#[derive(Debug)]
pub struct Device {
    streams: Streams,
}

impl Device {
    /// The device whose data is in `folder`, which is made if it is not there. The data is not encrypted on the disk.
    pub fn open(folder: &Path) -> Result<Device, Error> {
        Self::with_transport(folder, default_transport())
    }

    /// The same, reaching relays through `transport`.
    pub fn with_transport(folder: &Path, transport: Arc<dyn Transport>) -> Result<Device, Error> {
        std::fs::create_dir_all(folder).map_err(|e| state(format!("{}: {e}", folder.display())))?;
        let store = Store::open(&folder.join("device.db"))?;
        let device = match store.setting(None, "device")? {
            Some(name) => name,
            None => {
                let name = format!("d-{}", Sha256Hash(random()).hex().split_at(16).0);
                store.set_setting(None, "device", &name)?;
                name
            }
        };
        let device: DeviceId = device.parse().map_err(|e| state(format!("the device's name: {e}")))?;
        let blobs = Arc::new(FolderBlobs::open(&folder.join("files"))?);
        Ok(Device { streams: Streams::with_transport(DOMAIN, device, store, transport).with_blobs(blobs) })
    }

    /// Keeps what is written here until the next [`Device::sync`]: writing then waits for no network.
    pub fn sending_at_sync(self) -> Device {
        Device { streams: self.streams.sending_at_sync() }
    }

    /// The spaces below, for what this crate does not do.
    pub fn streams(&mut self) -> &mut Streams {
        &mut self.streams
    }

    fn setting(&self, space: Option<&SpaceId>, key: &str) -> Result<Option<serde_json::Value>, Error> {
        let Some(text) = self.streams.store().setting(space, key)? else { return Ok(None) };
        serde_json::from_str(&text).map(Some).map_err(|e| state(format!("the setting {key}: {e}")))
    }

    fn set(&self, space: Option<&SpaceId>, key: &str, value: &serde_json::Value) -> Result<(), Error> {
        Ok(self.streams.store().set_setting(space, key, &value.to_string())?)
    }

    fn keys(&self) -> Result<HybridKeys, Error> {
        let Some(seed) = self.streams.store().setting(None, "seed")? else {
            self.card()?;
            return Err(state("this device does not have your key: do this on the one where you made your card"));
        };
        let seed = from_base64url(&seed).and_then(|seed| seed.try_into().ok());
        Ok(HybridKeys::from_seed(DOMAIN, seed.ok_or_else(|| state("the person's key is damaged"))?))
    }

    /// Signs a card for the person at this device – the first time with a new key, then as the next of that key.
    pub fn issue(&mut self, address: &str, name: Option<&str>, relay: Option<&str>) -> Result<Card, Error> {
        let ways = relay.map(Way::space).transpose()?.into_iter().collect();
        let until = now_ms() / 1000 + CARD_LASTS;
        let content = Content { address: address.to_owned(), name: name.map(str::to_owned), ways, until };
        let before = self.setting(None, "card")?.map(|card| Card::of(&card)).transpose()?;
        let keys = if before.is_some() { self.keys()? } else { HybridKeys::generate(DOMAIN) };
        let card = Card::issue(&keys, before.as_ref(), content, now_ms())?;
        if before.is_none() {
            self.streams.store().set_setting(None, "seed", &base64url(&keys.seed()))?;
        }
        self.set(None, "card", &card.to_value())?;
        for room in self.streams.spaces()? {
            // Whoever is in a room sees the new card there; a room that cannot be written in stays as it is.
            if let Err(error) = self.introduce(&room, &card).and_then(|()| self.vouch(&room, &card))
                && !matches!(error, Error::Removed | Error::Spaces(_))
            {
                return Err(error);
            }
        }
        Ok(card)
    }

    /// The card of the person at this device.
    pub fn card(&self) -> Result<Card, Error> {
        self.own()?.ok_or_else(|| {
            state("there is no card here: make one – or, if another device of yours linked this one, synchronise that one, then this")
        })
    }

    fn own(&self) -> Result<Option<Card>, Error> {
        Ok(self.setting(None, "card")?.map(|card| Card::of(&card)).transpose()?)
    }

    /// The people this device knows.
    pub fn contacts(&self) -> Result<Contacts, Error> {
        Ok(self.setting(None, "contacts")?.map(|contacts| Contacts::of(&contacts)).transpose()?.unwrap_or_default())
    }

    /// Takes somebody's card. `replace` says that the person at this device asked them about their new key.
    pub fn take(&mut self, card: Card, replace: bool) -> Result<Taken, Error> {
        if card.person() == self.card()?.person() {
            return Err(state("this is your own card"));
        }
        let mut contacts = self.contacts()?;
        let taken = contacts.take(card, now_ms() / 1000, replace)?;
        self.set(None, "contacts", &contacts.to_value())?;
        Ok(taken)
    }

    /// Founds a room at the relay on the person's own card; `key` is an account's there, if the relay asks for one.
    ///
    /// With the room comes a code that brings the founder back when their device is lost ([`Device::recover`]). Whoever has
    /// it can read and manage the room, and it is not kept here: it belongs on paper.
    pub fn found(&mut self, name: &str, key: Option<&str>) -> Result<(SpaceId, RecoveryCode), Error> {
        if !is_name(name) {
            return Err(state("a room's name is one line of at most 200 bytes"));
        }
        let card = self.card()?;
        self.keys()?;
        let relay = agree(&Sort::Team, &card, &card)?;
        // No names: the relay could read them.
        let (room, code) = self.streams.found(relay, key, None, None)?;
        let stream = self.streams.space_stream(&room)?;
        let payload = Payload::Room { edition: konversacio_core::EDITION, sort: Sort::Team, name: name.to_owned() };
        self.streams.write_signed(&room, &stream, &payload)?;
        self.introduce(&room, &card)?;
        Ok((room, code))
    }

    /// Brings the founder back into their room on this device, at the relay on their own card. The device that was lost is still
    /// in the room: [`Device::remove`] takes its hash.
    pub fn recover(&mut self, room: &SpaceId, code: &RecoveryCode) -> Result<StreamsReport, Error> {
        let card = self.card()?;
        self.keys()?;
        let relay = agree(&Sort::Team, &card, &card)?;
        self.streams.recover(relay, room, code, None)?;
        // A new device of the space, also where an old one had introduced itself.
        self.introduce(room, &card)?;
        self.sync(room)
    }

    /// Says in a room whose this device is.
    fn introduce(&mut self, room: &SpaceId, card: &Card) -> Result<(), Error> {
        let device = self.streams.device_id(room)?.hex();
        let proof = belongs(&self.keys()?, room, &device, now_ms())?;
        let stream = self.streams.space_stream(room)?;
        self.streams.write_signed(room, &stream, &Payload::Member { card: card.to_value(), proof, device: None })?;
        self.set(Some(room), "introduced", &true.into())
    }

    /// The person's other devices in a room, and the card each has there.
    fn others(&self, room: &SpaceId) -> Result<Vec<(DeviceKeyId, Option<Card>)>, Error> {
        let (me, here) = (self.streams.person(room)?, self.streams.device_id(room)?);
        let roster = self.streams.roster(room)?;
        let others: Vec<_> =
            roster.devices_of(&me).filter(|other| other.id != here && !is_recovery(&other.device)).collect();
        if others.is_empty() {
            return Ok(Vec::new());
        }
        let seen = self.room(room)?;
        let card = |id: DeviceKeyId| seen.members.get(&id.hex()).and_then(|member| member.card.clone());
        Ok(others.iter().map(|other| (other.id, card(other.id))).collect())
    }

    /// Says whose another device of the person is, which cannot prove it itself: the key is here alone.
    fn speak_for(&mut self, room: &SpaceId, card: &Card, other: DeviceKeyId) -> Result<(), Error> {
        let other = other.hex();
        let proof = belongs(&self.keys()?, room, &other, now_ms())?;
        let stream = self.streams.space_stream(room)?;
        let says = Payload::Member { card: card.to_value(), proof, device: Some(other) };
        self.streams.write_signed(room, &stream, &says)?;
        Ok(())
    }

    /// Shows a newer card for the person's other devices, too.
    fn vouch(&mut self, room: &SpaceId, card: &Card) -> Result<(), Error> {
        for (other, shown) in self.others(room)? {
            let speaks = match shown {
                // One with another key is a device the person lost, or the one they came back from.
                Some(shown) => shown.person() == card.person() && shown.number() < card.number(),
                None => self.is_confirmed(room, &other)?,
            };
            if speaks {
                self.speak_for(room, card, other)?;
            }
        }
        Ok(())
    }

    /// The invitations and links from here with which somebody was let in by [`Device::confirm`], and the number of each.
    fn confirmed(&self, room: &SpaceId) -> Result<BTreeMap<String, String>, Error> {
        let Some(value) = self.setting(Some(room), "confirmed")? else { return Ok(BTreeMap::new()) };
        serde_json::from_value(value).map_err(|e| state(format!("who was confirmed: {e}")))
    }

    /// Whether a device in the room came in from here with a number that the person typed.
    fn is_confirmed(&self, room: &SpaceId, device: &DeviceKeyId) -> Result<bool, Error> {
        let confirmed = self.confirmed(room)?;
        Ok(self.streams.came_with(room, device)?.is_some_and(|id| confirmed.contains_key(&id.hex())))
    }

    /// The devices in the room as the person at this one's that nobody here said are theirs: another device of theirs let them in.
    pub fn unconfirmed(&self, room: &SpaceId) -> Result<Vec<DeviceKeyId>, Error> {
        if self.streams.store().setting(None, "seed")?.is_none() {
            return Ok(Vec::new());
        }
        Ok(self.others(room)?.into_iter().filter(|(_, card)| card.is_none()).map(|(other, _)| other).collect())
    }

    /// The number this device asked to come into a room with, while it waits: whoever invited it types it
    /// ([`Device::confirm`]). None once it is in.
    pub fn number(&self, room: &SpaceId) -> Result<Option<String>, Error> {
        Ok(self.streams.asked_with(room)?.map(|request| number(&request)))
    }

    /// Whether this device does not know yet whose it is: the one that linked it has not said so.
    pub fn is_unconfirmed(&self) -> Result<bool, Error> {
        Ok(self.own()?.is_none())
    }

    /// Who asked to come in with an invitation or a link from here, as of the last synchronisation. Nobody is let in before
    /// [`Device::confirm`], and until then they read nothing.
    pub fn asking(&self, room: &SpaceId) -> Result<Vec<Asking>, Error> {
        let (asking, made, contacts) = (self.asked(room)?, self.invitations(room)?, self.contacts()?);
        let address = |person: &Sha256Hash| {
            let contact = contacts.iter().find(|card| card.person() == *person);
            contact.map_or_else(|| person.hex(), |card| card.address().to_owned())
        };
        let tell = |(id, devices)| Asking { address: made.get(&id).map(|(person, _)| address(person)), devices };
        Ok(asking.into_iter().map(tell).collect())
    }

    /// The invitations somebody asks with, and how many do.
    fn asked(&self, room: &SpaceId) -> Result<BTreeMap<String, usize>, Error> {
        let Some(value) = self.setting(Some(room), "asking")? else { return Ok(BTreeMap::new()) };
        serde_json::from_value(value).map_err(|e| state(format!("who asks: {e}")))
    }

    /// Lets in the device with this number, which asks with an invitation or a link from here, and no other. The number is read from
    /// that device and comes over a way in which the two people recognise each other, not with the invitation. With a link the
    /// device is this person's from then on. After a break the next synchronisation goes on with it.
    pub fn confirm(&mut self, room: &SpaceId, typed: &str) -> Result<(), Error> {
        self.keys()?;
        let typed: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
        let report = self.sync(room)?;
        let asks = report.asking.iter().find(|asks| number(&asks.request).replace(' ', "") == typed);
        let mut confirmed = self.confirmed(room)?;
        let invitation = if let Some(asks) = asks {
            self.writable(room)?;
            let id = asks.invitation.hex();
            if self.invitations(room)?.contains_key(&id) {
                self.managing(room)?;
            }
            // First of all: whatever breaks off then, a device that is in is known to be the right one.
            confirmed.insert(id.clone(), typed);
            self.set(Some(room), "confirmed", &serde_json::to_value(confirmed).expect("JSON"))?;
            self.streams.let_in(room, &asks.invitation, &asks.request)?;
            let mut asking = self.asked(room)?;
            asking.remove(&id);
            self.set(Some(room), "asking", &serde_json::to_value(asking).expect("JSON"))?;
            self.sync(room)?;
            id
        } else {
            let before = confirmed.into_iter().find(|(_, number)| *number == typed).map(|(id, _)| id);
            before.ok_or_else(|| {
                state("nobody who asks has this number: if somebody asks all the same, it is not who you think")
            })?
        };
        for device in self.streams.roster(room)?.added_by(&self.streams.device_id(room)?) {
            if self.streams.came_with(room, &device)?.is_some_and(|id| id.hex() == invitation) {
                return Ok(());
            }
        }
        Err(state("confirmed, but the room did not take them in: they have to ask with a new invitation"))
    }

    /// On a device without the person's key: takes the card that the one with the key showed for it.
    fn adopt(&mut self, room: &SpaceId) -> Result<(), Error> {
        let (seen, here) = (self.room(room)?, self.streams.device_id(room)?.hex());
        let Some(card) = seen.members.get(&here).and_then(|member| member.card.as_ref()) else { return Ok(()) };
        match self.own()? {
            Some(own) if own.person() != card.person() => {
                Err(state("this device belongs to somebody else than whoever linked it to this room"))
            }
            Some(own) if own.number() >= card.number() => Ok(()),
            _ => self.set(None, "card", &card.to_value()),
        }
    }

    /// A link for another device of the same person, good once and for a day: [`Device::join`] takes it on a device that has no
    /// card. It lets nobody in by itself: [`Device::confirm`] does.
    pub fn link(&mut self, room: &SpaceId) -> Result<String, Error> {
        self.writable(room)?;
        self.keys()?;
        // It may write and not manage, also if this one may: a device that is lost does less harm.
        self.invitation(room, false)
    }

    /// An invitation that asks before it lets somebody in, who may write then.
    fn invitation(&self, room: &SpaceId, new_person: bool) -> Result<String, Error> {
        let permissions = vec![Permission::Write];
        Ok(self.streams.invite_as(room, &Inviting { new_person, permissions, asks: true, ..Inviting::default() })?)
    }

    /// An invitation for a contact, good once and for a day. Whoever has it can ask to come in, and nobody is let in before
    /// [`Device::confirm`]. If it was somebody else all the same, [`Device::room`] says so by their card.
    pub fn invite(&mut self, room: &SpaceId, address: &str) -> Result<String, Error> {
        self.writable(room)?;
        self.managing(room)?;
        let contacts = self.contacts()?;
        let contact = contacts.at(address).ok_or_else(|| state(format!("{address} is not among the contacts")))?;
        if contact.is_over(now_ms() / 1000) {
            return Err(CardError::Expired.into());
        }
        agree(&Sort::Team, &self.card()?, contact)?;
        let text = self.invitation(room, true)?;
        let id = invitation_id(&text).ok_or_else(|| state("the invitation cannot be read"))?;
        let mut made = self.invitations(room)?;
        made.insert(id.hex(), (contact.person(), self.streams.roster(room)?.records().len()));
        self.set(Some(room), "invitations", &serde_json::to_value(made).expect("JSON"))?;
        Ok(text)
    }

    /// The invitations made here: whom each is for, and how long the list of members was then.
    fn invitations(&self, room: &SpaceId) -> Result<BTreeMap<String, (Sha256Hash, usize)>, Error> {
        let Some(value) = self.setting(Some(room), "invitations")? else { return Ok(BTreeMap::new()) };
        serde_json::from_value(value).map_err(|e| state(format!("the invitations: {e}")))
    }

    /// The devices that came in with an invitation from here and whom it was for; none if that one was removed after it was
    /// made, by whomever. The list of members says who came, so it holds whatever became of the synchronisation that let them in.
    fn came(&self, room: &SpaceId, roster: &Roster) -> Result<BTreeMap<String, Option<Sha256Hash>>, Error> {
        let mut came = self.came_before(room)?;
        let made = self.invitations(room)?;
        if made.is_empty() {
            return Ok(came);
        }
        for device in roster.added_by(&self.streams.device_id(room)?) {
            if came.contains_key(&device.hex()) {
                continue;
            }
            let with = self.streams.came_with(room, &device)?.map(|id| id.hex());
            let Some((person, since)) = with.and_then(|id| made.get(&id)) else { continue };
            let adds = |record: &RosterRecord| record.add_devices.iter().any(|added| added.id == device);
            let until = roster.records().iter().position(adds).unwrap_or(roster.records().len());
            let seen = self.see(room, roster, &BTreeMap::new())?;
            let gone = persons_removed(roster, &seen, *since..until).contains(person);
            came.insert(device.hex(), (!gone).then_some(*person));
        }
        Ok(came)
    }

    /// What was noted of it: it stays known of those who are no longer in the room.
    fn came_before(&self, room: &SpaceId) -> Result<BTreeMap<String, Option<Sha256Hash>>, Error> {
        let Some(value) = self.setting(Some(room), "came")? else { return Ok(BTreeMap::new()) };
        serde_json::from_value(value).map_err(|e| state(format!("who came in: {e}")))
    }

    /// Asks to come into a room. It is there once the one who invited has confirmed the [`Device::number`] of this device, and this
    /// device has synchronised.
    pub fn join(&mut self, invitation: &str) -> Result<SpaceId, Error> {
        if !is_link(invitation) {
            self.card()?;
        } else if self.streams.store().setting(None, "seed")?.is_some() {
            return Err(state("this device has a card of its own: link one that has none"));
        }
        if !invitation.split_once('#').is_some_and(|(relay, _)| is_safe(relay)) {
            return Err(CardError::Content("an invitation names a relay at https://").into());
        }
        Ok(self.streams.join(invitation, None, None)?)
    }

    /// The rooms on this device, and those it waits to come into.
    pub fn rooms(&self) -> Result<(Vec<SpaceId>, Vec<SpaceId>), Error> {
        Ok((self.streams.spaces()?, self.streams.waiting()?))
    }

    /// Sends what waits, lets in who was confirmed, and fetches what others wrote.
    pub fn sync(&mut self, room: &SpaceId) -> Result<StreamsReport, Error> {
        let mut report = self.streams.sync(room)?;
        if report.waiting {
            return Ok(report);
        }
        let came = self.came(room, &self.streams.roster(room)?)?;
        if came != self.came_before(room)? {
            self.set(Some(room), "came", &serde_json::to_value(came).expect("JSON"))?;
        }
        let mut asking = BTreeMap::new();
        report.asking.iter().for_each(|asks| *asking.entry(asks.invitation.hex()).or_insert(0) += 1);
        if asking != self.asked(room)? {
            self.set(Some(room), "asking", &serde_json::to_value(asking).expect("JSON"))?;
        }
        if self.streams.store().setting(None, "seed")?.is_none() {
            self.adopt(room)?;
            return Ok(report);
        }
        let card = self.card()?;
        if self.setting(Some(room), "introduced")?.is_none() {
            self.introduce(room, &card)?;
        }
        self.vouch(room, &card)?;
        report.queued = self.streams.queued(room)?;
        Ok(report)
    }

    /// How much waits to be sent.
    pub fn queued(&self, room: &SpaceId) -> Result<usize, Error> {
        Ok(self.streams.queued(room)?)
    }

    /// The room as this device sees it.
    pub fn room(&self, room: &SpaceId) -> Result<Room, Error> {
        let roster = self.streams.roster(room)?;
        self.see(room, &roster, &self.came(room, &roster)?)
    }

    /// The same with this list of members, and these who came in with an invitation from here.
    fn see(
        &self,
        room: &SpaceId,
        roster: &Roster,
        invited: &BTreeMap<String, Option<Sha256Hash>>,
    ) -> Result<Room, Error> {
        let stream = self.streams.space_stream(room)?;
        let founder = roster.records().first().ok_or_else(|| state("the room has not arrived yet"))?.author.hex();
        let contacts = self.contacts()?;
        let me = self.own()?.map(|card| card.person());
        let listed = roster.records().iter().flat_map(|record| &record.add_devices);
        let persons = listed.map(|device| (device.id.hex(), device.person.to_string())).collect();
        let known = Known { room, founder: &founder, me, persons: &persons, contacts: &contacts, invited };
        let mut seen = Room::of(&self.streams.signed_events(room, &stream)?, &known);
        if seen.state == State::Open {
            let rights = rights(roster)?;
            if rights.founder_out {
                seen.state = State::Founderless;
            } else if !rights.offenders.is_empty() {
                seen.state = State::Usurped;
            }
        }
        Ok(seen)
    }

    /// Who may manage the room.
    pub fn rights(&self, room: &SpaceId) -> Result<Rights, Error> {
        rights(&self.streams.roster(room)?)
    }

    /// Who the person at this device is in the room's list of members.
    pub fn person(&self, room: &SpaceId) -> Result<PersonId, Error> {
        Ok(self.streams.person(room)?)
    }

    /// The devices of these persons that are in the room now.
    pub fn devices_of<'a>(
        &self,
        room: &SpaceId,
        persons: impl IntoIterator<Item = &'a PersonId>,
    ) -> Result<BTreeSet<String>, Error> {
        let roster = self.streams.roster(room)?;
        let devices = persons.into_iter().flat_map(|person| roster.devices_of(person));
        Ok(devices.filter(|device| !is_recovery(&device.device)).map(|device| device.id.hex()).collect())
    }

    /// The rights in the room, if the person at this device may manage it.
    fn managing(&self, room: &SpaceId) -> Result<Rights, Error> {
        let rights = self.rights(room)?;
        if !rights.may_manage(&self.streams.person(room)?) {
            return Err(state("only the founder and the administrators they appointed may do this"));
        }
        self.may_here(room)?;
        Ok(rights)
    }

    /// Whether this device, and not only its person, may manage the room: a linked one may not.
    fn may_here(&self, room: &SpaceId) -> Result<(), Error> {
        let here = self.streams.device_id(room)?;
        if self.streams.roster(room)?.device(&here).is_some_and(|device| device.may(Permission::Members)) {
            return Ok(());
        }
        Err(state("this device may not manage the room: do it on the one that linked it"))
    }

    /// The same for what is the founder's alone.
    fn founding(&self, room: &SpaceId) -> Result<Rights, Error> {
        let rights = self.rights(room)?;
        if rights.founder != self.streams.person(room)? {
            return Err(state("only the founder may do this"));
        }
        self.may_here(room)?;
        Ok(rights)
    }

    /// Makes a contact in the room an administrator: they may invite, and remove whoever is none. In a room that stands still
    /// this forgives somebody who broke the rule.
    pub fn appoint(&mut self, room: &SpaceId, who: &str) -> Result<(), Error> {
        self.sync(room)?;
        self.founding(room)?;
        let mut seen = self.room(room)?;
        if seen.state != State::Usurped {
            seen = self.writable(room)?;
        }
        let mut persons = BTreeSet::new();
        for (device, person) in self.named(room, &seen, who)? {
            // Whoever gets a right must be who the founder thinks: an address alone is only what a card says.
            if seen.members.get(&device).is_none_or(|member| member.standing != Standing::Contact) {
                return Err(state(format!("{who} is not in the room with the key of a contact")));
            }
            persons.insert(person);
        }
        for person in persons {
            self.streams.set_permissions(room, &person, &[Permission::Write, Permission::Members])?;
        }
        Ok(())
    }

    /// Takes the right to manage the room from somebody; they stay a member, and what they did stays done. Invitations they
    /// made before let nobody in any more. If they broke the rule, this settles it, also when they gave the right back.
    pub fn dismiss(&mut self, room: &SpaceId, who: &str) -> Result<(), Error> {
        self.sync(room)?;
        let rights = self.founding(room)?;
        let seen = self.room(room)?;
        let mut persons: BTreeSet<_> = self.named(room, &seen, who)?.into_values().collect();
        persons.retain(|person| rights.administrators.contains(person) || rights.offenders.contains(person));
        if persons.is_empty() {
            return Err(state(format!("{who} is no administrator")));
        }
        for person in persons {
            self.streams.set_permissions(room, &person, &[Permission::Write])?;
        }
        Ok(())
    }

    /// The devices in the room that an address or a device's hash names, and the persons of the space they are. More than one
    /// person only if all of them showed cards of the same key.
    fn named(&self, room: &SpaceId, seen: &Room, who: &str) -> Result<BTreeMap<String, PersonId>, Error> {
        let card = |hash: &str| seen.members.get(hash).and_then(|member| member.card.as_ref());
        let is = |hash: &str| hash == who || card(hash).is_some_and(|card| card.address() == who);
        let roster = self.streams.roster(room)?;
        let found: BTreeMap<_, _> = roster
            .devices()
            .map(|device| (device.id.hex(), device.person.clone()))
            .filter(|(hash, _)| is(hash))
            .collect();
        let persons: BTreeSet<_> = found.values().collect();
        let keys: BTreeSet<_> = found.keys().map(|hash| card(hash).map(Card::person)).collect();
        match persons.len() {
            0 => Err(state(format!("{who} is not in the room"))),
            1 => Ok(found),
            _ if keys.len() == 1 => Ok(found),
            _ => Err(state(format!("several people in the room say they are {who}: name the device instead"))),
        }
    }

    /// The devices something of which did not arrive here although something later did: the relay withheld it, or the
    /// device wrote two histories. What a relay withholds at the end nobody can see.
    pub fn incomplete(&self, room: &SpaceId) -> Result<BTreeSet<String>, Error> {
        // What is held back is here: it leaves no gap.
        let problems = self.streams.log(room, &self.streams.space_stream(room)?)?.all().verify();
        let device = |problem: ChainProblem| match problem {
            ChainProblem::Gap { device, .. }
            | ChainProblem::Fork { device, .. }
            | ChainProblem::BrokenLink { device, .. } => device.to_string(),
        };
        Ok(problems.into_iter().map(device).collect())
    }

    /// What is here and not shown yet, as it is dated more than a day ahead, by the device that wrote it. Nobody has to do anything
    /// about it, and the room goes on; but whoever reads is told that something is missing.
    pub fn held_back(&self, room: &SpaceId) -> Result<Vec<HeldBack>, Error> {
        let roster = self.streams.roster(room)?;
        let mut held: BTreeMap<String, HeldBack> = BTreeMap::new();
        for ahead in self.streams.ahead(room)?.into_iter().filter(|ahead| ahead.held) {
            // Signed events name their device by its hash, others by its name.
            let named = roster.devices().find(|device| device.device == ahead.device);
            let device = named.map_or_else(|| ahead.device.to_string(), |device| device.id.hex());
            let until_ms = ahead.time.saturating_sub(AHEAD_MS);
            let of = held.entry(device.clone()).or_insert(HeldBack { device, events: 0, until_ms });
            of.events += ahead.events;
            of.until_ms = of.until_ms.max(until_ms);
        }
        Ok(held.into_values().collect())
    }

    /// The hashes of the devices that are in the room now.
    pub fn present(&self, room: &SpaceId) -> Result<Vec<String>, Error> {
        let roster = self.streams.roster(room)?;
        Ok(roster.devices().filter(|device| !is_recovery(&device.device)).map(|device| device.id.hex()).collect())
    }

    /// The room, if one may write in it.
    fn writable(&self, room: &SpaceId) -> Result<Room, Error> {
        self.card()?;
        let seen = self.room(room)?;
        if seen.state != State::Open {
            return Err(Error::Room(seen.state));
        }
        let present = self.present(room)?;
        let stranger = present.iter().filter_map(|device| seen.members.get(device).map(|member| (device, member)));
        for (device, member) in stranger {
            if member.standing == Standing::NotInvited {
                let who = member.card.as_ref().map_or(device.as_str(), |card| card.address());
                return Err(Error::Stranger(who.to_owned()));
            }
        }
        Ok(seen)
    }

    fn write(&mut self, room: &SpaceId, payload: &Payload) -> Result<EventHash, Error> {
        let stream = self.streams.space_stream(room)?;
        Ok(self.streams.write_signed(room, &stream, payload)?.id())
    }

    /// Says something, as an answer to `reply` if there is one.
    pub fn say(&mut self, room: &SpaceId, text: &str, reply: Option<EventHash>) -> Result<EventHash, Error> {
        let seen = self.writable(room)?;
        if text.trim().is_empty() {
            return Err(state("there is nothing to say"));
        }
        if reply.is_some_and(|to| seen.messages.iter().all(|message| message.id != to)) {
            return Err(state("the message to answer is not here"));
        }
        self.write(room, &Payload::Message { text: text.to_owned(), reply })
    }

    /// Sets a sign at a message, or takes it back.
    pub fn react(&mut self, room: &SpaceId, to: EventHash, sign: &str, off: bool) -> Result<EventHash, Error> {
        let seen = self.writable(room)?;
        if !is_sign(sign) || seen.messages.iter().all(|message| message.id != to) {
            return Err(state("a sign is one short line, at a message that is here"));
        }
        self.write(room, &Payload::Reaction { to, text: sign.to_owned(), off })
    }

    /// Sends a file.
    pub fn send(&mut self, room: &SpaceId, name: &str, media: &str, bytes: &[u8]) -> Result<EventHash, Error> {
        self.writable(room)?;
        if !is_name(name) {
            return Err(state("a file's name is one line of at most 200 bytes"));
        }
        let stream = self.streams.space_stream(room)?;
        let parts = self.streams.put_original(room, &stream, bytes)?;
        let text = format!("File: {name}");
        let (name, media, size) = (name.to_owned(), media.to_owned(), bytes.len() as u64);
        self.write(room, &Payload::File { name, media, size, parts, text })
    }

    /// The bytes of a file somebody sent.
    pub fn file(&self, room: &SpaceId, message: EventHash) -> Result<Vec<u8>, Error> {
        let seen = self.room(room)?;
        let file = seen.messages.into_iter().find(|found| found.id == message).map(|found| found.body);
        let Some(Body::File { parts, size, .. }) = file else { return Err(state("there is no such file")) };
        let bytes = self.streams.original(room, &self.streams.space_stream(room)?, &parts)?;
        if bytes.len() as u64 != size {
            return Err(state("the file is not as large as its sender said"));
        }
        Ok(bytes)
    }

    /// Removes one device of somebody in the room, who lost it, and not the person. Gives the devices of theirs it had added: they
    /// may be a thief's. Who may do it is as with [`Device::remove`].
    pub fn remove_device(&mut self, room: &SpaceId, hash: &str) -> Result<Vec<String>, Error> {
        self.sync(room)?;
        let (rights, roster) = (self.managing(room)?, self.streams.roster(room)?);
        let me = self.streams.person(room)?;
        let seen = self.room(room)?;
        if me != rights.founder && matches!(seen.state, State::Usurped | State::Founderless) {
            return Err(Error::Room(seen.state));
        }
        let lost = roster.devices().find(|device| device.id.hex() == hash && !is_recovery(&device.device));
        let lost = lost.ok_or_else(|| state(format!("there is no device {hash} in the room")))?;
        if me != rights.founder && lost.person != me && rights.may_manage(&lost.person) {
            return Err(state("only the founder may remove an administrator's device, and nobody the founder's"));
        }
        if roster.devices_of(&lost.person).filter(|device| !is_recovery(&device.device)).count() < 2 {
            return Err(state("this is their only device: `remove` takes them out of the room"));
        }
        let added = roster.added_by(&lost.id);
        let added = added.iter().filter(|id| roster.device(id).is_some_and(|device| device.person == lost.person));
        let added = added.map(DeviceKeyId::hex).collect();
        self.streams.remove_device(room, &lost.id)?;
        Ok(added)
    }

    /// Removes somebody from the room, by address or by a device's hash, with all their devices: nothing said from then
    /// on reaches them. What they have they keep. An administrator is removed by the founder alone, and so is everybody
    /// while the room stands still.
    ///
    /// The hash of another device of the person at this one removes that device: it was lost or stolen.
    pub fn remove(&mut self, room: &SpaceId, who: &str) -> Result<(), Error> {
        // Another one may have removed them, or taken the right to: what the relay knows comes first.
        self.sync(room)?;
        let (seen, roster, me) = (self.room(room)?, self.streams.roster(room)?, self.streams.person(room)?);
        if let Some(device) = roster.devices_of(&me).find(|device| device.id.hex() == who) {
            self.managing(room)?;
            return Ok(self.streams.remove_device(room, &device.id)?);
        }
        let rights = self.managing(room)?;
        if me != rights.founder && matches!(seen.state, State::Usurped | State::Founderless) {
            return Err(Error::Room(seen.state));
        }
        let persons: BTreeSet<_> = self.named(room, &seen, who)?.into_values().collect();
        if persons.contains(&me) {
            return Err(state("leaving a room is not in this prototype"));
        }
        if me != rights.founder && persons.iter().any(|person| rights.may_manage(person)) {
            return Err(state("only the founder may remove an administrator, and nobody the founder"));
        }
        for person in persons {
            self.streams.remove_person(room, &person)?;
        }
        Ok(())
    }
}

/// Whether an invitation is for another device of the person who made it ([`Device::link`]).
fn is_link(invitation: &str) -> bool {
    invitation.split_once('#').is_some_and(|(_, rest)| rest.split('.').nth(2) == Some("d"))
}

/// The number of a device that asks: 24 digits of the hash of its request, with all keys in it. Fewer would not do: who knows the
/// number of somebody's device could make requests until one has the same.
fn number(request: &Sha256Hash) -> String {
    let hash = request.0;
    let high = hash[..16].iter().fold(0u128, |number, byte| number << 8 | u128::from(*byte));
    let digits = format!("{:024}", high % 10u128.pow(24));
    let groups: Vec<_> = (0..6).map(|group| &digits[group * 4..group * 4 + 4]).collect();
    groups.join(" ")
}

/// The device of a recovery code, which never writes.
fn is_recovery(name: &DeviceId) -> bool {
    name.as_str().starts_with("recovery-")
}

fn rights(roster: &Roster) -> Result<Rights, Error> {
    Rights::of(roster).ok_or_else(|| state("the room has not arrived yet"))
}

/// The keys on the cards of those whom these records of the list of members removed.
fn persons_removed(roster: &Roster, seen: &Room, by: Range<usize>) -> BTreeSet<Sha256Hash> {
    let records = roster.records();
    let removed: BTreeSet<_> =
        records.get(by).unwrap_or_default().iter().flat_map(|record| &record.remove_persons).collect();
    records
        .iter()
        .flat_map(|record| &record.add_devices)
        .filter(|device| removed.contains(&device.person))
        .filter_map(|device| seen.members.get(&device.id.hex())?.card.as_ref().map(Card::person))
        .collect()
}
