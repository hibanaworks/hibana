import Std

namespace EndpointRouteCommitRows

private def decode (raw : UInt16) : Option UInt16 :=
  if raw == 65535 || raw == 49152 || raw &&& 32768 == 0 then
    some raw
  else
    none

-- The capacity check requires each span to start where the last ended.
-- Constructor validation then reads and checks every word in each span.
private def checkedSpans (image : Nat → UInt16) (finish : Nat) :
    Nat → List Nat → Prop
  | start, [] => start = finish
  | start, count :: tail =>
      0 < count ∧
      (∀ i, start ≤ i → i < start + count → (decode (image i)).isSome = true) ∧
      checkedSpans image finish (start + count) tail

private theorem checkedAt (image : Nat → UInt16) (finish : Nat)
    (spans : List Nat) (start i : Nat)
    (checked : checkedSpans image finish start spans)
    (afterStart : start ≤ i) (beforeEnd : i < finish) :
    decode (image i) = some (image i) := by
  induction spans generalizing start with
  | nil =>
    simp [checkedSpans] at checked
    omega
  | cons count tail ih =>
    simp only [checkedSpans] at checked
    by_cases inside : i < start + count
    · have valid := checked.2.1 i afterStart inside
      unfold decode at *
      split at valid <;> simp_all
    · exact ih (start + count) checked.2.2 (Nat.le_of_not_gt inside)

/-- A read from any subspan of the sealed column sees exactly the same
    conflict words, in order, with or without per-word decoding checks. -/
theorem sealed_span_requires_no_runtime_decode (image : Nat → UInt16)
    (finish start count : Nat) (spans : List Nat)
    (checked : checkedSpans image finish 0 spans) (bound : start + count ≤ finish) :
    (List.range count).map (fun i => decode (image (start + i))) =
    (List.range count).map (fun i => some (image (start + i))) := by
  apply List.map_congr_left
  intro i member
  exact checkedAt image finish spans 0 (start + i) checked (Nat.zero_le _)
    (by have := List.mem_range.mp member; omega)

end EndpointRouteCommitRows
