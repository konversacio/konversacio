---
title: Design notes
nav_order: 2
---

# Design notes

What is planned beyond the [whitepaper](https://github.com/konversacio/whitepaper), until it becomes part of the
specification. What the first [draft of the protocol](protocol.md) has taken up stands there; the rest is not built, and nothing
has been reviewed. What is not settled is marked **OPEN**.

## The rules

**Decided** on 2 January 2027: the ten rules of the [whitepaper](https://github.com/konversacio/whitepaper/blob/main/whitepaper.md#the-rules) hold. Every edition is measured
by them, and so is every way that is added. Edition 0 has only a team room over one way, so it does not show all of them yet.

## Editions

- The specification appears as a whole, in numbered editions. A program keeps an edition or it does not; there are no
  optional parts that one has and the other lacks.
- What an edition demands is kept small. A program without sound still shows that there is a call, and who is in it.
- Something new can be tried in rooms marked as an experiment.
- Every room names its edition and moves to a newer one as a whole, once the programs of its members can – at the latest
  when the old edition ends.
- Each edition has a last day, known from the beginning. After it, a program that has not been updated can still read what
  it has, and says why it cannot write.
- Programs send harmless unknown values all the time, as [MLS](https://www.rfc-editor.org/rfc/rfc9420) suggests, so that
  nobody comes to rely on their absence. Every edition comes with tests that anybody can run.

**Decided** on 2 January 2027: the maintainer decides on an edition, also from edition 1 on, and by these rules:

- Before it is decided, the draft is public, and there is a period in which anybody can object.
- It comes with tests that anybody can run.
- There is at most one edition a year.

**OPEN:** how long the period for objections is, what becomes of an objection, how long an old edition lasts.

## Kinds of room

**Decided** on 1 January 2027: there are three kinds of room – private, a team's and public – and never a silent fallback to a weaker way.
A room sets the conditions; if no way meets them, the app says so and a person decides.

The letter is a fourth kind beside them, not a room: it goes to people who have only mail, mail servers can read it, it is marked, and it is never
sent by itself. So a room never turns into a letter. What each kind promises is in the whitepaper, section "Three kinds of rooms, and the letter".

## Private rooms

The aim is a server without a list of members. The direction: a different pseudonym in each room, a proof of membership by
the current key of the room, separate mailboxes for receiving, and no receipts sent by themselves.

- The proof by the key of the group follows
  [Hashimoto, Katsumata, Prest, 2022](https://eprint.iacr.org/2022/1533). It needs no common issuer, so it suits many
  independent servers. **OPEN:** read as the authors' slides and abstract only, not as the whole paper.
- Pseudonyms for each room were proposed for MIMI in
  [a draft](https://datatracker.ietf.org/doc/draft-kohbrok-mimi-metadata-minimalization/) that has expired.
- Delivery receipts make it much easier to link sender and recipient
  ([Martiny and others, 2021](https://www.ndss-symposium.org/ndss-paper/improving-signals-sealed-sender/)).

Put together, this is new and needs an independent review. **OPEN:** the cost in large rooms, protection against overload by
people the server does not know, and kernoid's relay, which knows the devices of a space today.

## Moving

**A person** has an address and beneath it a key of their own.

- With a domain of their own the address stays. This is recommended, but not required: a domain costs money and has to be
  renewed.
- With an address of the provider the old key signs the new address, and contacts confirm it. Letters do not follow. The
  provider may give the old address to somebody else: contacts notice that by the key, strangers with an old business
  card do not.
- If domain and key contradict each other, neither wins by itself. The app warns, and the contact asks in another way. So
  somebody who takes over an expired domain does not become the person who had it.
- A move takes effect after a delay, and all devices of the person are told at once, so that a stolen key does not carry off
  the contacts unnoticed.
- Addresses in an organisation do not move: `name@company` belongs to the company.
- Whoever loses the key and every device starts again with new requests for contact. That is why the app asks for a second
  device or a recovery code early on.
- The key is on the contact card, so it is no secret. In private rooms a server must never see it, or the pseudonyms would be
  worth nothing.

**A room** moves as a whole: its administrators sign the new server, and the programs of the members follow. If the old
server is gone, the devices of the members bring the history along, as far as they have it. A room at home in Matrix or MIMI
follows the rules there.

**Decided** on 2 January 2027: how a person's stolen key is revoked is designed together with moving, and there is no edition 1 before that.

**OPEN:** how long a move is delayed; how the key is revoked; two administrators who move a room to different servers;
moving a room without an administrator. Who administers a team room is in the [draft](protocol.md#administrators).

## Keeping order

**Decided** on 2 January 2027: this is the direction. There is no date for it, and nothing of it is built.

- **Private:** the members remove somebody, block or leave. The server cannot do it for them.
- **Team:** the organisation gives the rights, with the accounts and groups it already has. Whoever leaves it leaves its
  rooms. Edition 0 knows no organisation: there the founder appoints the [administrators](protocol.md#administrators).
- **Public:** moderators with graded rights, rules that everybody can read before joining, slower writing for newcomers, and
  a log of what was removed, by whom and why.
- **Reports:** whoever reports a message shows it to the moderators themselves, so nobody else has to read along.
  [Research](https://arxiv.org/abs/2507.19391) shows how moderators can check that a report is genuine.
- **Lists** of blocked people and servers can be shared, as
  [in Matrix](https://spec.matrix.org/latest/client-server-api/#moderation-policy-lists). A room chooses which it follows, and
  sees why somebody is on them. There is no central list.
- **The law:** in the European Union, those who store content for others have to accept notices of illegal content
  ([Regulation 2022/2065](https://eur-lex.europa.eu/eli/reg/2022/2065/oj), Article 16). The protocol has to give them the
  means.

**OPEN:** reports from private rooms without revealing members; how a decision reaches servers that take part from elsewhere.

## Labels

**Decided (direction), not built**, on 2 January 2027. A label is a short text at a person in one room, such as "Head of IT", "Support" or "Best man".

- It stands beside the name and the confirmed address, never instead of them.
- It is only shown and never gives a right. Programs show the real roles, founder and administrator, in a way that cannot be mistaken for a label.
- Each room sets who gives labels: everybody to themselves, or only the founder and the administrators. Unless a room says otherwise, it is the founder and the
  administrators in team and public rooms, and everybody to themselves in the others.
- Everybody sees where a label comes from: from the person themselves, or from whom. Whoever was given one by somebody else can remove it from themselves.
- The server does not learn labels: they are kept encrypted in the room. **OPEN:** what that means for a public room, which anybody may read.

**The risk:** somebody calls themselves "Support" or "Bank" and is believed. That is why the origin is shown, and why in larger rooms not everybody labels themselves. It does
not rule out the deception: whoever may give labels can give a false one.

**OPEN:** how long a label may be, and which characters it may have.

## Switches of a room

**Decided (direction), not built**, on 2 January 2027. The founder sets these for the room:

| Switch | Choices |
|---|---|
| who writes | everybody, or only the founder and the administrators |
| who invites | only the founder, the administrators too, or everybody |
| administrators may silence members | yes or no |
| administrators may remove members | yes or no |
| who gives [labels](#labels) | everybody to themselves, or only the founder and the administrators |

- The three roles stay as they are: founder, administrator, member. Only the founder appoints administrators, and nobody makes up roles of their own.
- A switch for a right comes only once the server and all devices can enforce it. A label gives no right, so there the devices check.

**OPEN:** what holds if a switch is changed in two places at once; what each switch is set to in a new room, apart from labels.

## Voice and stage

**Decided** on 2 January 2027: this is the direction. There is no date for it, and nothing of it is built.

- **Call:** two people or a few, directly from device to device where possible. Both sides then see each other's network
  address.
- **Voice channel:** a place in a room that stays open; whoever has time drops in.
- **Stage:** a few speak or show their screen, many listen; questions come in writing or by raising a hand.

For more than a few people a media server passes on sound and picture. In private and team rooms it cannot decrypt them:
[SFrame](https://www.rfc-editor.org/rfc/rfc9605) is made for that and can take its keys from MLS.
[Discord](https://daveprotocol.com/) does something similar for calls and voice channels, though not for its stages. The
server still sees which connections take part; in a private room the app says so before the call begins. A public stage is open.

Our own programs show everybody when they record. Nobody can prevent a foreign program from recording.

Large broadcasts and an archive of videos are not part of it: a stage can be passed on to a service made for that.

**OPEN:** which media server a room uses when its members come from several servers.
[MatrixRTC](https://github.com/matrix-org/matrix-spec-proposals/pull/4143) works on the same question and should be looked at
first.

## The basics

**Decided** on 2 January 2027: the contact card is found over HTTPS under the domain of the address, and people still compare the keys.

**OPEN:** under which path, and how the domain confirms an address; how much of a card a stranger sees; encryption towards
others – MLS, or the one of kernoid's spaces; the leaning is MLS.
