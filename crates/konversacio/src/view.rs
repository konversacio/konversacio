// SPDX-License-Identifier: AGPL-3.0-or-later
//! A room as text for a terminal.

use std::collections::BTreeSet;

use kernoid_codec::time::Time;
use kernoid_core::SpaceId;
use kernoid_core::log::EventHash;
use konversacio_core::room::{Body, Message, Room, Standing, State};
use konversacio_service::{Asking, Device, Error, HeldBack};

/// Somebody else's words for a terminal: without what would steer it or turn the text around.
pub fn plain(text: &str) -> String {
    let steers = |c: char| c.is_control() && c != '\n' && c != '\t';
    let turns = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().map(|c| if steers(c) || turns(c) { '\u{fffd}' } else { c }).collect()
}

/// The same in one line.
pub fn line(text: &str) -> String {
    plain(text).replace(['\n', '\t'], " ")
}

/// How a message is named here: the beginning of its hash.
pub fn short(id: &EventHash) -> String {
    id.hex()[..12].to_owned()
}

/// A time as a date to the minute; none if it is beyond any calendar.
pub fn date(ms: u64) -> Option<String> {
    let at = Time::from_unix(i64::try_from(ms / 1000).ok()?).civil();
    let (year, month, day, hour, minute) = (at.year, at.month, at.day, at.hour, at.minute);
    (year <= 9999).then(|| format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02} UTC"))
}

/// A room and who is in it, as this device sees it now.
pub struct View {
    pub room: Room,
    present: Vec<String>,
    founder: BTreeSet<String>,
    administrators: BTreeSet<String>,
    offenders: BTreeSet<String>,
    /// Whether the person at this device founded the room.
    founded: bool,
    incomplete: BTreeSet<String>,
    held: Vec<HeldBack>,
    /// Who asks to come in with an invitation or a link from here.
    asking: Vec<Asking>,
    /// Devices in the room as this person's that nobody here confirmed.
    unconfirmed: Vec<String>,
    /// Whether this device does not know yet whose it is.
    nobodys: bool,
}

impl View {
    pub fn of(device: &Device, id: &SpaceId) -> Result<View, Error> {
        let rights = device.rights(id)?;
        Ok(View {
            room: device.room(id)?,
            present: device.present(id)?,
            founder: device.devices_of(id, [&rights.founder])?,
            administrators: device.devices_of(id, &rights.administrators)?,
            offenders: device.devices_of(id, &rights.offenders)?,
            founded: rights.founder == device.person(id)?,
            incomplete: device.incomplete(id)?,
            held: device.held_back(id)?,
            unconfirmed: device.unconfirmed(id)?.iter().map(|other| other.hex()).collect(),
            asking: device.asking(id)?,
            nobodys: device.is_unconfirmed()?,
        })
    }

    fn address(&self, device: &str) -> Option<&str> {
        Some(self.room.members.get(device)?.card.as_ref()?.address())
    }

    /// Who writes from a device.
    pub fn who(&self, device: &str) -> String {
        let name = self.address(device).map_or_else(|| format!("device {}", device.get(..12).unwrap_or(device)), line);
        let mark = match self.room.members.get(device).map(|member| member.standing) {
            None | Some(Standing::Me | Standing::Contact) => "",
            Some(Standing::Unknown) => " [key not known]",
            Some(Standing::OtherKey) => " [NOT THE KEY YOU KNOW]",
            Some(Standing::Unconfirmed) => " [says nothing of who they are]",
            Some(Standing::NotInvited) => " [CAME IN WITH AN INVITATION THAT WAS NOT THEIRS]",
        };
        format!("{name}{mark}")
    }

    fn role(&self, device: &str) -> String {
        let mut role = String::new();
        for (devices, what) in [
            (&self.founder, " (founder)"),
            (&self.administrators, " (administrator)"),
            (&self.offenders, " [BROKE THE RULES]"),
        ] {
            role += if devices.contains(device) { what } else { "" };
        }
        // Two devices under one address are told apart by their hashes.
        let same = |other: &&String| self.address(device).is_some() && self.address(other) == self.address(device);
        if self.present.iter().filter(same).count() > 1 { format!("{role} ({device})") } else { role }
    }

    /// The room's name and state, and who is in it.
    pub fn head(&self) -> Vec<String> {
        let here: Vec<_> =
            self.present.iter().map(|device| format!("{}{}", self.who(device), self.role(device))).collect();
        vec![
            format!("# {}  ({})", line(&self.room.name), line(&self.room.state.to_string())),
            format!("in the room: {}", here.join(", ")),
        ]
    }

    /// What is here and not shown yet: whose it is, and until when.
    pub fn held_back(&self) -> Vec<String> {
        let tell = |held: &HeldBack| {
            let (who, events) = (self.who(&held.device), held.events);
            let what = if events == 1 { "1 entry".to_owned() } else { format!("{events} entries") };
            let until = date(held.until_ms).map_or_else(|| "for good".to_owned(), |date| format!("until {date}"));
            format!("NOT SHOWN {until}: {what} of {who}, dated too far ahead – a clock was wrong there")
        };
        self.held.iter().map(tell).collect()
    }

    /// Who waits for a word from the person here, or from their other device.
    pub fn waits(&self) -> Vec<String> {
        let asks = |asking: &Asking| {
            let (who, whose) = match &asking.address {
                Some(address) => (format!("the invitation for {}", line(address)), "they see"),
                None => ("the link for a device of yours".to_owned(), "it shows"),
            };
            let several = match asking.devices {
                1 => String::new(),
                devices => format!(" {devices} DEVICES ASK, and at most one is the right one."),
            };
            format!(
                "SOMEBODY ASKS TO COME IN with {who}.{several} `confirm` the number {whose}, if they told you in a way in which you recognise them; nobody is let in before"
            )
        };
        let other = |device: &String| {
            format!(
                "A DEVICE IS IN THE ROOM AS YOURS that you did not confirm here. If it is not yours, whoever manages the room has to take it out: `remove-device` {device}"
            )
        };
        let mut waits = Vec::new();
        if self.nobodys {
            waits.push("this device waits for your other one to say whose it is: synchronise there".to_owned());
        }
        waits.extend(self.asking.iter().map(asks));
        waits.extend(self.unconfirmed.iter().map(other));
        waits
    }

    /// What whoever reads the room has to know about it.
    pub fn notices(&self) -> Vec<String> {
        let mut notices = Vec::new();
        if self.room.state == State::Usurped {
            notices.push(if self.founded {
                "nobody writes until you have settled it: `dismiss`, `remove` or `appoint` everybody marked as having broken the rules".into()
            } else {
                "nobody writes until the founder has settled it: tell them in another way".into()
            });
        }
        notices.extend(
            self.incomplete.iter().map(|device| format!("SOMETHING IS MISSING of what {} wrote", self.who(device))),
        );
        notices.extend(self.waits());
        notices.extend(self.held_back());
        notices
    }

    /// A message, without the signs at it.
    pub fn message(&self, message: &Message) -> String {
        let gone = if self.present.contains(&message.device) { "" } else { " (no longer in the room)" };
        let body = match &message.body {
            Body::Text(text) => plain(text),
            Body::File { name, size, .. } => format!("[file {}, {size} bytes]", line(name)),
            Body::Other { kind, text } => {
                format!("[{}] {}", line(kind), text.as_deref().map(plain).unwrap_or_default())
            }
        };
        let answers = match &message.reply {
            Some((to, true)) => format!("(to {}) ", short(to)),
            Some((_, false)) => "(to a message that is not here) ".into(),
            None => String::new(),
        };
        format!(
            "{}  {}{gone}: {answers}{}",
            short(&message.id),
            self.who(&message.device),
            body.replace('\n', "\n    ")
        )
    }

    /// All of it.
    pub fn read(&self) -> String {
        let mut lines = self.head();
        lines.extend(self.notices());
        for message in &self.room.messages {
            lines.push(self.message(message));
            for (sign, devices) in &message.reactions {
                let devices: Vec<_> = devices.iter().map(|device| self.who(device)).collect();
                lines.push(format!("    {} {}", line(sign), devices.join(", ")));
            }
        }
        lines.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::{date, plain};

    #[test]
    fn a_date_ends_with_the_calendar() {
        assert_eq!(date(1_798_761_600_000).as_deref(), Some("2027-01-01 00:00 UTC"));
        assert_eq!(date((1 << 53) - 1), None);
        assert_eq!(date(u64::MAX), None);
    }

    #[test]
    fn nobody_steers_the_terminal() {
        assert_eq!(plain("a\u{1b}[2Jb\u{202e}c\nd"), "a\u{fffd}[2Jb\u{fffd}c\nd");
    }
}
