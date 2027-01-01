// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the tests of the program share: folders that stand for devices, and lines to a relay that can be cut.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

/// A line to `relay` of one's own, and the switch that cuts it.
pub fn line(relay: &str) -> (String, Arc<AtomicBool>) {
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
                let is_cut = is_cut.clone();
                thread::spawn(move || {
                    let mut bytes = [0; 8192];
                    while let Ok(read @ 1..) = from.read(&mut bytes) {
                        // A connection that was open is cut, too.
                        if is_cut.load(Ordering::SeqCst) {
                            let _ = from.shutdown(Shutdown::Both);
                            break;
                        }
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

pub struct Folder(pub PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn try_run(folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let program = env!("CARGO_BIN_EXE_konversacio");
    let done = Command::new(program).arg("--dir").arg(folder).args(arguments).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if done.status.success() { Ok(text(done.stdout)) } else { Err(text(done.stderr)) }
}

pub fn run(folder: &Path, arguments: &[&str]) -> String {
    try_run(folder, arguments).unwrap_or_else(|error| panic!("{arguments:?}: {error}"))
}

/// Two people on two devices, each with a card that names their line to the relay, who took each other's.
pub fn acquainted((ada, for_ada): (&Path, &str), (bob, for_bob): (&Path, &str)) {
    run(ada, &["new", "ada@example.org", "--relay", for_ada]);
    run(bob, &["new", "bob@example.net", "--relay", for_bob]);
    for (from, to) in [(ada, bob), (bob, ada)] {
        let card = from.with_extension("card");
        std::fs::write(&card, run(from, &["card"])).unwrap();
        assert!(run(to, &["contact", card.to_str().unwrap()]).starts_with("new: "));
    }
}
