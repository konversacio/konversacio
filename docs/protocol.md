---
title: Protocol, edition 0
nav_order: 3
---

# Protocol, edition 0

A draft of 31 December 2026. Edition 0 is an experiment: it promises nothing, no later edition has to read it, and nobody
outside the project has reviewed it. The prototype in this repository does what is written here.

- **Decided** – the maintainers have settled it.
- **Proposal** – this is how the draft and the prototype do it; it may change.
- **OPEN** – not settled, or not verified.

What is not marked is a proposal.

## The cut

**Decided:** konversacio is a protocol that anybody may implement; a room is private, a team's or public; there is never a
silent fallback to a weaker way; the specification appears in whole editions, and a room names the one it follows.

**Proposal:** edition 0 knows one kind of room, the team room, and one way, the encrypted *space*. A team room is the only
kind whose promise can be kept with a server of today, because there the server may know who is a member. One way without a
bridge is enough to try out card, room, events and writing offline.

Not in edition 0: private and public rooms, letters, bridges to mail, Matrix or MIMI, calls and stages, moving, several
devices of one person, and rights within a room.

## Encoding and keys

- Everything signed is an event in canonical JSON ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785)). An event is named by
  its SHA-256 hash.
- An event carries `kind`, a time, its number `seq` in the chain of its key and `prev`, the hash of the event before. The
  time is that of a hybrid logical clock: milliseconds since 1970, a counter, the device.
- It is signed with a hybrid key, Ed25519 and ML-DSA-65; both signatures must hold. Signatures are bound to the domain
  `konversacio/crypt` and are worth nothing in another program.
- A key is named by the SHA-256 hash of its public part.

The exact bytes are defined by kernoid's records on
[streams](https://github.com/kernoid/kernoid/blob/main/kpr/0012-streams.md) (KPR 0012) and
[signed events](https://github.com/kernoid/kernoid/blob/main/kpr/0013-signed-events.md) (KPR 0013), as of kernoid 0.13.3.

**OPEN:** nothing in the specification may need kernoid (decided), so an edition has to write these forms down itself or refer
to a fixed version of an open text. This draft does neither yet: it cannot be implemented from this page alone.

## Contact card

A card says who somebody is and which ways lead to them. It is signed with the person's own key.

```json
{ "type": "card", "key": "<public key, base64url>", "signed": { "type": "signed", "event": { }, "key": "sha256:…", "sig": "…" } }
```

There are exactly these three members; anything beside them would not be signed, so such a card is refused. The event has the
kind `card` and says:

| Member | What |
|---|---|
| `edition` | 0 |
| `address` | `name@domain`, at most 254 bytes, without spaces or invisible characters |
| `name` | what the person calls themselves; may be missing; one line, at most 200 bytes |
| `ways` | at most 32 [ways](#ways), the one the person likes best first |
| `until` | when the card expires, in seconds since 1970 |

The event's `seq` is the card's number, and `prev` names the card before it.

A program reads a card of at most 64 KiB and checks its form, the signature, the edition and the content, in this order. Then
it compares the card with what it knows:

| The card | What happens |
|---|---|
| has expired | refused |
| has the key and the hash of the one known | nothing |
| has a known key and a higher number | replaces the one known; the address may change with it |
| has a known key and a lower number | refused as old |
| has the same number with another content, or is the next one but does not name the one known | refused: the key signed two histories |
| has a known address with another key | refused, until the person at the device says that they asked in another way |

The first card of a person is believed. To be sure, two people compare the whole hash of the key, 64 hexadecimal digits,
over a way they trust.

**OPEN:** where a card is found, and how a domain confirms that it gave somebody the name – until then the address is only
what the card says; several devices; revoking a key; a second history hidden behind cards that were never seen, which nobody
notices today.

## Ways

A way is an object whose `way` names its kind. Edition 0 defines one:

```json
{ "way": "space", "relay": "https://example.org/relay/konversacio" }
```

- The relay is reached over `https://`; `http://` is allowed on the same machine alone.
- A way of an unknown kind is kept as it is and never chosen.
- Whoever founds a room takes the first space on their own card, and the other one must have a space on theirs. If there is
  none, the program says so and names the ways the other one has. It does not choose something weaker.
- The room is at the founder's relay. The others need no account there.

## Room

A room is one space with one stream of events.

- **Beginning.** The first signed event of the device that founded the space has the kind `room` and names `edition`, `sort`
  (`team`) and `name`. An event of this kind from anybody else or at any other place is ignored. If the founder signed two
  different first events, the room is disputed and nobody writes in it.
- **Unknown.** In a room of an unknown edition or sort a program does not write, and says why.
- **Members.** Before it says anything, each device writes an event `member` with the person's `card` and a `proof`: an event of the kind
  `belongs`, signed with the key on the card, that names the room and the device. The proof is worth nothing in another room
  or for another device. A device cannot change to another person.
- **Coming in.** The founder makes an invitation for one contact. It is a secret, good once and for 24 hours, and goes to the
  contact over a way nobody else reads. The guest comes in when the founder synchronises, and may write, but not invite.
- **Wrong guest.** The invitation itself does not know whom it is for. If somebody else uses it, the founder's device
  notices by the card, says so and writes nothing more until they are removed. The others are not told.
- **Removing.** The founder removes somebody. The key of the room changes, and what is written from then on does not reach the one who was removed. What
  they have they keep.

**OPEN:** who else may invite and remove – if the founder's device is lost, nobody can today; leaving; renaming; how the others
learn of a wrong guest; how to treat a device that never proves whose it is – today it is shown as unconfirmed, and writing goes on; a card that expires
while its owner is in the room, which is not noticed there today.

## Events

| `kind` | Members | What |
|---|---|---|
| `room` | `edition`, `sort`, `name` | the beginning |
| `member` | `card`, `proof` | who writes from this device |
| `message` | `text`, `reply`? | something said; `reply` is the hash of the event it answers |
| `reaction` | `to`, `text`, `off`? | a sign at a message, one line of at most 64 bytes; `off` takes it back |
| `file` | `name`, `media`, `size`, `parts`, `text` | a file; `parts` are the hashes of its pieces, which the relay keeps encrypted |

- **Order.** All devices sort by the event's time (milliseconds, counter, device) and then by its hash. So all who hold the
  same events see the same room.
- **Late.** An event that arrives late takes its place by its time, which can be above what somebody has read already.
- **Twice.** The same event twice is one event.
- **Missing.** An answer to an event that is not here is shown, and says so. A reaction waits for its message.
- **Unknown.** An event of an unknown kind is shown by its `text`, if it has one. Every new kind should bring a `text`.
- **Foreign words.** Names, texts and media types are somebody else's words. A program removes what would steer a terminal or
  turn the line around, and never takes a file's name as a path.

**OPEN:** editing and deleting; receipts; a limit for the length of a message; telling the reader that something arrived late.

## What goes wrong

### Who sees what

| Who | Sees | Does not see |
|---|---|---|
| The relay | the keys and names of the devices in a room, who added and removed whom, when something is written and how large it is, network addresses | texts, files, the room's name, contact cards, people's names and addresses |
| A member | everything said in the room since its beginning, all cards shown there | – |
| Somebody on the line | that a device talks to this relay, when and how much | the rest, as long as TLS holds |
| Whoever has the device's disk | everything: keys, cards, messages; the prototype does not encrypt them | – |

A device has a random name that is the same in all its rooms, and the relay can read it. So a relay recognises a device
across rooms, although its keys differ. This was read in kernoid's code, not shown by a test.

konversacio has no server of its own in edition 0; the relay is the only one.

### Cases

"Tested" means that a test of the prototype shows it.

| Case | What happens | |
|---|---|---|
| Somebody appears with a known address and another key | the card is refused; in the room they are shown as another key | tested |
| Somebody uses another's invitation | they are named and writing stops, **but they have read everything said before** | tested |
| Somebody is removed | they keep the past and get nothing new; what they wrote offline before is lost to the others | tested |
| The relay delivers something twice | it is there once | tested |
| Somebody was offline | their events take their place by time | tested |
| A member signs a second beginning of the room | it is ignored | tested |
| The founder signs two beginnings | the room is disputed | not tested |
| A member dates an event back | it stands among older ones; nobody is told | not tested |
| A member's clock says the last possible millisecond | **whatever the others write after they saw it carries that time too: times are worth nothing from then on, and only a counter keeps the order** | tested |
| The relay withholds events | nobody can be sure to notice; a gap in a device's chain may show it | OPEN |
| A device is stolen | the thief reads the whole past and writes as its owner until the device is removed | not tested |
| A person's key is stolen | the thief can sign new cards; nothing revokes the key | OPEN |

### What the prototype does not do

- It has not been reviewed. Do not use it for anything that matters.
- It does not encrypt what it keeps on the disk.
- It fetches when told to (`sync`) and does not notify.
- It does not check that an address belongs to somebody.
- It knows one device per person, and no way back if that is lost.
- It does not hide from the relay which devices are in a room, and does nothing against spam or an overloaded relay.
- It cannot leave a room, edit, delete, move or reach another network.

## Compared with others

Read on 31 December 2026: [RFC 9420](https://www.rfc-editor.org/rfc/rfc9420) (MLS),
[RFC 9750](https://www.rfc-editor.org/rfc/rfc9750) (its architecture),
[draft-ietf-mimi-protocol-07](https://www.ietf.org/archive/id/draft-ietf-mimi-protocol-07.txt),
[draft-ietf-mimi-content-10](https://www.ietf.org/archive/id/draft-ietf-mimi-content-10.txt),
[draft-ietf-mimi-room-policy-04](https://www.ietf.org/archive/id/draft-ietf-mimi-room-policy-04.txt) and the Matrix
specification v1.20 ([servers](https://spec.matrix.org/v1.20/server-server-api/),
[clients](https://spec.matrix.org/v1.20/client-server-api/)). Only the parts that matter here were read, not every text as a
whole. The MIMI texts are drafts and will change.

| | Edition 0 | MLS | MIMI | Matrix |
|---|---|---|---|---|
| What it is | card, room, events over one encrypted space | keys and encryption for a group | rooms between providers, encrypted with MLS | rooms shared by servers, with optional encryption |
| Who puts events in order | every device, by time and hash | changes of the group go in epochs, one after the other | the hub, one provider per room | the servers: events form a graph, and state resolution settles conflicts |
| Who knows the members | the relay knows the devices | depends on its use; the texts warn that servers may learn them (RFC 9750, 8.4.3.2) | the hub keeps the list of participants; in minimal metadata rooms (section 6) only pseudonyms | the servers in the room |
| After a key is stolen | the whole past can be read | old messages stay closed once old keys are deleted, and the group heals after an update (RFC 9420, 16.6) | as MLS | **OPEN:** not read closely enough |
| What newcomers read | everything | nothing from before by itself | set by the room's policy (room policy, 6.6) | set by the room's history visibility; for encrypted rooms **OPEN** |
| Coming in | a secret, not bound to a person | being added with a key package | being added, or by policy; the draft still lacks knocking and invitations (1.1) | invitation, knocking or open, by the room's join rule |
| If the server is gone | no new messages; the devices keep the past | not its subject | the hub is needed | the other servers go on |

**What follows (proposals):**

- For private rooms the space of edition 0 is not enough. They need MLS or something with the same protection of the past,
  and pseudonyms. **OPEN:** which.
- MIMI's content format already describes replies, reactions, edits, deletions and attachments. Before edition 1 it should
  be checked whether konversacio can take it over instead of its own events.
- The single relay is a weakness that MIMI's hub shares and Matrix does not have.

## Open for the maintainers

1. Is the team room over a space the right first cut, and edition 0 an experiment without promises?
2. The licences: CC BY 4.0 for this text, MIT for the libraries.
3. May an edition refer to kernoid's records in a fixed version, or does it write everything down itself?
4. MLS or spaces for private rooms, and with that perhaps for all.
5. Who decides on an edition (see the [design notes](design.md)).
