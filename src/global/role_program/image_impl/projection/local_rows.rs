//! Construction-only selection of logical operations for a projected actor.
//!
//! The map is immutable compiler workspace. It is never attached to an endpoint
//! or consulted as a runtime permission table. Logical atoms and scope identities
//! stay in the original global image.
use super::super::event_rows::{RoleLocalDirection, role_local_direction};
use super::{super::super::PackedLaneRange, ActorEventProjection};
use crate::global::{
    compiled::images::CompiledProgramRef,
    const_dsl::{EffList, ScopeId, ScopeKind},
};

const CONTEXT_BYTES: usize = (ScopeId::LOCAL_CAPACITY as usize).div_ceil(8);

pub(crate) struct ActorLocalRows<const E: usize> {
    actor: u8,
    program: CompiledProgramRef,
    resources: [u8; 32],
    transfers: [u16; E],
    transfer_offsets: [u16; 257],
    directions: [u8; E],
    starts: [u16; E],
    events: usize,
    receive_end: usize,
    len: u16,
    contexts: [u8; CONTEXT_BYTES],
}

impl<const E: usize> ActorLocalRows<E> {
    pub(crate) const fn new(program: &CompiledProgramRef, actor: u8) -> Self {
        if program.columns.atom_count() > E {
            crate::invariant();
        }
        let mut rows = Self {
            actor,
            program: *program,
            resources: [0; 32],
            transfers: [0; E],
            transfer_offsets: [0; 257],
            directions: [0; E],
            starts: [0; E],
            events: program.columns.atom_count(),
            receive_end: 0,
            len: 0,
            contexts: [0; CONTEXT_BYTES],
        };
        if program.actor_decision_count() == 0 {
            rows.collect(program, &mut []);
        } else {
            const BYTES: usize =
                crate::global::compiled::images::ACTOR_DECISION_CAPACITY.div_ceil(8);
            rows.collect(program, &mut [0; BYTES]);
        }
        let mut event = 0;
        while event < rows.events {
            if let Some(role) = program.event_endpoint(event) {
                if event >= u16::MAX as usize {
                    crate::invariant();
                }
                rows.resources[role as usize / 8] |= 1 << (role % 8);
                rows.transfer_offsets[role as usize] += 1;
            }
            rows.starts[event] = rows.len;
            let directions = rows.directions[event];
            let count = directions.count_ones() as u16;
            rows.len = match rows.len.checked_add(count) {
                Some(len) => len,
                None => panic!("actor local operation count exceeds compact domain"),
            };
            event += 1;
        }
        // A retirement witness must be a receive outside every repeating scope.
        // Find the last possible witness once, before examining any handoff.
        let mut end = 0u16;
        let mut role = 0;
        while role < 256 {
            end += rows.transfer_offsets[role];
            rows.transfer_offsets[role] = end;
            role += 1;
        }
        rows.transfer_offsets[256] = end;
        if end != 0 {
            // Fill backwards from each group's end, retaining source order.
            while event != 0 {
                event -= 1;
                if let Some(role) = program.event_endpoint(event) {
                    let offset = &mut rows.transfer_offsets[role as usize];
                    *offset -= 1;
                    rows.transfers[*offset as usize] = event as u16;
                }
            }
            event = rows.events;
            while event != 0 {
                event -= 1;
                if rows.directions[event] & (1 << RoleLocalDirection::Recv as u8) != 0
                    && program.source_nonrepeating(event)
                {
                    rows.receive_end = event + 1;
                    break;
                }
            }
        }
        rows
    }

    const fn collect(&mut self, program: &CompiledProgramRef, scratch: &mut [u8]) {
        {
            let Some(mut projection) = ActorEventProjection::new(program, self.actor, scratch)
            else {
                crate::invariant();
            };
            while let Some(row) = projection.next() {
                let bit = 1 << row.direction as u8;
                if self.directions[row.event] & bit != 0 {
                    crate::invariant();
                }
                self.directions[row.event] |= bit;
            }
        }
        // Reuse the membership scratch to mark exactly the decision ancestors
        // needed by local operation or peer bindings. Keep original route IDs
        // even when the guarded use lies after that route's join.
        let decisions = program.actor_decision_count();
        let mut index = 0;
        while index < decisions.div_ceil(8) {
            scratch[index] = 0;
            index += 1;
        }
        let mut event = 0;
        while event < self.events {
            if self.directions[event] != 0
                && let Some([sender, receiver]) = program.actor_binding_at(event)
            {
                Self::retain_reference(sender, scratch);
                Self::retain_reference(receiver, scratch);
            }
            event += 1;
        }
        index = decisions;
        while index != 0 {
            index -= 1;
            if scratch[index / 8] & (1 << (index % 8)) != 0 {
                let Some((scope, [left, right])) = program.actor_decision_at(index) else {
                    crate::invariant();
                };
                let scope = scope.local_ordinal() as usize;
                self.contexts[scope / 8] |= 1 << (scope % 8);
                Self::retain_reference(left, scratch);
                Self::retain_reference(right, scratch);
            }
        }
    }

    const fn retain_reference(reference: u16, scratch: &mut [u8]) {
        if reference >= 256 {
            let index = reference as usize - 256;
            if index / 8 >= scratch.len() {
                crate::invariant();
            }
            scratch[index / 8] |= 1 << (index % 8);
        }
    }
}

pub(crate) struct RoleLocalRows<const E: usize> {
    role: u8,
    starts: [u16; E],
    events: usize,
    len: u16,
}

impl<const E: usize> RoleLocalRows<E> {
    pub(crate) const fn new(effects: &EffList<E>, role: u8) -> Self {
        let mut rows = Self {
            role,
            starts: [0; E],
            events: effects.len(),
            len: 0,
        };
        let mut event = 0;
        while event < rows.events {
            rows.starts[event] = rows.len;
            let atom = effects.atom_at(event);
            if atom.from == role || atom.to == role {
                rows.len = match rows.len.checked_add(1) {
                    Some(len) => len,
                    None => panic!("role local operation count exceeds compact domain"),
                };
            }
            event += 1;
        }
        rows
    }
}

/// Both projections retain immutable prefix counts during image construction.
/// These compiler rows are never stored in a runtime endpoint.
#[derive(Clone, Copy)]
pub(crate) enum LocalRows<'a, const E: usize> {
    Role(&'a RoleLocalRows<E>),
    Actor(&'a ActorLocalRows<E>),
}

#[derive(Clone, Copy)]
pub(in crate::global::role_program::image_impl) struct RollEntryUse {
    event: u16,
    direction: RoleLocalDirection,
    pub(in crate::global::role_program::image_impl) local: bool,
}

impl RollEntryUse {
    const fn binding(self, program: &CompiledProgramRef) -> u16 {
        let Some(actors) = program.actor_binding_at(self.event as usize) else {
            crate::invariant();
        };
        actors[matches!(self.direction, RoleLocalDirection::Recv) as usize]
    }
}

impl<const E: usize> LocalRows<'_, E> {
    /// Source proof received by this actor after an entry resource cannot return.
    /// The image stores only the proof's handoff and actual receive row.
    pub(in crate::global::role_program::image_impl) const fn roll_retirement(
        self,
        effects: &EffList<E>,
        (scope, bounds): (ScopeId, (usize, usize)),
        entries: &[Option<RollEntryUse>; 256],
    ) -> Option<(u16, u16)> {
        let Self::Actor(rows) = self else {
            return None;
        };
        let (first, end) = bounds;
        if rows.receive_end <= end {
            return None;
        }
        let Some((source_start, _, source_end)) = rows.program.source_scope_bounds(scope) else {
            return None;
        };
        if source_start != first || source_end != end {
            crate::invariant();
        }
        let mut earliest = rows.receive_end;
        let mut witness = None;
        let mut role = 0;
        while role <= rows.program.facts.max_role as usize {
            let start = rows.transfer_offsets[role] as usize;
            let finish = rows.transfer_offsets[role + 1] as usize;
            if let Some(initial) = entries[role]
                && start < finish
            {
                let mut first_transfer = start;
                let mut stop = finish;
                while first_transfer < stop {
                    let middle = first_transfer + (stop - first_transfer) / 2;
                    if (rows.transfers[middle] as usize) < end {
                        first_transfer = middle + 1;
                    } else {
                        stop = middle;
                    }
                }
                if first_transfer < finish
                    && (rows.transfers[first_transfer] as usize) < earliest
                    && let Some(entry) = super::super::retirement::actor_in_scope(
                        &rows.program,
                        bounds,
                        initial.binding(&rows.program),
                    )
                {
                    let mut slot = start;
                    while slot < finish
                        && !super::super::retirement::returns_to_entry(
                            &rows.program,
                            bounds,
                            rows.transfers[slot] as usize,
                            entry,
                        )
                    {
                        slot += 1;
                    }
                    if slot == finish {
                        slot = first_transfer;
                        while slot < finish {
                            let transfer = rows.transfers[slot] as usize;
                            if transfer >= earliest {
                                break;
                            }
                            if let Some(event) = super::super::retirement::receipt(
                                &rows.program,
                                (scope, bounds, transfer, entry),
                                (rows.actor, rows.receive_end),
                            ) && rows.directions[event] & (1 << RoleLocalDirection::Recv as u8)
                                != 0
                            {
                                let step = self.range(effects, event, event + 1).end() - 1;
                                earliest = transfer;
                                witness = Some((transfer as u16, step as u16));
                                break;
                            }
                            slot += 1;
                        }
                    }
                }
            }
            role += 1;
        }
        witness
    }

    /// Actual local receipts from an irreversible receiver, after its mandatory
    /// handoff. A completed notice proves that an old loan cannot arrive again.
    pub(in crate::global::role_program::image_impl) const fn receipt_retirements(
        self,
        effects: &EffList<E>,
    ) -> [u16; 256] {
        let mut notices = [u16::MAX; 256];
        let Self::Actor(rows) = self else {
            return notices;
        };
        let terminals = super::super::ref_access::source_terminal_transfers(&rows.program);
        let mut event = 0;
        while event < rows.events {
            if rows.directions[event] & (1 << RoleLocalDirection::Recv as u8) != 0
                && rows.program.source_unconditional_once(event)
            {
                let Some([sender, receiver]) = rows.program.actor_binding_at(event) else {
                    crate::invariant();
                };
                if sender < 256 && receiver == rows.actor as u16 && sender != receiver {
                    let mut resource = 0;
                    while resource <= rows.program.facts.max_role as usize {
                        let transfer = terminals[resource];
                        if transfer != u16::MAX && notices[resource] == u16::MAX {
                            let Some([_, sink]) = rows.program.actor_binding_at(transfer as usize)
                            else {
                                crate::invariant();
                            };
                            if sender == sink
                                && rows.program.source_precedes(transfer as usize, event)
                            {
                                notices[resource] =
                                    (self.range(effects, event, event + 1).end() - 1) as u16;
                            }
                        }
                        resource += 1;
                    }
                }
            }
            event += 1;
        }
        notices
    }

    /// The first source occurrence reads the resource's entry owner: no
    /// preceding occurrence in this fragment could have transferred it.
    /// Enumeration here constructs immutable facts, never an execution order.
    pub(in crate::global::role_program::image_impl) const fn roll_entry_uses(
        self,
        effects: &EffList<E>,
        start: usize,
        end: usize,
    ) -> [Option<RollEntryUse>; 256] {
        let mut entries = [None; 256];
        let Self::Actor(rows) = self else {
            return entries;
        };
        let mut unseen = rows.resources;
        let mut event = start;
        while event < end {
            let atom = effects.atom_at(event);
            let delegated = match atom.payload {
                crate::eff::EventPayload::Endpoint(role) => Some(role),
                _ => None,
            };
            // At one event, both the sender and the transferred resource
            // use the sending actor. Inspect them before the receiver.
            let uses = [Some(atom.from), delegated, Some(atom.to)];
            let mut candidate = 0;
            while candidate < uses.len() {
                if let Some(role) = uses[candidate] {
                    let role = role as usize;
                    let bit = 1 << (role % 8);
                    let unseen_roles = &mut unseen[role / 8];
                    if *unseen_roles & bit != 0 {
                        // An entry owned elsewhere must also consume its first
                        // use. Later acquisitions are outside the entry check.
                        *unseen_roles &= !bit;
                        let side = (candidate == 2) as usize;
                        let direction = if atom.from == atom.to {
                            RoleLocalDirection::Local
                        } else if side == 0 {
                            RoleLocalDirection::Send
                        } else {
                            RoleLocalDirection::Recv
                        };
                        entries[role] = Some(RollEntryUse {
                            event: event as u16,
                            direction,
                            local: rows.directions[event] & (1 << direction as u8) != 0,
                        });
                    }
                }
                candidate += 1;
            }
            event += 1;
        }
        entries
    }

    pub(in crate::global::role_program::image_impl) const fn roll_entry_binding(
        self,
        entry: RollEntryUse,
    ) -> u16 {
        let Self::Actor(rows) = self else {
            crate::invariant();
        };
        entry.binding(&rows.program)
    }

    pub(crate) const fn retains_context(self, scope: ScopeId) -> bool {
        if !matches!(scope.kind(), Some(ScopeKind::Route)) {
            return false;
        }
        match self {
            Self::Role(_) => false,
            Self::Actor(rows) => {
                let ordinal = scope.local_ordinal() as usize;
                rows.contexts[ordinal / 8] & (1 << (ordinal % 8)) != 0
            }
        }
    }

    pub(crate) const fn actor(self) -> u8 {
        match self {
            Self::Role(rows) => rows.role,
            Self::Actor(rows) => rows.actor,
        }
    }

    pub(crate) const fn count(self, effects: &EffList<E>, event: usize) -> usize {
        match self {
            Self::Role(rows) => {
                if event >= rows.events || rows.events != effects.len() {
                    crate::invariant();
                }
                let end = if event + 1 == rows.events {
                    rows.len
                } else {
                    rows.starts[event + 1]
                };
                (end - rows.starts[event]) as usize
            }
            Self::Actor(rows) => {
                if event >= rows.events || rows.events != effects.len() {
                    crate::invariant();
                }
                rows.directions[event].count_ones() as usize
            }
        }
    }

    pub(crate) const fn direction(
        self,
        effects: &EffList<E>,
        event: usize,
        side: usize,
    ) -> RoleLocalDirection {
        match self {
            Self::Role(rows) => {
                if side != 0 {
                    crate::invariant();
                }
                let atom = effects.atom_at(event);
                match role_local_direction(rows.role, atom.from, atom.to) {
                    Some(direction) => direction,
                    None => crate::invariant(),
                }
            }
            Self::Actor(rows) => {
                if side >= self.count(effects, event) {
                    crate::invariant();
                }
                let mut mask = rows.directions[event];
                let mut index = 0;
                while index < side {
                    mask &= mask - 1;
                    index += 1;
                }
                match mask.trailing_zeros() {
                    0 => RoleLocalDirection::Local,
                    1 => RoleLocalDirection::Send,
                    2 => RoleLocalDirection::Recv,
                    _ => crate::invariant(),
                }
            }
        }
    }

    pub(crate) const fn range(
        self,
        effects: &EffList<E>,
        start: usize,
        end: usize,
    ) -> PackedLaneRange {
        if start > end || end > effects.len() {
            crate::invariant();
        }
        let (start, len) = match self {
            Self::Role(rows) => {
                if rows.events != effects.len() {
                    crate::invariant();
                }
                let first = if start == rows.events {
                    rows.len
                } else {
                    rows.starts[start]
                };
                let stop = if end == rows.events {
                    rows.len
                } else {
                    rows.starts[end]
                };
                (first as usize, (stop - first) as usize)
            }
            Self::Actor(rows) => {
                if rows.events != effects.len() {
                    crate::invariant();
                }
                let first = if start == rows.events {
                    rows.len
                } else {
                    rows.starts[start]
                };
                let stop = if end == rows.events {
                    rows.len
                } else {
                    rows.starts[end]
                };
                (first as usize, (stop - first) as usize)
            }
        };
        PackedLaneRange::new(if len == 0 { 0 } else { start }, len)
    }
}

#[cfg(all(test, hibana_repo_tests))]
mod tests {
    use super::*;
    use crate::eff::{EffAtom, EventOrigin, EventPayload};

    #[test]
    fn prefix_ranges_match_direct_counting_for_every_small_membership_mask() {
        for mask in 0u16..256 {
            let mut source = EffList::<8>::new();
            for event in 0..8 {
                let (from, to) = if mask & (1 << event) == 0 {
                    (1, 2)
                } else {
                    match event % 3 {
                        0 => (0, 1),
                        1 => (1, 0),
                        _ => (0, 0),
                    }
                };
                source.push_event_mut(EffAtom {
                    from,
                    to,
                    label: event,
                    lane: 0,
                    payload: EventPayload::Wire(0),
                    origin: EventOrigin::User,
                });
            }
            for role in [0, 1, 2, 255] {
                let index = RoleLocalRows::new(&source, role);
                let rows = LocalRows::Role(&index);
                let participates = |event| {
                    let atom = source.atom_at(event);
                    atom.from == role || atom.to == role
                };
                for start in 0..=8 {
                    for end in start..=8 {
                        let before = (0..start).filter(|&event| participates(event)).count();
                        let length = (start..end).filter(|&event| participates(event)).count();
                        let actual = rows.range(&source, start, end);
                        assert_eq!(
                            actual.len(),
                            length,
                            "mask={mask} role={role} {start}..{end}"
                        );
                        assert_eq!(actual.start(), if length == 0 { 0 } else { before });
                    }
                }
            }
        }
    }

    #[test]
    fn an_empty_source_has_one_empty_boundary_and_no_event_lookup() {
        let source = EffList::<0>::new();
        let index = RoleLocalRows::new(&source, 255);
        let range = LocalRows::Role(&index).range(&source, 0, 0);
        assert_eq!((range.start(), range.len()), (0, 0));
    }
}
