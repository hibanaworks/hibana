import Std

namespace PassiveReceives

structure Row where
  position : Nat
  sender : Nat
  receiver : Nat
  nonlocal : Bool
  passive : Bool

def arm (split : Nat) (row : Row) : Bool :=
  decide (row.position < split)

def inRoute (start stop : Nat) (row : Row) : Bool :=
  decide (start ≤ row.position ∧ row.position < stop)

def indexed (eligible : Row → Bool) (source : List Row) : List Row :=
  source.reverse.foldl (fun list row => if eligible row then row :: list else list) []

theorem reversedPrependingPreservesOrdering (eligible : Row → Bool) (source : List Row) :
    indexed eligible source = source.filter eligible := by
  induction source with
  | nil => rfl
  | cons row rest step =>
    have tail := step
    unfold indexed at tail ⊢
    rw [List.reverse_cons, List.foldl_append, tail]
    cases selected : eligible row <;> simp [selected]

def oldTargets (source : List Row) (start split stop : Nat) (seed : Row) : List Row :=
  (source.filter fun target => target.nonlocal && target.receiver == seed.receiver).filter
    fun target => inRoute start stop target && target.passive &&
      (arm split target != arm split seed) && (target.sender != seed.sender)

def newTargets (source : List Row) (start split stop : Nat) (seed : Row) : List Row :=
  (indexed (fun target => target.nonlocal && inRoute start stop target && target.passive &&
    (arm split target != arm split seed) && target.receiver == seed.receiver) source).filter
    fun target => target.sender != seed.sender

theorem identicalOrderedTargets (source : List Row) (start split stop : Nat) (seed : Row) :
    newTargets source start split stop seed = oldTargets source start split stop seed := by
  rw [newTargets, oldTargets, reversedPrependingPreservesOrdering]
  simp [List.filter_filter, Bool.and_comm, Bool.and_left_comm, Bool.and_assoc]

theorem firstRejectedTargetUnchanged (source : List Row) (start split stop : Nat) (seed : Row)
    (rejected : Row → Bool) :
    (newTargets source start split stop seed).find? rejected =
      (oldTargets source start split stop seed).find? rejected := by
  rw [identicalOrderedTargets]

#print axioms reversedPrependingPreservesOrdering
#print axioms identicalOrderedTargets
#print axioms firstRejectedTargetUnchanged

end PassiveReceives
