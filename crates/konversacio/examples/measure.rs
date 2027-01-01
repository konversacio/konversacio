// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a message costs over a space: bytes sent and received, and the time to catch up, with a relay in this process.
//! `cargo run --release --example measure -- 100`

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use kernoid_spaces::transport::{Transport, default_transport};
use konversacio_core::DOMAIN;
use konversacio_service::Device;

#[derive(Default)]
struct Count {
    requests: AtomicUsize,
    up: AtomicUsize,
    down: AtomicUsize,
}

struct Counting(Arc<Count>, Arc<dyn Transport>);

impl std::fmt::Debug for Counting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Counting")
    }
}

impl Transport for Counting {
    fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), String> {
        let sent = headers.iter().map(|(name, value)| name.len() + value.len() + 4).sum::<usize>();
        self.0.requests.fetch_add(1, Ordering::Relaxed);
        self.0.up.fetch_add(sent + url.len() + body.as_ref().map_or(0, Vec::len), Ordering::Relaxed);
        let answer = self.1.send(method, url, headers, body)?;
        self.0.down.fetch_add(answer.1.len(), Ordering::Relaxed);
        Ok(answer)
    }
}

impl Count {
    fn say(&self, what: &str, since: Instant) {
        let took = |count: &AtomicUsize| count.swap(0, Ordering::Relaxed);
        let (requests, up, down) = (took(&self.requests), took(&self.up), took(&self.down));
        println!("{what}: {requests} requests, {up} bytes up, {down} bytes down, {:?}", since.elapsed());
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let messages: usize = std::env::args().nth(1).map_or(Ok(100), |number| number.parse())?;
    let relay = kernoid_relay::testing::start(DOMAIN.scheme);
    let folder = std::env::temp_dir().join(format!("konversacio-measure-{}", std::process::id()));
    let person = |name: &str| -> Result<_, konversacio_service::Error> {
        let count = Arc::new(Count::default());
        let transport = Arc::new(Counting(count.clone(), default_transport()));
        let mut device = Device::with_transport(&folder.join(name), transport)?;
        device.issue(&format!("{name}@example.org"), None, Some(&relay))?;
        Ok((device, count))
    };
    let ((mut ada, from_ada), (mut bob, from_bob)) = (person("ada")?, person("bob")?);
    println!("a card: {} bytes", ada.card()?.to_value().to_string().len());
    ada.take(bob.card()?, false)?;

    let since = Instant::now();
    let (room, _) = ada.found("Garden", None)?;
    from_ada.say("found", since);
    let since = Instant::now();
    let text = "forty characters, as people write often.";
    for _ in 0..messages {
        ada.say(&room, text, None)?;
    }
    from_ada.say(&format!("{messages} messages of {} bytes", text.len()), since);

    let invitation = ada.invite(&room, "bob@example.org")?;
    let since = Instant::now();
    bob.join(&invitation)?;
    from_bob.say("asking to join", since);
    ada.confirm(&room, &bob.number(&room)?.expect("it waits"))?;
    let since = Instant::now();
    bob.sync(&room)?;
    from_bob.say(&format!("coming in, with {messages} messages to read"), since);
    let since = Instant::now();
    bob.sync(&room)?;
    from_bob.say("synchronising with nothing new", since);
    let since = Instant::now();
    assert_eq!(bob.room(&room)?.messages.len(), messages);
    println!("the room from its events: {:?}", since.elapsed());
    std::fs::remove_dir_all(&folder)?;
    Ok(())
}
