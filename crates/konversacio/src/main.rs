// SPDX-License-Identifier: AGPL-3.0-or-later
//! `konversacio`: the draft of the protocol on the command line, for trying it. All it does is in
//! `konversacio_service`; here are the arguments and what is printed.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use konversacio_core::card::Card;
use konversacio_core::contact::Taken;
use konversacio_core::room::{Body, Message, Room, Standing, State};
use konversacio_service::{Device, Error};

kernoid_runtime::commands! {
    /// Messages in end-to-end encrypted rooms: a prototype, not for anything that matters.
    struct Arguments {
        /// The folder with this device's data.
        #[arg(long, short = 'd', env = "KONVERSACIO_DIR", global, default = "konversacio-data")]
        dir: PathBuf,
        #[arg(command)]
        command: Command,
    }
}

kernoid_runtime::commands! {
    enum Command {
        /// Make your contact card, or a newer one with the same key.
        New {
            /// name@domain
            address: String,
            #[arg(long)]
            name: Option<String>,
            /// The relay where your rooms are, such as https://example.org/relay/konversacio
            #[arg(long)]
            relay: Option<String>,
        },
        /// Print your card, to be handed to others.
        Card,
        /// Take somebody's card from a file.
        Contact {
            file: PathBuf,
            /// Their key changed, and you asked them about it in another way.
            #[arg(long)]
            replace: bool,
        },
        /// The people you know, with their keys to compare.
        Contacts,
        /// Found a room at your relay; prints the room, and a secret code to come back with if this device is lost.
        Found {
            name: String,
            /// Your account's key at the relay, if it asks for one.
            #[arg(long, env = "KONVERSACIO_RELAY_KEY", secret)]
            key: Option<String>,
        },
        /// Come back into a room you founded on a new device, with its code.
        Recover {
            room: String,
            #[arg(secret)]
            code: String,
        },
        /// Let a contact in the room invite and remove others; only its founder can.
        Appoint { room: String, who: String },
        /// Take that right back.
        Dismiss { room: String, who: String },
        /// An invitation for a contact: a secret, good once and for a day.
        Invite { room: String, address: String },
        /// Come into a room with an invitation.
        Join {
            #[arg(secret)]
            invitation: String,
        },
        /// The rooms on this device.
        Rooms,
        /// Send what waits and fetch what is new, in one room or in all.
        Sync { room: Option<String> },
        /// What was said in a room, as far as it is on this device.
        Read { room: String },
        /// Say something; without a network it waits for the next `sync`.
        Say {
            room: String,
            text: String,
            /// The message this answers.
            #[arg(long)]
            reply: Option<String>,
        },
        /// Set a sign at a message.
        React {
            room: String,
            message: String,
            sign: String,
            /// Take it back.
            #[arg(long)]
            off: bool,
        },
        /// Send a file.
        Send { room: String, file: PathBuf },
        /// Save a file somebody sent; an existing file is not overwritten.
        Save { room: String, message: String, to: PathBuf },
        /// Remove somebody from a room, by address or by the device `read` names.
        Remove { room: String, who: String },
    }
}

fn main() -> ExitCode {
    let arguments: Arguments = kernoid_runtime::cli::parse("konversacio", env!("CARGO_PKG_VERSION"));
    match run(&arguments.dir, arguments.command) {
        Ok(text) => match std::io::stdout().write_all(text.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Err(error) => {
            eprintln!("konversacio: {}", line(&error.to_string()));
            ExitCode::FAILURE
        }
    }
}

/// Somebody else's words for a terminal: without what would steer it or turn the text around.
fn plain(text: &str) -> String {
    let steers = |c: char| c.is_control() && c != '\n' && c != '\t';
    let turns = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().map(|c| if steers(c) || turns(c) { '\u{fffd}' } else { c }).collect()
}

/// The same in one line.
fn line(text: &str) -> String {
    plain(text).replace(['\n', '\t'], " ")
}

fn wrong(why: impl Into<String>) -> Error {
    Error::State(why.into())
}

fn at(path: &Path) -> impl Fn(std::io::Error) -> Error {
    move |error| wrong(format!("{}: {error}", path.display()))
}

/// The one of `all` that ends or starts with what was typed.
fn one<T: Clone>(all: impl Iterator<Item = (String, T)>, typed: &str, what: &str) -> Result<T, Error> {
    let fits = |id: &str| !typed.is_empty() && (id.starts_with(typed) || id.ends_with(typed));
    let found: Vec<T> = all.filter(|(id, _)| fits(id)).map(|(_, found)| found).collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(wrong(format!("there is no {what} {typed}"))),
        _ => Err(wrong(format!("several {what}s fit {typed}"))),
    }
}

/// How a message is named here: the beginning of its hash.
fn short(message: &Message) -> String {
    message.id.hex()[..12].to_owned()
}

fn run(dir: &Path, command: Command) -> Result<String, Error> {
    let mut device = Device::open(dir)?;
    let known = {
        let (mut rooms, waiting) = device.rooms()?;
        rooms.extend(waiting);
        rooms
    };
    let find = |typed: &str| one(known.iter().map(|room| (room.to_string(), room.clone())), typed, "room");
    let message = |room: &Room, typed: &str| {
        one(room.messages.iter().map(|message| (message.id.hex(), message.id)), typed, "message")
    };
    Ok(match command {
        Command::New { address, name, relay } => {
            let card = device.issue(&address, name.as_deref(), relay.as_deref())?;
            format!("card {} of {}\n{}\n", card.number(), line(card.address()), card.fingerprint())
        }
        Command::Card => format!("{}\n", device.card()?.to_value()),
        Command::Contact { file, replace } => {
            let card = Card::read(&std::fs::read(&file).map_err(at(&file))?)?;
            let (address, fingerprint) = (line(card.address()), card.fingerprint());
            match device.take(card, replace)? {
                Taken::New => format!("new: {address}\ncompare their key with them:\n{fingerprint}\n"),
                Taken::Newer => format!("a newer card of {address}\n"),
                Taken::Same => format!("known already: {address}\n"),
                Taken::Replaced => format!("replaced: {address}\ncompare their new key with them:\n{fingerprint}\n"),
            }
        }
        Command::Contacts => {
            let contacts = device.contacts()?;
            contacts.iter().map(|card| format!("{}\n    {}\n", line(card.address()), card.fingerprint())).collect()
        }
        Command::Found { name, key } => {
            let (room, code) = device.found(&name, key.as_deref())?;
            format!("{room}\nto come back if this device is lost (secret, not kept here): {code}\n")
        }
        Command::Recover { room, code } => {
            let room = room.parse().map_err(|e| wrong(format!("the room: {e}")))?;
            device.recover(&room, &code.parse().map_err(|e| wrong(format!("the code: {e}")))?)?;
            "back: now remove the device you lost; `read` names it\n".into()
        }
        Command::Appoint { room, who } => {
            device.appoint(&find(&room)?, &who)?;
            "appointed\n".into()
        }
        Command::Dismiss { room, who } => {
            device.dismiss(&find(&room)?, &who)?;
            "dismissed\n".into()
        }
        Command::Invite { room, address } => format!("{}\n", device.invite(&find(&room)?, &address)?),
        Command::Join { invitation } => {
            let room = device.join(&invitation)?;
            format!("{room}\nwaiting: whoever invited you has to synchronise, then you\n")
        }
        Command::Rooms => {
            let (rooms, waiting) = device.rooms()?;
            let mut text = String::new();
            for room in rooms {
                text += &format!("{room}  {}\n", line(&device.room(&room)?.name));
            }
            waiting.iter().for_each(|room| text += &format!("{room}  (waiting to be let in)\n"));
            text
        }
        Command::Sync { room } => {
            let rooms = room.map(|room| find(&room)).transpose()?.map_or(known.clone(), |room| vec![room]);
            let (mut text, mut failed) = (String::new(), None);
            for room in rooms {
                match device.sync(&room) {
                    Ok(report) => {
                        text += &format!("{room}  {} received, {} sent", report.received, report.sent);
                        for (count, what) in [
                            (report.queued, "still to send"),
                            (report.added.len(), "let in"),
                            (report.not_let_in.len(), "not let in by the relay"),
                            (report.rejected.len(), "refused by the relay"),
                            (report.refused, "not authentic"),
                            (report.missing, "with a gap before it"),
                            (report.waiting.into(), "waiting to be let in"),
                        ] {
                            if count > 0 {
                                text += &format!(", {count} {what}");
                            }
                        }
                        if !report.waiting {
                            let state = device.room(&room)?.state;
                            if matches!(state, State::Usurped | State::Founderless) {
                                text += &format!("\n    {state}");
                            }
                        }
                        text.push('\n');
                    }
                    // One room that fails keeps no other from being synchronised.
                    Err(error) => {
                        eprintln!("{room}  {}", line(&error.to_string()));
                        failed = Some(error);
                    }
                }
            }
            if let Some(error) = failed {
                print!("{text}");
                return Err(error);
            }
            text
        }
        Command::Read { room } => read(&device, &find(&room)?)?,
        Command::Say { room, text, reply } => {
            let room = find(&room)?;
            let seen = device.room(&room)?;
            let reply = reply.map(|typed| message(&seen, &typed)).transpose()?;
            let id = device.say(&room, &text, reply)?;
            sent(&device, &room, &id.hex()[..12])?
        }
        Command::React { room, message: typed, sign, off } => {
            let room = find(&room)?;
            let to = message(&device.room(&room)?, &typed)?;
            let id = device.react(&room, to, &sign, off)?;
            sent(&device, &room, &id.hex()[..12])?
        }
        Command::Send { room, file } => {
            let room = find(&room)?;
            let name = file.file_name().and_then(|name| name.to_str()).ok_or_else(|| wrong("a file without a name"))?;
            let bytes = std::fs::read(&file).map_err(at(&file))?;
            let id = device.send(&room, name, "application/octet-stream", &bytes)?;
            sent(&device, &room, &id.hex()[..12])?
        }
        Command::Save { room, message: typed, to } => {
            let room = find(&room)?;
            let bytes = device.file(&room, message(&device.room(&room)?, &typed)?)?;
            let mut file = std::fs::File::create_new(&to).map_err(at(&to))?;
            file.write_all(&bytes).map_err(at(&to))?;
            format!("{} bytes\n", bytes.len())
        }
        Command::Remove { room, who } => {
            device.remove(&find(&room)?, &who)?;
            "removed\n".into()
        }
    })
}

/// What was written, and whether it is on its way.
fn sent(device: &Device, room: &kernoid_core::SpaceId, id: &str) -> Result<String, Error> {
    Ok(match device.queued(room)? {
        0 => format!("{id}\n"),
        waits => format!("{id}  (kept here: {waits} still to send)\n"),
    })
}

fn read(device: &Device, id: &kernoid_core::SpaceId) -> Result<String, Error> {
    let room = device.room(id)?;
    let present = device.present(id)?;
    let mut text = format!("# {}  ({})\n", line(&room.name), room.state);
    let who = |device: &str| {
        let Some(member) = room.members.get(device) else { return format!("device {}", &device[..12]) };
        let name =
            member.card.as_ref().map_or_else(|| format!("device {}", &device[..12]), |card| line(card.address()));
        let mark = match member.standing {
            Standing::Me | Standing::Contact => "",
            Standing::Unknown => " [key not known]",
            Standing::OtherKey => " [NOT THE KEY YOU KNOW]",
            Standing::Unconfirmed => " [says nothing of who they are]",
            Standing::NotInvited => " [CAME IN WITH AN INVITATION THAT WAS NOT THEIRS]",
        };
        format!("{name}{mark}")
    };
    let rights = device.rights(id)?;
    let (founder, administrators, offenders) = (
        device.devices_of(id, [&rights.founder])?,
        device.devices_of(id, &rights.administrators)?,
        device.devices_of(id, &rights.offenders)?,
    );
    let several = |hash: &String| {
        // Two devices under one address are told apart by their hashes.
        let address = |hash: &String| room.members.get(hash)?.card.as_ref().map(|card| card.address().to_owned());
        address(hash).is_some() && present.iter().filter(|other| address(other) == address(hash)).count() > 1
    };
    let role = |device: &String| {
        let mut role = String::new();
        for (devices, what) in
            [(&founder, " (founder)"), (&administrators, " (administrator)"), (&offenders, " [BROKE THE RULES]")]
        {
            role += if devices.contains(device) { what } else { "" };
        }
        if several(device) { format!("{role} ({device})") } else { role }
    };
    let here: Vec<_> = present.iter().map(|device| format!("{}{}", who(device), role(device))).collect();
    text += &format!("in the room: {}\n", here.join(", "));
    if room.state == State::Usurped {
        text += if rights.founder == device.person(id)? {
            "nobody writes until you have settled it: `dismiss`, `remove` or `appoint` everybody marked as having broken the rules\n"
        } else {
            "nobody writes until the founder has settled it: tell them in another way\n"
        };
    }
    for device in device.incomplete(id)? {
        text += &format!("SOMETHING IS MISSING of what {} wrote\n", who(&device));
    }
    for message in &room.messages {
        let gone = if present.contains(&message.device) { "" } else { " (no longer in the room)" };
        let body = match &message.body {
            Body::Text(text) => plain(text),
            Body::File { name, size, .. } => format!("[file {}, {size} bytes]", line(name)),
            Body::Other { kind, text } => format!("[{kind}] {}", text.as_deref().map(plain).unwrap_or_default()),
        };
        let answers = match message.reply {
            Some((to, true)) => format!("(to {}) ", &to.hex()[..12]),
            Some((_, false)) => "(to a message that is not here) ".into(),
            None => String::new(),
        };
        text +=
            &format!("{}  {}{gone}: {answers}{}\n", short(message), who(&message.device), body.replace('\n', "\n    "));
        for (sign, devices) in &message.reactions {
            let devices: Vec<_> = devices.iter().map(|device| who(device)).collect();
            text += &format!("    {} {}\n", line(sign), devices.join(", "));
        }
    }
    Ok(text)
}
