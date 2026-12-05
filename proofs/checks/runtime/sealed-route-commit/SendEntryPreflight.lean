import Std

namespace Hibana.SendEntryPreflight

inductive EntryError where
  | invariant
  | unavailable
  | otherViewPending
  | predecessorPending
  | heldPredecessorPending

private abbrev Admission := Except EntryError (Option Nat)

/-- When source eligibility has been established, delegated sends used to
check custody and later check it again for commit preparation. The later
stage collapses failures to a phase invariant. A program without delegated
entry state skips the first check. -/
private def original (custody : Bool) (admitted : Admission) (again : Admission) :
    Admission :=
  if custody then
    match admitted with
    | .error error => .error error
    | .ok _ => again.mapError (fun _ => .invariant)
  else
    again.mapError (fun _ => .invariant)

private def reuse (custody : Bool) (admitted : Admission) : Admission :=
  if custody then admitted else admitted.mapError (fun _ => .invariant)

/-- Before any callback or progress write, reading the same actor and event
gives the same roll-entry result. Moving it into the planner preserves the
new entry scope and all classifications of a failed admission. -/
theorem proven_entry_replaces_a_second_read (custody : Bool) (admitted : Admission) :
    reuse custody admitted = original custody admitted admitted := by
  cases custody <;> cases admitted <;> rfl

private def checksBeforeCommit (custody : Bool) (admitted : Admission) : Nat :=
  if custody then
    match admitted with
    | .error _ => 1
    | .ok _ => 2
  else 1

theorem ready_delegated_send_saves_one_preflight (entry : Option Nat) :
    1 + 1 = checksBeforeCommit true (.ok entry) := rfl

/-- The equivalence is within one snapshot. A resumed send must observe
the entry status after a different view or a callback has made progress. -/
theorem before_and_after_mutation_are_not_interchangeable :
    reuse true (.ok (some 7)) ≠ reuse true (.error .otherViewPending) := by
  intro equal
  cases equal

#print axioms proven_entry_replaces_a_second_read
#print axioms ready_delegated_send_saves_one_preflight
#print axioms before_and_after_mutation_are_not_interchangeable

end Hibana.SendEntryPreflight
