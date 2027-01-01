# konversacio

**One address for every conversation.** A [falkOSS](https://falkoss.org) project.

**konversacio** is to make messages as independent as mail: one address, a server of your choice and the app you like.
It is not one more island, but a common core above the protocols there are – and it always shows what a
conversation protects. Free software, everything included, no telemetry.

It is first of all a protocol: an open specification that anybody may implement. falkOSS builds its own server and apps on
it, standing on [kernoid](https://github.com/kernoid/kernoid); nobody needs them to take part.

This repository is for the specification and our server with its web and terminal interfaces.

konversacio is at its beginning. There is a [draft of the protocol](docs/protocol.md) and a prototype on the command line that
follows it: people talk in one end-to-end encrypted room, each on one device or several, also while one of them is offline. Neither has been reviewed; do
not use it for anything that matters. There is no server of its own, no app and no release yet.

Why it exists and what it wants to become is in the [whitepaper](https://github.com/konversacio/whitepaper).
The documentation is at [konversacio.github.io/konversacio](https://konversacio.github.io/konversacio/).

| Path | What |
|---|---|
| [docs/](docs/) | the documentation site with the draft of the protocol – Jekyll, published by GitHub Actions |
| [crates/konversacio-core](crates/konversacio-core/) | the protocol without network or disk: card, contacts, ways, room (MIT) |
| [crates/konversacio-service](crates/konversacio-service/) | what a person does on one device, over kernoid's encrypted spaces (MIT) |
| [crates/konversacio](crates/konversacio/) | the prototype's command line |

The apps are to live in [konversacio/apps](https://github.com/konversacio/apps), the brand kit in
[konversacio/brand](https://github.com/konversacio/brand).

## Trying it

It takes a relay of [kernoid](https://github.com/kernoid/kernoid) ([CONTRIBUTING.md](CONTRIBUTING.md) says how to run one) and
two folders that stand for two devices. `ada.card` and `bob.card` are handed over in any way, the invitation best in a secret one.

```sh
cargo build
alias ada='target/debug/konversacio --dir ada' bob='target/debug/konversacio --dir bob'
RELAY=http://127.0.0.1:8480/relay/konversacio   # where yours is

ada new ada@example.org --relay $RELAY && ada card > ada.card
bob new bob@example.net --relay $RELAY && bob card > bob.card
ada contact bob.card && bob contact ada.card

ada found Garden --key <founding key>  # prints the room, and a secret code in case the device is lost
ada invite <room> bob@example.net      # prints the invitation
bob join <invitation>                  # prints a number; Bob tells it to Ada, over the telephone for instance
ada confirm <room> <number>            # lets Bob in, and nobody else who has the invitation

ada chat <room>                        # in one terminal
bob chat <room>                        # in another
```

What is typed is sent, and what others write appears as it comes. Without a network `chat` waits, keeps what you write and goes on by itself.
`/reply <message> <text>` answers, `/react <message> <sign>` sets a sign, `/confirm <number>` lets in who asks, `/quit` or Ctrl+D ends. `say`, `sync` and `read` do the
same step by step.

Another device of yours is a folder in which no card was made. It shows a number, too; type it at the first one, and the device
comes in as yours.

```sh
ada link <room>                        # prints the link
target/debug/konversacio --dir ada-phone join <link>     # prints the number
ada confirm <room> <number>
target/debug/konversacio --dir ada-phone chat <room>
```

## The name

```
konversacio   Esperanto   → conversation
```

*konversacio* is Esperanto for *conversation*. The [Reta Vortaro](https://www.reta-vortaro.de/revo/art/konver2.html) describes it as familiar talk,
usually just for pleasure. Esperanto is a language for people who do not share one, and everybody keeps their own;
konversacio is meant to do the same for messengers. Say *kon-ver-sa-TSEE-o*.

## Principles

- **Everything included** – one edition, every feature free; no paid tiers, licence keys or unlocks.
- **No telemetry** – only connections that are technically needed or that users start themselves.
- **In the open** – issues, plans, reviews and decisions happen in public.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md); what changed is in [CHANGELOG.md](CHANGELOG.md). Every commit is signed off under the
[Developer Certificate of Origin](https://developercertificate.org) (`git commit -s`); there is no CLA.

## Licence

[AGPL-3.0-or-later](LICENSES/AGPL-3.0-or-later.txt), an SPDX header in every source file ([REUSE](https://reuse.software)).
The libraries `konversacio-core` and `konversacio-service` are under [MIT](LICENSES/MIT.txt), so that anybody can build on them.
The documentation's text (`docs/`) is under [CC BY 4.0](LICENSES/CC-BY-4.0.txt).
The copies of the brand's artwork are under [CC BY-ND 4.0](LICENSES/CC-BY-ND-4.0.txt); the brand (name, logo, marks)
itself is not covered by any licence.

© 2026 falkOSS – Falcon Lake Open Source Software gUG (haftungsbeschränkt) i. G. and the konversacio contributors
