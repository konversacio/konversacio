// SPDX-License-Identifier: AGPL-3.0-or-later
//! `konversacio`: the draft of the protocol on the command line, for trying it. All it does is in
//! `konversacio_service`; here are the arguments and what is printed.

mod chat;
mod terminal;
mod view;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kernoid_core::log::EventHash;
use konversacio_core::card::Card;
use konversacio_core::contact::Taken;
use konversacio_core::room::{Room, State};
use konversacio_service::{Device, Error};

use view::{View, line};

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
        /// An invitation for a contact, good once and for a day. It lets them in once you `confirm` the number they see.
        Invite { room: String, address: String },
        /// A link for another device of yours, where you have no card yet, good once and for a day. It lets that device in once
        /// you `confirm` the number it shows.
        Link { room: String },
        /// Let in who asks with your invitation or link, by the number their device shows. Take it from them in a way in which you
        /// recognise them, such as the telephone, and not from where you sent the invitation.
        Confirm {
            room: String,
            #[arg(required)]
            number: Vec<String>,
        },
        /// Come into a room with an invitation, or with a link from your other device.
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
        /// Talk in a room: shows what others write as it comes, and sends each line you type. Without a network it waits and goes on.
        Chat {
            room: String,
            /// The longest time between two looks at the relay, in seconds; while people write it looks more often.
            #[arg(long, default = "15", range = 1..=3600)]
            every: u64,
        },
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
        /// Remove one device of somebody who lost it, by the hash `read` names. Ask them in another way: a thief can ask, too.
        RemoveDevice { room: String, device: String },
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

/// The message in a room that is named by the beginning or the end of its hash.
fn message(room: &Room, typed: &str) -> Result<EventHash, Error> {
    one(room.messages.iter().map(|message| (message.id.hex(), message.id)), typed, "message")
}

fn run(dir: &Path, command: Command) -> Result<String, Error> {
    let mut device = Device::open(dir)?;
    let known = {
        let (mut rooms, waiting) = device.rooms()?;
        rooms.extend(waiting);
        rooms
    };
    let find = |typed: &str| one(known.iter().map(|room| (room.to_string(), room.clone())), typed, "room");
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
        Command::Link { room } => format!("{}\n", device.link(&find(&room)?)?),
        Command::Confirm { room, number } => {
            device.confirm(&find(&room)?, &number.concat())?;
            "confirmed: they are in the room\n".into()
        }
        Command::Join { invitation } => {
            let room = device.join(&invitation)?;
            let number = device.number(&room)?.ok_or_else(|| wrong("this device is in the room already"))?;
            format!(
                "{room}\nwaiting to be let in: whoever this came from has to `confirm` the number of this device. Tell it in a way in which they recognise you, such as the telephone: {number}\n"
            )
        }
        Command::Rooms => {
            let (rooms, waiting) = device.rooms()?;
            let mut text = String::new();
            for room in rooms {
                text += &format!("{room}  {}\n", line(&device.room(&room)?.name));
            }
            for room in waiting {
                let number = device.number(&room)?.unwrap_or_default();
                text += &format!("{room}  (waiting to be let in; the number to confirm: {number})\n");
            }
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
                            (report.asking.len(), "asking to come in"),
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
                            let view = View::of(&device, &room)?;
                            if matches!(view.room.state, State::Usurped | State::Founderless) {
                                text += &format!("\n    {}", view.room.state);
                            }
                            let more = view.waits().into_iter().chain(view.held_back());
                            more.for_each(|more| text += &format!("\n    {more}"));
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
        Command::Read { room } => View::of(&device, &find(&room)?)?.read(),
        Command::Chat { room, every } => {
            let room = find(&room)?;
            chat::run(device, &room, std::time::Duration::from_secs(every))?
        }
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
        Command::RemoveDevice { room, device: lost } => {
            let added = device.remove_device(&find(&room)?, &lost)?;
            let warn = |hash| format!("it had added this one: remove it, too, if it is not theirs: {hash}\n");
            format!("removed\n{}", added.iter().map(warn).collect::<String>())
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
