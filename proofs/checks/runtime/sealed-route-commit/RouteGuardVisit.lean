import Std

namespace Hibana.RouteGuardVisit

private inductive Outcome (Value : Type) where
  | complete
  | exhausted
  | stopped (value : Value)

-- The transition includes the observer's evolving state. The proof therefore
-- covers order and short circuiting even when the observer keeps a query cache.
private def sentinelWalk (inspect : State → Row → State × Option Value)
    (state : State) : List (Option Row) → State × Outcome Value
  | [] => (state, .exhausted)
  | none :: _ => (state, .complete)
  | some row :: tail =>
    match inspect state row with
    | (next, some value) => (next, .stopped value)
    | (next, none) => sentinelWalk inspect next tail

private def spanWalk (inspect : State → Row → State × Option Value)
    (state : State) (complete : Bool) : List Row → State × Outcome Value
  | [] => (state, if complete then .complete else .exhausted)
  | row :: tail =>
    match inspect state row with
    | (next, some value) => (next, .stopped value)
    | (next, none) => spanWalk inspect next complete tail

/-- For a certified route span, the old final sentinel represented completion.
An unmatched raw decision in an empty image still exhausts the old bound.
Keeping that distinction preserves admission, required-prefix and offer results. -/
theorem sentinel_is_only_the_completion_result
    (inspect : State → Row → State × Option Value)
    (state : State) (complete : Bool) (decisions : List Row) :
    sentinelWalk inspect state (decisions.map some ++ if complete then [none] else []) =
      spanWalk inspect state complete decisions := by
  induction decisions generalizing state with
  | nil => cases complete <;> rfl
  | cons row rest ih =>
    cases outcome : inspect state row with
    | mk next verdict =>
      cases verdict with
      | none => simpa [sentinelWalk, spanWalk, outcome] using ih next
      | some value => simp [sentinelWalk, spanWalk, outcome]

private def inspectionCount (inspect : State → Row → State × Option Value)
    (state : State) : List Row → Nat
  | [] => 0
  | row :: tail =>
      match inspect state row with
      | (_, some _) => 1
      | (next, none) => 1 + inspectionCount inspect next tail

/-- A successful full walk visits each real decision once. The removed
termination marker carried no branch row and never called the observer. -/
theorem a_complete_walk_counts_only_decisions
    (inspect : State → Row → State × Option Value)
    (state : State) (decisions : List Row)
    (complete : ∃ final, spanWalk inspect state true decisions = (final, .complete)) :
    inspectionCount inspect state decisions = decisions.length := by
  induction decisions generalizing state with
  | nil => rfl
  | cons row rest ih =>
    cases outcome : inspect state row with
    | mk next verdict =>
      cases verdict with
      | some value => simp [spanWalk, outcome] at complete
      | none =>
        have follows : ∃ final, spanWalk inspect next true rest = (final, .complete) := by
          simpa [spanWalk, outcome] using complete
        simp [inspectionCount, outcome, ih next follows, Nat.add_comm]

#print axioms sentinel_is_only_the_completion_result
#print axioms a_complete_walk_counts_only_decisions

end Hibana.RouteGuardVisit
