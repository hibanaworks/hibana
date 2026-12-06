//! Frozen pre-optimization credit query used only at qualification cuts.
use super::{EventCursor, ScopeId};

impl EventCursor {
    pub(crate) fn roll_credit_scan_reference(
        &self,
        child: ScopeId,
        entry: Option<usize>,
        selected: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> (bool, u64) {
        if self
            .machine()
            .event_program()
            .footprint()
            .borrow_epoch_count
            == 0
        {
            return (false, 0);
        }
        let Some(child_row) = self.machine().roll_scope_row(child) else {
            return (false, 0);
        };
        if self.completed_roll_credits(child) != 0 {
            return (true, 0);
        }
        let mut inspected = 0;
        let mut slot = 0;
        while let Some((parent, row)) = self.machine().roll_scope_row_by_slot(slot) {
            inspected += 1;
            if !parent.same(child)
                && Self::roll_rows_nested_within((child, child_row), (parent, row))
                && self.roll_scope_events_complete_at(parent, entry, selected)
                && (row.start()..row.end()).any(|index| {
                    !self.roll_scope_contains_index(child, index)
                        && self.event_lane_at(index).is_some()
                        && self.event_actor_is_local(index, selected) != Some(false)
                        && self.event_conflict_row_allows(
                            self.machine().event_conflict_for_index(index),
                            ScopeId::none(),
                            None,
                            selected,
                        )
                        && self.roll_has_parallel_entry(child, index)
                })
            {
                return (true, inspected);
            }
            slot += 1;
        }
        (false, inspected)
    }
}
