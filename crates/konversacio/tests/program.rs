// SPDX-License-Identifier: AGPL-3.0-or-later
//! The program itself: two people on two devices – two folders, a process for each command – over a relay behind a line
//! that is cut for a while.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use kernoid_crypt::stream::Permission;

/// A line to `relay` of one's own, and the switch that cuts it.
fn line(relay: &str) -> (String, Arc<AtomicBool>) {
    let (host, path) = relay.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let (host, cut) = (host.to_owned(), Arc::new(AtomicBool::new(false)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/{path}", listener.local_addr().unwrap());
    let is_cut = cut.clone();
    thread::spawn(move || {
        for near in listener.incoming().map_while(Result::ok) {
            if is_cut.load(Ordering::SeqCst) {
                continue;
            }
            let far = TcpStream::connect(&host).unwrap();
            for (mut from, mut to) in [(near.try_clone().unwrap(), far.try_clone().unwrap()), (far, near)] {
                thread::spawn(move || {
                    let mut bytes = [0; 8192];
                    while let Ok(read @ 1..) = from.read(&mut bytes) {
                        if to.write_all(&bytes[..read]).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(Shutdown::Write);
                });
            }
        }
    });
    (address, cut)
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn try_run(folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let program = env!("CARGO_BIN_EXE_konversacio");
    let done = Command::new(program).arg("--dir").arg(folder).args(arguments).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if done.status.success() { Ok(text(done.stdout)) } else { Err(text(done.stderr)) }
}

fn run(folder: &Path, arguments: &[&str]) -> String {
    try_run(folder, arguments).unwrap_or_else(|error| panic!("{arguments:?}: {error}"))
}

#[test]
fn two_devices_talk_through_a_relay_although_one_line_is_cut_for_a_while() {
    let all = Folder(std::env::temp_dir().join(format!("konversacio-program-{}", std::process::id())));
    let (ada, bob) = (&all.0.join("ada"), &all.0.join("bob"));
    let relay = kernoid_relay::testing::start("konversacio");
    let (for_bob, cut) = line(&relay);
    run(ada, &["new", "ada@example.org", "--relay", &relay]);
    run(bob, &["new", "bob@example.net", "--relay", &for_bob]);
    for (from, to) in [(ada, bob), (bob, ada)] {
        let card = from.with_extension("card");
        std::fs::write(&card, run(from, &["card"])).unwrap();
        assert!(run(to, &["contact", card.to_str().unwrap()]).starts_with("new: "));
    }

    let found = run(ada, &["found", "Garden"]);
    let (room, code) = found.trim().split_once('\n').unwrap();
    let code = code.rsplit_once(": ").unwrap().1;
    // Bob's line to the same relay: an invitation names the relay as whoever invites reaches it.
    let invitation = run(ada, &["invite", room, "bob@example.net"]).replace(&relay, &for_bob);
    run(bob, &["join", invitation.trim()]);
    assert!(run(bob, &["rooms"]).contains("waiting"));
    run(ada, &["sync"]);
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
