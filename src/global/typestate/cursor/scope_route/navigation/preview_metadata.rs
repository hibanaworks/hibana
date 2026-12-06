use super::{EventCursor, LocalConflict, PackedEventConflict, ScopeId};

/// A cache confined to one guard walk over one immutable image. A preview
/// need not agree with that walk: containment still decides every target.
pub(super) struct PreviewConflictQuery<'a> {
    cursor: &'a EventCursor,
    conflict: PackedEventConflict,
    decision: Option<Option<PreviewDecision>>,
}

struct PreviewDecision {
    scope: ScopeId,
    arm: u8,
    // None is unread; Some(None) remembers an absent resident/source row.
    source: Option<Option<(usize, usize)>>,
}

impl<'a> PreviewConflictQuery<'a> {
    pub(super) fn new(cursor: &'a EventCursor, conflict: PackedEventConflict) -> Self {
        Self {
            cursor,
            conflict,
            decision: None,
        }
    }

    pub(super) fn arm_for(&mut self, target: ScopeId) -> Option<u8> {
        let actual = self.read_arm(target);
        #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
        {
            // Same artifact and cut; no selected callback or progress mutation.
            let (expected, reads) = reference(self.cursor, self.conflict, target);
            assert_eq!(actual, expected, "preview metadata cache changed an arm");
            self.cursor.record_preview_query_work(reads, 0, 1);
        }
        actual
    }

    fn read_arm(&mut self, target: ScopeId) -> Option<u8> {
        if target.is_none() {
            return None;
        }
        let decision = self.decision.get_or_insert_with(|| {
            let LocalConflict::RouteArm { scope, arm } = self.conflict.to_conflict()? else {
                return None;
            };
            Some(PreviewDecision {
                scope,
                arm,
                source: None,
            })
        });
        let decision = decision.as_mut()?;
        if decision.scope == target {
            return Some(decision.arm);
        }
        // Both residency reads are immutable. Check the target first to avoid
        // materializing a preview for an omitted target.
        self.cursor.route_scope_slot_inner(target)?;
        let (start, end) = (*decision.source.get_or_insert_with(|| {
            self.cursor.route_scope_slot_inner(decision.scope)?;
            #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
            self.cursor.record_preview_query_work(0, 1, 0);
            let (start, _, end) = self
                .cursor
                .program_ref()
                .source_route_bounds(decision.scope)?;
            Some((start, end))
        }))?;
        let (first, split, boundary) = self.cursor.program_ref().source_route_bounds(target)?;
        if first <= start && end <= split {
            Some(0)
        } else if split <= start && end <= boundary {
            Some(1)
        } else {
            None
        }
    }
}

// Frozen pre-change query. Count only preview-side source interval reads;
// target interval lookups remain necessary and are not claimed as removed.
#[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
fn reference(
    cursor: &EventCursor,
    conflict: PackedEventConflict,
    target: ScopeId,
) -> (Option<u8>, u64) {
    if target.is_none() {
        return (None, 0);
    }
    let Some(LocalConflict::RouteArm { scope, arm }) = conflict.to_conflict() else {
        return (None, 0);
    };
    if scope == target {
        return (Some(arm), 0);
    }
    if cursor.route_scope_slot_inner(scope).is_none()
        || cursor.route_scope_slot_inner(target).is_none()
    {
        return (None, 0);
    }
    (
        cursor
            .program_ref()
            .source_route_ancestor_arm(scope, target),
        1,
    )
}

#[cfg(all(test, hibana_repo_tests))]
#[path = "preview_metadata_tests.rs"]
mod tests;
