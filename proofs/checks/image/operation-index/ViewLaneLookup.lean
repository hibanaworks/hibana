import Std

namespace Hibana.ViewLaneLookup

private def fromRow (rows : List Nat) (start : Nat) : List Nat :=
  rows.dropWhile fun row => decide (row < start)

private theorem head_reaches_cut (rows : List Nat) (start step : Nat) (tail : List Nat)
    (landed : fromRow rows start = step :: tail) :
    start ≤ step := by
  induction rows with
  | nil => simp [fromRow] at landed
  | cons row rest ih =>
    by_cases below : row < start
    · exact ih (by simpa [fromRow, below] using landed)
    · have head : row = step := by simpa [fromRow, below] using congrArg List.head? landed
      omega

/-- A forward jump never needs rows already skipped at the original cut
or the row that just rejected. The sorted view/lane index can seek in its suffix. -/
theorem next_cut_uses_only_remaining_slots (rows : List Nat) (start step advance : Nat)
    (tail : List Nat) (landed : fromRow rows start = step :: tail) (forward : step < advance) :
    fromRow rows advance = fromRow tail advance := by
  have reaches := head_reaches_cut rows start step tail landed
  induction rows with
  | nil => simp [fromRow] at landed
  | cons row rest ih =>
    by_cases below : row < start
    · have skipped : row < advance := by omega
      simp [fromRow, skipped]
      exact ih (by simpa [fromRow, below] using landed)
    · have same : row = step ∧ rest = tail := by simpa [fromRow, below] using landed
      obtain ⟨rfl, rfl⟩ := same
      simp [fromRow, forward]

/-- Continue(step + 1) needs no further key search once the remaining slots
are checked to have strictly greater local row numbers. -/
theorem consecutive_inspection_needs_no_search (step : Nat) (tail : List Nat)
    (later : ∀ row ∈ tail, step < row) :
    fromRow tail (step + 1) = tail := by
  cases tail with
  | nil => rfl
  | cons row rest =>
    have reaches : ¬row < step + 1 := by have := later row (by simp); omega
    simp [fromRow, reaches]

-- Each inspection returns either selection or a strictly later cut.
private def revisitFromRoot (rows : List Nat) (inspect : Nat → Option Nat)
    (start : Nat) : Nat → List Nat
  | 0 => []
  | fuel + 1 =>
    match fromRow rows start with
    | [] => []
    | step :: _ =>
      step :: match inspect step with
      | none => []
      | some advance => revisitFromRoot rows inspect advance fuel

private def visitRemaining (pending : List Nat) (inspect : Nat → Option Nat) :
    Nat → List Nat
  | 0 => []
  | fuel + 1 =>
    match pending with
    | [] => []
    | step :: tail =>
      step :: match inspect step with
      | none => []
      | some advance => visitRemaining (fromRow tail advance) inspect fuel

/-- Using the suffix preserves the exact inspected rows, in order, up to
and including the first selected row. A skipped arm gets no extra inspection. -/
theorem reused_slots_preserve_inspection_trace (rows : List Nat)
    (inspect : Nat → Option Nat) (forward : ∀ row next, inspect row = some next → row < next)
    (start fuel : Nat) :
    visitRemaining (fromRow rows start) inspect fuel = revisitFromRoot rows inspect start fuel := by
  induction fuel generalizing start with
  | zero => rfl
  | succ fuel ih =>
    cases atCut : fromRow rows start with
    | nil => simp [visitRemaining, revisitFromRoot, atCut]
    | cons step tail =>
      cases outcome : inspect step with
      | none => simp [visitRemaining, revisitFromRoot, atCut, outcome]
      | some advance =>
        have same := next_cut_uses_only_remaining_slots rows start step advance tail
          atCut (forward step advance outcome)
        simp only [visitRemaining, revisitFromRoot, atCut, outcome, List.cons.injEq, true_and]
        rw [← same]
        exact ih advance

#print axioms next_cut_uses_only_remaining_slots
#print axioms consecutive_inspection_needs_no_search
#print axioms reused_slots_preserve_inspection_trace

/-- Count occupied lanes strictly before the given wire lane. -/
def laneRank (present : Nat → Bool) : Nat → Nat
  | 0 => 0
  | next + 1 => laneRank present next + if present next then 1 else 0

/-- Prefix counts of whole words and the masked tail equal the scalar rank. -/
theorem lane_rank_by_blocks (present : Nat → Bool) (offset width : Nat) :
    laneRank present (offset + width) =
      laneRank present offset + laneRank (fun lane => present (offset + lane)) width := by
  induction width with
  | zero => simp [laneRank]
  | succ width ih => simp [laneRank, ih, Nat.add_assoc]

theorem occupied_lane_rank_strict (present : Nat → Bool) (lower upper : Nat)
    (occupied : present lower = true) (ordered : lower < upper) :
    laneRank present lower < laneRank present upper := by
  induction upper with
  | zero => omega
  | succ upper ih =>
    by_cases equal : lower = upper
    · subst lower
      simp [laneRank, occupied]
    · have below : lower < upper := by omega
      have previous := ih below
      simp only [laneRank]
      omega

/-- Each projected lane has a distinct slot inside the allocated count. -/
theorem occupied_lane_slot_bounded (present : Nat → Bool) (lane capacity : Nat)
    (occupied : present lane = true) (inside : lane < capacity) :
    laneRank present lane < laneRank present capacity :=
  occupied_lane_rank_strict present lane capacity occupied inside

#print axioms lane_rank_by_blocks
#print axioms occupied_lane_rank_strict
#print axioms occupied_lane_slot_bounded

end Hibana.ViewLaneLookup
