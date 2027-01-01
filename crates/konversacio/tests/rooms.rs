// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rooms of two and three people on devices of their own over a real relay in this process, with a network that can be
//! switched off, that says everything twice, and with people who do not keep to the rules.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use kernoid_core::log::{Event, Hlc};
use kernoid_core::{Bytes, SpaceId};
use kernoid_crypt::pq::HybridKeys;
use kernoid_crypt::signed::{Signed, device_of};
use kernoid_crypt::stream::{Permission, PersonId};
use kernoid_spaces::SyncError;
use kernoid_spaces::store::Backend as _;
use kernoid_spaces::store::streams::{NewEvent, StreamBackend as _};
use kernoid_spaces::transport::{Transport, default_transport};
use konversacio_core::DOMAIN;
use konversacio_core::contact::{Refused, Taken};
use konversacio_core::room::{AHEAD_MS, Body, Payload, Room, Standing, State};
use konversacio_service::{Asking, Device, Error, HeldBack};
use serde_json::{Value, json};

/// A network that can be off, or deliver every request twice – and a relay that does not hand out everything.
#[derive(Default)]
struct Network {
    off: AtomicBool,
    twice: AtomicBool,
    /// From now on, what is new is withheld.
    withholds: AtomicBool,
    /// The positions withheld so far; they stay so until this is emptied.
    withheld: Mutex<BTreeSet<i64>>,
    /// The relay keeps to itself that the roster has changed.
    old_roster: AtomicBool,
    /// What becomes of a change to the roster that is yet to come, counted from now.
    breaks: Mutex<Option<(u32, Break)>>,
}

/// How a connection breaks off while the roster is changed. The relay has the change in both cases.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Break {
    /// Before the answer arrives.
    Before,
    /// Right after it, and the network stays away.
    After,
}

impl Network {
    /// Whether the connection breaks off at this request.
    fn breaks_at(&self, method: &str, url: &str) -> Option<Break> {
        let mut breaks = self.breaks.lock().unwrap();
        if method != "POST" || !url.ends_with("/roster") {
            return None;
        }
        let (left, how) = breaks.take()?;
        if left > 1 {
            *breaks = Some((left - 1, how));
            return None;
        }
        Some(how)
    }

    /// What a relay that lies makes of its answer.
    fn answer(&self, url: &str, body: Vec<u8>) -> Vec<u8> {
        let Ok(mut answer) = serde_json::from_slice::<Value>(&body) else { return body };
        if url.contains("/roster?") && self.old_roster.load(Ordering::SeqCst) {
            // The first is the last one the device knows; it is asked for again.
            answer.as_array_mut().unwrap().truncate(1);
        } else if url.ends_with("/follow") {
            let mut withheld = self.withheld.lock().unwrap();
            for stream in answer["streams"].as_object_mut().unwrap().values_mut() {
                let Some(records) = stream["records"].as_array_mut() else { continue };
                if self.withholds.load(Ordering::SeqCst) {
                    withheld.extend(records.iter().skip(1).map(|record| record["position"].as_i64().unwrap()));
                }
                records.retain(|record| !withheld.contains(&record["position"].as_i64().unwrap()));
            }
        }
        answer.to_string().into_bytes()
    }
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
        let breaks = self.0.breaks_at(method, url);
        let (status, answer) = self.1.send(method, url, headers, body)?;
        match breaks {
            Some(Break::Before) => return Err("broke off".into()),
            Some(Break::After) => self.0.off.store(true, Ordering::SeqCst),
            None => {}
        }
        Ok((status, if status == 200 { self.0.answer(url, answer) } else { answer }))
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
        let mut person = Self::blank();
        person.device.issue(address, None, Some(relay)).unwrap();
        person
    }

    /// A device nobody has made a card on.
    fn blank() -> Person {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::SeqCst);
        let folder = std::env::temp_dir().join(format!("konversacio-{}-{next}", std::process::id()));
        let network = Arc::new(Network::default());
        let device = Self::open(&folder, &network);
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

    /// What this device shows while it waits.
    fn number(&self, room: &SpaceId) -> String {
        self.device.number(room).unwrap().expect("it waits")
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
    let (room, _) = ada.device.found("Garden", None).unwrap();
    comes(&mut ada, &mut bob, &room, "bob@example.net");
    (ada, bob, room)
}

fn comes(host: &mut Person, guest: &mut Person, room: &SpaceId, invited: &str) {
    let invitation = host.device.invite(room, invited).unwrap();
    assert_eq!(guest.device.join(&invitation).unwrap(), *room);
    assert!(guest.device.sync(room).unwrap().waiting);
    host.device.confirm(room, &guest.number(room)).unwrap();
    assert!(!guest.device.sync(room).unwrap().waiting);
    host.device.sync(room).unwrap();
}

/// Ada, who founded the room, with Bob and Cleo, all of them contacts.
fn three(relay: &str) -> (Person, Person, Person, SpaceId) {
    let (mut ada, mut bob, room) = two(relay);
    let mut cleo = Person::new("cleo@example.com", relay);
    ada.knows(&cleo);
    bob.knows(&cleo);
    cleo.knows(&ada);
    cleo.knows(&bob);
    comes(&mut ada, &mut cleo, &room, "cleo@example.com");
    bob.device.sync(&room).unwrap();
    (ada, bob, cleo, room)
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
    // Ada lets them in with an invitation meant for the one with the known key: she confirmed the wrong number.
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
    // The draft names it: whoever was confirmed by mistake has read it.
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

/// Somebody's program says something with a time of its choice; it goes out with the next synchronisation.
fn says_at(person: &mut Person, room: &SpaceId, (wall_ms, counter): (u64, u32), text: &str) {
    let streams = person.device.streams();
    let stream = streams.space_stream(room).unwrap();
    let state: Value = serde_json::from_str(&streams.store().space_state(room).unwrap().unwrap()).unwrap();
    let seed = kernoid_codec::hex::decode(state["seed"].as_str().unwrap()).unwrap().try_into().unwrap();
    let keys = HybridKeys::from_seed(DOMAIN, seed);
    let device = device_of(keys.verifying());
    let (seq, prev) = streams.log(room, &stream).unwrap().all().chain_head(&device);
    let says = json!({ "kind": "message", "text": text });
    let event = Event::new(Hlc { wall_ms, counter, device }, seq, prev, &says).unwrap();
    let signed = Signed::sign(event, &keys).unwrap();
    let (hash, canonical) = (signed.id().to_string(), signed.to_canonical());
    let payload = json!({ "kind": "event", "event": Bytes(canonical.clone()) }).to_string().into_bytes();
    let new = NewEvent { space: room.clone(), stream, hash, canonical, kind: "event", payload };
    streams.store_mut().add_new_events(&[new]).unwrap();
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

const LAST_MS: u64 = (1 << 53) - 1;

/// What is dated far ahead is held back and named, and nobody is held up or drawn along by it.
#[test]
fn a_false_clock_of_one_member_holds_back_their_words_and_nobody_elses() {
    const YEAR_MS: u64 = 365 * 24 * 60 * 60 * 1000;
    for ahead in [(now_ms() + YEAR_MS, 0), (LAST_MS, 0), (LAST_MS, u32::MAX)] {
        let relay = relay();
        let (mut ada, mut bob, room) = two(&relay);
        says_at(&mut bob, &room, ahead, "from the future");
        assert_eq!(bob.device.sync(&room).unwrap().sent, 1);
        ada.device.sync(&room).unwrap();
        ada.says(&room, "when is now?");
        bob.device.sync(&room).unwrap();
        bob.says(&room, "later");
        ada.device.sync(&room).unwrap();
        // Whoever comes later sees the same.
        let mut cleo = Person::new("cleo@example.com", &relay);
        ada.knows(&cleo);
        comes(&mut ada, &mut cleo, &room, "cleo@example.com");
        bob.device.sync(&room).unwrap();

        let of_bob = ada.device.room(&room).unwrap().messages[1].device.clone();
        for person in [&ada, &bob, &cleo] {
            let seen = person.device.room(&room).unwrap();
            assert_eq!((texts(&seen), seen.state), (vec!["when is now?".into(), "later".into()], State::Open));
            assert!(seen.messages.iter().all(|message| message.wall_ms <= now_ms() + 1000));
            let held = HeldBack { device: of_bob.clone(), events: 1, until_ms: ahead.0 - AHEAD_MS };
            assert_eq!(person.device.held_back(&room).unwrap(), [held]);
            // Nothing is missing that did not arrive.
            assert!(person.device.incomplete(&room).unwrap().is_empty());
        }
    }
}

/// Up to a day ahead is taken as it is, and what was held back is shown once it is no further ahead than that.
#[test]
fn what_was_held_back_is_shown_when_its_time_has_come() {
    let (mut ada, mut bob, room) = two(&relay());
    let soon = now_ms() + AHEAD_MS + 8_000;
    says_at(&mut bob, &room, (soon, 0), "tomorrow");
    bob.device.sync(&room).unwrap();
    assert_eq!(ada.device.sync(&room).unwrap().received, 0);
    ada.says(&room, "today");
    assert_eq!((ada.sees(&room), ada.device.held_back(&room).unwrap().len()), (vec!["today".into()], 1));
    std::thread::sleep(std::time::Duration::from_millis((soon + 100).saturating_sub(now_ms() + AHEAD_MS)));
    assert_eq!(ada.device.sync(&room).unwrap().received, 1);
    assert!(ada.device.held_back(&room).unwrap().is_empty());
    // From now on it counts: what is said after it stands after it, and carries its time.
    ada.says(&room, "after that");
    bob.device.sync(&room).unwrap();
    for person in [&ada, &bob] {
        assert_eq!(person.sees(&room), ["today", "tomorrow", "after that"]);
        assert_eq!(person.device.room(&room).unwrap().messages[2].wall_ms, soon);
    }
}

/// Another device of `person` in the room, which has no card before it is linked.
fn linked(person: &mut Person, room: &SpaceId) -> Person {
    let mut other = Person::blank();
    other.device.join(&person.device.link(room).unwrap()).unwrap();
    assert!(other.device.sync(room).unwrap().waiting);
    person.device.confirm(room, &other.number(room)).unwrap();
    other.device.sync(room).unwrap();
    other
}

#[test]
fn two_devices_of_one_person_are_that_person_to_everybody() {
    let (mut ada, mut bob, room) = two(&relay());
    let mut phone = linked(&mut ada, &room);
    assert_eq!(phone.device.card().unwrap(), ada.device.card().unwrap());
    // Both write while neither has a network.
    ada.online(false);
    phone.online(false);
    ada.says(&room, "from the laptop");
    phone.says(&room, "from the phone");
    for person in [&mut ada, &mut phone, &mut bob] {
        person.online(true);
        person.device.sync(&room).unwrap();
    }
    ada.device.sync(&room).unwrap();
    for (person, standing) in [(&ada, Standing::Me), (&phone, Standing::Me), (&bob, Standing::Contact)] {
        let seen = person.device.room(&room).unwrap();
        assert_eq!(texts(&seen), ["from the laptop", "from the phone"]);
        assert_ne!(seen.messages[0].device, seen.messages[1].device);
        for message in &seen.messages {
            let member = &seen.members[&message.device];
            assert_eq!((member.standing, member.card.as_ref().unwrap().address()), (standing, "ada@example.org"));
        }
    }
    // A newer card goes to both.
    let relay = "https://relay.example.org/relay/konversacio";
    ada.device.issue("ada@example.com", None, Some(relay)).unwrap();
    phone.device.sync(&room).unwrap();
    assert_eq!(phone.device.card().unwrap().address(), "ada@example.com");
    bob.device.sync(&room).unwrap();
    let seen = bob.device.room(&room).unwrap();
    assert_eq!(seen.members.values().filter(|m| m.card.as_ref().unwrap().address() == "ada@example.com").count(), 2);
}

#[test]
fn a_linked_device_has_neither_the_key_nor_the_right_to_manage() {
    let (mut ada, mut bob, room) = two(&relay());
    let mut phone = linked(&mut ada, &room);
    assert!(phone.device.streams().store().setting(None, "seed").unwrap().is_none());
    assert!(phone.device.issue("ada@example.org", None, None).is_err());
    assert!(phone.device.found("Shed", None).is_err());
    assert!(phone.device.link(&room).is_err());
    phone.knows(&bob);
    assert!(phone.device.invite(&room, "bob@example.net").is_err());
    assert!(phone.device.appoint(&room, "bob@example.net").is_err());
    assert!(phone.device.remove(&room, "bob@example.net").is_err());
    assert_eq!(phone.device.rooms().unwrap().0.len(), 1);
    // Nobody broke a rule, and the founder is still there.
    assert_eq!(ada.device.room(&room).unwrap().state, State::Open);
    // A link is for a device without a card.
    assert!(bob.device.join(&ada.device.link(&room).unwrap()).is_err());

    // The phone is lost.
    phone.says(&room, "where am I?");
    ada.device.sync(&room).unwrap();
    let lost = ada.device.room(&room).unwrap().messages[0].device.clone();
    ada.device.remove(&room, &lost).unwrap();
    ada.says(&room, "my phone is gone");
    assert!(matches!(phone.device.sync(&room), Err(Error::Removed)));
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.sees(&room), ["where am I?", "my phone is gone"]);
    assert_eq!(phone.sees(&room), ["where am I?"]);
}

/// A member who manages nothing has a second device, too.
#[test]
fn a_linked_device_comes_in_once_its_person_confirmed_it() {
    let (mut ada, mut bob, room) = two(&relay());
    ada.says(&room, "said before");
    let mut tablet = Person::blank();
    tablet.device.join(&bob.device.link(&room).unwrap()).unwrap();
    bob.device.sync(&room).unwrap();
    assert!(tablet.device.sync(&room).unwrap().waiting);
    assert_eq!(ada.device.present(&room).unwrap().len(), 2);
    bob.restart();
    assert_eq!(bob.device.asking(&room).unwrap(), [Asking { address: None, devices: 1 }]);
    let number = tablet.number(&room);
    assert_eq!(number.split(' ').map(str::len).collect::<Vec<_>>(), [4; 6]);
    bob.device.confirm(&room, &number.replace(' ', "")).unwrap();
    assert!(bob.device.asking(&room).unwrap().is_empty() && bob.device.unconfirmed(&room).unwrap().is_empty());
    tablet.device.sync(&room).unwrap();
    assert_eq!(tablet.device.number(&room).unwrap(), None);
    tablet.says(&room, "I am Bob's");
    ada.device.sync(&room).unwrap();
    let seen = ada.device.room(&room).unwrap();
    assert_eq!(seen.members[&seen.messages[1].device].standing, Standing::Contact);
    assert_eq!(ada.device.present(&room).unwrap().len(), 3);
}

/// Somebody else has the link or the invitation, too, and was faster: the number decides.
#[test]
fn whoever_found_an_invitation_or_a_link_does_not_come_in() {
    let relay = relay();
    for links in [false, true] {
        let (mut ada, _bob, room) = two(&relay);
        ada.says(&room, "said before");
        let cleo = Person::new("cleo@example.com", &relay);
        ada.knows(&cleo);
        let (mut right, mut thief) =
            if links { (Person::blank(), Person::blank()) } else { (cleo, Person::new("eve@example.com", &relay)) };
        let secret = if links { ada.device.link(&room) } else { ada.device.invite(&room, "cleo@example.com") }.unwrap();
        thief.device.join(&secret).unwrap();
        right.device.join(&secret).unwrap();
        assert!(ada.device.sync(&room).unwrap().added.is_empty());
        let address = (!links).then(|| "cleo@example.com".to_owned());
        assert_eq!(ada.device.asking(&room).unwrap(), [Asking { address, devices: 2 }]);
        assert!(matches!(ada.device.confirm(&room, "0000"), Err(Error::State(_))));

        ada.device.confirm(&room, &right.number(&room)).unwrap();
        assert!(!right.device.sync(&room).unwrap().waiting);
        assert_eq!(right.sees(&room), ["said before"]);
        // It was good once.
        assert!(matches!(ada.device.confirm(&room, &thief.number(&room)), Err(Error::State(_))));
        assert!(thief.device.sync(&room).unwrap().waiting);
        assert!(ada.device.asking(&room).unwrap().is_empty());
        assert_eq!(ada.device.present(&room).unwrap().len(), 3);
        ada.says(&room, "on we go");
    }
}

/// A break while somebody is let in: it goes on with the next synchronisation, or with the same number typed again.
#[test]
fn a_confirmed_device_is_its_persons_whatever_broke_off() {
    for (how, again) in [(Break::Before, false), (Break::After, false), (Break::Before, true), (Break::After, true)] {
        let (mut ada, mut bob, room) = two(&relay());
        let mut phone = Person::blank();
        phone.device.join(&ada.device.link(&room).unwrap()).unwrap();
        let number = phone.number(&room);
        *ada.network.breaks.lock().unwrap() = Some((1, how));
        assert!(matches!(ada.device.confirm(&room, &number), Err(Error::Spaces(_))), "{how:?}");
        ada.online(true);
        ada.restart();
        if again {
            ada.device.confirm(&room, &number).unwrap();
        } else {
            ada.device.sync(&room).unwrap();
        }
        assert!(ada.device.unconfirmed(&room).unwrap().is_empty());
        phone.device.sync(&room).unwrap();
        phone.says(&room, "it is me");
        bob.device.sync(&room).unwrap();
        assert_eq!(bob.device.present(&room).unwrap().len(), 3);
        let seen = bob.device.room(&room).unwrap();
        assert_eq!(seen.members[&seen.messages[0].device].standing, Standing::Contact);
    }
}

/// An invitation for Cleo, and Eve, who asks with it and whom Ada chooses by mistake. She is not let in yet.
fn eve_is_chosen(ada: &mut Person, room: &SpaceId, relay: &str) -> Person {
    let (cleo, mut eve) = (Person::new("cleo@example.com", relay), Person::new("eve@example.com", relay));
    ada.knows(&cleo);
    eve.device.join(&ada.device.invite(room, "cleo@example.com").unwrap()).unwrap();
    let asking = ada.device.sync(room).unwrap().asking;
    ada.device.streams().let_in(room, &asking[0].invitation, &asking[0].request).unwrap();
    eve
}

/// Eve came in and shows her card; Ada is told that she is not Cleo, and says nothing more.
fn is_warned(ada: &mut Person, eve: &mut Person, room: &SpaceId) {
    assert!(!eve.device.sync(room).unwrap().waiting);
    ada.device.sync(room).unwrap();
    assert_eq!(ada.standing(room, "eve@example.com"), Standing::NotInvited);
    assert!(matches!(ada.device.say(room, "secret", None), Err(Error::Stranger(who)) if who == "eve@example.com"));
    // It stays known when she is gone.
    ada.device.remove(room, "eve@example.com").unwrap();
    assert_eq!(ada.standing(room, "eve@example.com"), Standing::NotInvited);
    ada.says(room, "secret");
}

#[test]
fn a_wrong_guest_is_named_although_the_connection_broke_off() {
    for how in [Break::Before, Break::After] {
        let relay = relay();
        let (mut ada, _bob, room) = two(&relay);
        let mut eve = eve_is_chosen(&mut ada, &room, &relay);
        *ada.network.breaks.lock().unwrap() = Some((1, how));
        assert!(matches!(ada.device.sync(&room), Err(Error::Spaces(_))), "{how:?}");
        ada.online(true);
        ada.restart();
        is_warned(&mut ada, &mut eve, &room);
    }
}

#[test]
fn a_wrong_guest_is_named_although_the_answer_for_the_next_one_was_lost() {
    let relay = relay();
    let (mut ada, _bob, room) = two(&relay);
    let mut eve = eve_is_chosen(&mut ada, &room, &relay);
    // A second guest, chosen before the first is let in.
    let mut dan = Person::new("dan@example.org", &relay);
    ada.knows(&dan);
    let invitation = ada.device.invite(&room, "dan@example.org").unwrap();
    dan.device.join(&invitation).unwrap();
    let id = kernoid_spaces::streams::invitation_id(&invitation).unwrap();
    let request = dan.device.streams().asked_with(&room).unwrap().unwrap();
    ada.device.streams().let_in(&room, &id, &request).unwrap();
    *ada.network.breaks.lock().unwrap() = Some((2, Break::Before));
    assert!(matches!(ada.device.sync(&room), Err(Error::Spaces(_))));
    assert!(!dan.device.sync(&room).unwrap().waiting);
    is_warned(&mut ada, &mut eve, &room);
    assert_eq!(ada.standing(&room, "dan@example.org"), Standing::Contact);
}

/// The spaces below read on by themselves before some changes, and let in who was chosen: nobody gets a report of it.
#[test]
fn a_wrong_guest_is_named_who_came_in_without_a_report() {
    let relay = relay();
    let (mut ada, _bob, room) = two(&relay);
    let mut eve = eve_is_chosen(&mut ada, &room, &relay);
    ada.device.streams().read_on(&room).unwrap();
    assert!(!eve.device.sync(&room).unwrap().waiting);
    ada.device.streams().read_on(&room).unwrap();
    // Without a synchronisation of konversacio's own in between.
    assert!(matches!(ada.device.say(&room, "secret", None), Err(Error::Stranger(who)) if who == "eve@example.com"));
    is_warned(&mut ada, &mut eve, &room);
}

#[test]
fn nobody_is_let_in_while_the_room_stands_still() {
    let relay = relay();
    let (mut ada, mut bob, cleo, room) = three(&relay);
    let mut dan = Person::new("dan@example.org", &relay);
    ada.knows(&dan);
    dan.device.join(&ada.device.invite(&room, "dan@example.org").unwrap()).unwrap();
    ada.device.appoint(&room, "bob@example.net").unwrap();
    bob.device.sync(&room).unwrap();
    bob.device.streams().set_permissions(&room, &cleo.person(&room), &MANAGES).unwrap();
    let number = dan.number(&room);
    assert!(matches!(ada.device.confirm(&room, &number), Err(Error::Room(State::Usurped))));
    assert!(dan.device.sync(&room).unwrap().waiting);
    ada.device.dismiss(&room, "cleo@example.com").unwrap();
    ada.device.dismiss(&room, "bob@example.net").unwrap();
    ada.device.confirm(&room, &number).unwrap();
    assert!(!dan.device.sync(&room).unwrap().waiting);
}

#[test]
fn a_lost_device_is_removed_and_its_person_stays() {
    let (mut ada, mut bob, mut cleo, room) = three(&relay());
    let mut tablet = linked(&mut bob, &room);
    let hash = |person: &mut Person| person.device.streams().device_id(&room).unwrap().hex();
    let (of_ada, of_bob, of_tablet) = (hash(&mut ada), hash(&mut bob), hash(&mut tablet));
    // Bob manages nothing, and neither does Cleo.
    assert!(bob.device.remove_device(&room, &of_tablet).is_err());
    assert!(cleo.device.remove_device(&room, &of_tablet).is_err());
    ada.device.appoint(&room, "cleo@example.com").unwrap();
    cleo.device.sync(&room).unwrap();
    assert!(cleo.device.remove_device(&room, &of_ada).is_err());
    // Of the one that added the other, that is told.
    assert!(ada.device.remove_device(&room, &hash(&mut cleo)).is_err(), "her only device");
    assert_eq!(cleo.device.remove_device(&room, &of_tablet).unwrap(), Vec::<String>::new());
    assert!(matches!(tablet.device.sync(&room), Err(Error::Removed)));
    bob.says(&room, "still here");
    bob.device.sync(&room).unwrap();
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["still here"]);
    assert_eq!(ada.device.room(&room).unwrap().state, State::Open);

    let other = hash(&mut linked(&mut bob, &room));
    assert_eq!(ada.device.remove_device(&room, &of_bob).unwrap(), [other]);
    assert!(matches!(bob.device.sync(&room), Err(Error::Removed)));
}

/// What a relay withholds shows only once something later of the same device arrives, and it is lost to this device even if
/// the relay hands out everything again: it is not asked for a second time.
#[test]
fn what_a_relay_withholds_shows_late_and_does_not_come_back() {
    let (mut ada, mut bob, room) = two(&relay());
    bob.device.sync(&room).unwrap();
    bob.network.withholds.store(true, Ordering::SeqCst);
    ada.says(&room, "one");
    let report = bob.device.sync(&room).unwrap();
    bob.network.withholds.store(false, Ordering::SeqCst);
    assert_eq!(bob.network.withheld.lock().unwrap().len(), 1);
    // Nothing tells Bob that there was something.
    assert_eq!((report.received, report.missing), (0, 0));
    assert!(bob.device.incomplete(&room).unwrap().is_empty());

    ada.says(&room, "two");
    assert_eq!(bob.device.sync(&room).unwrap().missing, 1);
    bob.network.withheld.lock().unwrap().clear();
    assert_eq!(bob.device.sync(&room).unwrap().missing, 0);
    bob.restart();
    assert_eq!(bob.sees(&room), ["two"]);
    // It stays visible whose words are missing.
    let ada_device = ada.device.room(&room).unwrap().messages[0].device.clone();
    assert_eq!(bob.device.incomplete(&room).unwrap(), BTreeSet::from([ada_device]));
    assert!(ada.device.incomplete(&room).unwrap().is_empty());
}

/// Bob, whom the relay does not tell of a removal, goes on writing with the key that the one who was removed has.
#[test]
fn a_relay_can_hide_that_somebody_was_removed() {
    let relay = relay();
    let (mut ada, mut bob, room) = two(&relay);
    let mut eve = Person::new("eve@example.com", &relay);
    ada.knows(&eve);
    comes(&mut ada, &mut eve, &room, "eve@example.com");
    bob.device.sync(&room).unwrap();
    bob.network.old_roster.store(true, Ordering::SeqCst);
    ada.device.remove(&room, "eve@example.com").unwrap();
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.device.present(&room).unwrap().len(), 3);
    bob.says(&room, "only for Ada");
    assert_eq!(bob.device.queued(&room).unwrap(), 0);
    // Once Ada has written with the new key, Bob gets what he cannot read, and is told no more than that.
    ada.says(&room, "Eve is gone");
    assert_eq!(bob.device.sync(&room).unwrap().refused, 1);
    assert_eq!(bob.device.present(&room).unwrap().len(), 3);

    // An honest relay does not hand it to Eve.
    assert!(matches!(eve.device.sync(&room), Err(Error::Removed)));
    bob.network.old_roster.store(false, Ordering::SeqCst);
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.device.present(&room).unwrap().len(), 2);
    assert_eq!(bob.sees(&room), ["only for Ada", "Eve is gone"]);
}

/// One that was left over can still be confirmed for whom it was made after they were removed.
#[test]
fn who_was_removed_comes_back_with_an_old_invitation_but_not_unnoticed() {
    let (mut ada, mut bob, room) = two(&relay());
    let left_over = ada.device.invite(&room, "bob@example.net").unwrap();
    ada.device.remove(&room, "bob@example.net").unwrap();
    ada.says(&room, "Bob is gone");
    assert!(matches!(bob.device.sync(&room), Err(Error::Removed)));
    bob.device.streams().forget(&room).unwrap();
    bob.device.join(&left_over).unwrap();
    // Ada confirms him by mistake.
    ada.device.confirm(&room, &bob.number(&room)).unwrap();
    bob.device.sync(&room).unwrap();
    ada.device.sync(&room).unwrap();
    assert_eq!(bob.sees(&room), ["Bob is gone"]);
    assert!(matches!(ada.device.say(&room, "secret", None), Err(Error::Stranger(who)) if who == "bob@example.net"));

    // Removed again and invited anew, Bob is welcome.
    let here = ada.device.present(&room).unwrap();
    let seen = ada.device.room(&room).unwrap();
    let back = here.iter().find(|device| seen.members[*device].standing == Standing::NotInvited).unwrap();
    ada.device.remove(&room, back).unwrap();
    assert!(matches!(bob.device.sync(&room), Err(Error::Removed)));
    bob.device.streams().forget(&room).unwrap();
    comes(&mut ada, &mut bob, &room, "bob@example.net");
    ada.says(&room, "welcome back");
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.sees(&room), ["Bob is gone", "welcome back"]);
}

#[test]
fn only_founding_needs_an_account_at_the_relay() {
    let relay = kernoid_relay::testing::start_with_key(DOMAIN.scheme, "ada's key");
    let mut ada = Person::new("ada@example.org", &relay);
    // Bob's own relay is another one; there is nobody at it.
    let mut bob = Person::new("bob@example.net", "https://relay.example.net/relay/konversacio");
    ada.knows(&bob);
    assert!(ada.device.found("Garden", None).is_err());
    let (room, _) = ada.device.found("Garden", Some("ada's key")).unwrap();
    comes(&mut ada, &mut bob, &room, "bob@example.net");
    bob.says(&room, "without an account");
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["without an account"]);
    // Ada is no contact of Bob's: her address is no more than what her card says.
    assert_eq!(bob.standing(&room, "ada@example.org"), Standing::Unknown);
}

impl Person {
    /// Whether this person manages the room, as `other` sees it.
    fn manages(&self, other: &Person, room: &SpaceId) -> bool {
        other.device.rights(room).unwrap().administrators.contains(&self.person(room))
    }

    fn person(&self, room: &SpaceId) -> PersonId {
        self.device.person(room).unwrap()
    }

    fn state(&self, room: &SpaceId) -> State {
        self.device.room(room).unwrap().state
    }
}

const MANAGES: [Permission; 2] = [Permission::Write, Permission::Members];

#[test]
fn an_appointed_administrator_manages_until_dismissed() {
    let relay = relay();
    let (mut ada, mut bob, mut cleo, room) = three(&relay);
    assert!(matches!(bob.device.invite(&room, "cleo@example.com"), Err(Error::State(_))));
    assert!(matches!(bob.device.remove(&room, "cleo@example.com"), Err(Error::State(_))));
    ada.device.appoint(&room, "bob@example.net").unwrap();
    bob.device.sync(&room).unwrap();
    cleo.device.sync(&room).unwrap();
    assert!(bob.manages(&ada, &room) && bob.manages(&bob, &room) && bob.manages(&cleo, &room));

    // Ada is away: Bob does it all.
    bob.device.remove(&room, "cleo@example.com").unwrap();
    assert!(matches!(cleo.device.sync(&room), Err(Error::Removed)));
    let mut dan = Person::new("dan@example.org", &relay);
    bob.knows(&dan);
    comes(&mut bob, &mut dan, &room, "dan@example.org");
    dan.says(&room, "thanks, Bob");
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["thanks, Bob"]);
    assert_eq!(ada.device.present(&room).unwrap().len(), 3);

    // What Bob still had out when he was dismissed lets nobody in.
    let pending = bob.device.invite(&room, "cleo@example.com").unwrap();
    ada.device.dismiss(&room, "bob@example.net").unwrap();
    cleo.device.streams().forget(&room).unwrap();
    cleo.device.join(&pending).unwrap();
    assert!(matches!(bob.device.confirm(&room, &cleo.number(&room)), Err(Error::State(_))));
    assert!(cleo.device.sync(&room).unwrap().waiting);
    assert!(!bob.manages(&bob, &room));
    assert!(matches!(bob.device.remove(&room, "dan@example.org"), Err(Error::State(_))));
    bob.says(&room, "still a member");
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["thanks, Bob", "still a member"]);
}

#[test]
fn only_a_contact_is_appointed_and_only_by_the_founder() {
    let relay = relay();
    let (mut ada, mut bob, _cleo, room) = three(&relay);
    let mut eve = Person::new("eve@example.com", &relay);
    comes(&mut ada, &mut eve, &room, "bob@example.net");
    assert!(ada.device.appoint(&room, "eve@example.com").is_err());
    ada.device.remove(&room, "eve@example.com").unwrap();
    ada.device.appoint(&room, "bob@example.net").unwrap();
    ada.device.appoint(&room, "cleo@example.com").unwrap();
    for refused in [
        bob.device.appoint(&room, "cleo@example.com"),
        bob.device.dismiss(&room, "cleo@example.com"),
        bob.device.remove(&room, "cleo@example.com"),
        bob.device.remove(&room, "ada@example.org"),
    ] {
        assert!(matches!(refused, Err(Error::State(_))));
    }
    assert_eq!(bob.state(&room), State::Open);
}

/// The relay takes one change after the other: of two that contradict each other the first holds, for everybody.
#[test]
fn of_two_contradicting_changes_the_first_at_the_relay_holds() {
    let (mut ada, mut bob, mut cleo, room) = three(&relay());
    ada.device.appoint(&room, "bob@example.net").unwrap();
    bob.device.sync(&room).unwrap();
    // Bob does not know yet that he was dismissed when he removes Cleo.
    bob.network.old_roster.store(true, Ordering::SeqCst);
    ada.device.dismiss(&room, "bob@example.net").unwrap();
    let refused = bob.device.remove(&room, "cleo@example.com");
    assert!(matches!(refused, Err(Error::Spaces(SyncError::Refused { status: 409, .. }))), "{refused:?}");
    bob.network.old_roster.store(false, Ordering::SeqCst);
    for person in [&mut ada, &mut bob, &mut cleo] {
        person.device.sync(&room).unwrap();
        assert_eq!(person.device.present(&room).unwrap().len(), 3);
    }
    assert!(!bob.manages(&bob, &room));

    // The other way round, the removal came first and stays.
    ada.device.appoint(&room, "bob@example.net").unwrap();
    bob.device.remove(&room, "cleo@example.com").unwrap();
    ada.device.dismiss(&room, "bob@example.net").unwrap();
    assert!(matches!(cleo.device.sync(&room), Err(Error::Removed)));
    // Both remove the same person: the second is told that they are gone.
    assert!(matches!(ada.device.remove(&room, "cleo@example.com"), Err(Error::State(_))));
}

/// Bob's program does not keep to the rule. What it does cannot be prevented, but everybody sees it and stops writing.
#[test]
fn an_administrator_who_appoints_others_stops_the_room_until_the_founder_settles_it() {
    let (mut ada, mut bob, mut cleo, room) = three(&relay());
    ada.device.appoint(&room, "bob@example.net").unwrap();
    let (offender, accomplice) = (bob.person(&room), cleo.person(&room));
    bob.device.streams().set_permissions(&room, &accomplice, &MANAGES).unwrap();
    for person in [&mut ada, &mut bob, &mut cleo] {
        person.device.sync(&room).unwrap();
        assert_eq!(person.state(&room), State::Usurped);
        assert!(matches!(person.device.say(&room, "on", None), Err(Error::Room(State::Usurped))));
        let offenders = person.device.rights(&room).unwrap().offenders;
        assert_eq!(offenders, BTreeSet::from([offender.clone(), accomplice.clone()]));
    }
    ada.device.dismiss(&room, "cleo@example.com").unwrap();
    assert_eq!(ada.state(&room), State::Usurped);
    ada.device.dismiss(&room, "bob@example.net").unwrap();
    ada.says(&room, "settled");
    cleo.device.sync(&room).unwrap();
    assert_eq!(cleo.sees(&room), ["settled"]);
    // Forgiven: whoever the founder appoints anew starts afresh.
    ada.device.appoint(&room, "bob@example.net").unwrap();
    assert_eq!(ada.state(&room), State::Open);
}

/// Only the founder settles a breach: giving the right back does not, and nobody else changes anything until then.
#[test]
fn a_stopped_room_waits_for_the_founder_whatever_the_others_do() {
    let (mut ada, mut bob, mut cleo, room) = three(&relay());
    let mut dan = Person::new("dan@example.org", "http://127.0.0.1:1/relay/konversacio");
    ada.knows(&dan);
    comes(&mut ada, &mut dan, &room, "dan@example.org");
    ada.device.appoint(&room, "bob@example.net").unwrap();
    ada.device.appoint(&room, "dan@example.org").unwrap();
    let (offender, accomplice) = (bob.person(&room), cleo.person(&room));
    bob.device.sync(&room).unwrap();
    bob.device.streams().set_permissions(&room, &accomplice, &MANAGES).unwrap();
    bob.device.streams().set_permissions(&room, &accomplice, &[Permission::Write]).unwrap();
    bob.device.streams().set_permissions(&room, &offender, &[Permission::Write]).unwrap();
    for person in [&mut ada, &mut bob, &mut cleo, &mut dan] {
        person.device.sync(&room).unwrap();
        assert_eq!(person.state(&room), State::Usurped);
        assert_eq!(person.device.rights(&room).unwrap().offenders, BTreeSet::from([offender.clone()]));
        assert!(matches!(person.device.say(&room, "on", None), Err(Error::Room(State::Usurped))));
        assert!(matches!(person.device.invite(&room, "bob@example.net"), Err(Error::Room(State::Usurped))));
    }
    // Dan is an administrator and did nothing wrong; he waits like everybody.
    assert!(matches!(dan.device.remove(&room, "cleo@example.com"), Err(Error::Room(State::Usurped))));
    ada.device.dismiss(&room, "bob@example.net").unwrap();
    dan.device.sync(&room).unwrap();
    dan.says(&room, "on we go");
}

/// The founder has three ways to let a room go on: dismiss, remove, or appoint anew.
#[test]
fn the_founder_lets_a_stopped_room_go_on_by_removing_or_forgiving() {
    for forgives in [false, true] {
        let (mut ada, mut bob, mut cleo, room) = three(&relay());
        ada.device.appoint(&room, "bob@example.net").unwrap();
        let accomplice = cleo.person(&room);
        bob.device.sync(&room).unwrap();
        bob.device.streams().set_permissions(&room, &accomplice, &MANAGES).unwrap();
        let settles = if forgives { Device::appoint } else { Device::remove };
        settles(&mut ada.device, &room, "bob@example.net").unwrap();
        // Cleo was never appointed by the founder, whatever becomes of Bob.
        assert_eq!(ada.state(&room), State::Usurped);
        settles(&mut ada.device, &room, "cleo@example.com").unwrap();
        assert_eq!(ada.state(&room), State::Open);
        ada.says(&room, "settled");
        if forgives {
            cleo.device.sync(&room).unwrap();
            assert_eq!(cleo.sees(&room), ["settled"]);
            assert!(cleo.manages(&cleo, &room) && bob.manages(&cleo, &room));
        } else {
            assert!(matches!(bob.device.sync(&room), Err(Error::Removed)));
        }
    }
}

/// What was written before its writer heard of the breach still goes out, with the synchronisation that tells them.
#[test]
fn what_waited_is_sent_into_a_stopped_room() {
    let (mut ada, mut bob, mut cleo, room) = three(&relay());
    ada.device.appoint(&room, "bob@example.net").unwrap();
    let accomplice = cleo.person(&room);
    bob.device.sync(&room).unwrap();
    cleo.online(false);
    cleo.says(&room, "knows nothing of it");
    bob.device.streams().set_permissions(&room, &accomplice, &MANAGES).unwrap();
    cleo.online(true);
    cleo.device.sync(&room).unwrap();
    assert_eq!(cleo.state(&room), State::Usurped);
    ada.device.sync(&room).unwrap();
    assert_eq!(ada.sees(&room), ["knows nothing of it"]);
}

/// The worst an administrator can do: nobody is left to settle it, and the others begin a new room.
#[test]
fn an_administrator_who_puts_the_founder_out_ends_the_room() {
    for only_the_right in [false, true] {
        let (mut ada, mut bob, mut cleo, room) = three(&relay());
        cleo.says(&room, "said before");
        ada.device.appoint(&room, "bob@example.net").unwrap();
        let founder = ada.person(&room);
        if only_the_right {
            bob.device.streams().set_permissions(&room, &founder, &[Permission::Write]).unwrap();
            ada.device.sync(&room).unwrap();
            assert!(ada.device.dismiss(&room, "bob@example.net").is_err());
        } else {
            bob.device.streams().remove_person(&room, &founder).unwrap();
            assert!(matches!(ada.device.sync(&room), Err(Error::Removed)));
        }
        cleo.device.sync(&room).unwrap();
        assert_eq!(cleo.state(&room), State::Founderless);
        assert!(matches!(cleo.device.say(&room, "on", None), Err(Error::Room(State::Founderless))));
        assert_eq!(cleo.sees(&room), ["said before"]);
    }
}

#[test]
fn a_founder_whose_device_is_lost_comes_back_with_the_code() {
    let relay = relay();
    let (mut ada, mut bob) = (Person::new("ada@example.org", &relay), Person::new("bob@example.net", &relay));
    ada.knows(&bob);
    bob.knows(&ada);
    let (room, code) = ada.device.found("Garden", None).unwrap();
    comes(&mut ada, &mut bob, &room, "bob@example.net");
    ada.says(&room, "before");
    let lost = ada.device.streams().device_id(&room).unwrap().hex();

    // A new device: a new key too, as the prototype has no way to take the old one along.
    let mut new_ada = Person::new("ada@example.org", &relay);
    new_ada.device.recover(&room, &code).unwrap();
    assert_eq!(new_ada.sees(&room), ["before"]);
    new_ada.knows(&bob);
    new_ada.device.remove(&room, &lost).unwrap();
    assert!(matches!(ada.device.sync(&room), Err(Error::Removed)));
    new_ada.device.appoint(&room, "bob@example.net").unwrap();
    new_ada.says(&room, "back again");
    bob.device.sync(&room).unwrap();
    assert_eq!(bob.sees(&room), ["before", "back again"]);
    assert!(bob.manages(&bob, &room));
    // Bob is warned, as with any other key under a known address.
    let seen = bob.device.room(&room).unwrap();
    assert!(seen.members.values().any(|member| member.standing == Standing::OtherKey));
}

/// Without device and code the founder is gone for good. Administrators carry on; without any, the members still write, but
/// nobody comes in or is removed any more.
#[test]
fn without_the_founder_administrators_carry_on_and_without_them_the_members_stay_as_they_are() {
    let relay = relay();
    let (mut ada, mut bob, mut cleo, room) = three(&relay);
    ada.device.appoint(&room, "bob@example.net").unwrap();
    bob.device.sync(&room).unwrap();
    drop(ada);
    let mut dan = Person::new("dan@example.org", &relay);
    bob.knows(&dan);
    comes(&mut bob, &mut dan, &room, "dan@example.org");
    assert!(bob.device.appoint(&room, "cleo@example.com").is_err());
    drop(bob);
    dan.says(&room, "just us");
    cleo.device.sync(&room).unwrap();
    cleo.says(&room, "yes");
    dan.device.sync(&room).unwrap();
    assert_eq!(dan.sees(&room), ["just us", "yes"]);
    assert!(cleo.device.remove(&room, "dan@example.org").is_err());
    assert!(cleo.device.invite(&room, "bob@example.net").is_err());
}

/// An invitation of one administrator is left over when another removes its guest.
#[test]
fn a_left_over_invitation_shows_also_after_another_administrator_removed_the_guest() {
    let (mut ada, mut bob, mut cleo, room) = three(&relay());
    ada.device.appoint(&room, "bob@example.net").unwrap();
    let left_over = ada.device.invite(&room, "cleo@example.com").unwrap();
    bob.device.remove(&room, "cleo@example.com").unwrap();
    cleo.device.streams().forget(&room).unwrap();
    cleo.device.join(&left_over).unwrap();
    ada.device.confirm(&room, &cleo.number(&room)).unwrap();
    cleo.device.sync(&room).unwrap();
    ada.device.sync(&room).unwrap();
    assert!(matches!(ada.device.say(&room, "secret", None), Err(Error::Stranger(who)) if who == "cleo@example.com"));
}
