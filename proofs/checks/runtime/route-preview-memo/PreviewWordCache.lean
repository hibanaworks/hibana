import Std

namespace Hibana.PreviewWordCache

/-- A four-state 2-bit field: zero is untouched, 1 is absent, and the two
    route arms are stored as 2 and 3. -/
def encode : Option Bool → Nat
  | none => 1
  | some false => 2
  | some true => 3

def decode : Nat → Option (Option Bool)
  | 1 => some none
  | 2 => some (some false)
  | 3 => some (some true)
  | _ => none

theorem encoding_is_exact (choice : Option Bool) : decode (encode choice) = some choice := by
  cases choice with
  | none => rfl
  | some arm => cases arm <;> rfl

def PageSound (answer : Nat → Option Bool) (width page : Nat)
    (fields : Nat → Nat) : Prop :=
  ∀ offset < width, ∀ choice,
    decode (fields offset) = some choice → choice = answer (page * width + offset)

theorem blank_page_is_sound (answer : Nat → Option Bool) (width page : Nat) :
    PageSound answer width page (fun _ => 0) := by
  intro offset _ choice hit
  simp [decode] at hit

/-- Eviction affects reuse only. A miss recomputes the snapshot's current
    answer, and a hit is for the exact queried slot within the current page. -/
theorem reading_cached_slot_is_exact (answer : Nat → Option Bool)
    (fields : Nat → Nat) (width page slot : Nat) (positive : 0 < width)
    (sound : PageSound answer width page fields) :
    (if page = slot / width
     then (decode (fields (slot % width))).getD (answer slot)
     else answer slot) = answer slot := by
  split
  · rename_i same
    cases hit : decode (fields (slot % width)) with
    | none => simp
    | some choice =>
      simp only [Option.getD_some]
      have selected := sound (slot % width) (Nat.mod_lt _ positive) choice hit
      rwa [same, Nat.mul_comm (slot / width) width, Nat.div_add_mod] at selected
  · rfl

/-- Installing a result in the matching slot retains the invariant for
    every other cached answer. This also applies immediately after a reset. -/
theorem storing_slot_keeps_page_sound (answer : Nat → Option Bool)
    (fields : Nat → Nat) (width page slot : Nat)
    (same : page = slot / width) (sound : PageSound answer width page fields) :
    PageSound answer width page
      (fun offset => if offset = slot % width then encode (answer slot) else fields offset) := by
  intro offset valid choice hit
  by_cases eq : offset = slot % width
  · have selected : choice = answer slot := by
      simpa only [eq, ↓reduceIte, encoding_is_exact, Option.some.injEq, eq_comm] using hit
    simp only [eq, same, Nat.mul_comm (slot / width) width, Nat.div_add_mod]
    exact selected
  · have unchanged : decode (fields offset) = some choice := by simpa [eq] using hit
    exact sound offset valid choice unchanged

theorem field_shift_inside_word (bits index : Nat) (wide : 2 ≤ bits) :
    2 * (index % (bits / 2)) + 1 < bits := by
  have positive : 0 < bits / 2 := by omega
  have within := Nat.mod_lt index positive
  omega

private theorem encoding_fits_two_bits (choice : Option Bool) : encode choice < 4 := by
  cases choice with
  | none => decide
  | some arm => cases arm <;> decide

theorem setting_one_field_keeps_other_bits
    (word offset other bit : Nat) (choice : Option Bool)
    (different : offset ≠ other) (within : bit < 2) :
    (word ||| (encode choice <<< (2 * offset))).testBit (2 * other + bit) =
      word.testBit (2 * other + bit) := by
  rw [Nat.testBit_or]
  have added : (encode choice <<< (2 * offset)).testBit (2 * other + bit) = false := by
    rw [Nat.testBit_shiftLeft]
    by_cases lower : 2 * offset ≤ 2 * other + bit
    · have upper : 2 ≤ 2 * other + bit - 2 * offset := by omega
      have threshold : 4 ≤ 2 ^ (2 * other + bit - 2 * offset) :=
        Nat.pow_le_pow_right (n := 2) (by decide) upper
      have outside := Nat.testBit_lt_two_pow
        (Nat.lt_of_lt_of_le (encoding_fits_two_bits choice) threshold)
      simp [outside]
    · simp [lower]
  rw [added, Bool.or_false]

#print axioms encoding_is_exact
#print axioms blank_page_is_sound
#print axioms reading_cached_slot_is_exact
#print axioms storing_slot_keeps_page_sound
#print axioms field_shift_inside_word
#print axioms setting_one_field_keeps_other_bits

end Hibana.PreviewWordCache
