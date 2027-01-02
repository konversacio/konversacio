---
title: Protocol, edition 0
nav_order: 3
---

# Protocol, edition 0

A draft of 2 January 2027. Edition 0 is an experiment: it promises nothing, no later edition has to read it, and nobody
outside the project has reviewed it. The prototype in this repository does what is written here.

- **Decided** – the maintainers have settled it.
- **Proposal** – this is how the draft and the prototype do it; it may change.
- **OPEN** – not settled, or not verified.

What is not marked is a proposal.

## The cut

**Decided:** konversacio is a protocol that anybody may implement; the specification appears in whole editions, and a room names
the one it follows.

**Decided** on 1 January 2027:

- The first cut is a team room over a space, and edition 0 is an experiment without promises.
- The founder of a room appoints further [administrators](#administrators).
- The libraries are under MIT, this text under CC BY 4.0.
- Edition 0 refers to two records of kernoid in a fixed version. From edition 1 on everything is written down here.
- Whether private rooms use MLS or spaces stays open; the maintainers lean towards MLS.
- The maintainer decides on editions. By which rules, the [design notes](design.md#editions) say (decided on 2 January 2027).
- There are three kinds of room: private, a team's and public. Beside them stands the letter, a kind of its own for people who have only
  mail (decided on 30 December 2026). It is no room: mail servers can read it, it is marked as a letter, and it is never sent by itself.
- There is never a silent fallback to a weaker way. If no way fits, the program says so, and a person decides.
- If an administrator breaks the rule, the room stands still until the founder has settled it.
- If the founder is gone without a code, nobody takes over.

Edition 0 knows one kind of room, the team room, and one way, the encrypted *space*. A team room is the only
kind whose promise can be kept with a server of today, because there the server may know who is a member. One way without a
bridge is enough to try out card, room, events and writing offline.

Not in edition 0: private and public rooms, letters, bridges to mail, Matrix or MIMI, calls and stages, moving, and rights within
a room beyond those of its administrators. A person can have several devices in a room, but only one of them has their key.

## Encoding and keys

- Everything signed is an event in canonical JSON ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785)). An event is named by
  its SHA-256 hash.
- An event carries `kind`, a time, its number `seq` in the chain of its key and `prev`, the hash of the event before. The
  time is that of a hybrid logical clock: milliseconds since 1970, a counter, the device.
- It is signed with a hybrid key, Ed25519 and ML-DSA-65; both signatures must hold. Signatures are bound to the domain
  `konversacio/crypt` and are worth nothing in another program.
- A key is named by the SHA-256 hash of its public part.

The exact bytes are defined by kernoid's records on
[streams](https://github.com/kernoid/kernoid/blob/v0.14.1/kpr/0012-streams.md) (KPR 0012) and
[signed events](https://github.com/kernoid/kernoid/blob/v0.14.1/kpr/0013-signed-events.md) (KPR 0013), as of kernoid 0.14.1.

**Decided:** edition 0 refers to these two texts in this fixed version; from edition 1 on the forms are written down here. Nothing
in the specification may need kernoid: both texts are open and can be implemented without it, but until then it takes three
texts instead of one.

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

**Decided** on 2 January 2027: a card is found over HTTPS under the domain of its address. Comparing the keys stays: a domain can say that it
gave somebody the name, not that the key is theirs. The prototype does not look for cards yet, they are handed over as files.

**OPEN:** under which path, and how the domain confirms the name – until then the address is only
what the card says; how the person's key gets to another device; revoking a key, which comes before edition 1 (see the [design notes](design.md#moving)); a second history hidden behind cards that were never seen, which nobody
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
- **Another device of the same person.** The device with the person's key makes a link: an invitation for a device, not for a person. The other
  device asks with it and comes in once its person has [confirmed](#letting-in) it at the first one. It does not get the key, so the first one speaks for it, with an event
  `member` that names it in `device` and brings a proof for it. Programs take such an event only if the space's list of members has
  both devices as the same person's. The linked device takes its card from there, and writes nothing before. It may write, but not
  manage the room, invite or sign a card, not even if its person founded the room.
- **Coming in.** The founder or an administrator makes an invitation for one contact, good once and for 24 hours. Whoever has it can ask to
  come in, and nobody comes in by it alone: the one who made it has to [confirm](#letting-in) the guest. The guest may then write, but not invite.
- **Wrong guest.** If the wrong one was confirmed all the same, the device that made the invitation notices by the card, says so and writes
  nothing more until they are removed. It goes by the signed list of members, so it notices also if a synchronisation broke off. The others
  are not told. The same holds for somebody who was removed, by whichever administrator, and comes back with an invitation that was left over.
- **Removing.** The founder or an administrator removes somebody. The key of the room changes, and what is written from then on does not reach the one who was removed. What
  they have they keep.

### Letting in

An invitation and a link can reach somebody they were not meant for. So whoever made one is asked before it lets anybody in.

1. The guest's device asks at the relay, with its keys. Its program shows a number: 24 digits in six groups, made of the SHA-256 of the whole
   request. The first 16 bytes of the hash are read as one number, highest byte first, and its last 24 decimal digits are shown.
2. The guest tells the number to the one who invited them, in a way in which the two recognise each other, such as the telephone, and not
   over the way the invitation took.
3. At the next synchronisation the one who invited is told that somebody asks, with which invitation, and how many do. Their program does not show the
   numbers of those who ask: a number has to come from the guest.
4. They type it. Their device lets in the one whose request has this number, and no other. The invitation is used up with that.

Until then a device that asks reads nothing: the relay tells it only that it waits. Nobody is confirmed in a room that stands still, and
an administrator who was dismissed confirms nobody. If the connection breaks off after the number was typed, the next
synchronisation goes on with it.

The number covers the keys that the room's keys are sealed to. Fewer digits would not do: whoever has the invitation could make requests until one
has the same number. How the request and its hash are made is kernoid's (KPR 0012). **OPEN:** to write it down here before edition 1.

### Administrators

**Decided:** the founder appoints further administrators; a breach of the rule stops the room until the founder has settled it; nobody
takes over from a founder who is gone. **Proposal:** how this is done, as written below.

The space keeps a signed list of its members. Each change to it is signed by the device that makes it and names the one
before. The list knows one right for managing, `members`
([KPR 0012, 6](https://github.com/kernoid/kernoid/blob/v0.14.1/kpr/0012-streams.md)), and whoever has it may do everything,
also give it to others or put the founder out. Who may do what is therefore a rule of konversacio. Programs keep to it, and every
program checks it against the list, with the same result for the same list.

| | Founder | Administrator | Member |
|---|---|---|---|
| invite, let in | yes | yes | no |
| remove a member | yes | yes | no |
| appoint and dismiss administrators, or remove one | yes | no | no |
| remove the founder | – | no | no |

- **The founder** is the person whose device signed the first entry of the list, with every device of theirs in the room.
- **Appointing.** The founder gives somebody in the room the right `members`. Their device does so only if it knows the other one's
  key as that of a contact: an address alone is no more than what a card says.
- **Dismissing.** The founder takes the right back. The one dismissed stays a member, and whom they let in or removed stays so.
  Their invitations that are still out let nobody in.
- **Contradictions.** The relay takes one change after the other and refuses one that does not follow the latest. So of two
  changes made at once the first to arrive holds, for everybody; the other device reads the new list and decides again. No
  clock is asked. If the founder dismisses somebody who is removing a member, either the removal came first and stays, or it is
  refused.
- **Against the rule** (decided). If an administrator does what is the founder's alone, nothing undoes it, but every program sees it in the
  list, names them, and [the room stands still](#a-room-that-stands-still) until the founder has settled it.
- **The founder put out.** If somebody takes the founder's right away or removes them, nobody can settle anything. The room stays readable, nobody
  writes in it, and the others begin a new one.
- **A lost device of the founder.** Founding a room gives a code for paper. With it the founder comes back on a new device, with
  all rights, and removes the lost device. Whoever finds the code can do the same. The prototype has no way to take the person's key
  along, so the others see another key under the known address and have to ask.
- **No code either** (decided). Nobody takes over. Whoever is an administrator goes on inviting and removing, but nobody can appoint or dismiss
  any more, and a room that stands still then stays so.
- **No administrator left.** The members go on writing, but nobody comes in and nobody can be removed. Nobody takes over by themselves: a rule for that
  could be used to take a room away from a founder who is only on holiday. The members begin a new room.

#### A room that stands still

Everybody can read it. Nobody writes, invites or removes, not even an administrator who did nothing wrong; the founder alone can dismiss,
appoint and remove. In the prototype `sync` tells of it, and a member who reads the room sees who it was:

```
# Garden  (stopped: somebody did what only the founder may, and the founder has to settle it)
in the room: ada@example.org (founder), bob@example.net (administrator) [BROKE THE RULES], cleo@example.com [BROKE THE RULES]
nobody writes until the founder has settled it: tell them in another way
```

Marked is who broke the rule, and who can manage the room although the founder never appointed them. The founder decides about each of them:

- `dismiss` – they stay as a member,
- `remove` – they are put out,
- `appoint` – they are forgiven and are an administrator from now on.

Once nobody is marked, the room goes on for everybody with the next `sync`. To give the right back by oneself settles nothing.

**The known price:** a malicious administrator can stop the room at any time, and it stays so for as long as the founder is away. They can
harm it anyway, by removing everybody; this way nobody goes on writing without knowing.

Two things still happen in a room that stands still. What somebody wrote before they knew goes out with the synchronisation that
tells them; **decided** on 2 January 2027: so it stays, as otherwise words would be lost without any fault of who wrote them. And a guest who was confirmed
before comes in if only the connection was missing. **OPEN:** to hold back the guest. An invitation that is out lets nobody in, as nobody is confirmed.

Why the founder alone appoints: if administrators could appoint and dismiss each other, a single malicious one could dismiss all others, and the list would not
show who is in the right. What a malicious administrator can do within the rule remains: let strangers in, who then read the past, and remove members.
Strangers are shown as unknown, and the founder can dismiss the administrator and invite the members again.

**Handing over the founder's role** (decided on 2 January 2027, not in the prototype): the founder can give it to somebody else. It takes the consent of the
founder, who has to be there for it: nobody takes the role from them, and nobody gets it after they are gone. **OPEN:** how it is done in the list of members.

**OPEN:** an administrator who breaks the rule and then
leaves or is removed by another program that does not keep to it – nobody is marked any more, and the room goes on.

A false clock is no breach: what it dates too far ahead is [held back](#events), and the room goes on.

**A lost device of one's own** (decided, not in the prototype): a device may remove the devices of the same person that it added, and
those that these added. So the device that made a link removes the one that came with it, and never the other way round; who added whom stands signed in
the list of members. The relay and every device of the room have to know this rule, which the spaces below do not have yet. Until then whoever
does not manage the room asks the founder or an administrator, who has to make sure that it is not the thief who asks.

**OPEN**, for a person's devices: a link is for one room, and the contacts do not come with it.

**Leaving and renaming** (decided on 2 January 2027, not in the prototype): both become part of the specification. **OPEN:** how, who may rename, and what
becomes of a room whose founder leaves without having handed it over.

**OPEN**, for the room as a whole: how the others
learn of a wrong guest; how to treat a device that never proves whose it is – today it is shown as unconfirmed, and writing goes on; a card that expires
while its owner is in the room, which is not noticed there today.

## Events

| `kind` | Members | What |
|---|---|---|
| `room` | `edition`, `sort`, `name` | the beginning |
| `member` | `card`, `proof`, `device`? | who writes from this device, or from `device`, another one of the same person |
| `message` | `text`, `reply`? | something said; `reply` is the hash of the event it answers |
| `reaction` | `to`, `text`, `off`? | a sign at a message, one line of at most 64 bytes; `off` takes it back |
| `file` | `name`, `media`, `size`, `parts`, `text` | a file; `parts` are the hashes of its pieces, which the relay keeps encrypted |

- **Order.** All devices sort by the event's time (milliseconds, counter, device) and then by its hash. So all who hold the
  same events see the same room.
- **Late.** An event that arrives late takes its place by its time, which can be above what somebody has read already. A program that
  shows messages as they come says so, and when it was written.
- **Dated ahead** (the 24 hours: decided for edition 0 on 2 January 2027). An event dated more than 24 hours ahead of the device's own clock is held back: the device keeps it, and shows it
  once its time is no further ahead than that. This holds for every event, whoever wrote it, and follows from its time alone, so all devices
  with the same events show the same, as far as their clocks agree. The program names the device, how many events are held back, and until when.
- **The clock.** A device dates what it writes after the latest event it shows, never after one that is held back. So it is drawn along by
  a day at most.
- **Twice.** The same event twice is one event.
- **Gaps.** Each device numbers its events. If one is missing and a later one is here, the program says whose words are
  incomplete, for as long as they are. One that is held back is here, and leaves no gap.
- **Missing.** An answer to an event that is not here is shown, and says so. A reaction waits for its message.
- **Unknown.** An event of an unknown kind is shown by its `text`, if it has one. Every new kind should bring a `text`.
- **Foreign words.** Names, texts and media types are somebody else's words. A program removes what would steer a terminal or
  turn the line around, and never takes a file's name as a path.

**OPEN:** editing and deleting; receipts; a limit for the length of a message.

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
| Somebody else asks with an invitation or a link | they wait and read nothing; the number decides who comes in, and then it is used up | tested |
| The wrong one is confirmed | they are named and writing stops, also if the connection broke off while they came in, **but they have read everything said before** | tested |
| The connection breaks off while somebody is let in | the next synchronisation goes on with it, and so does typing the number again | tested |
| Somebody is removed | they keep the past and get nothing new; what they wrote offline before is lost to the others | tested |
| The relay delivers something twice | it is there once | tested |
| Somebody was offline | their events take their place by time | tested |
| A member signs a second beginning of the room | it is ignored | tested |
| Two administrators change the list of members at once | the relay takes the first and refuses the second | tested |
| An administrator was dismissed while they invite or remove | the change is refused, and they cannot confirm anybody | tested |
| An administrator appoints somebody | every program names both, and the room stands still until the founder has settled it: dismissed, removed or forgiven | tested |
| They take it back, or give up their own right | the room stands still all the same | tested |
| Another administrator wants to remove somebody from a room that stands still | refused by their own program; the founder alone can | tested |
| Somebody wrote before they knew that the room stands still | it goes out with the synchronisation that tells them | tested |
| An invitation was still out when the room came to stand still | its guest waits and can be confirmed once the room goes on | tested |
| The founder is gone without a code, and an administrator breaks the rule | **the room stands still for good**; the others begin a new one | follows from the rule, not tested |
| An administrator puts the founder out, or takes their right | **the room has ended**: it can be read, but not written in | tested |
| An administrator lets a stranger in | allowed by the rule; the stranger reads the past. Members who do not know the key see that, but are not stopped | not tested |
| The founder's device is lost | with the code they come back and remove it; their key is a new one | tested |
| The founder's device is stolen | the thief has all rights. The founder can remove the device with the code, **but the thief can be faster and put the new device out** | not tested |
| The founder is gone without a code | administrators go on, nobody new is appointed | tested |
| The last administrator is gone | members write on, nobody comes in or is removed | tested |
| The relay shows different lists of members to different people | not noticed while they see only their own | OPEN |
| The founder signs two beginnings | the room is disputed | tested |
| A member dates an event back | it stands among older ones; nobody is told | tested |
| A member's clock is ahead by more than a day, by a year or to the last possible moment | what they wrote is held back and everybody is told whose it is and until when – from the last possible moment on, for good; the others go on writing with their own times | tested |
| The time of something held back has come | it takes its place, and what is written after it stands after it | tested |
| A member's clock is ahead by up to a day | **whatever the others write after they saw it carries that time too**; a counter still keeps the order | tested |
| A device comes in and dates the event that says who it is far ahead | it is shown as unconfirmed, and with it that something is held back; writing goes on, as with a device that says nothing | read in the code, not tested |
| A person writes on two devices, both without a network | both come in, and everybody sees the same person | tested |
| A linked device is lost | the founder or an administrator removes it, and the person stays; it gets nothing new and never had the key | tested |
| A device is in the room as the person's, and nobody confirmed it at the one with the key | the one with the key says so and does not speak for it; to the others it says nothing of who it is | read in the code, not tested |
| The relay withholds an event | nothing shows it until a later one of the same device arrives; then the gap is shown and stays. **The event is not fetched again**, even if the relay gives it out later | tested |
| The relay withholds the newest events for good | nobody is told. Signed statements of what a device holds (KPR 0013, 3) could show it once three people are in a room; edition 0 does not use them | OPEN |
| The relay hides from a member that somebody was removed | **that member goes on writing with the old key**, which the one who was removed has. Together with the relay they could read it; an honest relay gives them nothing | tested, but for the reading |
| Somebody who was removed asks with an invitation that was left over | they wait as everybody does. If they are confirmed, they read the past; the device that made the invitation names them and stops writing, also if another administrator had removed them | tested |
| Somebody who was removed writes on with the relay's help | it can be passed off as written before the removal | read in KPR 0012, not tested |
| A device is stolen | the thief reads the whole past and writes as its owner until the device is removed | not tested |
| A person's key is stolen | the thief can sign new cards; nothing revokes the key | OPEN |

### What the prototype does not do

- It has not been reviewed. Do not use it for anything that matters.
- It does not encrypt what it keeps on the disk.
- It does not notify. `sync` fetches once; `chat` asks the relay again and again while it runs, every 2 to 15 seconds, as the relay
  does not call. Each time costs 36 to 53 KB, also if there is nothing new, as the last entry and the last event come once more: 9 to 13 MB an
  hour while nobody writes.
- It cannot withdraw an invitation. One that is out lets nobody in by itself, and ends after a day.
- It does not bind an invitation to the contact's key: what tells the right guest is the number, and a person who types what the wrong one
  told them lets that one in.
- It does not check that an address belongs to somebody.
- It has the person's key on one device alone. Only the founder of a room has a way back into it if that is lost, and with a new key.
- It links another device for one room at a time, and that one does not know the contacts: they are taken there once more.
- It does not hide from the relay which devices are in a room, and does nothing against spam or an overloaded relay.
- It cannot leave a room, edit, delete, move or reach another network.

## Compared with others

Read on 31 December 2026 and 1 January 2027: [RFC 9420](https://www.rfc-editor.org/rfc/rfc9420) (MLS),
[RFC 9750](https://www.rfc-editor.org/rfc/rfc9750) (its architecture), the MIMI drafts
[protocol 07](https://www.ietf.org/archive/id/draft-ietf-mimi-protocol-07.txt),
[content 10](https://www.ietf.org/archive/id/draft-ietf-mimi-content-10.txt) and
[room policy 04](https://www.ietf.org/archive/id/draft-ietf-mimi-room-policy-04.txt), and Matrix v1.20
([servers](https://spec.matrix.org/v1.20/server-server-api/), [clients](https://spec.matrix.org/v1.20/client-server-api/), [room version 12](https://spec.matrix.org/v1.20/rooms/v12/),
[Megolm](https://spec.matrix.org/v1.20/olm-megolm/megolm/)). The sections named below were read, not every text as a whole. The MIMI texts are drafts and
will change. What others' programs really do was not tried.

| | Edition 0 | MLS | MIMI | Matrix |
|---|---|---|---|---|
| What it is | card, room, events over one encrypted space | keys and encryption for a group | rooms between providers, encrypted with MLS | rooms shared by servers, with optional encryption |
| Who puts events in order | every device, by the writers' times and the hash | changes of the group go in epochs, one after the other | the hub, by the time it accepted them; it could change the order (content, 3.4 and 4.2) | the servers: events form a graph, and [state resolution](https://spec.matrix.org/v1.20/rooms/v12/#state-resolution) settles conflicts |
| A member's false clock | more than a day ahead it is held back; up to a day it draws the others along; dated back it is not noticed | not its subject | changes nothing: the hub's time counts | the order follows from the graph; how programs show a false time was not looked at (**OPEN**) |
| Who knows the members | the relay knows the devices | depends on its use; servers may learn them (RFC 9750, 8.4.3.2) | the hub keeps the list of participants (protocol, 4.3.1); in minimal metadata rooms only pseudonyms, but how their keys are managed is not written yet (6.1) | the servers in the room |
| After a key is stolen: the past | the whole past can be read | closed, once old keys are deleted (RFC 9420, 16.6) | as MLS | readable as far back as the stolen state of a session goes ([partial forward secrecy](https://spec.matrix.org/v1.20/olm-megolm/megolm/#partial-forward-secrecy)) |
| After a key is stolen: the future | readable until the device is removed | closed after an update of the one concerned | as MLS | readable until the next session; by default a new one begins after a week or 100 messages, and when somebody leaves ([rotation](https://spec.matrix.org/v1.20/client-server-api/#mmegolmv1aes-sha2)) |
| What newcomers read | everything | nothing from before by itself | nothing, unless the room's policy lets members share it, with a limit in time (room policy, 6.6) | set by the [history visibility](https://spec.matrix.org/v1.20/client-server-api/#room-history-visibility), by default everything; in encrypted rooms the keys are marked as [shareable](https://spec.matrix.org/v1.20/client-server-api/#shareable-encryption-sessions) to match |
| Coming in | a secret, and a number that whoever invited confirms | being added with a key package | being added, or by policy; [consent](https://www.ietf.org/archive/id/draft-ietf-mimi-protocol-07.txt) can be asked for first (protocol, 8); knocking and invitations are still missing (1.1), links to join are in the room policy (6.2) | public, invitation, knocking, or on a condition such as being in another room ([join rules](https://spec.matrix.org/v1.20/client-server-api/#mroomjoin_rules)) |
| Somebody removed writes on | an honest relay refuses it; with the relay's help it can be passed off as written before the removal (KPR 0012, security considerations) | not possible in the new epoch | as MLS | servers accept the event but need not show it ([soft failure](https://spec.matrix.org/v1.20/server-server-api/#soft-failure)) |
| Everybody has the same events | not assured; gaps in the chain of a device are shown | the members agree on the state of the group, not on every message | a hub can change the order; finding out takes confirmations (content, 4.2) | missing events can be [asked for again](https://spec.matrix.org/v1.20/server-server-api/#backfilling-and-retrieving-missing-events); Megolm itself [does not assure it](https://spec.matrix.org/v1.20/olm-megolm/megolm/#lack-of-transcript-consistency) |
| If the server is gone | no new messages; the devices keep the past | not its subject | the hub orders and distributes, so the room stands still | the other servers go on |

**What follows (proposals):**

- For private rooms the space of edition 0 is not enough. They need MLS or something with the same protection of the past,
  and pseudonyms. **OPEN:** which.
- MIMI's content format already describes replies, reactions, edits, deletions and attachments. Before edition 1 it should
  be checked whether konversacio can take it over instead of its own events.
- Times need a witness. MIMI takes the hub's, which the hub can falsify; edition 0 takes the writer's, which every member can, and holds
  back what lies far ahead of the reader's clock. A day is decided for edition 0. **OPEN:** what is dated back.
- What is missing has to be asked for again, as Matrix does.
- An invitation should be bound to a key, so that no number has to be compared. MIMI's consent is worth a look for who may invite whom.
- The single relay is a weakness that MIMI's hub shares and Matrix does not have.

## Open for the maintainers

MLS or spaces for private rooms, and with that perhaps for all.
