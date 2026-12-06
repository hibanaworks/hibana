// Exact d226 validator; method renamed and ancestor paths made absolute.
use super::*;

impl RoleImageRef {
    pub(super) const fn validate_roll_projection_reference<const E: usize>(
        &self,
        rows: &ValidationRows<E>,
    ) {
        let owned = self.program.actor_binding_at(0).is_some();
        if !owned && self.columns.roll_entry_view_count != 0 {
            invalid_resident_descriptor();
        }
        let mut resources = [0u8; 32];
        let mut transfers = [0u16; PROGRAM_IMAGE_ATOM_ONLY_EVENT_CAPACITY];
        let mut transfer_count = 0;
        let mut event = 0;
        while owned && event < self.program.columns.atom_count() {
            if let Some(role) = self.program.event_endpoint(event) {
                resources[role as usize / 8] |= 1 << (role % 8);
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
                        crate::global::role_program::RoleLocalDirection::Recv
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
                let Some(entry) =
                    crate::global::role_program::image_impl::retirement::permanent_entry_owner(
                        self.program,
                        bounds,
                        resource,
                        transfers,
                    )
                else {
                    invalid_resident_descriptor();
                };
                let Some(before) = crate::global::role_program::image_impl::retirement::receipt(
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
            let mut resource = 0;
            while resource <= self.program.facts.max_role as usize {
                if resources[resource / 8] & (1 << (resource % 8)) != 0
                    && let Some(owner) = self.source_entry_owner(rows, start, end, resource as u8)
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
}
