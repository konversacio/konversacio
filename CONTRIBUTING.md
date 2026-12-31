# Contributing to konversacio

Thank you for helping. The rules for every konversacio repository – sign-off, licences, everything included, no
telemetry – are in the [organisation's CONTRIBUTING.md](https://github.com/konversacio/.github/blob/main/CONTRIBUTING.md).
This file adds how to work on this one.

## Building and testing

Rust in the version `rust-toolchain.toml` names is all it takes:

```sh
cargo build
cargo test --locked
```

The tests start a relay in memory; they need no network and no account. The other checks are in [CLAUDE.md](CLAUDE.md).

## A relay to try it with

The prototype talks to a relay of [kernoid](https://github.com/kernoid/kernoid):

```sh
cargo install kernoid-relay --locked --no-default-features --features program
kernoid-relay --data relay-data --domain konversacio serve
kernoid-relay --data relay-data keys add "me"     # in another terminal: the key to found rooms with
```

It is then at `http://127.0.0.1:8480/relay/konversacio`; more is in
[its documentation](https://github.com/kernoid/kernoid/blob/main/docs/relay.md). `konversacio` reaches a relay over
`https://`, or over `http://` on the same machine.

## Changing the protocol

[docs/protocol.md](docs/protocol.md) and the code change in one commit. Mark what is decided, what is a proposal and what is
**OPEN**, and add a test for every case the draft calls tested.
