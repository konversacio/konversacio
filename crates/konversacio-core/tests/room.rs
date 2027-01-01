// SPDX-License-Identifier: MIT
//! What events add up to when their writers do not keep to the rules – signed here directly, as a foreign program could.

use std::collections::BTreeMap;

use kernoid_core::SpaceId;
use kernoid_core::log::{Event, Hlc};
use kernoid_crypt::pq::HybridKeys;
use kernoid_crypt::signed::{Signed, device_of};
use konversacio_core::DOMAIN;
use konversacio_core::contact::Contacts;
use konversacio_core::room::{Body, Known, Message, Room, State};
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
    let (room, contacts, invited) = (SpaceId::generate(NOW_MS), Contacts::default(), BTreeMap::new());
    let me = HybridKeys::generate(DOMAIN).verifying().id();
    Room::of(events, &Known { room: &room, founder: &founder, me, contacts: &contacts, invited: &invited })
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
