import Std

/-!
One grouped pass over source-checked (view,lane) keys is equivalent to an
independent scan for every view. Resetting touched views restores zero state.
The final checker is arbitrary, so equality preserves rejection as well as
acceptance. This module does not assume or trust emitter-produced mask bytes.
-/
namespace Hibana.ParallelMaskScan

abbrev Lane := Fin 256
abbrev Key := Lane × Lane
abbrev Bits := Lane → Lane → Prop
abbrev Lengths := Lane → Nat

def emptyBits : Bits := fun _ _ => False
def emptyLengths : Lengths := fun _ => 0

def referenceLanes : List Key → Lane → List Lane
  | [], _ => []
  | key :: rest, view =>
      if key.1 = view then key.2 :: referenceLanes rest view else referenceLanes rest view

def recordBits (table : Bits) (key : Key) : Bits :=
  fun view lane => if key.1 = view then table view lane ∨ lane = key.2 else table view lane

def groupedBits : List Key → Bits → Bits
  | [], table => table
  | key :: rest, table => groupedBits rest (recordBits table key)

theorem grouped_bits_eq_reference (keys : List Key) (initial : Bits)
    (view lane : Lane) :
    groupedBits keys initial view lane ↔
      initial view lane ∨ lane ∈ referenceLanes keys view := by
  induction keys generalizing initial with
  | nil => simp [groupedBits, referenceLanes]
  | cons key rest ih =>
      rw [groupedBits, ih]
      by_cases hit : key.1 = view
      · simp [recordBits, referenceLanes, hit, or_assoc]
      · simp [recordBits, referenceLanes, hit]

theorem empty_grouped_bits_eq_reference (keys : List Key) (view lane : Lane) :
    groupedBits keys emptyBits view lane ↔ lane ∈ referenceLanes keys view := by
  rw [grouped_bits_eq_reference]
  simp [emptyBits]

def laneBytes (lane : Lane) : Nat := lane.val / 8 + 1

theorem lane_bytes_bounds (lane : Lane) : 0 < laneBytes lane ∧ laneBytes lane ≤ 32 := by
  have bound := lane.isLt
  simp only [laneBytes]
  omega

def referenceLength : List Lane → Nat
  | [] => 0
  | lane :: rest => max (laneBytes lane) (referenceLength rest)

def recordLength (table : Lengths) (key : Key) : Lengths :=
  fun view => if key.1 = view then max (table view) (laneBytes key.2) else table view

def groupedLengths : List Key → Lengths → Lengths
  | [], table => table
  | key :: rest, table => groupedLengths rest (recordLength table key)

theorem grouped_lengths_eq_reference (keys : List Key) (initial : Lengths)
    (view : Lane) : groupedLengths keys initial view =
      max (initial view) (referenceLength (referenceLanes keys view)) := by
  induction keys generalizing initial with
  | nil => simp [groupedLengths, referenceLanes, referenceLength]
  | cons key rest ih =>
      rw [groupedLengths, ih]
      by_cases hit : key.1 = view
      · simp [recordLength, referenceLanes, referenceLength, hit, Nat.max_assoc]
      · simp [recordLength, referenceLanes, hit]

theorem empty_grouped_lengths_eq_reference (keys : List Key) (view : Lane) :
    groupedLengths keys emptyLengths view = referenceLength (referenceLanes keys view) := by
  rw [grouped_lengths_eq_reference]
  simp [emptyLengths]

theorem reference_length_bound (lanes : List Lane) : referenceLength lanes ≤ 32 := by
  induction lanes with
  | nil => simp [referenceLength]
  | cons lane rest ih =>
      exact Nat.max_le.mpr ⟨(lane_bytes_bounds lane).2, ih⟩

theorem reference_length_positive (lanes : List Lane) (present : lanes ≠ []) :
    0 < referenceLength lanes := by
  cases lanes with
  | nil => contradiction
  | cons lane rest =>
      exact Nat.lt_of_lt_of_le (lane_bytes_bounds lane).1 (Nat.le_max_left _ _)

theorem reference_presence (keys : List Key) (view : Lane) :
    referenceLanes keys view ≠ [] ↔ ∃ lane, lane ∈ referenceLanes keys view := by
  cases referenceLanes keys view <;> simp

def clearTouchedBits (keys : List Key) (table : Bits) : Bits :=
  fun view lane => if referenceLanes keys view = [] then table view lane else False

def clearTouchedLengths (keys : List Key) (table : Lengths) : Lengths :=
  fun view => if referenceLanes keys view = [] then table view else 0

theorem clearing_present_views_restores_empty_bits (keys : List Key) :
    clearTouchedBits keys (groupedBits keys emptyBits) = emptyBits := by
  funext view lane
  apply propext
  by_cases absent : referenceLanes keys view = []
  · simp [clearTouchedBits, absent, empty_grouped_bits_eq_reference, emptyBits]
  · simp [clearTouchedBits, absent, emptyBits]

theorem clearing_present_views_restores_empty_lengths (keys : List Key) :
    clearTouchedLengths keys (groupedLengths keys emptyLengths) = emptyLengths := by
  funext view
  by_cases absent : referenceLanes keys view = []
  · simp [clearTouchedLengths, absent, empty_grouped_lengths_eq_reference,
      emptyLengths, referenceLength]
  · simp [clearTouchedLengths, absent, emptyLengths]

/-- The remaining ordered byte comparisons, bounds checks and sibling-mask
check are unchanged. Their complete result is preserved by exact substitution. -/
theorem complete_checker_result {Result : Type} (keys : List Key)
    (checker : Bits → Lengths → Result) :
    checker (groupedBits keys emptyBits) (groupedLengths keys emptyLengths) =
      checker (fun view lane => lane ∈ referenceLanes keys view)
        (fun view => referenceLength (referenceLanes keys view)) := by
  congr 1
  · funext view lane
    apply propext
    exact empty_grouped_bits_eq_reference keys view lane
  · funext view
    exact empty_grouped_lengths_eq_reference keys view

theorem packed_key_fields (view lane : Lane) :
    (view.val * 256 + lane.val) / 256 = view.val ∧
      (view.val * 256 + lane.val) % 256 = lane.val := by
  have bound := lane.isLt
  omega

end Hibana.ParallelMaskScan
