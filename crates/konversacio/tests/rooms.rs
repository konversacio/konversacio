// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rooms of two and three people on devices of their own over a real relay in this process, with a network that can be
//! switched off, that says everything twice, and with people who do not keep to the rules.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use kernoid_core::SpaceId;
use kernoid_core::log::{Event, Hlc};
use kernoid_spaces::transport::{Transport, default_transport};
use konversacio_core::DOMAIN;
use konversacio_core::contact::{Refused, Taken};
use konversacio_core::room::{Body, Payload, Room, Standing, State};
use konversacio_service::{Device, Error};
use serde_json::json;

/// A network that can be off, or deliver every request twice.
#[derive(Default)]
struct Network {
    off: AtomicBool,
    twice: AtomicBool,
}

struct Wire(Arc<Network>, Arc<dyn Transport>);

impl std::fmt::Debug for Wire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wire")
    }
}

impl Transport for Wire {
    fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), String> {
        if self.0.off.load(Ordering::SeqCst) {
            return Err("switched off".into());
        }
        if self.0.twice.load(Ordering::SeqCst) && method == "POST" {
            // The answer got lost, and the sender's network tries again.
            self.1.send(method, url, headers, body.clone())?;
        }
        self.1.send(method, url, headers, body)
    }
}

struct Person {
    device: Device,
    network: Arc<Network>,
    folder: PathBuf,
}

impl Drop for Person {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Person {
    fn new(address: &str, relay: &str) -> Person {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::SeqCst);
        let folder = std::env::temp_dir().join(format!("konversacio-{}-{next}", std::process::id()));
        let network = Arc::new(Network::default());
        let mut device = Self::open(&folder, &network);
        device.issue(address, None, Some(relay)).unwrap();
        Person { device, network, folder }
    }

    fn open(folder: &std::path::Path, network: &Arc<Network>) -> Device {
        Device::with_transport(folder, Arc::new(Wire(network.clone(), default_transport()))).unwrap()
    }

    /// The program ends and starts again.
    fn restart(&mut self) {
        self.device = Self::open(&self.folder, &self.network);
    }

    fn online(&self, on: bool) {
        self.network.off.store(!on, Ordering::SeqCst);
    }

    fn knows(&mut self, other: &Person) {
        assert_eq!(self.device.take(other.device.card().unwrap(), false).unwrap(), Taken::New);
    }

    fn says(&mut self, room: &SpaceId, text: &str) -> kernoid_core::log::EventHash {
        self.device.say(room, text, None).unwrap()
    }

    fn sees(&self, room: &SpaceId) -> Vec<String> {
        texts(&self.device.room(room).unwrap())
    }

    fn standing(&self, room: &SpaceId, address: &str) -> Standing {
        let room = self.device.room(room).unwrap();
        let is = |member: &&konversacio_core::room::Member| {
            member.card.as_ref().is_some_and(|card| card.address() == address)
        };
        room.members.values().find(is).expect("in the room").standing
    }
}

fn texts(room: &Room) -> Vec<String> {
    let text = |body: &Body| match body {
        Body::Text(text) => text.clone(),
        Body::File { name, .. } => format!("file {name}"),
        Body::Other { kind, text } => format!("{kind}: {}", text.as_deref().unwrap_or("-")),
    };
    room.messages.iter().map(|message| text(&message.body)).collect()
}

/// Two people who know each other, in a room of the first.
fn two(relay: &str) -> (Person, Person, SpaceId) {
    let (mut ada, mut bob) = (Person::new("ada@example.org", relay), Person::new("bob@example.net", relay));
    ada.knows(&bob);
    bob.knows(&ada);
    let room = ada.device.found("Garden", None).unwrap();
    comes(&mut ada, &mut bob, &room, "bob@example.net");
    (ada, bob, room)
}

fn comes(host: &mut Person, guest: &mut Person, room: &SpaceId, invited: &str) {
    let invitation = host.device.invite(room, invited).unwrap();
    assert_eq!(guest.device.join(&invitation).unwrap(), *room);
    assert_eq!(host.device.sync(room).unwrap().added.len(), 1);
    assert!(!guest.device.sync(room).unwrap().waiting);
    host.device.sync(room).unwrap();
}

fn relay() -> String {
    kernoid_relay::testing::start(DOMAIN.scheme)
}

#[test]
fn two_people_write_while_one_is_offline_and_see_the_same_afterwards() {
    let (mut ada, mut bob, room) = two(&relay());
    assert_eq!(ada.standing(&room, "bob@example.net"), Standing::Contact);
    assert_eq!(bob.standing(&room, "ada@example.org"), Standing::Contact);
    assert_eq!(bob.standing(&room, "bob@example.net"), Standing::Me);
    let hello = ada.says(&room, "hello");
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.sees(&room), ["hello"]);

    bob.online(false);
    let answer = bob.device.say(&room, "from the train", Some(hello)).unwrap();
    bob.device.react(&room, hello, "👍", false).unwrap();
    let file = bob.device.send(&room, "plan.txt", "text/plain", b"beans, then peas").unwrap();
    assert!(matches!(bob.device.sync(&room), Err(Error::Spaces(_))));
    ada.says(&room, "are you there?");
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["hello", "are you there?"]);
    // What waits outlives the program.
    bob.restart();
    assert!(bob.device.queued(&room).unwrap() >= 3);
    assert_eq!(bob.sees(&room), ["hello", "from the train", "file plan.txt"]);

    bob.online(true);
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.device.queued(&room).unwrap(), 0);
    ada.device.sync(&room).unwrap();
    // Late, but in its place: it was written before the question.
    assert_eq!(ada.sees(&room), ["hello", "from the train", "file plan.txt", "are you there?"]);
    let (at_ada, at_bob) = (ada.device.room(&room).unwrap(), bob.device.room(&room).unwrap());
    assert_eq!(at_ada.messages, at_bob.messages);
    assert_eq!(at_ada.messages[1].id, answer);
    assert_eq!(at_ada.messages[1].reply, Some((hello, true)));
    assert_eq!(at_ada.messages[0].reactions["👍"].len(), 1);
    assert_eq!(ada.device.file(&room, file).unwrap(), b"beans, then peas");

    bob.device.react(&room, hello, "👍", true).unwrap();
    ada.device.sync(&room).unwrap();
    assert!(ada.device.room(&room).unwrap().messages[0].reactions.is_empty());
}

#[test]
fn what_is_delivered_twice_is_there_once() {
    let (mut ada, mut bob, room) = two(&relay());
    ada.network.twice.store(true, Ordering::SeqCst);
    let sent = ada.device.say(&room, "once", None);
    ada.device.sync(&room).unwrap();
    bob.device.sync(&room).unwrap();
    bob.device.sync(&room).unwrap();
    assert!(sent.is_ok());
    assert_eq!(bob.sees(&room), ["once"]);
    assert_eq!(ada.sees(&room), ["once"]);
}

#[test]
fn whoever_is_removed_keeps_the_past_and_gets_nothing_new() {
    let (mut ada, mut bob, room) = two(&relay());
    ada.says(&room, "before");
    bob.device.sync(&room).unwrap();
    bob.online(false);
    bob.says(&room, "written offline, never sent");
    ada.device.remove(&room, "bob@example.net").unwrap();
    ada.says(&room, "after");
    bob.online(true);
    assert!(matches!(bob.device.sync(&room), Err(Error::Removed)));
    assert_eq!(bob.sees(&room), ["before", "written offline, never sent"]);
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["before", "after"]);
    assert_eq!(ada.device.present(&room).unwrap().len(), 1);
}

#[test]
fn another_key_for_a_known_address_is_not_taken_and_shows_in_the_room() {
    let relay = relay();
    let (mut ada, _bob, room) = two(&relay);
    let mut new_bob = Person::new("bob@example.net", &relay);
    let card = new_bob.device.card().unwrap();
    assert!(matches!(ada.device.take(card.clone(), false), Err(Error::Refused(Refused::OtherKey))));
    // Somebody lets them in with an invitation meant for the one with the known key.
    comes(&mut ada, &mut new_bob, &room, "bob@example.net");
    let seen = ada.device.room(&room).unwrap();
    let standings: Vec<_> = seen.members.values().map(|member| member.standing).collect();
    assert!(standings.contains(&Standing::NotInvited) && standings.contains(&Standing::Contact));
    assert!(matches!(ada.device.say(&room, "secret", None), Err(Error::Stranger(_))));
    assert!(matches!(ada.device.remove(&room, "bob@example.net"), Err(Error::State(_))));

    assert_eq!(ada.device.take(card, true).unwrap(), Taken::Replaced);
    // Now the old device is the one with a key that is not known.
    let seen = ada.device.room(&room).unwrap();
    assert!(seen.members.values().any(|member| member.standing == Standing::OtherKey));
}

#[test]
fn who_uses_anothers_invitation_is_named_and_has_read_the_past() {
    let relay = relay();
    let (mut ada, _bob, room) = two(&relay);
    ada.says(&room, "said before");
    let mut eve = Person::new("eve@example.com", &relay);
    comes(&mut ada, &mut eve, &room, "bob@example.net");
    assert_eq!(ada.standing(&room, "eve@example.com"), Standing::NotInvited);
    // The draft names this as a gap: an invitation lets in whoever holds it.
    assert_eq!(eve.sees(&room), ["said before"]);
    assert!(matches!(ada.device.say(&room, "secret", None), Err(Error::Stranger(who)) if who == "eve@example.com"));
    ada.device.remove(&room, "eve@example.com").unwrap();
    ada.says(&room, "secret");
    assert!(matches!(eve.device.sync(&room), Err(Error::Removed)));
    assert_eq!(eve.sees(&room), ["said before"]);
}

#[test]
fn a_kind_nobody_knows_is_shown_by_its_text_and_a_false_beginning_is_ignored() {
    let (mut ada, mut bob, room) = two(&relay());
    let stream = bob.device.streams().space_stream(&room).unwrap();
    let poll = json!({ "kind": "poll", "text": "Peas or beans?", "choices": ["peas", "beans"] });
    bob.device.streams().write_signed(&room, &stream, &poll).unwrap();
    let begin = json!({ "kind": "room", "edition": 0, "sort": "team", "name": "Bob's" });
    bob.device.streams().write_signed(&room, &stream, &begin).unwrap();
    let missing = kernoid_core::Sha256Hash([7; 32]);
    let reply = Payload::Message { text: "to nothing".into(), reply: Some(missing) };
    bob.device.streams().write_signed(&room, &stream, &reply).unwrap();
    ada.device.sync(&room).unwrap();
    let seen = ada.device.room(&room).unwrap();
    assert_eq!((seen.name.as_str(), &seen.state), ("Garden", &State::Open));
    assert_eq!(texts(&seen), ["poll: Peas or beans?", "to nothing"]);
    assert_eq!(seen.messages[1].reply, Some((missing, false)));
}

/// A member whose clock says the last millisecond there is takes the order from all that follows. A gap of the draft
/// and of what is below; `docs/protocol.md` names it.
#[test]
fn a_clock_at_the_end_of_time_draws_every_later_event_there() {
    const LAST_MS: u64 = (1 << 53) - 1;
    let (mut ada, mut bob, room) = two(&relay());
    let streams = bob.device.streams();
    let stream = streams.space_stream(&room).unwrap();
    let (seq, prev) = streams.log(&room, &stream).unwrap().chain_head(streams.device_name());
    let time = Hlc { wall_ms: LAST_MS, counter: 0, device: streams.device_name().clone() };
    let event = Event::new(time, seq, prev, &json!({ "kind": "nothing" })).unwrap();
    streams.write_events(&[(room.clone(), stream, event)]).unwrap();
    ada.device.sync(&room).unwrap();
    ada.says(&room, "when is now?");
    assert_eq!(ada.device.room(&room).unwrap().messages[0].wall_ms, LAST_MS);
}

#[test]
fn only_founding_needs_an_account_at_the_relay() {
    let relay = kernoid_relay::testing::start_with_key(DOMAIN.scheme, "ada's key");
    let mut ada = Person::new("ada@example.org", &relay);
    // Bob's own relay is another one; there is nobody at it.
    let mut bob = Person::new("bob@example.net", "https://relay.example.net/relay/konversacio");
    ada.knows(&bob);
    assert!(ada.device.found("Garden", None).is_err());
    let room = ada.device.found("Garden", Some("ada's key")).unwrap();
    comes(&mut ada, &mut bob, &room, "bob@example.net");
    bob.says(&room, "without an account");
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["without an account"]);
    // Ada is no contact of Bob's: her address is no more than what her card says.
    assert_eq!(bob.standing(&room, "ada@example.org"), Standing::Unknown);
}
