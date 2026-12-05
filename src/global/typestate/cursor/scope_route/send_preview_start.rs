use super::super::{EventCursor, ScopeId, SendPreviewError};
use super::EventAdmissionError;
use crate::global::typestate::{EventArmView, EventCommitMeta, MessageSelector};

#[cfg(all(test, hibana_repo_tests))]
#[path = "send_preview_start_tests.rs"]
mod tests;

impl EventCursor {
    #[inline]
    fn send_preview_outbound_event_at(&self, idx: usize) -> Option<EventCommitMeta> {
        if let Some(meta) = self.try_send_meta_at(idx) {
            return Some(meta.into());
        }
        self.try_local_meta_at(idx).map(|meta| {
            EventCommitMeta::new(
                meta.eff_index,
                meta.label,
                meta.origin,
                meta.scope,
                meta.route_arm,
                meta.lane,
            )
        })
    }

    /// An ordinary send cannot choose between matching operations in sibling
    /// parallel regions. A borrow excludes every row outside its source span.
    pub(super) fn check_parallel_send_contract(
        &self,
        selector: MessageSelector,
        candidates: core::ops::Range<usize>,
        indexed: impl Iterator<Item = usize> + Clone,
    ) -> Result<(), SendPreviewError> {
        let program = self.program_ref();
        if program.source_scope_count() == 0 {
            return Ok(());
        }
        let matching = self.outbound_candidates(selector, indexed);
        for row in matching.clone().filter(|row| candidates.contains(row)) {
            let (effect, _) =
                crate::invariant_some(self.machine().event_program().operation_at(row));
            let start = effect.dense_ordinal();
            if matching.clone().any(|other| {
                if other == row {
                    return false;
                }
                let (effect, _) =
                    crate::invariant_some(self.machine().event_program().operation_at(other));
                program.source_range_parallel_to_event(start, start + 1, effect.dense_ordinal())
            }) {
                return Err(SendPreviewError::Unavailable);
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn send_preview_start_for_contract(
        &self,
        selector: MessageSelector,
        indexed: impl Iterator<Item = usize> + Clone,
        committed_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Result<Option<usize>, SendPreviewError> {
        // Reuse one immutable lookup for scope checking and live admission.
        // Check membership before completion filtering or resolver callbacks.
        if selector.borrowed.fragment.is_some()
            && !self.source_has_outbound_contract(selector, indexed.clone())
        {
            return Err(SendPreviewError::OutOfOrder);
        }
        let mut blocked = None;
        for idx in self.outbound_candidates(selector, indexed.clone()) {
            let event = crate::invariant_some(self.send_preview_outbound_event_at(idx));
            let preview_conflict = self.machine().event_conflict_for_index(idx);
            let mut arms = |scope, view| match view {
                EventArmView::Committed => committed_arm_for_scope(scope),
                EventArmView::Preview => self.selected_arm_for_reentry_preview_conflict(
                    scope,
                    preview_conflict,
                    committed_arm_for_scope,
                ),
            };
            match self.event_enabled_borrowing(idx, event, selector.borrowed, &mut arms) {
                Ok(_) => {
                    return Ok(Some(idx));
                }
                Err(EventAdmissionError::OtherViewPending) => {
                    blocked = Some(SendPreviewError::OtherViewPending);
                }
                Err(
                    EventAdmissionError::PredecessorPending
                    | EventAdmissionError::HeldPredecessorPending,
                ) if matches!(selector.payload_kind, crate::eff::EventPayload::Wire(_)) => {
                    if blocked != Some(SendPreviewError::OtherViewPending) {
                        blocked = Some(SendPreviewError::Unavailable);
                    }
                }
                Err(
                    EventAdmissionError::PredecessorPending
                    | EventAdmissionError::HeldPredecessorPending,
                ) if blocked.is_none() => {
                    blocked = Some(SendPreviewError::OutOfOrder);
                }
                Err(
                    EventAdmissionError::Invariant
                    | EventAdmissionError::EntryViewUnavailable
                    | EventAdmissionError::PredecessorPending
                    | EventAdmissionError::HeldPredecessorPending,
                ) => {}
            }
        }
        if let Some(error) = blocked {
            Err(error)
        } else if self.source_has_outbound_contract(selector, indexed.clone())
            && self.outbound_candidates(selector, indexed).all(|idx| {
                self.local_event_done(idx)
                    || matches!(
                        self.event_conflict_row_admission_with_preview(
                            self.machine().event_conflict_for_index(idx),
                            self.machine().event_conflict_for_index(idx),
                            committed_arm_for_scope,
                        ),
                        super::ConflictAdmission::Excluded { .. }
                    )
            })
        {
            // Reentry admission above found no enabled or independently waiting
            // occurrence. Every remaining row is completed or excluded by the
            // committed choice. No callback, ownership transfer or I/O started.
            Err(SendPreviewError::Unavailable)
        } else {
            Ok(None)
        }
    }
}
