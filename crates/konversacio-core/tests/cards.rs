// SPDX-License-Identifier: MIT
//! Contact cards, contacts and the way two people have in common.

use konversacio_core::DOMAIN;
use konversacio_core::card::{Card, CardError, Content, Way, belongs, is_safe};
use konversacio_core::contact::{Contacts, Refused, Taken, agree};
use konversacio_core::room::Sort;

use kernoid_core::SpaceId;
use kernoid_crypt::pq::HybridKeys;
use serde_json::json;

const NOW: u64 = 1_800_000_000;
const NOW_MS: u64 = NOW * 1000;

fn content(address: &str) -> Content {
    let ways = vec![Way::space("https://relay.example/relay/konversacio/").unwrap()];
    Content { address: address.into(), name: Some("Ada".into()), ways, until: NOW + 100 }
}

fn card(keys: &HybridKeys, before: Option<&Card>, address: &str) -> Card {
    Card::issue(keys, before, content(address), NOW_MS).unwrap()
}

#[test]
fn a_card_is_read_as_it_was_written_and_not_when_a_word_of_it_changed() {
    let keys = HybridKeys::generate(DOMAIN);
    let card = card(&keys, None, "ada@example.org");
    let text = card.to_value().to_string();
    assert_eq!(Card::read(text.as_bytes()).unwrap(), card);
    assert_eq!(card.content().ways[0].relay(), Some("https://relay.example/relay/konversacio"));

    let changed = text.replace("ada@example.org", "eve@example.org");
    assert_ne!(changed, text);
    assert!(Card::read(changed.as_bytes()).is_err());

    // Another key beside a whole signature.
    let mut other = card.to_value();
    other["key"] =
        Card::issue(&HybridKeys::generate(DOMAIN), None, content("a@b"), NOW_MS).unwrap().to_value()["key"].clone();
    assert!(Card::of(&other).is_err());

    // What is not signed has no place on it.
    let mut more = card.to_value();
    more["note"] = "call me".into();
    assert!(matches!(Card::of(&more), Err(CardError::Form(_))));
}

#[test]
fn a_proof_is_no_card_and_holds_for_one_room_and_one_device() {
    let keys = HybridKeys::generate(DOMAIN);
    let card = card(&keys, None, "ada@example.org");
    let (room, other) = (SpaceId::generate(NOW_MS), SpaceId::generate(NOW_MS + 1));
    let proof = belongs(&keys, &room, "aa", NOW_MS).unwrap();
    assert!(card.vouches(&proof, &room, "aa"));
    assert!(!card.vouches(&proof, &other, "aa"));
    assert!(!card.vouches(&proof, &room, "bb"));
    assert!(!card.vouches(&json!({}), &room, "aa"));

    let mut as_card = card.to_value();
    as_card["signed"] = proof;
    assert!(matches!(Card::of(&as_card), Err(CardError::Form(_))));
}

#[test]
fn an_older_card_a_second_history_and_another_key_are_refused() {
    let keys = HybridKeys::generate(DOMAIN);
    let first = card(&keys, None, "ada@example.org");
    let second = card(&keys, Some(&first), "ada@example.org");
    let third = card(&keys, Some(&second), "ada@example.net");
    let mut contacts = Contacts::default();
    assert_eq!(contacts.take(first.clone(), NOW, false), Ok(Taken::New));
    assert_eq!(contacts.take(first.clone(), NOW, false), Ok(Taken::Same));
    assert_eq!(contacts.take(second.clone(), NOW, false), Ok(Taken::Newer));
    assert_eq!(contacts.take(first.clone(), NOW, false), Err(Refused::Older { known: 2, found: 1 }));

    // The same number with another content, and a next one that follows it.
    let forked = card(&keys, Some(&first), "ada@evil.example");
    assert_eq!(contacts.take(forked.clone(), NOW, false), Err(Refused::Forked));
    let after = card(&keys, Some(&forked), "ada@example.org");
    assert_eq!(contacts.take(after, NOW, false), Err(Refused::Forked));

    let stranger = card(&HybridKeys::generate(DOMAIN), None, "ada@example.org");
    assert_eq!(contacts.take(stranger.clone(), NOW, false), Err(Refused::OtherKey));
    assert_eq!(contacts.at("ada@example.org").unwrap().person(), first.person());
    // The address may change, the key says who it is.
    assert_eq!(contacts.take(third, NOW, false), Ok(Taken::Newer));
    assert!(contacts.at("ada@example.org").is_none());

    let mut contacts = Contacts::of(&contacts.to_value()).unwrap();
    assert_eq!(contacts.iter().count(), 1);
    assert_eq!(contacts.take(second, NOW + 100, false), Err(Refused::Card(CardError::Expired)));
    let mut contacts = Contacts::default();
    contacts.take(first, NOW, false).unwrap();
    assert_eq!(contacts.take(stranger, NOW, true), Ok(Taken::Replaced));
    assert_eq!(contacts.iter().count(), 1);
}

#[test]
fn a_way_nobody_knows_is_kept_and_never_chosen_and_none_in_common_is_said() {
    let keys = HybridKeys::generate(DOMAIN);
    let mine = card(&HybridKeys::generate(DOMAIN), None, "me@example.org");
    let mut other = content("ada@example.org");
    let pigeon: Way = serde_json::from_value(json!({ "way": "pigeon", "loft": 7 })).unwrap();
    other.ways = vec![pigeon.clone()];
    let theirs = Card::issue(&keys, None, other.clone(), NOW_MS).unwrap();
    let theirs = Card::of(&theirs.to_value()).unwrap();
    assert_eq!(theirs.content().ways, [pigeon]);
    assert_eq!(agree(&Sort::Team, &mine, &theirs).unwrap_err().theirs, ["pigeon"]);

    other.ways.extend(content("a@b").ways);
    let theirs = Card::issue(&keys, None, other, NOW_MS).unwrap();
    assert_eq!(agree(&Sort::Team, &mine, &theirs), Ok("https://relay.example/relay/konversacio"));
    // Of a room nobody knows, nobody knows what it needs.
    assert!(agree(&Sort::Other("stage".into()), &mine, &theirs).is_err());
}

#[test]
fn what_would_mislead_does_not_go_on_a_card() {
    for safe in ["https://a.example/x", "http://127.0.0.1:80/x", "http://localhost/x", "http://[::1]:8/x"] {
        assert!(is_safe(safe), "{safe}");
    }
    let unsafe_ =
        ["http://a.example", "http://127.0.0.1.a.example", "http://localhost@a.example", "ftp://a", "https://", ""];
    for address in unsafe_ {
        assert!(!is_safe(address), "{address}");
    }
    let keys = HybridKeys::generate(DOMAIN);
    for address in ["ada", "@b", "a@", "a@b@c", "a b@c", "a\n@b", "a\u{202e}@b"] {
        let issued = Card::issue(&keys, None, Content { address: address.into(), ..content("a@b") }, NOW_MS);
        assert!(issued.is_err(), "{address:?}");
    }
}
