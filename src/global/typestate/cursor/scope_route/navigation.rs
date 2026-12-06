use core::ops::ControlFlow;

use super::super::{
    ARM_SHARED, CursorInvariantError, EventCursor, InboundFrameKey, PackedEventConflict,
    RouteScopeRows, ScopeId, StateIndex, state_index_to_usize,
};
use crate::global::{role_program::PackedLaneRange, typestate::LocalConflict};

#[path = "navigation/preview_metadata.rs"]
mod preview_metadata;
use preview_metadata::PreviewConflictQuery;

#[cfg(all(test, hibana_repo_tests))]
#[path = "navigation/tests.rs"]
mod tests;

impl EventCursor {
    #[cfg(all(test, hibana_repo_tests))]
    fn deeper_route_scope(&self, current: ScopeId, candidate: ScopeId) -> ScopeId {
        if current.same(candidate) || self.route_scope_descends_from(current, candidate) {
            return current;
        }
        if self.route_scope_descends_from(candidate, current) {
            return candidate;
        }
        crate::invariant();
    }

    #[cfg(all(test, hibana_repo_tests))]
    fn route_scope_descends_from(&self, scope: ScopeId, ancestor: ScopeId) -> bool {
        let mut current = scope;
        let mut depth = 0usize;
        let depth_bound = self.route_chain_bound();
        while depth < depth_bound {
            if current.same(ancestor) {
                return true;
            }
            let Some((parent, _)) = self.route_conflict_parent_arm(current) else {
                return false;
            };
            if parent.same(current) {
                crate::invariant();
            }
            current = parent;
            depth += 1;
        }
        crate::invariant();
    }

    #[inline(always)]
    pub(crate) fn route_scope_rows(&self, scope_id: ScopeId) -> Option<RouteScopeRows> {
        self.machine().route_scope_rows(scope_id)
    }

    pub(crate) fn enclosing_route_scope_rows_at(&self, idx: usize) -> Option<RouteScopeRows> {
        if idx == self.local_steps_len() {
            return None;
        }
        let conflict = self.machine().event_conflict_for_index(idx);
        let Some(LocalConflict::RouteArm { scope, .. }) = conflict.to_conflict() else {
            return None;
        };
        // RoleImageRef validates every event's exact enclosing interval and
        // arm before publication, including the absence of any enclosing route.
        Some(crate::invariant_some(self.route_scope_rows(scope)))
    }

    pub(crate) fn visit_route_arms_for_index(
        &self,
        idx: usize,
        mut visit: impl FnMut(ScopeId, u8),
    ) {
        if idx >= self.local_steps_len() {
            return;
        }
        let Some(chain) = self.route_commit_range_for_conflict(self.event_conflict_for_index(idx))
        else {
            return;
        };
        for row in self.route_commit_rows(chain) {
            let Some(LocalConflict::RouteArm { scope, arm }) = row.to_conflict() else {
                crate::invariant();
            };
            visit(scope, arm);
        }
    }

    #[inline(always)]
    pub(crate) fn route_scope_end_by_id(&self, scope_id: ScopeId) -> Option<usize> {
        self.route_scope_rows(scope_id).map(|region| region.end())
    }

    pub(crate) fn passive_materialization_index_for_selected_arm(
        &self,
        scope_id: ScopeId,
        arm: u8,
        mut selected_arm_for_scope: impl FnMut(ScopeId) -> Option<u8>,
    ) -> Option<usize> {
        let mut scope = scope_id;
        let mut selected_arm = arm;
        let mut depth = 0usize;
        let depth_bound = self.route_chain_bound();
        while depth < depth_bound {
            if let Some(entry) = self.route_scope_arm_recv_index(scope, selected_arm) {
                return Some(entry);
            }
            let entry_idx = self.passive_observer_arm_entry_index(scope, selected_arm)?;
            if self.is_recv_at(entry_idx)
                || self.is_send_at(entry_idx)
                || self.is_local_action_at(entry_idx)
            {
                return Some(entry_idx);
            }
            let child_scope = self.passive_child_scope(scope, selected_arm)?;
            selected_arm = selected_arm_for_scope(child_scope)?;
            scope = child_scope;
            depth += 1;
        }
        crate::invariant();
    }

    #[inline]
    pub(crate) fn passive_observer_arm_entry(
        &self,
        scope_id: ScopeId,
        arm: u8,
    ) -> Option<StateIndex> {
        self.follow_passive_observer_arm_for_scope(scope_id, arm)
    }

    #[inline]
    pub(crate) fn passive_observer_arm_entry_index(
        &self,
        scope_id: ScopeId,
        arm: u8,
    ) -> Option<usize> {
        self.passive_observer_arm_entry(scope_id, arm)
            .map(state_index_to_usize)
    }

    pub(crate) fn route_arm_for_index(&self, scope_id: ScopeId, idx: usize) -> Option<u8> {
        let slot = self.route_scope_slot_inner(scope_id)?;
        let lane = self.event_row_at(idx)?.atom().lane;
        let Ok(step) = self.relocatable_resident_lane_step_at_index(idx, lane as usize) else {
            crate::invariant();
        };
        let step_idx = step.0.step_idx as usize;
        let mut arm = 0u8;
        while arm <= 1 {
            if let Some(row) = self
                .machine()
                .event_program()
                .route_arm_event_row_by_slot(slot, arm)
                && step_idx >= row.start()
                && step_idx < row.end()
            {
                return Some(arm);
            }
            if arm == 1 {
                break;
            }
            arm += 1;
        }
        None
    }

    #[inline(always)]
    pub(crate) fn route_scope_reentry(&self, scope_id: ScopeId) -> bool {
        self.machine().route_scope_reentry(scope_id)
    }

    #[inline]
    pub(crate) fn intrinsic_passive_scope_evidence_materializes_poll(
        &self,
        scope_id: ScopeId,
    ) -> bool {
        !self.contains_route_controller(scope_id) && self.route_scope_resolver(scope_id).is_none()
    }

    pub(crate) fn passive_descendant_dispatch_arm_for_key(
        &self,
        scope_id: ScopeId,
        key: InboundFrameKey,
    ) -> Result<Option<u8>, CursorInvariantError> {
        self.first_recv_descendant_target_for_key(scope_id, key)
            .map(|target| {
                target.and_then(|(dispatch_arm, _)| {
                    (dispatch_arm != ARM_SHARED).then_some(dispatch_arm)
                })
            })
    }

    pub(crate) fn passive_descendant_target_index_for_key(
        &self,
        scope_id: ScopeId,
        key: InboundFrameKey,
    ) -> Result<Option<usize>, CursorInvariantError> {
        self.first_recv_descendant_target_for_key(scope_id, key)
            .map(|target| {
                target.and_then(|(dispatch_arm, target)| {
                    (dispatch_arm != ARM_SHARED).then_some(state_index_to_usize(target))
                })
            })
    }

    pub(crate) fn enclosing_passive_route_target_for_key(
        &self,
        idx: usize,
        key: InboundFrameKey,
    ) -> Result<Option<(ScopeId, usize)>, CursorInvariantError> {
        if idx >= self.local_steps_len() {
            return Ok(None);
        }
        let Some(chain) = self.route_commit_range_for_conflict(self.event_conflict_for_index(idx))
        else {
            return Ok(None);
        };
        let mut selected = None;
        // The sealed chain lists precisely the enclosing scopes, outermost
        // first. Keep the target from the deepest matching dispatch.
        for row in self.route_commit_rows(chain) {
            let Some(LocalConflict::RouteArm { scope, .. }) = row.to_conflict() else {
                crate::invariant();
            };
            if let Some((arm, target)) = self.first_recv_descendant_target_for_key(scope, key)?
                && arm != ARM_SHARED
            {
                selected = Some((scope, state_index_to_usize(target)));
            }
        }
        Ok(selected)
    }

    fn first_recv_descendant_target_for_key(
        &self,
        scope_id: ScopeId,
        key: InboundFrameKey,
    ) -> Result<Option<(u8, StateIndex)>, CursorInvariantError> {
        self.machine()
            .first_recv_descendant_target_for_key(scope_id, key)
    }

    /// Whether a first-visible local send belongs to this route's controller.
    /// Holding that role before or after the route does not make the actor a
    /// controller here. Kernel entry must also check its active logical view.
    #[inline]
    pub(crate) fn contains_route_controller(&self, scope_id: ScopeId) -> bool {
        self.machine()
            .event_program()
            .contains_route_controller(scope_id)
    }

    #[inline(always)]
    pub(crate) fn route_conflict_parent_arm(&self, scope_id: ScopeId) -> Option<(ScopeId, u8)> {
        let LocalConflict::RouteArm { scope, arm } =
            self.route_scope_conflict_row(scope_id).to_conflict()?
        else {
            return None;
        };
        (!scope.is_none()).then_some((scope, arm))
    }

    #[inline(always)]
    pub(crate) fn event_conflict_for_index(&self, idx: usize) -> PackedEventConflict {
        self.machine().event_conflict_for_index(idx)
    }

    #[inline]
    pub(crate) fn event_conflict_row_allows(
        &self,
        conflict: PackedEventConflict,
        preview_scope: ScopeId,
        preview_arm: Option<u8>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        matches!(
            self.event_conflict_row_admission(
                conflict,
                preview_scope,
                preview_arm,
                selected_arm_for_scope
            ),
            super::ConflictAdmission::Allowed
        )
    }

    /// Walk the real decisions from inner to outer. Inspect the supplied
    /// decision before touching its descriptor span. Completion comes from
    /// the sealed span, with the original bound for nonresident raw decisions.
    pub(crate) fn visit_route_guards<B>(
        &self,
        conflict: PackedEventConflict,
        mut visit: impl FnMut(PackedEventConflict, ScopeId, u8) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, CursorInvariantError> {
        let Some(LocalConflict::RouteArm { scope, arm }) = conflict.to_conflict() else {
            return Ok(ControlFlow::Continue(()));
        };
        if let ControlFlow::Break(value) = visit(conflict, scope, arm) {
            return Ok(ControlFlow::Break(value));
        }
        if let Some(chain) = self.route_commit_range_for_conflict(conflict) {
            // Skip the final row in the outer-first span: the raw decision
            // supplied by the caller has already been inspected.
            let ancestors = PackedLaneRange::new(chain.start(), chain.len() - 1);
            for row in self.route_commit_rows(ancestors).rev() {
                let Some(LocalConflict::RouteArm { scope, arm }) = row.to_conflict() else {
                    crate::invariant();
                };
                if let ControlFlow::Break(value) = visit(row, scope, arm) {
                    return Ok(ControlFlow::Break(value));
                }
            }
        } else if self.route_chain_bound() == 1 {
            return Err(CursorInvariantError::INVARIANT);
        }
        Ok(ControlFlow::Continue(()))
    }

    fn admission_from_route_guards(
        &self,
        conflict: PackedEventConflict,
        mut effective_arm: impl FnMut(ScopeId) -> Option<u8>,
    ) -> super::ConflictAdmission {
        match self.visit_route_guards(conflict, |_, scope, arm| {
            if effective_arm(scope).is_some_and(|selected| selected != arm) {
                ControlFlow::Break((scope, arm))
            } else {
                ControlFlow::Continue(())
            }
        }) {
            Ok(ControlFlow::Continue(())) => super::ConflictAdmission::Allowed,
            Ok(ControlFlow::Break((scope, arm))) => {
                super::ConflictAdmission::Excluded { scope, arm }
            }
            Err(_) => super::ConflictAdmission::Invalid,
        }
    }

    #[inline(never)]
    pub(in crate::global::typestate::cursor) fn event_conflict_row_admission(
        &self,
        conflict: PackedEventConflict,
        preview_scope: ScopeId,
        preview_arm: Option<u8>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> super::ConflictAdmission {
        self.admission_from_route_guards(conflict, |scope| {
            selected_arm_for_scope(scope).or_else(|| {
                if scope == preview_scope {
                    preview_arm
                } else {
                    None
                }
            })
        })
    }

    #[inline(never)]
    pub(crate) fn event_conflict_row_allows_with_preview(
        &self,
        conflict: PackedEventConflict,
        preview_conflict: PackedEventConflict,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        matches!(
            self.event_conflict_row_admission_with_preview(
                conflict,
                preview_conflict,
                selected_arm_for_scope,
            ),
            super::ConflictAdmission::Allowed
        )
    }

    /// A required prefix must hold on the candidate's actual path. Merely
    /// compatible unknown alternatives are insufficient to prove impossibility.
    pub(super) fn event_conflict_row_required_with_preview(
        &self,
        conflict: PackedEventConflict,
        preview_conflict: PackedEventConflict,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        matches!(
            self.visit_route_guards(conflict, |_, scope, arm| {
                if selected_arm_for_scope(scope)
                    .or_else(|| self.preview_conflict_arm(preview_conflict, scope))
                    == Some(arm)
                {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            }),
            Ok(ControlFlow::Continue(()))
        )
    }

    pub(super) fn event_conflict_row_admission_with_preview(
        &self,
        conflict: PackedEventConflict,
        preview_conflict: PackedEventConflict,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> super::ConflictAdmission {
        // Preserve callback order and short circuiting. Only the immutable
        // preview descriptor is reused, never live choices or admission.
        let mut preview = PreviewConflictQuery::new(self, preview_conflict);
        #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
        let mut answers = std::vec::Vec::new();
        let actual = self.admission_from_route_guards(conflict, |scope| {
            let selected = selected_arm_for_scope(scope);
            #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
            answers.push((scope, selected));
            selected.or_else(|| preview.arm_for(scope))
        });
        #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
        {
            // Replay immutable queries with captured answers, never invoke a
            // stateful selected callback twice. This also checks actual
            // Endpoint query cuts, including which guard short-circuited.
            let mut next = 0;
            let expected = self.admission_from_route_guards(conflict, |scope| {
                let (observed, selected) = answers[next];
                assert_eq!(scope, observed);
                next += 1;
                selected.or_else(|| self.preview_conflict_arm(preview_conflict, scope))
            });
            assert_eq!(next, answers.len());
            use super::ConflictAdmission::{Allowed, Excluded, Invalid};
            assert!(match (&actual, &expected) {
                (Allowed, Allowed) | (Invalid, Invalid) => true,
                (
                    Excluded {
                        scope: left,
                        arm: a,
                    },
                    Excluded {
                        scope: right,
                        arm: b,
                    },
                ) => left == right && a == b,
                _ => false,
            });
        }
        actual
    }

    #[inline(never)]
    pub(super) fn preview_conflict_arm(
        &self,
        conflict: PackedEventConflict,
        target_scope: ScopeId,
    ) -> Option<u8> {
        if target_scope.is_none() {
            return None;
        }
        let LocalConflict::RouteArm { scope, arm } = conflict.to_conflict()? else {
            return None;
        };
        if scope == target_scope {
            return Some(arm);
        }
        // Projection can omit routes with no local operations. Such a global
        // ancestor is not part of this endpoint's preview context.
        self.route_scope_slot_inner(scope)?;
        self.route_scope_slot_inner(target_scope)?;
        self.program_ref()
            .source_route_ancestor_arm(scope, target_scope)
    }

    #[inline(always)]
    fn route_scope_conflict_row(&self, scope_id: ScopeId) -> PackedEventConflict {
        let Some(slot) = self.route_scope_slot_inner(scope_id) else {
            return PackedEventConflict::none();
        };
        self.machine().route_scope_conflict_by_slot(slot)
    }

    pub(crate) fn offer_scope_id_at(
        &self,
        index: usize,
        preview_selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> ScopeId {
        let node_scope = self.node_scope_id_at(index);
        if node_scope.is_none() {
            return node_scope;
        }
        let conflict = self.machine().event_conflict_for_index(index);
        // Conflict rows run from the event outwards. An unresolved ancestor
        // must decide before any of its descendants, including on a fresh roll.
        // The operation's shared query already prefers the committed live arm
        // before ingress/parked preview knowledge; do not recompute it here.
        let mut pending_scope = ScopeId::none();
        let _ = self.visit_route_guards(conflict, |_, scope, arm| {
            if preview_selected_arm_for_scope(scope) != Some(arm) {
                pending_scope = scope;
            }
            ControlFlow::<()>::Continue(())
        });
        if !pending_scope.is_none() {
            return pending_scope;
        }
        node_scope
    }

    pub(crate) fn rebase_passive_descendant_scope(
        &self,
        stop_scope: ScopeId,
        initial_scope: ScopeId,
        mut selected_or_preview_arm_for_scope: impl FnMut(ScopeId) -> Option<u8>,
    ) -> ScopeId {
        let Some(stop_arm) = selected_or_preview_arm_for_scope(stop_scope) else {
            return initial_scope;
        };
        let Some(mut selected_scope) = self.passive_child_scope(stop_scope, stop_arm) else {
            return initial_scope;
        };
        if selected_scope == initial_scope {
            return initial_scope;
        }
        let depth_bound = self.route_chain_bound();
        let mut depth = 0usize;
        while depth < depth_bound {
            let Some(arm) = selected_or_preview_arm_for_scope(selected_scope) else {
                return selected_scope;
            };
            let Some(child_scope) = self.passive_child_scope(selected_scope, arm) else {
                return selected_scope;
            };
            if child_scope == initial_scope {
                return initial_scope;
            }
            selected_scope = child_scope;
            depth += 1;
        }
        crate::invariant();
    }
}
