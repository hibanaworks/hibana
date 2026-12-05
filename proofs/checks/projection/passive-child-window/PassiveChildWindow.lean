import Std

namespace Hibana.PassiveChildWindow

/- The source helper's half-open binary lower-bound loop. Duplicate offsets
   are allowed; selecting only one equal-offset marker would be incorrect. -/
def Sorted (t : Nat → Nat) (n : Nat) : Prop :=
  ∀ i j, i ≤ j → j < n → t i ≤ t j

def LowerBound (t : Nat → Nat) (q n b : Nat) : Prop :=
  b ≤ n ∧ (∀ i, i < b → t i < q) ∧ (∀ i, b ≤ i → i < n → q ≤ t i)

def search (t : Nat → Nat) (q lo hi : Nat) : Nat → Nat
  | 0 => lo
  | fuel + 1 =>
      if lo < hi then
        let mid := lo + (hi - lo) / 2
        if t mid < q then search t q (mid + 1) hi fuel
        else search t q lo mid fuel
      else lo

theorem search_lower_bound (t : Nat → Nat) (q n fuel : Nat)
    (sorted : Sorted t n) (lo hi : Nat)
    (bounds : lo ≤ hi ∧ hi ≤ n) (room : hi - lo < fuel)
    (before : ∀ i, i < lo → t i < q)
    (after : ∀ i, hi ≤ i → i < n → q ≤ t i) :
    LowerBound t q n (search t q lo hi fuel) := by
  induction fuel generalizing lo hi with
  | zero => omega
  | succ fuel ih =>
      by_cases active : lo < hi
      · let mid := lo + (hi - lo) / 2
        have midbounds : lo ≤ mid ∧ mid < hi := by dsimp [mid]; omega
        by_cases right : t mid < q
        · have before' : ∀ i, i < mid + 1 → t i < q := by
            intro i hi'
            by_cases old : i < lo
            · exact before i old
            · have order := sorted i mid (by omega) (by omega)
              omega
          simpa [search, active, mid, right] using
            ih (mid + 1) hi (by omega) (by omega) before' after
        · have after' : ∀ i, mid ≤ i → i < n → q ≤ t i := by
            intro i hi' hin
            have order := sorted mid i hi' hin
            omega
          simpa [search, active, mid, right] using
            ih lo mid (by omega) (by omega) before after'
      · have same : hi = lo := by omega
        simpa [search, active, LowerBound, same] using
          And.intro (show lo ≤ n by omega) (And.intro before after)

theorem initial_search_lower_bound (t : Nat → Nat) (q n : Nat)
    (sorted : Sorted t n) :
    LowerBound t q n (search t q 0 n (n + 1)) := by
  exact search_lower_bound t q n (n + 1) sorted 0 n
    (by omega) (by omega) (by intro i hi; omega) (by intro i hi hin; omega)

theorem no_equal_marker_skipped (t : Nat → Nat) (q n b i : Nat)
    (bound : LowerBound t q n b) (same : t i = q) : b ≤ i := by
  by_cases h : b ≤ i
  · exact h
  · have bad := bound.2.1 i (by omega)
    omega

theorem first_greater_ends_equal_group (t : Nat → Nat) (q n j i : Nat)
    (sorted : Sorted t n) (greater : q < t j) (later : j ≤ i) (hin : i < n) :
    t i ≠ q := by
  have order := sorted j i later hin
  omega

/-- Every sorted sealed column induces two prefix predicates. A search over
arbitrary prefix boundaries therefore covers arbitrary column contents, even
when many rows have the same public contract or wire identity. -/
theorem sorted_column_queries_are_prefixes (t : Nat → Nat) (n key : Nat)
    (sorted : Sorted t n) :
    ∃ lower upper, lower ≤ upper ∧ upper ≤ n ∧
      ∀ i, i < n →
        (t i < key ↔ i < lower) ∧ (t i ≤ key ↔ i < upper) ∧
        (t i = key ↔ lower ≤ i ∧ i < upper) := by
  obtain ⟨loBound, loBefore, loAfter⟩ := initial_search_lower_bound t key n sorted
  obtain ⟨hiBound, hiBefore, hiAfter⟩ := initial_search_lower_bound t (key + 1) n sorted
  let lo := search t key 0 n (n + 1)
  let hi := search t (key + 1) 0 n (n + 1)
  change lo ≤ n at loBound
  change hi ≤ n at hiBound
  change ∀ i, i < lo → t i < key at loBefore
  change ∀ i, lo ≤ i → i < n → key ≤ t i at loAfter
  change ∀ i, i < hi → t i < key + 1 at hiBefore
  change ∀ i, hi ≤ i → i < n → key + 1 ≤ t i at hiAfter
  have order : lo ≤ hi := by
    apply Nat.le_of_not_gt
    intro h
    have := loBefore hi h
    have := hiAfter hi (Nat.le_refl _) (by omega)
    omega
  refine ⟨lo, hi, order, hiBound, ?_⟩
  intro i inside
  have below : t i < key ↔ i < lo := by
    constructor
    · intro h
      apply Nat.lt_of_not_ge
      intro later
      have := loAfter i later inside
      omega
    · exact loBefore i
  have atMost : t i ≤ key ↔ i < hi := by
    constructor
    · intro h
      apply Nat.lt_of_not_ge
      intro later
      have := hiAfter i later inside
      omega
    · intro h
      have := hiBefore i h
      omega
  exact ⟨below, atMost, by omega⟩

#print axioms sorted_column_queries_are_prefixes

/- Preserve the exact stable fold over candidates. The state and visit function
   are arbitrary, so this includes the source's outermost tie selection and an
   error/invalid state: no commutativity, uniqueness, or tree assumption is used. -/
def visitAt {α σ : Type} (offset : α → Nat) (q : Nat)
    (visit : σ → α → σ) (state : σ) (row : α) : σ :=
  if offset row = q then visit state row else state

theorem fold_skips_unmatched {α σ : Type} (offset : α → Nat) (q : Nat)
    (visit : σ → α → σ) (rows : List α) (state : σ)
    (unmatched : ∀ row ∈ rows, offset row ≠ q) :
    rows.foldl (visitAt offset q visit) state = state := by
  induction rows with
  | nil => rfl
  | cons row tail ih =>
      have head : offset row ≠ q := unmatched row (by simp)
      have rest : ∀ x ∈ tail, offset x ≠ q := by
        intro x hx
        exact unmatched x (by simp [hx])
      simpa [List.foldl, visitAt, head] using ih rest

theorem stable_window_exact {α σ : Type} (offset : α → Nat) (q : Nat)
    (visit : σ → α → σ) (pre window suffix : List α) (state : σ)
    (before : ∀ row ∈ pre, offset row < q)
    (after : ∀ row ∈ suffix, q < offset row) :
    (pre ++ window ++ suffix).foldl (visitAt offset q visit) state =
      window.foldl (visitAt offset q visit) state := by
  rw [List.foldl_append, List.foldl_append]
  rw [fold_skips_unmatched offset q visit pre state
    (by intro row hr; have h := before row hr; omega)]
  exact fold_skips_unmatched offset q visit suffix _
    (by intro row hr; have h := after row hr; omega)

-- Equal-offset ties must all survive; an empty or absent group also works.
example : search (fun i => i / 3) 2 0 12 13 = 6 := by decide
example : search (fun _ => 4) 4 0 8 9 = 0 := by decide
example : search (fun _ => 4) 5 0 8 9 = 8 := by decide
example : search id 0 0 0 1 = 0 := by decide

#print axioms initial_search_lower_bound
#print axioms no_equal_marker_skipped
#print axioms first_greater_ends_equal_group
#print axioms stable_window_exact

end Hibana.PassiveChildWindow

namespace Hibana.SelectorWindow
open PassiveChildWindow

def indexKey (width key source : Nat) : Nat := key * width + source

theorem packed_lt_iff (width key source wanted floor : Nat)
    (sourceBound : source < width) (floorBound : floor ≤ width) :
    indexKey width key source < indexKey width wanted floor ↔
      key < wanted ∨ key = wanted ∧ source < floor := by
  unfold indexKey
  constructor
  · intro small
    by_cases lower : key < wanted
    · exact Or.inl lower
    · by_cases same : key = wanted
      · subst key
        exact Or.inr ⟨rfl, by omega⟩
      · have upper : wanted + 1 ≤ key := by omega
        have adjacent := Nat.mul_le_mul_right width upper
        rw [Nat.add_mul, Nat.one_mul] at adjacent
        omega
  · rintro (lower | ⟨same, before⟩)
    · have upper : key + 1 ≤ wanted := by omega
      have adjacent := Nat.mul_le_mul_right width upper
      rw [Nat.add_mul, Nat.one_mul] at adjacent
      omega
    · subst key
      omega

/-- In a stable outbound-selector index, all entries with one selector and
    source event in a parallel arm form a single half-open range. -/
theorem source_arm_is_one_window
    (count width wanted start stop : Nat) (key source : Nat → Nat)
    (allSource : ∀ row < count, source row < width)
    (bounds : start ≤ stop ∧ stop ≤ width)
    (sorted : Sorted (fun row => indexKey width (key row) (source row)) count) :
    ∃ lo hi, lo ≤ hi ∧ hi ≤ count ∧
      ∀ row, row < count →
        (lo ≤ row ∧ row < hi ↔ key row = wanted ∧ start ≤ source row ∧ source row < stop) := by
  let t := fun row => indexKey width (key row) (source row)
  let lowKey := indexKey width wanted start
  let highKey := indexKey width wanted stop
  let lo := search t lowKey 0 count (count + 1)
  let hi := search t highKey 0 count (count + 1)
  obtain ⟨loCount, loBefore, loAfter⟩ := initial_search_lower_bound t lowKey count sorted
  obtain ⟨hiCount, hiBefore, hiAfter⟩ := initial_search_lower_bound t highKey count sorted
  change lo ≤ count at loCount
  change ∀ i, i < lo → t i < lowKey at loBefore
  change ∀ i, lo ≤ i → i < count → lowKey ≤ t i at loAfter
  change hi ≤ count at hiCount
  change ∀ i, i < hi → t i < highKey at hiBefore
  change ∀ i, hi ≤ i → i < count → highKey ≤ t i at hiAfter
  have keyOrder : lowKey ≤ highKey := by
    exact Nat.add_le_add_left bounds.1 (wanted * width)
  refine ⟨lo, hi, ?_, hiCount, ?_⟩
  · apply Nat.le_of_not_gt
    intro wrong
    have a := loBefore hi wrong
    have b := hiAfter hi (by omega) (by omega)
    omega
  · intro row inside
    have afterLow : lo ≤ row ↔ ¬ t row < lowKey := by
      constructor
      · intro after bad
        have enough := loAfter row after inside
        omega
      · intro enough
        exact Nat.le_of_not_gt (fun before => enough (loBefore row before))
    have beforeHigh : row < hi ↔ t row < highKey := by
      refine ⟨hiBefore row, ?_⟩
      intro before
      apply Nat.lt_of_not_ge
      intro after
      have tooFar := hiAfter row after inside
      omega
    rw [afterLow, beforeHigh]
    change (¬ indexKey width (key row) (source row) < indexKey width wanted start) ∧
      indexKey width (key row) (source row) < indexKey width wanted stop ↔ _
    rw [packed_lt_iff _ _ _ _ _ (allSource row inside) (Nat.le_trans bounds.1 bounds.2),
      packed_lt_iff _ _ _ _ _ (allSource row inside) bounds.2]
    omega

#print axioms packed_lt_iff
#print axioms source_arm_is_one_window

end Hibana.SelectorWindow
