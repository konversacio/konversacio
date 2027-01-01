# Changelog

What changes from release to release, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), the versions [Semantic Versioning](https://semver.org) – before
1.0 a minor version (0.2) may break things, and says here what to do.

## [Unreleased]

### Added

- A draft of the protocol, edition 0: contact card, ways, team room and events, with what can go wrong and a comparison with MLS,
  MIMI and Matrix (`docs/protocol.md`). An experiment, not reviewed.
- A prototype on the command line that follows it: two people write in one end-to-end encrypted room through a relay, also
  while one of them is offline.
- Administrators: the founder of a room appoints and dismisses them, they invite and remove. A room stands still when one of them does what
  only the founder may, until the founder dismisses, removes or forgives them; `sync` and `read` say so. Founding a room prints a code that brings the founder back when their device is lost.
- `konversacio chat`: a conversation that goes on by itself. It shows what others write as it comes, sends what is typed, and goes on after
  the network was away.
- `konversacio link`: another device of the same person in a room. The person's key stays on the first one.
- `konversacio confirm`: nobody comes into a room by an invitation or a link alone. The guest's device shows a number, and whoever invited them
  types it; until then the guest waits and reads nothing. `sync`, `read` and `chat` say who asks.
- `konversacio remove-device`: the founder or an administrator removes one lost device of somebody who stays in the room.
- What is dated more than a day ahead is held back until its time has come and draws no clock along. `read`, `sync` and `chat` say
  whose it is and until when; the room goes on.
