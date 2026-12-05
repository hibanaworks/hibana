import Std

namespace EndpointRowAdmission

/-- A resident row has already selected an in-range index in the actor's
    immutable image. Reusing its conflict preserves every admission result. -/
theorem reuse_conflict_from_validated_row (image : Array Conflict)
    (index : Fin image.size) (admit : Conflict → Result) :
    (image[index.val]?).map admit = some (admit image[index.val]) := by
  simp [index.isLt]

/-- Guard admission reads the caller's choice once. Both fallbacks read the
    same immutable source arm. The guard observes the same optional choice
    when it owns the fallback instead of also asking the caller to do it. -/
theorem one_preview_lookup_preserves_guard (selected : Option Arm)
    (preview : Unit → Option Arm) :
    (selected.orElse preview).orElse preview = selected.orElse preview := by
  cases selected with
  | some arm => rfl
  | none =>
    cases h : preview () <;> simp [Option.orElse, h]

end EndpointRowAdmission
