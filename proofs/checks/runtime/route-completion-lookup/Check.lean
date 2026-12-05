import Std

namespace EndpointRouteCompletion

def completeAfterTwoLookups (lookup : Scope → Option Slot)
    (isReentrant : Slot → Bool) (readArm : Slot → Option Result)
    (scope : Scope) (expected : Bool) : Option Result :=
  if (lookup scope).any isReentrant == expected then
    (lookup scope).bind readArm
  else none

def completeAfterOneLookup (lookup : Scope → Option Slot)
    (isReentrant : Slot → Bool) (readArm : Slot → Option Result)
    (scope : Scope) (expected : Bool) : Option Result :=
  (lookup scope).bind fun slot =>
    if isReentrant slot == expected then readArm slot else none

-- Scope-to-slot mappings come from the immutable role image. The result can
-- include every observation made by the selected-arm completion operation.
theorem one_lookup_preserves_completion (lookup : Scope → Option Slot)
    (isReentrant : Slot → Bool) (readArm : Slot → Option Result)
    (scope : Scope) (expected : Bool) :
    completeAfterTwoLookups lookup isReentrant readArm scope expected =
      completeAfterOneLookup lookup isReentrant readArm scope expected := by
  unfold completeAfterTwoLookups completeAfterOneLookup
  cases lookup scope <;> cases expected <;> simp [Option.any]

-- ScopeId::kind reads these two bits from a decoded scope. The absent
-- sentinel is also a valid input to the lookup.
private abbrev hasRouteKind (raw : BitVec 16) : Prop :=
  raw ≠ 65535 ∧ ((raw >>> 13) &&& 3) = 0

theorem validated_index_range_excludes_other_kinds
    (raw extent : BitVec 16) (hExtent : extent ≤ 8192)
    (readSlot : BitVec 16 → Option Slot) :
    (if hasRouteKind raw then (if raw < extent then readSlot raw else none) else none) =
      (if raw < extent then readSlot raw else none) := by
  by_cases h : raw < extent
  · have hRaw : raw.toNat < 8192 := by
      have hBound := BitVec.le_def.mp hExtent
      have hWithin := BitVec.lt_def.mp h
      change extent.toNat ≤ 8192 at hBound
      omega
    have hShift : raw >>> 13 = 0 := by
      apply BitVec.eq_of_toNat_eq
      rw [BitVec.toNat_ushiftRight, Nat.shiftRight_eq_div_pow]
      exact Nat.div_eq_of_lt hRaw
    have kind : hasRouteKind raw := by
      constructor
      · intro eq
        rw [eq] at hRaw
        change 65535 < 8192 at hRaw
        omega
      · simp [hShift]
    rw [if_pos kind, if_pos h]
  · simp [h]

end EndpointRouteCompletion
