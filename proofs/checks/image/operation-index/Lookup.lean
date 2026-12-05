import Std

namespace Hibana.OperationIndex

/- Model of the half-open lower-bound search over immutable operation keys.
   Sorting, ordinal coverage and row decoding are checked by the Rust image
   constructor and independent decoded-row tests. Live admission is unchanged. -/
def lower (key : Nat → Nat) (query lo hi : Nat) : Nat → Nat
  | 0 => lo
  | fuel + 1 =>
      if lo < hi then
        let mid := lo + (hi - lo) / 2
        if key mid < query then lower key query (mid + 1) hi fuel
        else lower key query lo mid fuel
      else lo

def Ordered (key : Nat → Nat) (n : Nat) : Prop :=
  ∀ i j, i ≤ j → j < n → key i ≤ key j

theorem lower_partition (key : Nat → Nat) (n query fuel : Nat)
    (ordered : Ordered key n) (lo hi : Nat)
    (bounds : lo ≤ hi ∧ hi ≤ n) (room : hi - lo < fuel)
    (prior : ∀ i, i < lo → key i < query)
    (suffix : ∀ i, hi ≤ i → i < n → query ≤ key i) :
    let result := lower key query lo hi fuel
    lo ≤ result ∧ result ≤ hi ∧
      ∀ i, i < n → (key i < query ↔ i < result) := by
  induction fuel generalizing lo hi with
  | zero =>
      have impossible : False := by omega
      exact False.elim impossible
  | succ fuel ih =>
      rcases Nat.lt_or_ge lo hi with active | inactive
      · let mid := lo + (hi - lo) / 2
        have middle : lo ≤ mid ∧ mid < hi := by constructor <;> (dsimp [mid]; omega)
        rcases Nat.lt_or_ge (key mid) query with right | left
        · have nextPrefix : ∀ i, i < mid + 1 → key i < query := by
            intro i h
            have hle : key i ≤ key mid := ordered i mid (by omega) (by omega)
            omega
          have result := ih (mid + 1) hi (by constructor <;> omega)
            (by omega) nextPrefix suffix
          dsimp only [mid] at result
          simp only [lower, active, mid, right, ↓reduceIte]
          exact ⟨by omega, result.2⟩
        · have right : ¬key mid < query := by omega
          have nextSuffix : ∀ i, mid ≤ i → i < n → query ≤ key i := by
            intro i h hin
            have hle := ordered mid i h hin
            omega
          have result := ih lo mid (by constructor <;> omega) (by omega) prior nextSuffix
          dsimp only [mid] at result
          simp only [lower, active, mid, right, ↓reduceIte]
          exact ⟨result.1, by omega, result.2.2⟩
      · have active : ¬lo < hi := by omega
        simp only [lower, active, ↓reduceIte]
        refine ⟨by omega, by omega, ?_⟩
        intro i hin
        constructor
        · intro h
          rcases Nat.lt_or_ge i lo with before | outside
          · exact before
          · have hs := suffix i (by omega) hin
            omega
        · exact prior i

theorem lower_exact (key : Nat → Nat) (n query : Nat) (ordered : Ordered key n) :
    lower key query 0 n (n + 1) ≤ n ∧
      ∀ i, i < n → (key i < query ↔ i < lower key query 0 n (n + 1)) := by
  have result := lower_partition key n query (n + 1) ordered 0 n
    (by constructor <;> omega) (by omega) (by intro i h; omega) (by intro i h hn; omega)
  exact result.2

/-- At the first equal midpoint, the two bounds search disjoint halves.
Without a hit, both ends coincide at the insertion point. -/
def operationRange (key : Nat → Nat) (query lo hi : Nat) : Nat → Nat × Nat
  | 0 => (lo, lo)
  | fuel + 1 =>
    if lo < hi then
      let mid := lo + (hi - lo) / 2
      if key mid = query then
        (lower key query lo mid fuel, lower key (query + 1) (mid + 1) hi fuel)
      else if key mid < query then operationRange key query (mid + 1) hi fuel
      else operationRange key query lo mid fuel
    else (lo, lo)

/- Each midpoint reads one immutable operation key. Count key reads separately
   from elapsed time and from subsequent event admission. -/
private def lowerReads (key : Nat → Nat) (query lo hi : Nat) : Nat → Nat
  | 0 => 0
  | fuel + 1 =>
    if lo < hi then
      let mid := lo + (hi - lo) / 2
      1 + if key mid < query then lowerReads key query (mid + 1) hi fuel
          else lowerReads key query lo mid fuel
    else 0

private def operationRangeReads (key : Nat → Nat) (query lo hi : Nat) : Nat → Nat
  | 0 => 0
  | fuel + 1 =>
    if lo < hi then
      let mid := lo + (hi - lo) / 2
      1 + if key mid = query then
            lowerReads key query lo mid fuel + lowerReads key (query + 1) (mid + 1) hi fuel
          else if key mid < query then operationRangeReads key query (mid + 1) hi fuel
          else operationRangeReads key query lo mid fuel
    else 0

/-- A nonempty search with fuel uses at least one fewer key read than the two
independent bounds. The common midpoint need only be read once before deciding
whether the searches diverge. -/
theorem operation_range_saves_key_reads (key : Nat → Nat) (query lo hi fuel : Nat) :
    operationRangeReads key query lo hi fuel + (if lo < hi ∧ 0 < fuel then 1 else 0) ≤
      lowerReads key query lo hi fuel + lowerReads key (query + 1) lo hi fuel := by
  induction fuel generalizing lo hi with
  | zero => simp [operationRangeReads, lowerReads]
  | succ fuel ih =>
    by_cases active : lo < hi
    · let mid := lo + (hi - lo) / 2
      by_cases same : key mid = query
      · dsimp only [mid] at same
        simp only [operationRangeReads, lowerReads, active, same, Nat.lt_irrefl,
          Nat.lt_succ_self, Nat.zero_lt_succ, and_self, ↓reduceIte]
        omega
      · by_cases below : key mid < query
        · have belowUpper : key mid < query + 1 := by omega
          have prior := ih (mid + 1) hi
          have saved := Nat.le_trans (Nat.le_add_right _ _) prior
          dsimp only [mid] at same below belowUpper saved
          simp only [operationRangeReads, lowerReads, active, same, below, belowUpper,
            Nat.zero_lt_succ, and_self, ↓reduceIte]
          omega
        · have notBelowUpper : ¬ key mid < query + 1 := by omega
          have prior := ih lo mid
          have saved := Nat.le_trans (Nat.le_add_right _ _) prior
          dsimp only [mid] at same below notBelowUpper saved
          simp only [operationRangeReads, lowerReads, active, same, below, notBelowUpper,
            Nat.zero_lt_succ, and_self, ↓reduceIte]
          omega
    · simp [operationRangeReads, lowerReads, active]

private theorem partition_point_unique (key : Nat → Nat) (n query a b : Nat)
    (ha : a ≤ n) (hb : b ≤ n)
    (left : ∀ i, i < n → (key i < query ↔ i < a))
    (right : ∀ i, i < n → (key i < query ↔ i < b)) : a = b := by
  rcases Nat.lt_trichotomy a b with ab | same | ba
  · have inside : a < n := by omega
    have impossible := (left a inside).mp ((right a inside).mpr ab)
    omega
  · exact same
  · have inside : b < n := by omega
    have impossible := (right b inside).mp ((left b inside).mpr ba)
    omega

private theorem operation_range_partition (key : Nat → Nat) (n query fuel : Nat)
    (ordered : Ordered key n) (lo hi : Nat)
    (bounds : lo ≤ hi ∧ hi ≤ n) (room : hi - lo < fuel)
    (prior : ∀ i, i < lo → key i < query)
    (suffix : ∀ i, hi ≤ i → i < n → query < key i) :
    let ends := operationRange key query lo hi fuel
    ends.1 ≤ n ∧ ends.2 ≤ n ∧
      ∀ i, i < n → (key i < query ↔ i < ends.1) ∧
        (key i < query + 1 ↔ i < ends.2) := by
  induction fuel generalizing lo hi with
  | zero => omega
  | succ fuel ih =>
    by_cases active : lo < hi
    · let mid := lo + (hi - lo) / 2
      have middle : lo ≤ mid ∧ mid < hi := by dsimp [mid]; omega
      by_cases same : key mid = query
      · have leftSuffix : ∀ i, mid ≤ i → i < n → query ≤ key i := by
          intro i h inside
          have le := ordered mid i h inside
          omega
        have rightPrefix : ∀ i, i < mid + 1 → key i < query + 1 := by
          intro i h
          have le := ordered i mid (by omega) (by omega)
          omega
        have left := lower_partition key n query fuel ordered lo mid
          (by omega) (by omega) prior leftSuffix
        have right := lower_partition key n (query + 1) fuel ordered (mid + 1) hi
          (by omega) (by omega) rightPrefix (by intro i h inside; exact suffix i h inside)
        dsimp only [mid] at same
        simp only [operationRange, active, same, ↓reduceIte]
        exact ⟨Nat.le_trans left.2.1 (by omega), Nat.le_trans right.2.1 bounds.2,
          fun i inside => ⟨left.2.2 i inside, right.2.2 i inside⟩⟩
      · by_cases below : key mid < query
        · have nextPrefix : ∀ i, i < mid + 1 → key i < query := by
            intro i h
            have le := ordered i mid (by omega) (by omega)
            omega
          dsimp only [mid] at same below
          simpa only [operationRange, active, same, below, ↓reduceIte] using
            ih (mid + 1) hi (by omega) (by omega) nextPrefix suffix
        · have rest : ∀ i, mid ≤ i → i < n → query < key i := by
            intro i h inside
            have le := ordered mid i h inside
            omega
          dsimp only [mid] at same below
          simpa only [operationRange, active, same, below, ↓reduceIte] using
            ih lo mid (by omega) (by omega) prior rest
    · simp only [operationRange, active, ↓reduceIte]
      refine ⟨by omega, by omega, ?_⟩
      intro i inside
      by_cases h : i < lo
      · have lt := prior i h
        simp [h, lt, show key i < query + 1 by omega]
      · have gt := suffix i (by omega) inside
        simp [h, show ¬key i < query by omega, show ¬key i < query + 1 by omega]

/-- Both endpoints of the new slot range equal the original bounds, including
when the key is absent or occurs more than once. -/
theorem operation_range_eq_two_bounds (key : Nat → Nat) (n query : Nat)
    (ordered : Ordered key n) :
    operationRange key query 0 n (n + 1) =
      (lower key query 0 n (n + 1), lower key (query + 1) 0 n (n + 1)) := by
  have ends := operation_range_partition key n query (n + 1) ordered 0 n
    (by omega) (by omega) (by intro i h; omega) (by intro i h inside; omega)
  have a := lower_exact key n query ordered
  have b := lower_exact key n (query + 1) ordered
  exact Prod.ext
    (partition_point_unique key n query _ _ ends.1 a.1
      (fun i inside => (ends.2.2 i inside).1) a.2)
    (partition_point_unique key n (query + 1) _ _ ends.2.1 b.1
      (fun i inside => (ends.2.2 i inside).2) b.2)

/-- Every matching key, including duplicates, is retained; no other key enters. -/
theorem candidate_range_exact (key : Nat → Nat) (n query i : Nat)
    (ordered : Ordered key n) (inside : i < n) :
    ((operationRange key query 0 n (n + 1)).1 ≤ i ∧
      i < (operationRange key query 0 n (n + 1)).2) ↔ key i = query := by
  rw [operation_range_eq_two_bounds key n query ordered]
  have left := (lower_exact key n query ordered).2 i inside
  have right := (lower_exact key n (query + 1) ordered).2 i inside
  constructor
  · intro range
    have notBefore : ¬key i < query := fun h => Nat.not_lt_of_ge range.1 (left.mp h)
    have beforeUpper := right.mpr range.2
    omega
  · intro same
    constructor
    · apply Nat.le_of_not_gt
      intro below
      have conflict := left.mpr below
      omega
    · exact right.mp (by omega)

/-- Narrowing candidates preserves any subsequent ownership/branch/roll check. -/
theorem live_candidates_exact (key : Nat → Nat) (n query i : Nat)
    (ordered : Ordered key n) (inside : i < n) (admitted : Prop) :
    ((operationRange key query 0 n (n + 1)).1 ≤ i ∧
      i < (operationRange key query 0 n (n + 1)).2 ∧ admitted) ↔
      key i = query ∧ admitted := by
  have exactRange := candidate_range_exact key n query i ordered inside
  constructor
  · rintro ⟨a, b, live⟩
    exact ⟨exactRange.mp ⟨a, b⟩, live⟩
  · rintro ⟨same, live⟩
    obtain ⟨a, b⟩ := exactRange.mpr same
    exact ⟨a, b, live⟩

/-- The immutable key binds both message fields, without depending on schema. -/
theorem message_key_exact (role label wantedRole wantedLabel : Nat)
    (labelBound : label < 256) (wantedBound : wantedLabel < 256) :
    role * 256 + label = wantedRole * 256 + wantedLabel ↔
      role = wantedRole ∧ label = wantedLabel := by
  constructor
  · intro same
    constructor <;> omega
  · rintro ⟨rfl, rfl⟩
    rfl

def operationKey (outbound : Bool) (role label : Nat) : Nat :=
  (if outbound then 65536 else 0) + role * 256 + label

/-- Direction, logical role and label have disjoint encodings in the existing
two-byte ordinal index. No new runtime state participates in lookup. -/
theorem operation_key_exact (outbound wantedOutbound : Bool)
    (role label wantedRole wantedLabel : Nat)
    (roleBound : role < 256) (wantedRoleBound : wantedRole < 256)
    (labelBound : label < 256) (wantedLabelBound : wantedLabel < 256) :
    operationKey outbound role label = operationKey wantedOutbound wantedRole wantedLabel ↔
      outbound = wantedOutbound ∧ role = wantedRole ∧ label = wantedLabel := by
  cases outbound <;> cases wantedOutbound <;> constructor
  · intro same
    exact ⟨rfl, (message_key_exact role label wantedRole wantedLabel labelBound wantedLabelBound).mp
      (by simpa [operationKey] using same)⟩
  · rintro ⟨_, rfl, rfl⟩
    rfl
  · intro same
    dsimp [operationKey] at same
    omega
  · rintro ⟨impossible, _, _⟩
    cases impossible
  · intro same
    dsimp [operationKey] at same
    omega
  · rintro ⟨impossible, _, _⟩
    cases impossible
  · intro same
    have fields : role * 256 + label = wantedRole * 256 + wantedLabel := by
      dsimp [operationKey] at same
      omega
    exact ⟨rfl, (message_key_exact role label wantedRole wantedLabel labelBound wantedLabelBound).mp fields⟩
  · rintro ⟨_, rfl, rfl⟩
    rfl

/-- Restrict a checked message-key interval by the source range already
owned by a fragment. The second search starts at the first bound. -/
def sourceSubrange (origin : Nat → Nat) (n start stop : Nat) : Nat × Nat :=
  let first := lower origin start 0 n (n + 1)
  (first, lower origin stop first n (n + 1))

private theorem lower_reads_logarithmic (key : Nat → Nat)
    (query lo hi fuel height : Nat) (width : hi - lo < 2 ^ height) :
    lowerReads key query lo hi fuel ≤ height := by
  induction height generalizing lo hi fuel with
  | zero =>
    simp only [Nat.pow_zero] at width
    have closed : ¬lo < hi := by omega
    cases fuel <;> simp [lowerReads, closed]
  | succ height ih =>
    cases fuel with
    | zero => simp [lowerReads]
    | succ fuel =>
      by_cases active : lo < hi
      · let mid := lo + (hi - lo) / 2
        have half : hi - lo < 2 ^ height * 2 := by
          simpa only [Nat.pow_succ] using width
        have leftWidth : mid - lo < 2 ^ height := by dsimp [mid]; omega
        have rightWidth : hi - (mid + 1) < 2 ^ height := by dsimp [mid]; omega
        have left := ih lo mid fuel leftWidth
        have right := ih (mid + 1) hi fuel rightWidth
        simp only [lowerReads, active, ↓reduceIte]
        change (1 + if key mid < query then lowerReads key query (mid + 1) hi fuel
                    else lowerReads key query lo mid fuel) ≤ height + 1
        split <;> omega
      · simp [lowerReads, active]

/-- Bounding both searches also bounds all source ordinal reads before the
selected interval is iterated. The second interval is contained in the first. -/
theorem source_subrange_reads_logarithmic (origin : Nat → Nat) (n start stop height : Nat)
    (width : n < 2 ^ height) :
    let first := lower origin start 0 n (n + 1)
    lowerReads origin start 0 n (n + 1) +
      lowerReads origin stop first n (n + 1) ≤ 2 * height := by
  dsimp
  have left := lower_reads_logarithmic origin start 0 n (n + 1) height (by omega)
  have right := lower_reads_logarithmic origin stop (lower origin start 0 n (n + 1)) n
    (n + 1) height (by omega)
  omega

theorem source_subrange_exact (origin : Nat → Nat) (n start stop i : Nat)
    (ordered : Ordered origin n) (bounds : start ≤ stop) (inside : i < n) :
    let slots := sourceSubrange origin n start stop
    (slots.1 ≤ i ∧ i < slots.2) ↔ (start ≤ origin i ∧ origin i < stop) := by
  let first := lower origin start 0 n (n + 1)
  have firstExact := lower_exact origin n start ordered
  have valid : first ≤ n := firstExact.1
  have leftPrefix : ∀ j, j < first → origin j < stop := by
    intro j before
    have begin := (firstExact.2 j (by omega)).mpr before
    omega
  have lastExact := lower_partition origin n stop (n + 1) ordered first n
    (by omega) (by omega) leftPrefix (by intro j past within; omega)
  have left := firstExact.2 i inside
  have right := lastExact.2.2 i inside
  change (first ≤ i ∧ i < lower origin stop first n (n + 1)) ↔
    (start ≤ origin i ∧ origin i < stop)
  omega

/-- Each fixed-key run is ordered by constructor-checked local step ordinals.
The checked projection places those steps in nondecreasing source order. -/
theorem checked_step_order_implies_source_order (effect steps : Nat → Nat)
    (rowCount slotCount : Nat) (checkedSource : Ordered effect rowCount)
    (checkedSlots : Ordered steps slotCount)
    (inRange : ∀ i, i < slotCount → steps i < rowCount) :
    Ordered (fun i => effect (steps i)) slotCount := by
  intro i j order bound
  exact checkedSource (steps i) (steps j) (checkedSlots i j order bound) (inRange j bound)

theorem source_restriction_preserves_exact_candidates (key origin : Nat → Nat)
    (n query i start stop : Nat) (ordered : Ordered key n) (inside : i < n) :
    ((operationRange key query 0 n (n + 1)).1 ≤ i ∧
      i < (operationRange key query 0 n (n + 1)).2 ∧ start ≤ origin i ∧ origin i < stop) ↔
      key i = query ∧ start ≤ origin i ∧ origin i < stop := by
  exact live_candidates_exact key n query i ordered inside _

/-- Elimination preserves both acceptance and a legitimate wait for another
view. Rust tests check both rejection conditions against full admission. -/
theorem completion_prefilter_preserves_admission
    (repeatable completed admitted otherViewPending : Bool)
    (disabled : repeatable = false → completed = true →
      admitted = false ∧ otherViewPending = false) :
    (((repeatable || !completed) && admitted),
      ((repeatable || !completed) && otherViewPending)) = (admitted, otherViewPending) := by
  cases repeatable <;> cases completed <;> simp_all

#print axioms lower_partition
#print axioms operation_range_eq_two_bounds
#print axioms operation_range_saves_key_reads
#print axioms candidate_range_exact
#print axioms live_candidates_exact
#print axioms message_key_exact
#print axioms operation_key_exact
#print axioms source_subrange_exact
#print axioms source_subrange_reads_logarithmic
#print axioms checked_step_order_implies_source_order
#print axioms source_restriction_preserves_exact_candidates
#print axioms completion_prefilter_preserves_admission

end Hibana.OperationIndex
