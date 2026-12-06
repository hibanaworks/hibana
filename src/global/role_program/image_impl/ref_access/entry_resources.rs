//! Re-derive entry obligations from checked global atoms and local membership.
//! Missing rows cannot disable the check. Nothing survives as runtime state.
use super::{RoleImageRef, invalid_resident_descriptor, validation::ValidationRows};
use crate::global::compiled::images::{CompiledProgramRef, PROGRAM_IMAGE_ATOM_ONLY_EVENT_CAPACITY};

#[cfg(all(test, hibana_repo_tests))]
mod tests;

/// A resource received by an actor with no possible outgoing handoff cannot
/// return. Conditional senders conservatively prevent this conclusion. These
/// are immutable source facts, not the live location of any Endpoint.
pub(in crate::global::role_program::image_impl) const fn source_terminal_transfers(
    program: &CompiledProgramRef,
) -> [u16; 256] {
    let mut terminals = [u16::MAX; 256];
    if program.actor_binding_at(0).is_none() {
        return terminals;
    }
    let mut senders = [[0u8; 32]; 256];
    let mut event = 0;
    while event < program.columns.atom_count() {
        if let Some(resource) = program.event_endpoint(event) {
            let Some([sender, _]) = program.actor_binding_at(event) else {
                crate::invariant();
            };
            if sender < 256 {
                senders[resource as usize][sender as usize / 8] |= 1 << (sender % 8);
            } else {
                senders[resource as usize] = [u8::MAX; 32];
            }
        }
        event += 1;
    }
    event = 0;
    while event < program.columns.atom_count() {
        if let Some(resource) = program.event_endpoint(event)
            && terminals[resource as usize] == u16::MAX
            && program.source_unconditional_once(event)
        {
            let Some([_, receiver]) = program.actor_binding_at(event) else {
                crate::invariant();
            };
            if receiver < 256
                && senders[resource as usize][receiver as usize / 8] & (1 << (receiver % 8)) == 0
            {
                terminals[resource as usize] = event as u16;
            }
        }
        event += 1;
    }
    terminals
}

impl RoleImageRef {
    pub(super) const fn validate_receipt_retirement(&self, resource: u8, step: u16, transfer: u16) {
        let step = step as usize;
        if transfer == u16::MAX
            || step >= self.local_step_count()
            || !matches!(
                self.local_step_direction(step),
                super::super::RoleLocalDirection::Recv
            )
        {
            invalid_resident_descriptor();
        }
        let event = self.local_step_effect(step).dense_ordinal();
        let Some([_, sink]) = self.program.actor_binding_at(transfer as usize) else {
            invalid_resident_descriptor();
        };
        let Some([sender, receiver]) = self.program.actor_binding_at(event) else {
            invalid_resident_descriptor();
        };
        if !matches!(self.program.event_endpoint(transfer as usize), Some(role) if role == resource)
            || sink >= 256
            || sender != sink
            || receiver != self.role as u16
            || sender == receiver
            || !self.program.source_unconditional_once(event)
            || !self.program.source_precedes(transfer as usize, event)
        {
            invalid_resident_descriptor();
        }
    }

    pub(super) const fn validate_roll_projection<const E: usize>(&self, rows: &ValidationRows<E>) {
        let owned = self.program.actor_binding_at(0).is_some();
        if !owned && self.columns.roll_entry_view_count != 0 {
            invalid_resident_descriptor();
        }
        let mut resources = [0u8; 32];
        let mut resource_count = 0;
        let mut transfers = [0u16; PROGRAM_IMAGE_ATOM_ONLY_EVENT_CAPACITY];
        let mut transfer_count = 0;
        let mut event = 0;
        while owned && event < self.program.columns.atom_count() {
            if let Some(role) = self.program.event_endpoint(event) {
                let byte = &mut resources[role as usize / 8];
                let bit = 1 << (role % 8);
                if *byte & bit == 0 {
                    *byte |= bit;
                    resource_count += 1;
                }
                transfers[transfer_count] = event as u16;
                transfer_count += 1;
            }
            event += 1;
        }
        let transfers = transfers.split_at(transfer_count).0;
        let mut expected = 0;
        let mut slot = 0;
        let mut marker = 0;
        let mut previous = None;
        while marker < self.program.source_scope_marker_count() {
            let Some((scope, start, end)) = self.program.source_roll_at(marker) else {
                marker += 1;
                continue;
            };
            marker += 1;
            let first = rows.bound(start);
            let finish = rows.bound(end);
            if first == finish {
                continue;
            }
            let row = match self.roll_scope_row(slot) {
                Some(row) => row,
                None => invalid_resident_descriptor(),
            };
            if !row.scope().same(scope)
                || row.event_row().start() != first
                || row.event_row().end() != finish
            {
                invalid_resident_descriptor();
            }
            if let Some((transfer, witness)) = row.retirement() {
                let witness = witness as usize;
                if witness < finish
                    || witness >= rows.len
                    || !matches!(
                        rows.directions[witness],
                        super::super::super::RoleLocalDirection::Recv
                    )
                {
                    invalid_resident_descriptor();
                }
                let event = rows.effects[witness] as usize;
                let transfer = transfer as usize;
                if transfer > event {
                    invalid_resident_descriptor();
                }
                let Some(resource) = self.program.event_endpoint(transfer) else {
                    invalid_resident_descriptor();
                };
                let bounds = (start, end);
                let Some(entry) = super::super::retirement::permanent_entry_owner(
                    self.program,
                    bounds,
                    resource,
                    transfers,
                ) else {
                    invalid_resident_descriptor();
                };
                let Some(before) = super::super::retirement::receipt(
                    self.program,
                    (scope, bounds, transfer, entry),
                    (self.role, event + 1),
                ) else {
                    invalid_resident_descriptor();
                };
                if !self
                    .program
                    .source_mandatory_in_context((start, end), event)
                    || !(before == event || self.program.source_precedes(before, event))
                {
                    invalid_resident_descriptor();
                }
            }
            if let Some(prior) = previous
                && prior >= scope.local_ordinal()
            {
                invalid_resident_descriptor();
            }
            previous = Some(scope.local_ordinal());
            slot += 1;
            if !owned {
                continue;
            }
            let range = self.roll_entry_range(slot - 1);
            if range.start() != expected {
                invalid_resident_descriptor();
            }
            // One resource already needs only one source walk. Keep that
            // path free of the multi-resource collector's workspace.
            let entries = if resource_count > 1 {
                Some(self.source_entry_owners(rows, start, end, &resources, resource_count))
            } else {
                None
            };
            let mut resource = 0;
            while resource <= self.program.facts.max_role as usize {
                if resources[resource / 8] & (1 << (resource % 8)) != 0
                    && let Some(owner) = match &entries {
                        Some(entries) => entries[resource],
                        None => self.source_entry_owner(rows, start, end, resource as u8),
                    }
                {
                    if expected >= range.end() {
                        invalid_resident_descriptor();
                    }
                    let (actual_resource, actual_owner) = self.roll_entry_view(expected);
                    if actual_resource != resource as u8 || actual_owner != owner {
                        invalid_resident_descriptor();
                    }
                    expected += 1;
                }
                resource += 1;
            }
            if expected != range.end() {
                invalid_resident_descriptor();
            }
        }
        if slot != self.columns.roll_scopes.len as usize
            || expected != self.columns.roll_entry_view_count as usize
        {
            invalid_resident_descriptor();
        }
    }

    const fn source_entry_owners<const E: usize>(
        &self,
        rows: &ValidationRows<E>,
        start: usize,
        end: usize,
        resources: &[u8; 32],
        mut remaining: usize,
    ) -> [Option<u16>; 256] {
        let mut owners = [None; 256];
        let mut unseen = *resources;
        let mut event = start;
        while event < end && remaining != 0 {
            let (from, to) = self.program.event_roles(event);
            // A sender or payload occurrence takes precedence over a receiver
            // occurrence at the same event, as in source_entry_owner.
            let candidates = [Some(from), self.program.event_endpoint(event), Some(to)];
            let mut bindings = [0; 2];
            let mut directions = 0u8;
            let mut prepared = false;
            let mut candidate = 0;
            while candidate < candidates.len() && remaining != 0 {
                if let Some(resource) = candidates[candidate] {
                    let resource = resource as usize;
                    let bit = 1 << (resource % 8);
                    let byte = &mut unseen[resource / 8];
                    if *byte & bit != 0 {
                        // A first occurrence without a local side also settles
                        // the resource. A later acquisition is not its entry.
                        *byte &= !bit;
                        remaining -= 1;
                        if !prepared {
                            bindings = match self.program.actor_binding_at(event) {
                                Some(bindings) => bindings,
                                None => invalid_resident_descriptor(),
                            };
                            // ValidationRows already checked all facets and
                            // source bounds independently of the producer.
                            let mut local = rows.bound(event);
                            let limit = rows.bound(event + 1);
                            while local < limit {
                                directions |= 1 << rows.directions[local] as u8;
                                local += 1;
                            }
                            prepared = true;
                        }
                        let side = (candidate == 2) as usize;
                        let direction = if from == to { 0 } else { side + 1 };
                        if directions & (1 << direction) != 0 {
                            owners[resource] = Some(bindings[side]);
                        }
                    }
                }
                candidate += 1;
            }
            event += 1;
        }
        owners
    }

    const fn source_entry_owner<const E: usize>(
        &self,
        rows: &ValidationRows<E>,
        start: usize,
        end: usize,
        resource: u8,
    ) -> Option<u16> {
        let mut event = start;
        while event < end {
            let (from, to) = self.program.event_roles(event);
            let side = if from == resource
                || matches!(self.program.event_endpoint(event), Some(role) if role == resource)
            {
                0
            } else if to == resource {
                1
            } else {
                event += 1;
                continue;
            };
            let bindings = match self.program.actor_binding_at(event) {
                Some(bindings) => bindings,
                None => invalid_resident_descriptor(),
            };
            let direction = if from == to { 0 } else { side + 1 };
            let mut local = rows.bound(event);
            while local < rows.len && rows.effects[local] as usize == event {
                if rows.directions[local] as usize == direction {
                    return Some(bindings[side]);
                }
                local += 1;
            }
            return None;
        }
        None
    }
}
