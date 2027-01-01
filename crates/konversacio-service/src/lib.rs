// SPDX-License-Identifier: MIT
//! Everything a person does with konversacio on one device: their card, their contacts and their rooms, over
//! end-to-end encrypted spaces ([`kernoid_spaces`]). An interface calls [`Device`] and shows what it answers.
//!
//! What is written without a network waits on the device; [`Device::sync`] sends it and fetches what others wrote.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kernoid_blob::{BlobError, FolderBlobs};
use kernoid_core::log::{ChainProblem, DeviceId, EventHash};
use kernoid_core::{Sha256Hash, SpaceId, base64url, from_base64url, random};
use kernoid_crypt::pq::HybridKeys;
use kernoid_spaces::SyncError;
use kernoid_spaces::store::{Backend as _, Store, StoreError};
use kernoid_spaces::streams::{Streams, StreamsReport, invitation_id};
use kernoid_spaces::transport::{Transport, default_transport};
use konversacio_core::DOMAIN;
use konversacio_core::card::{Card, CardError, Content, Way, belongs, is_safe};
use konversacio_core::contact::{Contacts, NoWay, Refused, Taken, agree};
use konversacio_core::room::{Body, Known, Payload, Room, Sort, Standing, State, is_name, is_sign};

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
        let seed = self.streams.store().setting(None, "seed")?.ok_or_else(|| state("make a card first"))?;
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
            if let Err(error) = self.introduce(&room, &card)
                && !matches!(error, Error::Removed | Error::Spaces(_))
            {
                return Err(error);
            }
        }
        Ok(card)
    }

    /// The card of the person at this device.
    pub fn card(&self) -> Result<Card, Error> {
        let card = self.setting(None, "card")?.ok_or_else(|| state("make a card first"))?;
        Ok(Card::of(&card)?)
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
    pub fn found(&mut self, name: &str, key: Option<&str>) -> Result<SpaceId, Error> {
        if !is_name(name) {
            return Err(state("a room's name is one line of at most 200 bytes"));
        }
        let card = self.card()?;
        let relay = agree(&Sort::Team, &card, &card)?;
        // No names: the relay could read them.
        let (room, _) = self.streams.found(relay, key, None, None)?;
        let stream = self.streams.space_stream(&room)?;
        let payload = Payload::Room { edition: konversacio_core::EDITION, sort: Sort::Team, name: name.to_owned() };
        self.streams.write_signed(&room, &stream, &payload)?;
        self.introduce(&room, &card)?;
        Ok(room)
    }

    /// Says in a room whose this device is.
    fn introduce(&mut self, room: &SpaceId, card: &Card) -> Result<(), Error> {
        let device = self.streams.device_id(room)?.hex();
        let proof = belongs(&self.keys()?, room, &device, now_ms())?;
        let stream = self.streams.space_stream(room)?;
        self.streams.write_signed(room, &stream, &Payload::Member { card: card.to_value(), proof })?;
        self.set(Some(room), "introduced", &true.into())
    }

    /// An invitation for a contact, good once and for a day. It is a secret: whoever has it comes in and reads all that
    /// was said, so it goes to them over a way nobody else reads. If somebody else uses it, [`Device::room`] says so.
    pub fn invite(&mut self, room: &SpaceId, address: &str) -> Result<String, Error> {
        self.writable(room)?;
        let contacts = self.contacts()?;
        let contact = contacts.at(address).ok_or_else(|| state(format!("{address} is not among the contacts")))?;
        if contact.is_over(now_ms() / 1000) {
            return Err(CardError::Expired.into());
        }
        agree(&Sort::Team, &self.card()?, contact)?;
        let text = self.streams.invite(room, true)?;
        let id = invitation_id(&text).ok_or_else(|| state("the invitation cannot be read"))?;
        let mut made = self.invitations(room, "invitations")?;
        made.insert(id.hex(), Some(contact.person()));
        self.set(Some(room), "invitations", &serde_json::to_value(made).expect("JSON"))?;
        Ok(text)
    }

    /// Hexadecimal hashes – of invitations, or of devices that came in with one – and the persons invited; none for
    /// somebody who was removed since.
    fn invitations(&self, room: &SpaceId, key: &str) -> Result<BTreeMap<String, Option<Sha256Hash>>, Error> {
        let Some(value) = self.setting(Some(room), key)? else { return Ok(BTreeMap::new()) };
        serde_json::from_value(value).map_err(|e| state(format!("the setting {key}: {e}")))
    }

    /// Asks to come into a room. It is there once the one who invited has synchronised, then this device.
    pub fn join(&mut self, invitation: &str) -> Result<SpaceId, Error> {
        self.card()?;
        if !invitation.split_once('#').is_some_and(|(relay, _)| is_safe(relay)) {
            return Err(CardError::Content("an invitation names a relay at https://").into());
        }
        Ok(self.streams.join(invitation, None, None)?)
    }

    /// The rooms on this device, and those it waits to come into.
    pub fn rooms(&self) -> Result<(Vec<SpaceId>, Vec<SpaceId>), Error> {
        Ok((self.streams.spaces()?, self.streams.waiting()?))
    }

    /// Sends what waits, lets in who was invited, and fetches what others wrote.
    pub fn sync(&mut self, room: &SpaceId) -> Result<StreamsReport, Error> {
        let mut report = self.streams.sync(room)?;
        if !report.added.is_empty() {
            let made = self.invitations(room, "invitations")?;
            let mut came = self.invitations(room, "came")?;
            for device in &report.added {
                let with = self.streams.came_with(room, device)?.map(|id| id.hex());
                if let Some(person) = with.and_then(|id| made.get(&id)) {
                    came.insert(device.hex(), *person);
                }
            }
            self.set(Some(room), "came", &serde_json::to_value(came).expect("JSON"))?;
        }
        if !report.waiting && self.setting(Some(room), "introduced")?.is_none() {
            self.introduce(room, &self.card()?)?;
            report.queued = self.streams.queued(room)?;
        }
        Ok(report)
    }

    /// How much waits to be sent.
    pub fn queued(&self, room: &SpaceId) -> Result<usize, Error> {
        Ok(self.streams.queued(room)?)
    }

    /// The room as this device sees it.
    pub fn room(&self, room: &SpaceId) -> Result<Room, Error> {
        let stream = self.streams.space_stream(room)?;
        let roster = self.streams.roster(room)?;
        let founder = roster.records().first().ok_or_else(|| state("the room has not arrived yet"))?.author.hex();
        let (contacts, invited) = (self.contacts()?, self.invitations(room, "came")?);
        let known =
            Known { room, founder: &founder, me: self.card()?.person(), contacts: &contacts, invited: &invited };
        Ok(Room::of(&self.streams.signed_events(room, &stream)?, &known))
    }

    /// The devices something of which did not arrive here although something later did: the relay withheld it, or the
    /// device wrote two histories. What a relay withholds at the end nobody can see.
    pub fn incomplete(&self, room: &SpaceId) -> Result<BTreeSet<String>, Error> {
        let problems = self.streams.log(room, &self.streams.space_stream(room)?)?.verify();
        let device = |problem: ChainProblem| match problem {
            ChainProblem::Gap { device, .. }
            | ChainProblem::Fork { device, .. }
            | ChainProblem::BrokenLink { device, .. } => device.to_string(),
        };
        Ok(problems.into_iter().map(device).collect())
    }

    /// The hashes of the devices that are in the room now.
    pub fn present(&self, room: &SpaceId) -> Result<Vec<String>, Error> {
        // The recovery device of a person never writes.
        let recovery = |name: &DeviceId| name.as_str().starts_with("recovery-");
        let roster = self.streams.roster(room)?;
        Ok(roster.devices().filter(|device| !recovery(&device.device)).map(|device| device.id.hex()).collect())
    }

    /// The room, if one may write in it.
    fn writable(&self, room: &SpaceId) -> Result<Room, Error> {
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

    /// Removes somebody from the room, by address or by a device's hash, with all their devices: nothing said from then
    /// on reaches them. What they have they keep.
    pub fn remove(&mut self, room: &SpaceId, who: &str) -> Result<(), Error> {
        let (seen, roster) = (self.room(room)?, self.streams.roster(room)?);
        let me = self.streams.person(room)?;
        let is = |hash: &str| {
            let card = seen.members.get(hash).and_then(|member| member.card.as_ref());
            hash == who || card.is_some_and(|card| card.address() == who)
        };
        let mut persons: Vec<_> =
            roster.devices().filter(|device| is(&device.id.hex())).map(|device| device.person.clone()).collect();
        persons.sort();
        persons.dedup();
        match persons.as_slice() {
            [] => Err(state(format!("{who} is not in the room"))),
            [person] if *person == me => Err(state("leaving a room is not in this prototype")),
            [person] => {
                // An invitation cannot be withdrawn. One made for them before no longer brings them in unnoticed.
                let mut made = self.invitations(room, "invitations")?;
                let gone: BTreeSet<_> = roster
                    .devices()
                    .filter(|device| device.person == *person)
                    .filter_map(|device| seen.members.get(&device.id.hex())?.card.as_ref().map(Card::person))
                    .collect();
                for invited in made.values_mut().filter(|invited| invited.is_some_and(|one| gone.contains(&one))) {
                    *invited = None;
                }
                self.set(Some(room), "invitations", &serde_json::to_value(made).expect("JSON"))?;
                Ok(self.streams.remove_person(room, person)?)
            }
            _ => Err(state(format!("several people in the room say they are {who}: name the device instead"))),
        }
    }
}
