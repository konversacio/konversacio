// SPDX-License-Identifier: AGPL-3.0-or-later
//! `konversacio chat`: a conversation that goes on by itself. The relay does not call, so it is asked again and again – soon
//! after something happened, less and less often while nobody writes.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use kernoid_core::SpaceId;
use kernoid_core::log::EventHash;
use konversacio_service::{Device, Error};

use crate::terminal::{Terminal, Typed};
use crate::view::{View, date, line, short};
use crate::{message, wrong};

/// How soon the relay is asked again after something happened.
const SOON: Duration = Duration::from_secs(2);

/// How many messages of the past are shown at the beginning.
const PAST: usize = 20;

struct Chat<'a> {
    device: Device,
    id: &'a SpaceId,
    terminal: Terminal,
    /// The messages that were shown.
    shown: BTreeSet<EventHash>,
    /// The signs that were shown: at which message, which, and of which device.
    signs: BTreeSet<(EventHash, String, String)>,
    /// What was said last about the room itself; none before it was shown at all.
    about: Option<Vec<String>>,
    /// Whether the last synchronisation failed.
    offline: bool,
    /// Whether it was said that this device waits to be let in.
    waiting: bool,
}

/// Talks in a room until the input ends; gives what is to be said at the end.
pub fn run(device: Device, id: &SpaceId, every: Duration) -> Result<String, Error> {
    let (terminal, typed) = Terminal::open();
    let mut chat = Chat {
        device: device.sending_at_sync(),
        id,
        terminal,
        shown: BTreeSet::new(),
        signs: BTreeSet::new(),
        about: None,
        offline: false,
        waiting: false,
    };
    chat.talk(&typed, every)
}

impl Chat<'_> {
    fn talk(&mut self, typed: &Receiver<Typed>, every: Duration) -> Result<String, Error> {
        // What is here is shown before the network is asked.
        self.show()?;
        let soon = SOON.min(every);
        let (mut wait, mut next, mut ends) = (soon, Instant::now(), false);
        loop {
            match typed.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Typed::Line(line)) => {
                    ends = self.typed(&line)?;
                    next = Instant::now();
                }
                Ok(Typed::End) | Err(RecvTimeoutError::Disconnected) => ends = true,
                Err(RecvTimeoutError::Timeout) => {
                    wait = if self.sync()? { soon } else { (wait * 3 / 2).min(every) };
                    next = Instant::now() + wait;
                }
            }
            if ends {
                return self.leave();
            }
        }
    }

    /// Sends what is still here, and says what stays.
    fn leave(&mut self) -> Result<String, Error> {
        let queued = |chat: &Self| if chat.in_the_room()? { chat.device.queued(chat.id) } else { Ok(0) };
        if queued(self)? > 0 {
            self.sync()?;
        }
        Ok(match queued(self)? {
            0 => String::new(),
            waits => format!("kept here: {waits} still to send, with the next `chat` or `sync`\n"),
        })
    }

    fn in_the_room(&self) -> Result<bool, Error> {
        Ok(self.device.rooms()?.0.contains(self.id))
    }

    fn say(&self, lines: &[String]) -> Result<(), Error> {
        self.terminal.print(lines).map_err(|error| wrong(format!("the terminal: {error}")))
    }

    fn note(&self, text: &str) -> Result<(), Error> {
        self.say(&[format!("* {}", line(text))])
    }

    /// Synchronises and shows what is new; whether anything happened.
    fn sync(&mut self) -> Result<bool, Error> {
        self.terminal.busy(true);
        let report = self.device.sync(self.id);
        self.terminal.busy(false);
        let report = match report {
            Ok(report) => report,
            Err(Error::Removed) => {
                self.show()?;
                return Err(Error::Removed);
            }
            // The network, the relay or this device's clock: all of it can pass.
            Err(error @ Error::Spaces(_)) => {
                if !std::mem::replace(&mut self.offline, true) {
                    self.note(&format!("not connected: {error}. What you write waits here"))?;
                }
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        let back = std::mem::take(&mut self.offline);
        if back {
            self.note("connected again")?;
        }
        if report.waiting {
            if !std::mem::replace(&mut self.waiting, true) {
                let number = self.device.number(self.id)?.unwrap_or_default();
                self.note(&format!(
                    "waiting to be let in: whoever the invitation came from has to `confirm` the number of this device: {number}"
                ))?;
            }
            return Ok(false);
        }
        for (count, what) in [
            (report.rejected.len(), "of what you wrote refused by the relay"),
            (report.not_let_in.len(), "not let in by the relay"),
        ] {
            if count > 0 {
                self.note(&format!("{count} {what}"))?;
            }
        }
        self.show()?;
        let happened = report.received + report.sent + report.queued + report.added.len();
        Ok(back || happened > 0)
    }

    /// Shows what was not shown yet.
    fn show(&mut self) -> Result<(), Error> {
        if !self.in_the_room()? {
            return Ok(());
        }
        let view = View::of(&self.device, self.id)?;
        let mut lines = Vec::new();
        let mut about = view.head();
        about.extend(view.notices());
        let first = self.about.is_none();
        let before = self.about.take().unwrap_or_default();
        lines.extend(about.iter().filter(|line| !before.contains(line)).cloned());
        self.about = Some(about);

        let messages = &view.room.messages;
        let skipped = if first { messages.len().saturating_sub(PAST) } else { 0 };
        if skipped > 0 {
            lines.push(format!("* {skipped} earlier: `read` shows them"));
        }
        let last = messages.iter().rposition(|message| self.shown.contains(&message.id));
        for (at, message) in messages.iter().enumerate() {
            let new = self.shown.insert(message.id);
            if new && at >= skipped {
                let mut text = view.message(message);
                // Its place is above something that was read already.
                if last.is_some_and(|last| at < last) {
                    let when = date(message.wall_ms).unwrap_or_default();
                    text = format!("(late, written {when}) {text}");
                }
                lines.push(text);
            }
            for (sign, devices) in &message.reactions {
                for device in devices {
                    if self.signs.insert((message.id, sign.clone(), device.clone())) && at >= skipped {
                        lines.push(format!("    {} {} (at {})", line(sign), view.who(device), short(&message.id)));
                    }
                }
            }
        }
        // One that was taken back and is set again is shown again.
        self.signs.retain(|(id, sign, device)| {
            let at = messages.iter().find(|message| message.id == *id);
            at.and_then(|message| message.reactions.get(sign)).is_some_and(|devices| devices.contains(device))
        });
        self.say(&lines)
    }

    /// Does what a line asks for; whether it ends the conversation.
    fn typed(&mut self, text: &str) -> Result<bool, Error> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(false);
        }
        if text == "/quit" {
            return Ok(true);
        }
        if let Err(error) = self.act(text) {
            self.note(&format!("NOT SENT ({error}): {text}"))?;
        }
        self.show()?;
        Ok(false)
    }

    fn act(&mut self, text: &str) -> Result<(), Error> {
        if !self.in_the_room()? {
            return Err(wrong("this device is not let in yet"));
        }
        let Some(command) = text.strip_prefix('/') else { return self.device.say(self.id, text, None).map(drop) };
        // `//` begins a message with a slash.
        if command.starts_with('/') {
            return self.device.say(self.id, command, None).map(drop);
        }
        if let Some(number) = command.strip_prefix("confirm ") {
            return self.device.confirm(self.id, number);
        }
        let mut words = command.splitn(3, char::is_whitespace);
        match (words.next(), words.next(), words.next().map(str::trim)) {
            (Some("reply"), Some(to), Some(text)) => {
                let to = message(&self.device.room(self.id)?, to)?;
                self.device.say(self.id, text, Some(to)).map(drop)
            }
            (Some("react"), Some(to), Some(sign)) => {
                let to = message(&self.device.room(self.id)?, to)?;
                self.device.react(self.id, to, sign, false).map(drop)
            }
            _ => Err(wrong(
                "there is /reply <message> <text>, /react <message> <sign>, /confirm <number> and /quit; // begins a message with a slash",
            )),
        }
    }
}
