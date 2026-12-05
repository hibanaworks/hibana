import Std

/-!
Route-arm lane spans store cumulative ends. The preceding end is the start of
the next span. Validation checks monotonicity, the 256-lane bound and the exact
terminal bound before the image is published. This model compares direct
lookup with a traversal that accumulates each span's decoded length.
-/
namespace Hibana.ArmRowIndex

/-- Removing one observed lane for each accepted record proves the scratch
domain is empty at the next arm exactly when the observed lane count matches
the record count. A repeated or foreign record cannot remove a lane. -/
inductive ConsumeLanes : List Nat → List Nat → List Nat → Prop where
  | nil (observed) : ConsumeLanes observed [] observed
  | cons {observed remaining key records} : key ∈ observed →
      ConsumeLanes (observed.erase key) records remaining →
      ConsumeLanes observed (key :: records) remaining

theorem remaining_lane_count {observed records remaining}
    (consume : ConsumeLanes observed records remaining) :
    remaining.length + records.length = observed.length := by
  induction consume with
  | nil observed => simp
  | @cons observed remaining key records member next ih =>
      have removed : (observed.erase key).length = observed.length - 1 :=
        List.length_erase_of_mem member
      have nonempty : 0 < observed.length := List.length_pos_of_mem member
      simp only [List.length_cons]
      omega

theorem equal_record_count_clears_arm_scratch {observed records remaining}
    (consume : ConsumeLanes observed records remaining)
    (count : records.length = observed.length) : remaining = [] := by
  have exactCount := remaining_lane_count consume
  exact List.length_eq_zero_iff.mp (by omega)

#print axioms remaining_lane_count
#print axioms equal_record_count_clears_arm_scratch

inductive Ordered : Nat → List Nat → Prop where
  | nil (start) : Ordered start []
  | cons {start stop tail} : start ≤ stop → Ordered stop tail → Ordered start (stop :: tail)

def accumulatedStart (start : Nat) : List Nat → Nat → Option Nat
  | _, 0 => some start
  | [], _ + 1 => none
  | stop :: tail, n + 1 =>
      if start ≤ stop then accumulatedStart (start + (stop - start)) tail n else none

def indexedStart (start : Nat) (ends : List Nat) : Nat → Option Nat
  | 0 => some start
  | n + 1 => ends[n]?

theorem direct_start_equals_accumulated_prefix {start ends}
    (h : Ordered start ends) (n : Nat) :
    indexedStart start ends n = accumulatedStart start ends n := by
  induction h generalizing n with
  | nil start => cases n <;> simp [indexedStart, accumulatedStart]
  | @cons start stop tail ordered rest ih =>
      have step : start + (stop - start) = stop := by omega
      cases n with
      | zero => rfl
      | succ n =>
          simp only [accumulatedStart, ordered, ↓reduceIte, step]
          rw [← ih]
          cases n <;> simp [indexedStart]

def checkedSpan (start stop total : Nat) : Option (Nat × Nat) :=
  if start ≤ stop ∧ stop ≤ total ∧ stop - start ≤ 256 then
    some (start, stop - start)
  else none

theorem accepted_span_has_exact_bounds {start stop total range}
    (h : checkedSpan start stop total = some range) :
    range.1 = start ∧ range.1 + range.2 = stop ∧ range.2 ≤ 256 ∧ stop ≤ total := by
  simp only [checkedSpan] at h
  split at h
  · rename_i valid
    simp only [Option.some.injEq] at h
    subst range
    exact ⟨rfl, by omega, valid.2.2, valid.2.1⟩
  · cases h

theorem decreasing_end_is_rejected {start stop total} (h : stop < start) :
    checkedSpan start stop total = none := by
  simp [checkedSpan, show ¬ start ≤ stop by omega]

theorem outside_storage_is_rejected {start stop total} (h : total < stop) :
    checkedSpan start stop total = none := by
  simp [checkedSpan, show ¬ stop ≤ total by omega]

theorem too_many_lanes_is_rejected {start stop total} (h : 256 < stop - start) :
    checkedSpan start stop total = none := by
  simp [checkedSpan, show ¬ stop - start ≤ 256 by omega]

theorem repeated_end_preserves_empty_arm (start total : Nat) (h : start ≤ total) :
    checkedSpan start start total = some (start, 0) := by
  simp [checkedSpan, h]

theorem direct_start_uses_previous_row : indexedStart 0 [5, 8, 8, 264] 3 = some 8 := by decide
theorem full_lane_domain_is_accepted : checkedSpan 8 264 264 = some (8, 256) := by decide

#print axioms direct_start_equals_accumulated_prefix
#print axioms accepted_span_has_exact_bounds
#print axioms decreasing_end_is_rejected
#print axioms outside_storage_is_rejected
#print axioms too_many_lanes_is_rejected
#print axioms repeated_end_preserves_empty_arm
#print axioms direct_start_uses_previous_row
#print axioms full_lane_domain_is_accepted

private def matchedArm (raw : Nat) : Option Nat :=
  if raw = 0 then some 0 else if raw = 1 then some 1 else none

private def boundedArm (raw : Nat) : Option Nat :=
  if raw < 2 then some raw else none

theorem bound_decodes_exact_binary_arm (raw : Nat) :
    boundedArm raw = matchedArm raw := by
  by_cases h0 : raw = 0
  · simp [boundedArm, matchedArm, h0]
  by_cases h1 : raw = 1
  · simp [boundedArm, matchedArm, h1]
  have rejected : ¬ raw < 2 := by omega
  simp [boundedArm, matchedArm, h0, h1, rejected]

private def checkedAddRow (limit slot raw : Nat) : Option Nat := do
  let arm ← matchedArm raw
  if 2 * slot < limit then
    if 2 * slot + arm < limit then some (2 * slot + arm) else none
  else none

private def checkedPackedRow (limit slot raw : Nat) : Option Nat := do
  let arm ← boundedArm raw
  if 2 * slot < limit then some ((2 * slot) ||| arm) else none

/-- For every even exclusive word limit, checking the doubled slot suffices
    for either binary arm. An unsigned Rust word has such a limit at every
    supported word width. Both invalid arms and invalid slots stay rejected. -/
theorem packed_row_preserves_checked_result (limit slot raw : Nat)
    (limitEven : limit % 2 = 0) :
    checkedPackedRow limit slot raw = checkedAddRow limit slot raw := by
  unfold checkedPackedRow checkedAddRow
  rw [← bound_decodes_exact_binary_arm]
  by_cases arm : raw < 2
  · simp only [boundedArm, arm, ↓reduceIte]
    by_cases fits : 2 * slot < limit
    · have full : 2 * slot + raw < limit := by omega
      have packed : 2 * slot + raw = (2 * slot) ||| raw :=
        Nat.two_pow_add_eq_or_of_lt (i := 1) arm slot
      simp [fits, full, ← packed]
    · simp [fits]
  · simp [boundedArm, arm]

#print axioms bound_decodes_exact_binary_arm
#print axioms packed_row_preserves_checked_result

end Hibana.ArmRowIndex
