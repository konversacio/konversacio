# CLAUDE.md – konversacio

Rules for working in this repository. This file is public: nothing personal goes here.

## What this is

konversacio – one address for every conversation. A falkOSS project.
konversacio is first of all a protocol, a common core above the messaging protocols there are: person, contact card,
room, events, ways. Its open specification (`docs/`, CC BY 4.0; its library MIT) may be implemented by anybody. This
repository also holds our own implementation: the server with its web and terminal interfaces (AGPL-3.0-or-later); the
apps are in `konversacio/apps`. Nothing in the specification may need kernoid, and our apps and server may use nothing
that it does not describe. The server is to stand on [kernoid](https://github.com/kernoid/kernoid) and uses its
accounts, groups and rights; it has none of its own. There is no software yet. **OPEN:** the specification (`docs/`)
and which part belongs into kernoid.

## Practices

The rules every falkOSS project follows are in
[falkoss/starterpack, docs/practices.md](https://github.com/falkoss/starterpack/blob/main/docs/practices.md), checked by
its `bin/check-project`. What this repository does differently goes into a section "Deviations from falkOSS practices"
here, one point per rule with its reason.

## Principles

- **Everything included:** one edition, every feature free; no paid tiers, licence keys or unlocks.
- **No telemetry.** Only connections that are technically needed or that users start themselves.

## Licences

- Everything here: **AGPL-3.0-or-later**, an SPDX header in every own source file; REUSE checked in CI.
- The documentation's text (`docs/**/*.md`) is **CC BY 4.0**.
- `docs/assets/`
  are copies from `konversacio/brand` under CC BY-ND 4.0 – update them by copying, never edit them here.
- Code taken over from elsewhere keeps its licence and names its origin.

## Rules

- English in code, docs and commits; commits signed off (`git commit -s`).
- No personal data in tracked files (names, paths like `/Users/…`, hostnames, keys).
- Claims need a source; unverified statements are marked **OPEN**.
- No externally loaded fonts or scripts in anything web-based.
- What users notice goes into `CHANGELOG.md` under `[Unreleased]`, in the commit that changes it.

## Checks

None yet beyond CI: licences (REUSE) and sign-off (DCO).
