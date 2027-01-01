// SPDX-License-Identifier: AGPL-3.0-or-later
//! The program itself: two people on two devices – two folders, a process for each command – over a relay behind a line
//! that is cut for a while.

mod common;

use std::sync::atomic::Ordering;

use common::{Folder, acquainted, line, run, try_run};
use kernoid_crypt::stream::Permission;

#[test]
fn two_devices_talk_through_a_relay_although_one_line_is_cut_for_a_while() {
    let all = Folder(std::env::temp_dir().join(format!("konversacio-program-{}", std::process::id())));
    let (ada, bob) = (&all.0.join("ada"), &all.0.join("bob"));
    let relay = kernoid_relay::testing::start("konversacio");
    let (for_bob, cut) = line(&relay);
    acquainted((ada, &relay), (bob, &for_bob));

    let found = run(ada, &["found", "Garden"]);
    let (room, code) = found.trim().split_once('\n').unwrap();
    let code = code.rsplit_once(": ").unwrap().1;
    // Bob's line to the same relay: an invitation names the relay as whoever invites reaches it.
    let invitation = run(ada, &["invite", room, "bob@example.net"]).replace(&relay, &for_bob);
    let joined = run(bob, &["join", invitation.trim()]);
    let number = joined.trim().rsplit_once(": ").unwrap().1;
    assert!(run(bob, &["rooms"]).contains(&format!("waiting to be let in; the number to confirm: {number}")));
    let asks = run(ada, &["sync"]);
    assert!(asks.contains("1 asking to come in"), "{asks}");
    assert!(
        asks.contains("SOMEBODY ASKS TO COME IN with the invitation for bob@example.net") && !asks.contains(number)
    );
    assert!(run(ada, &["read", room]).contains("SOMEBODY ASKS TO COME IN"));
    assert!(try_run(ada, &["confirm", room, "1234"]).unwrap_err().contains("nobody who asks has this number"));
    run(ada, &["confirm", room, number]);
    assert!(!run(ada, &["read", room]).contains("SOMEBODY ASKS"));
    run(bob, &["sync"]);
    run(ada, &["say", room, "hello"]);
    run(bob, &["sync"]);
    assert!(run(bob, &["read", room]).contains("ada@example.org: hello"));

    cut.store(true, Ordering::SeqCst);
    assert!(run(bob, &["say", room, "from the tunnel"]).contains("still to send"));
    assert!(try_run(bob, &["sync"]).unwrap_err().contains("cannot be reached"));
    run(ada, &["say", room, "are you there?"]);
    run(ada, &["sync"]);
    assert!(!run(ada, &["read", room]).contains("tunnel"));

    cut.store(false, Ordering::SeqCst);
    run(bob, &["sync"]);
    run(ada, &["sync"]);
    let said = |folder| -> Vec<String> {
        let text = run(folder, &["read", room]);
        text.lines().skip(2).map(str::to_owned).collect()
    };
    let (at_ada, at_bob) = (said(ada), said(bob));
    assert_eq!(at_ada, at_bob);
    let ends = ["ada@example.org: hello", "bob@example.net: from the tunnel", "ada@example.org: are you there?"];
    assert_eq!(at_ada.len(), 3);
    assert!(at_ada.iter().zip(ends).all(|(line, end)| line.ends_with(end)), "{at_ada:?}");

    run(ada, &["appoint", room, "bob@example.net"]);
    run(bob, &["sync"]);
    assert!(run(bob, &["read", room]).contains("bob@example.net (administrator)"));

    // Bob breaks the rule with a program of his own: both are told, and Ada settles it.
    {
        let mut device = konversacio_service::Device::open(bob).unwrap();
        let id = room.parse().unwrap();
        let bob = device.person(&id).unwrap();
        let gives = [Permission::Write, Permission::Members];
        device.streams().set_permissions(&id, &bob, &gives).unwrap();
    }
    assert!(run(ada, &["sync"]).contains("\n    stopped: "));
    let (at_ada, at_bob) = (run(ada, &["read", room]), run(bob, &["read", room]));
    // In which order the people in the room are named depends on their keys.
    assert!(at_ada.contains("bob@example.net (administrator) [BROKE THE RULES]"), "{at_ada}");
    assert!(at_ada.contains("\nnobody writes until you have settled it"), "{at_ada}");
    assert!(at_bob.contains("nobody writes until the founder has settled it"), "{at_bob}");
    assert!(try_run(ada, &["say", room, "on"]).unwrap_err().contains("cannot write here: stopped"));
    run(ada, &["dismiss", room, "bob@example.net"]);
    run(ada, &["say", room, "on"]);
    // Ada's device is lost; the new one removes it.
    let new_ada = &all.0.join("new-ada");
    run(new_ada, &["new", "ada@example.org", "--relay", &relay]);
    run(new_ada, &["recover", room, code]);
    let text = run(new_ada, &["read", room]);
    // Both devices are the founder's until the lost one is removed, by the hash that is printed with it.
    assert_eq!(text.matches(" (founder) (").count(), 2, "{text}");
    let lost = text.split("ada@example.org [key not known] (founder) (").nth(1).unwrap();
    run(new_ada, &["remove", room, lost.split_once(')').unwrap().0]);
    assert_eq!(run(new_ada, &["read", room]).matches("(founder)").count(), 1);
}
