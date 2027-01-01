// SPDX-License-Identifier: AGPL-3.0-or-later
//! `konversacio chat`: programs that run at the same time and talk over a relay, one of them behind a line that is cut, and two
//! of them on devices of the same person.

mod common;

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use common::{Folder, acquainted, line, run};

/// A chat that runs, and what it has said so far.
struct Chat {
    name: &'static str,
    program: Child,
    keyboard: Option<ChildStdin>,
    lines: Receiver<String>,
    said: Vec<String>,
}

impl Chat {
    fn start(name: &'static str, folder: &Path, room: &str) -> Chat {
        let mut program = Command::new(env!("CARGO_BIN_EXE_konversacio"));
        program.arg("--dir").arg(folder).args(["chat", room, "--every", "1"]);
        let mut program = program.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (say, lines) = channel();
        let out = BufReader::new(program.stdout.take().unwrap());
        thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|line| say.send(line)));
        Chat { name, keyboard: program.stdin.take(), program, lines, said: Vec::new() }
    }

    fn types(&mut self, line: &str) {
        writeln!(self.keyboard.as_mut().unwrap(), "{line}").unwrap();
    }

    /// Waits for a line with all of these in it; gives the line.
    fn sees(&mut self, parts: &[&str]) -> String {
        let end = Instant::now() + Duration::from_secs(60);
        let fits = |line: &&String| parts.iter().all(|part| line.contains(part));
        loop {
            if let Some(line) = self.said.iter().find(fits) {
                return line.clone();
            }
            match self.lines.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(line) => self.said.push(line),
                Err(why) => panic!("{} does not see {parts:?} ({why}): {:#?}", self.name, self.said),
            }
        }
    }

    /// The input ends, and with it the program.
    fn leaves(mut self) -> Vec<String> {
        drop(self.keyboard.take());
        assert!(self.program.wait().unwrap().success());
        self.said.extend(self.lines.iter());
        std::mem::take(&mut self.said)
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

/// The beginning of a message's hash, as its line names it.
fn id(line: &str) -> String {
    line.split("  ").next().unwrap().rsplit(' ').next().unwrap().to_owned()
}

fn times(said: &[String], text: &str) -> usize {
    said.iter().filter(|line| line.ends_with(text)).count()
}

#[test]
fn people_and_a_second_device_talk_while_one_line_is_cut() {
    let all = Folder(std::env::temp_dir().join(format!("konversacio-chat-{}", std::process::id())));
    let (ada, bob, phone) = (&all.0.join("ada"), &all.0.join("bob"), &all.0.join("phone"));
    let relay = kernoid_relay::testing::start("konversacio");
    let (for_bob, cut) = line(&relay);
    acquainted((ada, &relay), (bob, &for_bob));
    let found = run(ada, &["found", "Garden"]);
    let room = found.lines().next().unwrap();
    let invitation = run(ada, &["invite", room, "bob@example.net"]).replace(&relay, &for_bob);
    let joined = run(bob, &["join", invitation.trim()]);
    let of_bob = joined.trim().rsplit_once(": ").unwrap().1;
    let link = run(ada, &["link", room]);
    let joined = run(phone, &["join", link.trim()]);
    let number = joined.trim().rsplit_once(": ").unwrap().1;

    // Nobody says `sync`: who is let in, and by whom, happens in the conversation.
    let mut at_bob = Chat::start("Bob", bob, room);
    at_bob.sees(&["waiting to be let in", of_bob]);
    let mut at_ada = Chat::start("Ada", ada, room);
    let mut at_phone = Chat::start("Ada's phone", phone, room);
    at_phone.sees(&["waiting to be let in", number]);
    for (with, number) in [("the invitation for bob@example.net", of_bob), ("the link for a device of yours", number)] {
        let asks = at_ada.sees(&["SOMEBODY ASKS TO COME IN", with]);
        assert!(!asks.contains(number), "{asks}");
    }
    at_ada.types(&format!("/confirm {of_bob}"));
    at_bob.sees(&["in the room: ", "ada@example.org (founder)", "bob@example.net"]);
    at_ada.types("/confirm 0000 0000 0000 0000 0000 0000");
    at_ada.sees(&["NOT SENT", "nobody who asks has this number"]);
    at_ada.types(&format!("/confirm {number}"));
    at_phone.sees(&["in the room: ", "bob@example.net [key not known]", "ada@example.org (founder)"]);
    // Two devices under one address are told apart by their hashes.
    let here = at_bob.sees(&["in the room: ", "ada@example.org (founder) (", ", ada@example.org (founder) ("]);
    assert!(!here.contains("says nothing of who they are"), "{here}");

    at_bob.types("hello");
    let hello = id(&at_ada.sees(&["bob@example.net: hello"]));
    at_phone.sees(&["bob@example.net [key not known]: hello"]);
    at_phone.types(&format!("/reply {hello} from the phone"));
    at_ada.sees(&["ada@example.org: (to ", "from the phone"]);
    at_bob.sees(&["ada@example.org: (to ", "from the phone"]);
    at_ada.types(&format!("/react {hello} 👍"));
    at_bob.sees(&["👍 ada@example.org", &hello]);
    at_ada.types("/nonsense");
    at_ada.sees(&["NOT SENT", "/nonsense"]);
    at_ada.types("//home is where the heart is");
    at_bob.sees(&["ada@example.org: /home is where"]);

    cut.store(true, Ordering::SeqCst);
    at_bob.sees(&["* not connected"]);
    at_bob.types("from the tunnel");
    // It is there at once, though it cannot be sent.
    at_bob.sees(&["bob@example.net: from the tunnel"]);
    at_ada.types("are you there?");
    at_phone.sees(&["ada@example.org: are you there?"]);
    cut.store(false, Ordering::SeqCst);
    at_bob.sees(&["* connected again"]);
    at_bob.sees(&["ada@example.org: are you there?"]);
    // It was written before the question, and comes after it.
    at_ada.sees(&["(late, written ", "from the tunnel"]);
    at_phone.sees(&["(late, written ", "from the tunnel"]);

    // Bob's program ends without a network and sends with the next one.
    cut.store(true, Ordering::SeqCst);
    at_bob.types("before the lights go out");
    let said = at_bob.leaves();
    assert!(said.last().unwrap().contains("1 still to send"), "{said:#?}");
    assert_eq!(times(&said, "are you there?"), 1);
    cut.store(false, Ordering::SeqCst);
    let mut at_bob = Chat::start("Bob again", bob, room);
    at_ada.sees(&["before the lights go out"]);
    at_bob.sees(&["ada@example.org: are you there?"]);
    at_ada.types("good night");
    at_bob.sees(&["good night"]);
    at_phone.sees(&["good night"]);

    // Everything was shown once, and in the end all have the same.
    for said in [at_ada.leaves(), at_phone.leaves(), at_bob.leaves()] {
        for text in ["hello", "from the phone", "are you there?", "from the tunnel", "good night"] {
            assert_eq!(times(&said, text), 1, "{text}: {said:#?}");
        }
    }
    let read = |folder| -> Vec<String> {
        let text = run(folder, &["read", room]).replace(" [key not known]", "");
        text.lines().skip(2).map(str::to_owned).collect()
    };
    run(phone, &["sync"]);
    assert_eq!(read(ada), read(bob));
    assert_eq!(read(ada), read(phone));
}

#[test]
fn what_is_piped_in_is_sent_and_the_chat_ends() {
    let all = Folder(std::env::temp_dir().join(format!("konversacio-pipe-{}", std::process::id())));
    let (ada, bob) = (&all.0.join("ada"), &all.0.join("bob"));
    let relay = kernoid_relay::testing::start("konversacio");
    acquainted((ada, &relay), (bob, &relay));
    let found = run(ada, &["found", "Garden"]);
    let room = found.lines().next().unwrap();
    let joined = run(bob, &["join", run(ada, &["invite", room, "bob@example.net"]).trim()]);
    run(ada, &["confirm", room, joined.trim().rsplit_once(": ").unwrap().1]);
    let mut chat = Chat::start("Ada", ada, room);
    (1..=25).for_each(|n| chat.types(&format!("line {n}")));
    assert_eq!(times(&chat.leaves(), "ada@example.org: line 25"), 1);
    run(bob, &["sync"]);
    // Of the past the last twenty are shown.
    let said = Chat::start("Bob", bob, room).leaves();
    assert!(said.contains(&"* 5 earlier: `read` shows them".to_owned()), "{said:#?}");
    assert_eq!((times(&said, ": line 5"), times(&said, ": line 6"), times(&said, ": line 25")), (0, 1, 1));
}
