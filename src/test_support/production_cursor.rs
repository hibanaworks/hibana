struct ProductionCursorTrace {
    descriptor: RoleDescriptorRef,
    event_program: LocalEventProgram,
    selected: Vec<(ScopeId, u8)>,
    cursor_storage: Box<MaybeUninit<EventCursor>>,
    _state_storage: Box<MaybeUninit<EventCursorState>>,
    _lane_cursors: Vec<u16>,
    _current_labels: Vec<u16>,
    _completed_words: Vec<u32>,
}

impl ProductionCursorTrace {
    fn new<const ROLE: u8>(program: &impl Projectable) -> Box<Self> {
        let projected: crate::runtime::program::RoleProgram<ROLE> =
            crate::runtime::program::project(program);
        let descriptor = RoleDescriptorRef::from_resident(projected.role_image_ref());
        let event_program = LocalEventProgram::from_rows(descriptor.local_event_rows());
        let cursor_storage = Box::new(MaybeUninit::<EventCursor>::uninit());
        let state_storage = Box::new(MaybeUninit::<EventCursorState>::uninit());
        let lane_cursors = vec![0u16; descriptor.logical_lane_count()];
        let current_labels = vec![0u16; descriptor.logical_lane_count()];
        let completed_word_count = descriptor
            .local_event_rows()
            .footprint()
            .completion_bit_count()
            .checked_add(31)
            .expect("completed word count overflow")
            / 32;
        let completed_words = vec![0u32; completed_word_count];
        let mut trace = Box::new(Self {
            descriptor,
            event_program,
            selected: Vec::new(),
            cursor_storage,
            _state_storage: state_storage,
            _lane_cursors: lane_cursors,
            _current_labels: current_labels,
            _completed_words: completed_words,
        });
        unsafe {
            EventCursor::init_from_compiled(
                trace.cursor_storage.as_mut_ptr(),
                trace._state_storage.as_mut_ptr(),
                trace._lane_cursors.as_mut_ptr(),
                trace._current_labels.as_mut_ptr(),
                trace._completed_words.as_mut_ptr(),
                descriptor,
            );
        }
        trace
    }

    fn cursor(&self) -> &EventCursor {
        unsafe { self.cursor_storage.assume_init_ref() }
    }

    fn cursor_mut(&mut self) -> &mut EventCursor {
        unsafe { self.cursor_storage.assume_init_mut() }
    }

    fn enabled_commit_at(&self, idx: usize) -> Option<(u8, usize, RelocatableResidentLaneStep)> {
        let row = self.event_program.event_row_at(idx)?;
        let lane = self.event_program.local_step_lane(idx)?;
        let node = self.event_program.node(idx);
        let (eff_index, label, origin) = match node.action() {
            LocalAction::Send {
                eff_index,
                label,
                origin,
                ..
            }
            | LocalAction::Recv {
                eff_index,
                label,
                origin,
                ..
            }
            | LocalAction::Local {
                eff_index,
                label,
                origin,
                ..
            } => (eff_index, label, origin),
            LocalAction::Terminate => return None,
        };
        let mut committed = |scope| selected_arm(&self.selected, scope);
        let mut selected_arm_for_scope = |scope, view| match view {
            crate::global::typestate::EventArmView::Committed => committed(scope),
            crate::global::typestate::EventArmView::Preview => self
                .cursor()
                .selected_arm_for_reentry_preview_conflict(scope, row.conflict(), &mut committed),
        };
        self.cursor()
            .event_enabled(
                idx,
                crate::global::typestate::EventCommitMeta::new(
                    eff_index,
                    label,
                    origin,
                    node.scope(),
                    node.route_arm(),
                    lane,
                ),
                &mut selected_arm_for_scope,
            )
            .map(|commit| {
                (
                    label,
                    state_index_to_usize(commit.cursor_after()),
                    commit.progress_step(),
                )
            })
            .ok()
    }

    fn body_reentry_scope_for_step(
        &self,
        progress_step: RelocatableResidentLaneStep,
    ) -> Option<ScopeId> {
        let selected = &self.selected;
        let mut selected_arm_for_scope = |scope| selected_arm(selected, scope);
        self.cursor()
            .roll_body_reentry_scope_for_step(progress_step, &mut selected_arm_for_scope)
    }

    fn clear_body_reentry_scope(&mut self, reentry_scope: Option<ScopeId>, entry: usize) {
        if let Some(scope) = reentry_scope {
            let reset = self
                .cursor()
                .prepare_roll_reset(scope, Some(entry), &mut |scope| {
                    selected_arm(&self.selected, scope)
                });
            self.clear_selected_routes_inside_roll(scope, entry);
            self.cursor_mut().clear_reentry_scope_events(reset);
        }
    }

    fn clear_selected_routes_inside_roll(&mut self, scope: ScopeId, entry: usize) {
        let mut idx = 0usize;
        while idx < self.selected.len() {
            let route_scope = self.selected[idx].0;
            if self
                .cursor()
                .route_scope_contained_in_roll_scope(route_scope, scope)
                && !self
                    .cursor()
                    .roll_reentry_preserves_route(scope, route_scope, entry)
            {
                self.selected.remove(idx);
            } else {
                idx += 1;
            }
        }
    }

    fn apply_selected_route_completion_cursor(&mut self) {
        let idx = self.cursor().index();
        let selected = &self.selected;
        if let Some(end) = self
            .cursor()
            .selected_enclosing_route_scope_end_at(idx, |scope| selected_arm(selected, scope))
            && end != idx
            && self.cursor().contains_node_index(end)
        {
            self.cursor_mut().set_index(end);
        }
    }

    fn record_event_conflict_selection(&mut self, idx: usize) {
        let mut conflict = self.event_program.event_conflict_for_index(idx);
        let mut depth = 0usize;
        let depth_bound = self.event_program.footprint().route_scope_count + 1;
        while depth < depth_bound {
            let Some(LocalConflict::RouteArm { scope, arm }) = conflict.to_conflict() else {
                return;
            };
            self.record_or_replace_selected_arm(scope, arm);
            let slot = self
                .event_program
                .route_scope_slot(scope)
                .expect("route conflict scope must have a dense route slot");
            conflict = self.event_program.route_scope_conflict_by_slot(slot);
            depth += 1;
        }
        panic!("production conflict row chain exceeded depth bound");
    }

    fn record_or_replace_selected_arm(&mut self, scope: ScopeId, arm: u8) {
        if let Some(idx) = self
            .selected
            .iter()
            .position(|(candidate, _)| *candidate == scope)
        {
            let old = self.selected[idx].1;
            if old == arm {
                return;
            }
            let mut selected_arm_for_scope = |candidate| selected_arm(&self.selected, candidate);
            assert!(
                self.cursor().reentrant_route_arm_event_row_done(
                    scope,
                    old,
                    &mut selected_arm_for_scope
                ),
                "route scope arm replacement requires completed reentrant arm"
            );
            let reset = self.cursor().prepare_roll_reset(scope, None, &mut |scope| {
                selected_arm(&self.selected, scope)
            });
            self.selected[idx].1 = arm;
            self.cursor_mut().clear_reentry_scope_events(reset);
            let mut candidate_idx = 0usize;
            while candidate_idx < self.selected.len() {
                let candidate = self.selected[candidate_idx].0;
                if candidate != scope
                    && self
                        .cursor()
                        .route_scope_conflict_arm_for_scope(candidate, scope)
                        == Some(old)
                {
                    self.selected.remove(candidate_idx);
                } else {
                    candidate_idx += 1;
                }
            }
            return;
        }
        self.selected.push((scope, arm));
    }
}

fn selected_arm(selected: &[(ScopeId, u8)], scope: ScopeId) -> Option<u8> {
    selected
        .iter()
        .find(|(candidate, _)| *candidate == scope)
        .map(|(_, arm)| *arm)
}
