namespace OrdinaryOfferIngress

inductive Match where
  | missing
  | ambiguous
  | ordinary
  | branch (arm : Bool)

inductive Action where
  | reject
  | restore
  | ordinaryPreview
  | preview (arm : Bool)
  deriving DecidableEq

def action (tryIndependentChoice : Bool) : Match → Action
  | .missing | .ambiguous => .reject
  | .ordinary => if tryIndependentChoice then .restore else .ordinaryPreview
  | .branch arm => .preview arm

-- If attempting the choice leaves no staged frame and no preview, the caller
-- can inspect the restored FIFO head once more in the same poll. Its exact
-- current match is an input: transport callbacks may have changed it.
def finishChoice (choice : Option Bool) (reread : Option Match) : Option Action :=
  match choice with
  | some arm => some (.preview arm)
  | none => reread.map (action false)

structure State (Payload : Type) where
  position : Nat
  selected : Option Bool
  receive : Nat → List Payload
  offers : List Nat

-- This models successful requeue of the one borrowed frame. Classification
-- assumes an exact, unique enabled user receive from the descriptor matcher.
def restore (s : State Payload) (lane : Nat) (frame : Payload) : State Payload :=
  { s with
    receive := fun candidate =>
      if candidate = lane then frame :: s.receive candidate else s.receive candidate
    offers := s.offers.filter (fun candidate => decide (candidate ≠ lane)) }

theorem ordinary_has_no_branch_authority (priority arm : Bool) :
    action priority .ordinary ≠ .preview arm := by cases priority <;> simp [action]

theorem preview_requires_unique_branch (priority : Bool) (m : Match) (arm : Bool)
    (chosen : action priority m = .preview arm) : m = .branch arm := by
  cases m <;> cases priority <;> simp_all [action]

theorem missing_and_ambiguous_reject (priority : Bool) :
    action priority .missing = .reject ∧ action priority .ambiguous = .reject := ⟨rfl, rfl⟩

theorem executable_choice_has_priority (arm : Bool) (reread : Option Match) :
    finishChoice (some arm) reread = some (.preview arm) := rfl

theorem pending_choice_preserves_ordinary_preview :
    action true .ordinary = .restore ∧
    finishChoice none (some .ordinary) = some .ordinaryPreview := ⟨rfl, rfl⟩

theorem reread_never_defers_again (reread : Option Match) :
    finishChoice none reread ≠ some .restore := by
  cases reread with
  | none => decide
  | some m => cases m <;> simp [finishChoice, action]

theorem restore_preserves_progress (s : State Payload) (lane : Nat) (frame : Payload) :
    (restore s lane frame).position = s.position ∧
    (restore s lane frame).selected = s.selected := ⟨rfl, rfl⟩

theorem restore_keeps_exact_frame_at_head (s : State Payload) (lane : Nat) (frame : Payload) :
    (restore s lane frame).receive lane = frame :: s.receive lane := by
  simp [restore]

theorem restore_preserves_other_queue (s : State Payload) (lane other : Nat)
    (frame : Payload) (different : other ≠ lane) :
    (restore s lane frame).receive other = s.receive other := by
  simp [restore, different]

theorem restored_lane_excluded_during_choice (s : State Payload) (lane : Nat) (frame : Payload) :
    lane ∉ (restore s lane frame).offers := by
  simp [restore]

theorem independent_offer_stays_enabled (s : State Payload) (lane other : Nat)
    (frame : Payload) (different : other ≠ lane) (enabled : other ∈ s.offers) :
    other ∈ (restore s lane frame).offers := by
  simp [restore, different, enabled]

inductive OfferPhase where
  | selecting
  | collecting
  | resolving

/-- The selecting frame and a later phase's frame are two placements of the
same owner. Other frames inspected within a poll are not stored in either slot. -/
def splitIngress (phase : OfferPhase) (frame : Option Payload) :
    Option Payload × Option Payload :=
  match phase with
  | .selecting => (frame, none)
  | .collecting | .resolving => (none, frame)

theorem detaching_from_any_phase_returns_exactly_the_staged_frame
    (phase : OfferPhase) (frame : Option Payload) :
    (splitIngress phase frame).1.toList ++ (splitIngress phase frame).2.toList =
      frame.toList := by
  cases phase <;> simp [splitIngress]

theorem phase_transfer_preserves_staged_frame
    (before after : OfferPhase) (frame : Option Payload) :
    splitIngress after ((splitIngress before frame).1.orElse (fun _ =>
      (splitIngress before frame).2)) = splitIngress after frame := by
  cases before <;> cases frame <;> rfl

#print axioms ordinary_has_no_branch_authority
#print axioms preview_requires_unique_branch
#print axioms missing_and_ambiguous_reject
#print axioms executable_choice_has_priority
#print axioms pending_choice_preserves_ordinary_preview
#print axioms reread_never_defers_again
#print axioms restore_preserves_progress
#print axioms restore_keeps_exact_frame_at_head
#print axioms restore_preserves_other_queue
#print axioms restored_lane_excluded_during_choice
#print axioms independent_offer_stays_enabled
#print axioms detaching_from_any_phase_returns_exactly_the_staged_frame
#print axioms phase_transfer_preserves_staged_frame
end OrdinaryOfferIngress
