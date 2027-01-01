// SPDX-License-Identifier: MIT
//! What events add up to when their writers do not keep to the rules – signed here directly, as a foreign program could.

use std::collections::BTreeMap;

use kernoid_core::SpaceId;
use kernoid_core::log::{Event, Hlc};
use kernoid_crypt::pq::HybridKeys;
use kernoid_crypt::signed::{Signed, device_of};
use konversacio_core::DOMAIN;
use konversacio_core::card::{Card, Content, belongs};
use konversacio_core::contact::Contacts;
use konversacio_core::room::{Body, Known, Message, Room, Standing, State};
use serde_json::{Value, json};

const NOW_MS: u64 = 1_800_000_000_000;

/// The event of `keys` that follows `before`, at a time of the writer's choice.
fn says(keys: &HybridKeys, before: Option<&Signed>, wall_ms: u64, payload: &Value) -> Signed {
    let time = Hlc { wall_ms, counter: 0, device: device_of(keys.verifying()) };
    let (seq, prev) = before.map_or((1, None), |before| (before.event().seq + 1, Some(before.id())));
    Signed::sign(Event::new(time, seq, prev, payload).unwrap(), keys).unwrap()
}

fn begins(name: &str) -> Value {
    json!({ "kind": "room", "edition": 0, "sort": "team", "name": name })
}

fn seen(founder: &HybridKeys, events: &[Signed]) -> Room {
    let founder = device_of(founder.verifying()).to_string();
    seen_in(&SpaceId::generate(NOW_MS), &founder, events, &BTreeMap::new())
}

fn seen_in(room: &SpaceId, founder: &str, events: &[Signed], persons: &BTreeMap<String, String>) -> Room {
    let (contacts, invited) = (Contacts::default(), BTreeMap::new());
    let me = Some(HybridKeys::generate(DOMAIN).verifying().id());
    Room::of(events, &Known { room, founder, me, persons, contacts: &contacts, invited: &invited })
}

fn text(message: &Message) -> &str {
    if let Body::Text(text) = &message.body { text } else { "-" }
}

#[test]
fn a_founder_who_signs_two_beginnings_has_a_disputed_room() {
    let ada = HybridKeys::generate(DOMAIN);
    let (one, two) = (says(&ada, None, NOW_MS, &begins("Garden")), says(&ada, None, NOW_MS + 1, &begins("Trap")));
    let room = seen(&ada, &[one.clone(), one.clone()]);
    assert_eq!((room.name.as_str(), room.state), ("Garden", State::Open));
    for events in [[one.clone(), two.clone()], [two, one]] {
        assert_eq!(seen(&ada, &events).state, State::Disputed);
    }
}

/// Nothing tells that a message was dated back, though its writer had written later ones already. `docs/protocol.md`
/// names it.
#[test]
fn what_is_dated_back_stands_among_the_old() {
    let (ada, bob) = (HybridKeys::generate(DOMAIN), HybridKeys::generate(DOMAIN));
    let message = |text: &str| json!({ "kind": "message", "text": text });
    let begin = says(&ada, None, NOW_MS, &begins("Garden"));
    let question = says(&ada, Some(&begin), NOW_MS + 1000, &message("who was it?"));
    let answer = says(&bob, None, NOW_MS + 2000, &message("not me"));
    let late = says(&bob, Some(&answer), NOW_MS + 500, &message("I said so at once"));
    let room = seen(&ada, &[begin, question, answer, late]);
    let texts: Vec<_> = room.messages.iter().map(text).collect();
    assert_eq!(texts, ["I said so at once", "who was it?", "not me"]);
}

/// A device says whose another one is only if the list of members has both as the same person's, and with a proof.
#[test]
fn a_device_speaks_for_another_of_its_person_and_for_nobody_elses() {
    let (person, laptop, phone) =
        (HybridKeys::generate(DOMAIN), HybridKeys::generate(DOMAIN), HybridKeys::generate(DOMAIN));
    let name = |keys: &HybridKeys| device_of(keys.verifying()).to_string();
    let content = Content { address: "ada@example.org".into(), name: None, ways: vec![], until: NOW_MS / 1000 + 60 };
    let card = Card::issue(&person, None, content, NOW_MS).unwrap();
    let room = SpaceId::generate(NOW_MS);
    let begin = says(&laptop, None, NOW_MS, &begins("Garden"));
    let standing = |proof: &Value, persons: &[(&HybridKeys, &str)]| {
        let speaks = json!({ "kind": "member", "card": card.to_value(), "proof": proof, "device": name(&phone) });
        let events = [begin.clone(), says(&laptop, Some(&begin), NOW_MS + 1, &speaks)];
        let persons = persons.iter().map(|(keys, person)| (name(keys), (*person).to_owned())).collect();
        seen_in(&room, &name(&laptop), &events, &persons).members.get(&name(&phone)).map(|member| member.standing)
    };
    let proof = belongs(&person, &room, &name(&phone), NOW_MS).unwrap();
    assert_eq!(standing(&proof, &[(&laptop, "ada"), (&phone, "ada")]), Some(Standing::Unknown));
    assert_eq!(standing(&proof, &[(&laptop, "ada"), (&phone, "bob")]), None);
    assert_eq!(standing(&proof, &[]), None);
    let for_laptop = belongs(&person, &room, &name(&laptop), NOW_MS).unwrap();
    assert_eq!(standing(&for_laptop, &[(&laptop, "ada"), (&phone, "ada")]), None);
}
