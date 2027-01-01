// SPDX-License-Identifier: MIT
//! Who may manage a room, read from the signed list of its members (`docs/protocol.md`, Administrators).
//!
//! The list itself knows one right, `members`, and whoever has it may do everything. That the founder alone appoints
//! and dismisses is konversacio's rule: every device checks it here, for itself and with the same result.

use std::collections::{BTreeMap, BTreeSet};

use kernoid_crypt::stream::{DeviceKeyId, Permission, PersonId, Roster};

/// Who may manage a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rights {
    /// The person who founded the room: with any of their devices, also one brought back with a recovery code.
    pub founder: PersonId,
    /// Whom the founder appointed.
    pub administrators: BTreeSet<PersonId>,
    /// Who is in the room and broke the rule, until the founder decides about them – giving the right back does not
    /// settle it –, and who can manage the room without having been appointed by the founder.
    pub offenders: BTreeSet<PersonId>,
    /// Whether the founder can no longer manage the room: then nobody can settle anything in it.
    pub founder_out: bool,
}

impl Rights {
    /// The rights a list of members adds up to; none for an empty one.
    pub fn of(roster: &Roster) -> Option<Rights> {
        let mut owners: BTreeMap<DeviceKeyId, PersonId> = BTreeMap::new();
        for device in roster.records().iter().flat_map(|record| &record.add_devices) {
            owners.insert(device.id, device.person.clone());
        }
        let owner = |device: &DeviceKeyId| owners.get(device);
        let founder = owner(&roster.records().first()?.author)?.clone();
        let (mut administrators, mut broke) = (BTreeSet::new(), BTreeSet::new());
        for record in &roster.records()[1..] {
            let Some(author) = owner(&record.author) else { continue };
            let manages = |person: &PersonId| *person == founder || administrators.contains(person);
            let others = |person: &PersonId| person != author;
            if *author != founder {
                let removes = record.remove_persons.iter().chain(record.remove_devices.iter().filter_map(owner));
                let wrong = !record.set_permissions.is_empty()
                    || removes.into_iter().any(|person| others(person) && manages(person))
                    || record
                        .add_devices
                        .iter()
                        .any(|device| others(&device.person) && device.may(Permission::Members));
                if wrong {
                    broke.insert(author.clone());
                }
            } else {
                let joined = record.add_devices.iter().filter(|device| others(&device.person));
                let given = record.set_permissions.iter().map(|set| (&set.person, &set.permissions));
                // What the founder decides about somebody settles what they did before.
                for (person, permissions) in given.chain(joined.map(|device| (&device.person, &device.permissions))) {
                    broke.remove(person);
                    if permissions.contains(&Permission::Members) && *person != founder {
                        administrators.insert(person.clone());
                    } else {
                        administrators.remove(person);
                    }
                }
            }
            for person in &record.remove_persons {
                administrators.remove(person);
                if *author == founder {
                    broke.remove(person);
                }
            }
        }
        let can = |person: &PersonId| roster.devices_of(person).any(|device| device.may(Permission::Members));
        let offenders = roster
            .persons()
            .map(|person| &person.id)
            .filter(|person| **person != founder)
            .filter(|person| broke.contains(*person) || (can(person) && !administrators.contains(*person)))
            .cloned()
            .collect();
        Some(Rights { founder_out: !can(&founder), founder, administrators, offenders })
    }

    /// Whether this person may invite, and remove whoever does not manage the room.
    pub fn may_manage(&self, person: &PersonId) -> bool {
        *person == self.founder || self.administrators.contains(person)
    }
}
