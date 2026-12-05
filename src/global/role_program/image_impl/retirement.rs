//! Source-only knowledge of a permanently departed roll entry resource.
//! These temporary facts build/check immutable image rows, never live owners.
use crate::global::{compiled::images::CompiledProgramRef, const_dsl::ScopeId};

pub(super) const fn actor_in_scope(
    program: &CompiledProgramRef,
    (first, finish): (usize, usize),
    mut reference: u16,
) -> Option<u8> {
    let mut remaining = program.actor_decision_count();
    while reference >= 256 {
        if remaining == 0 {
            return None;
        }
        remaining -= 1;
        let Some((choice, [left, right])) = program.actor_decision_at(reference as usize - 256)
        else {
            return None;
        };
        let Some((start, split, end)) = program.source_scope_bounds(choice) else {
            return None;
        };
        reference = if start <= first && finish <= split {
            left
        } else if split <= first && finish <= end {
            right
        } else {
            return None;
        };
    }
    Some(reference as u8)
}

/// Find the entry owner of the one resource named by a stored witness.
/// Its first occurrence determines the binding, including an unresolved binding.
pub(super) const fn permanent_entry_owner(
    program: &CompiledProgramRef,
    bounds: (usize, usize),
    resource: u8,
    transfers: &[u16],
) -> Option<u8> {
    let (first, finish) = bounds;
    let mut event = first;
    while event < finish {
        let (from, to) = program.event_roles(event);
        let side = if from == resource
            || matches!(program.event_endpoint(event), Some(role) if role == resource)
        {
            0
        } else if to == resource {
            1
        } else {
            event += 1;
            continue;
        };
        let Some(binding) = program.actor_binding_at(event) else {
            crate::invariant();
        };
        let Some(entry) = actor_in_scope(program, bounds, binding[side]) else {
            return None;
        };
        let mut slot = 0;
        while slot < transfers.len() {
            let transfer = transfers[slot] as usize;
            if matches!(program.event_endpoint(transfer), Some(role) if role == resource)
                && returns_to_entry(program, bounds, transfer, entry)
            {
                return None;
            }
            slot += 1;
        }
        return Some(entry);
    }
    None
}

pub(super) const fn returns_to_entry(
    program: &CompiledProgramRef,
    bounds: (usize, usize),
    transfer: usize,
    entry: u8,
) -> bool {
    let Some([_, receiver]) = program.actor_binding_at(transfer) else {
        crate::invariant();
    };
    if let Some(receiver) = actor_in_scope(program, bounds, receiver)
        && receiver != entry
    {
        return false;
    }
    !(transfer < bounds.0
        && program.source_nonrepeating(transfer)
        && program.source_precedes(transfer, bounds.0))
}

/// Find the first receipt of a permanent departure by this actor. Every edge
/// uses a mandatory, nonrepeating source message and the same physical actor
/// on its receive/send boundary. Lexical order across par is not a causal edge.
pub(super) const fn receipt(
    program: &CompiledProgramRef,
    (scope, bounds, transfer, entry): (ScopeId, (usize, usize), usize, u8),
    (actor, limit): (u8, usize),
) -> Option<usize> {
    if transfer >= limit || limit > program.columns.atom_count() {
        return None;
    }
    if !program.source_mandatory_in_context(bounds, transfer)
        || !program.roll_precedes(scope, transfer)
    {
        return None;
    }
    let Some([_, receiver]) = program.actor_binding_at(transfer) else {
        return None;
    };
    let Some(receiver) = actor_in_scope(program, bounds, receiver) else {
        return None;
    };
    if receiver == entry {
        return None;
    }

    if receiver == actor {
        return Some(transfer);
    }
    let mut known = [u16::MAX; 256];
    known[receiver as usize] = transfer as u16;
    let mut event = transfer + 1;
    while event < limit {
        if let Some(end) = program.source_repeating_end(event) {
            event = end;
            continue;
        }
        let Some([sender, receiver]) = program.actor_binding_at(event) else {
            return None;
        };
        if let Some(sender) = actor_in_scope(program, bounds, sender) {
            let before = known[sender as usize];
            // An event can teach only a new recipient of a known actor.
            // Choices and source order need checking only for those edges.
            if before != u16::MAX
                && let Some(receiver) = actor_in_scope(program, bounds, receiver)
                && known[receiver as usize] == u16::MAX
                && program.source_routes_required_in_context(bounds, event)
                && program.source_precedes(before as usize, event)
            {
                if receiver == actor {
                    return Some(event);
                }
                known[receiver as usize] = event as u16;
            }
        }
        event += 1;
    }
    None
}
