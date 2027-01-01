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
