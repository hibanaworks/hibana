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

    /// Only another live occurrence in an opposite parallel arm can make this
    /// send ambiguous. Intersect that arm with the caller's borrowed span.
    pub(super) fn has_parallel_send_contract(
        &self,
        selector: MessageSelector,
        source_event: usize,
    ) -> bool {
        let program = self.machine().event_program();
        self.program_ref()
            .source_parallel_siblings(source_event)
            .any(|mut range| {
                if let Some(borrowed) = selector.borrowed.fragment {
                    range.start = range.start.max(borrowed.start);
                    range.end = range.end.min(borrowed.end);
                }
                range.start < range.end
                    && self
                        .outbound_candidates(
                            selector,
                            program.outbound_candidates(selector.role, selector.label, range),
                        )
                        .next()
                        .is_some()
            })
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
