import Std

namespace ParallelLocalFork

structure Candidate where
  left : Bool
  right : Bool
  frontier : Bool
  deriving DecidableEq

def eligible (multiple : Bool) (candidate : Candidate) : Bool :=
  candidate.frontier && (candidate.left || candidate.right) &&
    (!multiple || (candidate.left && candidate.right))

def choose (multiple : Bool) (candidates : List Candidate) : Option Candidate :=
  candidates.find? (eligible multiple)

/-- Looking through unary source groups never removes the frontier check. -/
theorem selected_frontier_is_valid (multiple : Bool) (candidates : List Candidate)
    (candidate : Candidate) (selected : choose multiple candidates = some candidate) :
    candidate.frontier = true := by
  have h := List.find?_some selected
  simp only [eligible, Bool.and_eq_true] at h
  exact h.1.1

/-- Explicit one-fragment borrows retain the old source-group selection. -/
theorem explicit_single_fragment_is_unchanged (candidates : List Candidate) :
    choose false candidates =
      candidates.find? (fun candidate => candidate.frontier && (candidate.left || candidate.right)) := by
  have same : eligible false =
      (fun candidate => candidate.frontier && (candidate.left || candidate.right)) := by
    funext candidate
    simp [eligible]
  simp [choose, same]

/-- Every width above one uses the same candidate search. Width validation
therefore cannot search past a real fork to find a different matching width. -/
theorem multi_fragment_search_is_independent_of_exact_width (n m : Nat)
    (hn : 1 < n) (hm : 1 < m) (candidates : List Candidate) :
    choose (decide (1 < n)) candidates = choose (decide (1 < m)) candidates := by
  simp [hn, hm]

theorem unary_source_groups_are_transparent (left right : Bool)
    (single : left = false ∨ right = false) (tail : List Candidate) :
    choose true (⟨left, right, true⟩ :: tail) = choose true tail := by
  rcases single with h | h
  · simp [choose, eligible, h]
  · simp [choose, eligible, h]

theorem an_unfinished_prefix_cannot_be_skipped (left right : Bool) :
    eligible true ⟨left, right, false⟩ = false := rfl

#print axioms selected_frontier_is_valid
#print axioms explicit_single_fragment_is_unchanged
#print axioms multi_fragment_search_is_independent_of_exact_width
#print axioms unary_source_groups_are_transparent
#print axioms an_unfinished_prefix_cannot_be_skipped

/-- Rows use the compiler's immutable (logical view, source event, lane) facts.
Removing a source suffix with no row in this view keeps every local operation,
its order, its multiplicity and hence the lane set used by a parallel borrow. -/
theorem foreign_suffix_preserves_local_rows
    (events : List (Nat × Nat × Nat)) (view first cut limit : Nat)
    (bounded : cut ≤ limit)
    (foreign : ∀ row ∈ events, row.1 = view → cut ≤ row.2.1 → row.2.1 < limit → False) :
    events.filter (fun row => decide (row.1 = view ∧ first ≤ row.2.1 ∧ row.2.1 < limit)) =
    events.filter (fun row => decide (row.1 = view ∧ first ≤ row.2.1 ∧ row.2.1 < cut)) := by
  apply List.filter_congr
  intro row member
  apply decide_eq_decide.mpr
  constructor
  · rintro ⟨same, afterFirst, beforeLimit⟩
    refine ⟨same, afterFirst, ?_⟩
    by_cases beforeCut : row.2.1 < cut
    · exact beforeCut
    · exact False.elim (foreign row member same (by omega) beforeLimit)
  · rintro ⟨same, afterFirst, beforeCut⟩
    exact ⟨same, afterFirst, Nat.lt_of_lt_of_le beforeCut bounded⟩

/-- The empty-range fast path returns the same empty local projection without
searching any row. This law holds for arbitrary views and row populations. -/
theorem an_empty_source_range_has_no_local_rows
    (events : List (Nat × Nat × Nat)) (view boundary : Nat) :
    events.filter (fun row => decide (row.1 = view ∧ boundary ≤ row.2.1 ∧ row.2.1 < boundary)) = [] := by
  apply List.filter_eq_nil_iff.mpr
  intro row _
  simp only [Bool.not_eq_true, decide_eq_false_iff_not]
  omega

#print axioms foreign_suffix_preserves_local_rows
#print axioms an_empty_source_range_has_no_local_rows

/-- Ignoring completed rows of an earlier rolled prefix during fork selection
preserves every unfinished row. This is a read-only frontier law; the actual
operation still needs its predecessor admission, tested at the Endpoint cut. -/
theorem ignoring_completed_prefix_rows_preserves_unfinished_rows
    (rows : List (Nat × Bool)) (first stop forward : Nat) :
    ((rows.filter fun row =>
        !(decide (first ≤ row.1 ∧ row.1 < stop ∧ stop ≤ forward) && row.2)).filter
      fun row => !row.2) = rows.filter (fun row => !row.2) := by
  simp only [List.filter_filter]
  apply List.filter_congr
  intro row _
  cases row.2 <;> simp

#print axioms ignoring_completed_prefix_rows_preserves_unfinished_rows

/-- A completed nonrepeating row cannot contribute work to its arm in a
future cut. Dropping such rows preserves all unfinished or repeatable rows,
including a parallel rolled sibling that has completed a visit. -/
theorem retiring_finished_rows_preserves_arm_work
    {α : Type} (rows : List α) (complete repeatable : α → Bool) :
    ((rows.filter fun row => !(complete row && !repeatable row)).filter
      fun row => !complete row || repeatable row) =
      rows.filter (fun row => !complete row || repeatable row) := by
  simp only [List.filter_filter]
  apply List.filter_congr
  intro row _
  cases complete row <;> cases repeatable row <;> simp

#print axioms retiring_finished_rows_preserves_arm_work

def nextLocalFork (current : Candidate) (successors : List (Candidate × Bool)) :
    Candidate :=
  ((successors.find? fun (candidate, afterPrefix) =>
      afterPrefix && eligible true candidate).map Prod.fst).getD current

/-- Retain the current associative group when its surviving arm contributes
only pieces of the same fork. A new fork requires a separate local prefix. -/
theorem current_fork_without_later_prefix
    (current : Candidate) (successors : List (Candidate × Bool))
    (sameFork : ∀ entry ∈ successors, entry.2 = false) :
    nextLocalFork current successors = current := by
  unfold nextLocalFork
  have absent : successors.find? (fun entry => entry.2 && eligible true entry.1) = none := by
    rw [List.find?_eq_none]
    intro entry member
    simp [sameFork entry member]
  simp [absent]

#print axioms current_fork_without_later_prefix



/-- When selecting a parallel borrow, an outside row waiting for a peer in a
strict source suffix contributes no immediate operation. Removing these rows
preserves the order and multiplicity of every admitted row and every row
outside the suffix, including earlier prerequisites and independent siblings. -/
theorem removing_waiting_successors_preserves_the_competing_rows
    {α : Type} (rows : List α) (admitted waiting suffix : α → Bool)
    (disjoint : ∀ row ∈ rows, admitted row = true → waiting row = false) :
    let kept := rows.filter fun row => !(waiting row && suffix row)
    kept.filter admitted = rows.filter admitted ∧
      kept.filter (fun row => !suffix row) = rows.filter (fun row => !suffix row) := by
  dsimp only
  constructor
  · simp only [List.filter_filter]
    apply List.filter_congr
    intro row member
    cases h : admitted row with
    | false => simp
    | true => simp [disjoint row member h]
  · simp only [List.filter_filter]
    apply List.filter_congr
    intro row _
    cases suffix row <;> simp

#print axioms removing_waiting_successors_preserves_the_competing_rows

/-- Source ranges, rather than the previous visit's selected arm, determine
which arm contains a proposed parallel group. -/
def armAt (first split finish event : Nat) : Option Bool :=
  if first ≤ event ∧ event < split then some false
  else if split ≤ event ∧ event < finish then some true
  else none

theorem equal_endpoint_arms_cover_every_group_event
    (first split finish start stop event : Nat) (arm : Bool)
    (inside : start ≤ event ∧ event < stop)
    (head : armAt first split finish start = some arm)
    (last : armAt first split finish (stop - 1) = some arm) :
    armAt first split finish event = some arm := by
  cases arm with
  | false =>
    have lower : first ≤ start ∧ start < split := by
      by_cases left : first ≤ start ∧ start < split
      · exact left
      · by_cases right : split ≤ start ∧ start < finish <;>
          simp [armAt, left, right] at head
    have upper : first ≤ stop - 1 ∧ stop - 1 < split := by
      by_cases left : first ≤ stop - 1 ∧ stop - 1 < split
      · exact left
      · by_cases right : split ≤ stop - 1 ∧ stop - 1 < finish <;>
          simp [armAt, left, right] at last
    have bounds : first ≤ event ∧ event < split := by omega
    simp [armAt, bounds]
  | true =>
    have lower : split ≤ start ∧ start < finish := by
      by_cases left : first ≤ start ∧ start < split
      · simp [armAt, left] at head
      · by_cases right : split ≤ start ∧ start < finish
        · exact right
        · simp [armAt, left, right] at head
    have upper : split ≤ stop - 1 ∧ stop - 1 < finish := by
      by_cases left : first ≤ stop - 1 ∧ stop - 1 < split
      · simp [armAt, left] at last
      · by_cases right : split ≤ stop - 1 ∧ stop - 1 < finish
        · exact right
        · simp [armAt, left, right] at last
    have notLeft : ¬ (first ≤ event ∧ event < split) := by omega
    have bounds : split ≤ event ∧ event < finish := by omega
    simp [armAt, notLeft, bounds]

/-- Filtering by an already materialized input must precede choosing a group.
The chosen group still satisfies its ordinary frontier admission. -/
theorem a_selected_group_retains_its_materialized_input
    (multiple : Bool) (candidates : List Candidate) (keepsInput : Candidate → Bool)
    (candidate : Candidate)
    (selected : choose multiple (candidates.filter keepsInput) = some candidate) :
    keepsInput candidate = true ∧ candidate.frontier = true := by
  have member : candidate ∈ candidates.filter keepsInput :=
    List.mem_of_find?_eq_some selected
  exact ⟨(List.mem_filter.mp member).2,
    selected_frontier_is_valid multiple (candidates.filter keepsInput) candidate selected⟩

#print axioms equal_endpoint_arms_cover_every_group_event
#print axioms a_selected_group_retains_its_materialized_input

private inductive FrontierRow where
  | inside (admitted : Bool)
  | outside (competing : Bool)

private def scanFrontier : Bool → List FrontierRow → Bool
  | witness, [] => witness
  | witness, .inside admitted :: rows => scanFrontier (witness || admitted) rows
  | witness, .outside competing :: rows => !competing && scanFrontier witness rows

private def scanWithWitness : Bool → List FrontierRow → Bool
  | witness, [] => witness
  | true, .inside _ :: rows => scanWithWitness true rows
  | false, .inside admitted :: rows => scanWithWitness admitted rows
  | witness, .outside competing :: rows => !competing && scanWithWitness witness rows

/-- After finding one admissible row in the fork, later in-fork admissions
cannot change whether an outside operation competes with the borrow. -/
theorem one_inside_witness_suffices (witness : Bool) (rows : List FrontierRow) :
    scanWithWitness witness rows = scanFrontier witness rows := by
  induction rows generalizing witness with
  | nil => rfl
  | cons row rows ih =>
    cases row <;> cases witness <;> simp [scanFrontier, scanWithWitness, ih]

#print axioms one_inside_witness_suffices

/-- A matching send can conflict with this row only in an opposite arm.
Intersecting that arm with the borrowed span retains every possible match. -/
theorem opposite_arm_within_borrow
    (first split finish active other borrowStart borrowEnd : Nat)
    (inside : first ≤ active ∧ active < finish) :
    ((first ≤ active ∧ active < split ∧ split ≤ other ∧ other < finish) ∨
      (first ≤ other ∧ other < split ∧ split ≤ active ∧ active < finish)) ∧
      (borrowStart ≤ other ∧ other < borrowEnd) ↔
    max (if active < split then split else first) borrowStart ≤ other ∧
      other < min (if active < split then finish else split) borrowEnd := by
  rcases inside with ⟨afterFirst, beforeFinish⟩
  have rearrange (a b c d : Prop) : (a ∧ b) ∧ c ∧ d ↔ (a ∧ c) ∧ b ∧ d :=
    ⟨fun ⟨⟨ha, hb⟩, hc, hd⟩ => ⟨⟨ha, hc⟩, hb, hd⟩,
      fun ⟨⟨ha, hc⟩, hb, hd⟩ => ⟨⟨ha, hb⟩, hc, hd⟩⟩
  by_cases left : active < split
  · simpa [left, Nat.max_le, Nat.lt_min, afterFirst, show ¬ split ≤ active by omega] using
      rearrange (split ≤ other) (other < finish) (borrowStart ≤ other) (other < borrowEnd)
  · simpa [left, Nat.max_le, Nat.lt_min, beforeFinish, show split ≤ active by omega] using
      rearrange (first ≤ other) (other < split) (borrowStart ≤ other) (other < borrowEnd)

#print axioms opposite_arm_within_borrow

/-- An unfinished selection constrains the current visit. A completed
reentrant selection can be replaced by the candidate's prospective arm. -/
def prospectiveArm (selected : Option Bool) (completed candidate : Bool) : Option Bool :=
  selected.bind fun arm => if completed && arm != candidate then none else some arm

def routeCompatible (selected : Option Bool) (completed candidate : Bool) : Bool :=
  (prospectiveArm selected completed candidate).all (· == candidate)

theorem unfinished_selection_excludes_the_other_arm (selected : Bool) :
    routeCompatible (some selected) false (!selected) = false := by
  cases selected <;> decide

theorem completed_selection_leaves_either_arm_possible (selected candidate : Bool) :
    routeCompatible (some selected) true candidate = true := by
  cases selected <;> cases candidate <;> decide

/-- Every ambiguity witness must itself remain possible under the current
choices. Parallel aliases in an excluded route cannot witness a conflict. -/
theorem ambiguity_requires_a_possible_row {Row : Type}
    (rows : List Row) (possible parallelAlias : Row → Bool) :
    (rows.filter possible).any parallelAlias = true ↔
      ∃ row ∈ rows, possible row = true ∧ parallelAlias row = true := by
  simp only [List.any_eq_true, List.mem_filter]
  constructor
  · rintro ⟨row, ⟨present, allowed⟩, alias⟩
    exact ⟨row, present, allowed, alias⟩
  · rintro ⟨row, present, allowed, alias⟩
    exact ⟨row, ⟨present, allowed⟩, alias⟩

#print axioms unfinished_selection_excludes_the_other_arm
#print axioms completed_selection_leaves_either_arm_possible
#print axioms ambiguity_requires_a_possible_row

end ParallelLocalFork
