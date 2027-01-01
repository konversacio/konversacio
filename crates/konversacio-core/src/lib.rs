// SPDX-License-Identifier: MIT
//! konversacio's protocol without I/O, as `docs/protocol.md` drafts it for edition 0: a person's contact [`card`] with
//! the ways to them, the [`contact`]s a device knows and the way two of them have in common, and the events of a
//! [`room`] with what they add up to, and the [`rights`] in it.
//!
//! Nothing here encrypts or signs by itself: keys and signatures are `kernoid_crypt`'s, events `kernoid_core`'s.

pub mod card;
pub mod contact;
pub mod rights;
pub mod room;

use kernoid_crypt::Domain;

/// The edition of the specification this is. 0 is the draft: it promises nothing, and no later edition reads it.
pub const EDITION: u32 = 0;

/// What konversacio's keys and signatures are bound to, so that they are worth nothing in another program.
pub const DOMAIN: Domain = Domain { label: "konversacio/crypt", scheme: "konversacio" };
