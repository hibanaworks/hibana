import Std

namespace Hibana.ConstRadixIndex

/-- Each pass drains the stable buckets in increasing order. The histogram
    and scatter target are modeled separately below, not assumed correct. -/
def buckets (digit : Nat → Nat) : Nat → List Nat → List Nat
  | 0, _ => []
  | k+1, xs => buckets digit k xs ++ xs.filter (fun s => digit s == k)

theorem split_filter (digit : Nat → Nat) (k : Nat) (xs : List Nat) :
    ((xs.filter (fun x => digit x < k)) ++ xs.filter (fun x => digit x == k)).Perm
      (xs.filter (fun x => digit x < k+1)) := by
  induction xs with
  | nil => simp
  | cons x xs ih =>
    by_cases h : digit x < k
    · have hne : digit x ≠ k := by omega
      simp [h,hne,show digit x < k+1 by omega]
      exact ih
    · by_cases he : digit x = k
      · simp [he]
        exact List.perm_middle.trans (ih.cons x)
      · have hge : ¬ digit x < k+1 := by omega
        simpa [List.filter_cons,h,he,hge] using ih

theorem buckets_perm (digit : Nat → Nat) (k : Nat) (xs : List Nat) :
    (buckets digit k xs).Perm (xs.filter (fun x => digit x < k)) := by
  induction k with
  | zero => simp [buckets]
  | succ k ih =>
    exact (ih.append_right _).trans (split_filter digit k xs)

theorem pass_perm (digit : Nat → Nat) (k : Nat) (xs : List Nat)
    (bound : ∀ x ∈ xs, digit x < k) : (buckets digit k xs).Perm xs := by
  have h : xs.filter (fun x => digit x < k) = xs := List.filter_eq_self.mpr (by simpa using bound)
  simpa [h] using buckets_perm digit k xs

/-- Exact target of the Rust counting pass: prefix histogram plus prior
    occurrences in this bucket. Does not take the target or result as input. -/
def target (digit : Nat → Nat) (xs before : List Nat) (x : Nat) : Nat :=
  (xs.filter (fun s => digit s < digit x)).length +
  (before.filter (fun s => digit s == digit x)).length

theorem scatter_at (digit : Nat → Nat) (k : Nat) (before after : List Nat) (x : Nat)
    (h : digit x < k) :
    (buckets digit k (before ++ x :: after))[target digit (before ++ x :: after) before x]? = some x := by
  induction k with
  | zero => omega
  | succ k ih =>
    by_cases hk : digit x < k
    · rw [buckets, List.getElem?_append_left]
      · exact ih hk
      · exact (List.getElem?_eq_some_iff.mp (ih hk)).choose
    · have he : digit x = k := by omega
      have len := (buckets_perm digit k (before ++ x :: after)).length_eq
      rw [buckets,List.getElem?_append_right]
      · unfold target
        rw [he, ←len, Nat.add_sub_cancel_left, List.filter_append]
        simp only [List.filter_cons,he,beq_self_eq_true,if_true]
        rw [List.getElem?_append_right (by omega)]
        simp
      · simp [target,he,len]

/-- A pass is sorted by the newly exposed key; ties retain prior ordering. -/
def Ordered (key : Nat → Nat) (xs : List Nat) : Prop :=
  xs.Pairwise (fun a b => key a ≤ key b ∧ (key a = key b → a ≤ b))

theorem buckets_ordered (digit low : Nat → Nat) (radix k : Nat) (xs : List Nat)
    (h : Ordered low xs) (width : ∀ x ∈ xs, low x < radix) :
    Ordered (fun x => digit x * radix + low x) (buckets digit k xs) := by
  induction k with
  | zero => simp [Ordered,buckets]
  | succ k ih =>
    simp only [Ordered,buckets,List.pairwise_append]
    refine ⟨ih,?_,?_⟩
    · have hp := h.filter (fun x => digit x == k)
      apply List.Pairwise.imp_of_mem (R := fun a b => low a ≤ low b ∧ (low a = low b → a ≤ b)) _ hp
      intro a b ha hb hab
      have ha' := (List.mem_filter.mp ha).2
      have hb' := (List.mem_filter.mp hb).2
      simp at ha' hb'
      rw [ha',hb']
      exact ⟨by omega,fun he => hab.2 (by omega)⟩
    · intro a ha b hb
      have ha' := (List.mem_filter.mp ((buckets_perm digit k xs).mem_iff.mp ha))
      have hb' := List.mem_filter.mp hb
      simp at ha' hb'
      have wa := width a ha'.1
      have wb := width b hb'.1
      have hm : (digit a + 1) * radix ≤ k * radix := Nat.mul_le_mul_right _ (by omega)
      rw [Nat.add_mul] at hm
      rw [hb'.2]
      exact ⟨by omega,by omega⟩

/-- Fixed byte passes correspond to the only two call sites (16,17 bits). -/
def low8 (key : Nat → Nat) (x : Nat) : Nat := key x % 256
def high8 (key : Nat → Nat) (x : Nat) : Nat := key x / 256 % 256
def top1 (key : Nat → Nat) (x : Nat) : Nat := key x / 65536 % 2

def sort16 (key : Nat → Nat) (xs : List Nat) : List Nat :=
  buckets (high8 key) 256 (buckets (low8 key) 256 xs)
def sort17 (key : Nat → Nat) (xs : List Nat) : List Nat :=
  buckets (top1 key) 2 (sort16 key xs)

theorem sort16_perm (key : Nat → Nat) (xs : List Nat) : (sort16 key xs).Perm xs := by
  exact (pass_perm _ _ _ (fun x _ => Nat.mod_lt _ (by decide))).trans
    (pass_perm _ _ _ (fun x _ => Nat.mod_lt _ (by decide)))
theorem sort17_perm (key : Nat → Nat) (xs : List Nat) : (sort17 key xs).Perm xs := by
  exact (pass_perm _ _ _ (fun x _ => Nat.mod_lt _ (by decide))).trans (sort16_perm key xs)

theorem low16_eq (n : Nat) : n / 256 % 256 * 256 + n % 256 = n % 65536 := by omega
theorem low17_eq (n : Nat) : n / 65536 % 2 * 65536 + n % 65536 = n % 131072 := by omega

theorem sort16_ordered (key : Nat → Nat) (xs : List Nat)
    (h : xs.Pairwise (· ≤ ·)) : Ordered (fun x => key x % 65536) (sort16 key xs) := by
  have h0 : Ordered (fun _ => 0) xs := h.imp (fun h => ⟨Nat.le_refl 0,fun _ => h⟩)
  have h1 := buckets_ordered (low8 key) (fun _ => 0) 1 256 xs h0 (by simp)
  simp only [Nat.mul_one,Nat.add_zero] at h1
  have h2 := buckets_ordered (high8 key) (low8 key) 256 256 _ h1 (fun _ _ => Nat.mod_lt _ (by decide))
  simpa only [high8,low8,low16_eq,sort16] using h2
theorem sort17_ordered (key : Nat → Nat) (xs : List Nat)
    (h : xs.Pairwise (· ≤ ·)) : Ordered (fun x => key x % 131072) (sort17 key xs) := by
  have h2 := sort16_ordered key xs h
  have h3 := buckets_ordered (top1 key) (fun x => key x % 65536) 65536 2 _ h2 (fun _ _ => Nat.mod_lt _ (by decide))
  simpa only [top1,low17_eq,sort17] using h3

/-- The histogram's exclusive prefix sum counts exactly the lower buckets. -/
def histogramPrefix (digit : Nat → Nat) (xs : List Nat) : Nat → Nat
  | 0 => 0
  | k+1 => histogramPrefix digit xs k + (xs.filter (fun x => digit x == k)).length

theorem histogram_prefix_exact (digit : Nat → Nat) (xs : List Nat) (k : Nat) :
    histogramPrefix digit xs k = (xs.filter (fun x => digit x < k)).length := by
  induction k with
  | zero =>
    have hf : xs.filter (fun x => digit x < 0) = [] := List.filter_eq_nil_iff.mpr (by simp)
    rw [histogramPrefix,hf]; rfl
  | succ k ih =>
    rw [histogramPrefix,ih,← List.length_append]
    exact (split_filter digit k xs).length_eq

/-- After processing any prefix, the incremented scatter cursor for a bucket
    equals its exclusive start plus the count already visited. -/
def advancePositions (digit : Nat → Nat) (positions : Nat → Nat) : List Nat → Nat → Nat
  | [], b => positions b
  | x::xs, b => advancePositions digit (fun i => positions i + if digit x = i then 1 else 0) xs b

theorem advance_positions_exact (digit : Nat → Nat) (positions : Nat → Nat) (xs : List Nat) (b : Nat) :
    advancePositions digit positions xs b = positions b + (xs.filter (fun x => digit x == b)).length := by
  induction xs generalizing positions with
  | nil => simp [advancePositions]
  | cons x xs ih =>
    rw [advancePositions,ih]
    by_cases h : digit x = b <;> simp [h] <;> omega

theorem native_target_exact (digit : Nat → Nat) (xs before : List Nat) (x : Nat) :
    advancePositions digit (histogramPrefix digit xs) before (digit x) = target digit xs before x := by
  rw [advance_positions_exact,histogram_prefix_exact,target]

theorem scatter_target_bound (digit : Nat → Nat) (k : Nat) (before after : List Nat) (x : Nat)
    (h : digit x < k) : target digit (before ++ x :: after) before x < (before ++ x :: after).length := by
  have hi := (List.getElem?_eq_some_iff.mp (scatter_at digit k before after x h)).choose
  have hl := (buckets_perm digit k (before ++ x :: after)).length_eq
  have hb := List.length_filter_le (fun x => digit x < k) (before ++ x :: after)
  omega

theorem split_storage_bounds (e len i : Nat) (h : i < len) (cap : len ≤ 2*e) :
    e > 0 ∧ i/e < 2 ∧ i%e < e := by
  have he : e > 0 := by omega
  exact ⟨he,(Nat.div_lt_iff_lt_mul he).mpr (by omega),Nat.mod_lt _ he⟩

/-- The initially ascending ordinals are a permutation after either radix
    sort, strictly sorted by the full (key, ordinal) pair. -/
def Strict (key : Nat → Nat) (xs : List Nat) : Prop :=
  xs.Pairwise (fun a b => key a < key b ∨ (key a = key b ∧ a < b))

theorem ordered_strict (key : Nat → Nat) (xs : List Nat) (h : Ordered key xs) (nd : xs.Nodup) : Strict key xs := by
  apply h.imp₂ (fun a b hab hn => ?_) (List.nodup_iff_pairwise_ne.mp nd)
  by_cases he : key a = key b
  · exact Or.inr ⟨he,by have := hab.2 he; omega⟩
  · exact Or.inl (by have := hab.1; omega)

theorem full_key_order (key : Nat → Nat) (xs : List Nat) (width : Nat)
    (h : Ordered (fun x => key x % width) xs) (cap : ∀ x ∈ xs, key x < width) : Ordered key xs := by
  apply h.imp_of_mem
  intro a b ha hb hab
  simpa [Nat.mod_eq_of_lt (cap a ha),Nat.mod_eq_of_lt (cap b hb)] using hab

theorem operation_index_exact (key : Nat → Nat) (len : Nat) (cap : ∀ x < len, key x < 131072) :
    (sort17 key (List.range len)).Perm (List.range len) ∧ Strict key (sort17 key (List.range len)) := by
  have p := sort17_perm key (List.range len)
  refine ⟨p, ordered_strict _ _ (full_key_order _ _ 131072 (sort17_ordered _ _ List.pairwise_le_range) ?_) (p.nodup_iff.mpr List.nodup_range)⟩
  intro x hx
  exact cap x (List.mem_range.mp (p.mem_iff.mp hx))

theorem view_index_exact (key : Nat → Nat) (len : Nat) (cap : ∀ x < len, key x < 65536) :
    (sort16 key (List.range len)).Perm (List.range len) ∧ Strict key (sort16 key (List.range len)) := by
  have p := sort16_perm key (List.range len)
  refine ⟨p, ordered_strict _ _ (full_key_order _ _ 65536 (sort16_ordered _ _ List.pairwise_le_range) ?_) (p.nodup_iff.mpr List.nodup_range)⟩
  intro x hx
  exact cap x (List.mem_range.mp (p.mem_iff.mp hx))

/-- Rust's early exit for an empty or singleton list is observationally equal
    to the corresponding sorted permutation. -/
theorem short_perm_eq (xs ys : List Nat) (p : xs.Perm ys) (h : ys.length < 2) : xs = ys := by
  have l := p.length_eq
  cases ys with
  | nil => cases xs <;> simp_all
  | cons y ys =>
    cases ys with
    | cons z zs => simp at h; omega
    | nil =>
      cases xs with
      | nil => simp at l
      | cons x xs =>
        cases xs with
        | cons z zs => simp at l
        | nil => have m := p.mem_iff.mp (show x ∈ [x] by simp); simpa using m

/-- Scratch writes in Rust's input-slot order. The rank formula is the
    proved exclusive histogram + incremented cursor, not a sorting oracle. -/
def scatterWrites (digit : Nat → Nat) (xs : List Nat) (before : List Nat) : List Nat → List (Nat × Nat)
  | [] => []
  | x::rest => (target digit xs before x,x) :: scatterWrites digit xs (before ++ [x]) rest

def applyScatter (scratch : List Nat) : List (Nat × Nat) → List Nat
  | [] => scratch
  | (i,x)::rest => applyScatter (scratch.set i x) rest

theorem scatter_length (scratch : List Nat) (ws : List (Nat × Nat)) :
    (applyScatter scratch ws).length = scratch.length := by
  induction ws generalizing scratch with
  | nil => rfl
  | cons w ws ih => rcases w with ⟨i,x⟩; simp [applyScatter,ih]

theorem writes_correct (digit : Nat → Nat) (k : Nat) (xs before rest : List Nat)
    (split : before ++ rest = xs) (cap : ∀ x ∈ xs, digit x < k) :
    ∀ w ∈ scatterWrites digit xs before rest, (buckets digit k xs)[w.1]? = some w.2 := by
  induction rest generalizing before with
  | nil => simp [scatterWrites]
  | cons x rest ih =>
    intro w hw
    simp only [scatterWrites,List.mem_cons] at hw
    rcases hw with rfl|hw
    · have hx : x ∈ xs := by rw [←split]; simp
      simpa only [←split] using scatter_at digit k before rest x (cap x hx)
    · exact ih (before ++ [x]) (by simpa [List.append_assoc] using split) w hw

theorem writes_contains (digit : Nat → Nat) (xs before pre suffix : List Nat) (x : Nat) :
    (target digit xs (before ++ pre) x,x) ∈ scatterWrites digit xs before (pre ++ x :: suffix) := by
  induction pre generalizing before with
  | nil => simp [scatterWrites]
  | cons y ys ih =>
    simp only [List.cons_append,scatterWrites,List.mem_cons]
    exact Or.inr (by simpa [List.append_assoc] using ih (before ++ [y]))

theorem preserve_scatter (scratch spec : List Nat) (ws : List (Nat × Nat))
    (len : scratch.length = spec.length) (correct : ∀ w ∈ ws, spec[w.1]? = some w.2)
    (i v : Nat) (hs : spec[i]? = some v) (initial : scratch[i]? = some v) :
    (applyScatter scratch ws)[i]? = some v := by
  induction ws generalizing scratch with
  | nil => exact initial
  | cons w ws ih =>
    rcases w with ⟨j,x⟩
    apply ih _ (by simp [len]) (fun w hw => correct w (by simp [hw]))
    by_cases h : j = i
    · subst j
      have eq := correct (i,x) (by simp)
      simp [hs] at eq
      have hi := (List.getElem?_eq_some_iff.mp hs).choose
      rw [List.getElem?_set_self (by omega),eq]
    · rwa [List.getElem?_set_ne h]

theorem scatter_written (scratch spec : List Nat) (ws : List (Nat × Nat))
    (len : scratch.length = spec.length) (correct : ∀ w ∈ ws, spec[w.1]? = some w.2)
    (i v : Nat) (mem : (i,v) ∈ ws) : (applyScatter scratch ws)[i]? = some v := by
  induction ws generalizing scratch with
  | nil => simp at mem
  | cons w ws ih =>
    rcases w with ⟨j,x⟩
    simp only [List.mem_cons] at mem
    rcases mem with he|hm
    · cases he
      have h := correct (i,v) (by simp)
      have hi := (List.getElem?_eq_some_iff.mp h).choose
      exact preserve_scatter (scratch.set i v) spec ws (by simp [len])
        (fun w hw => correct w (by simp [hw])) i v h (List.getElem?_set_self (by omega))
    · exact ih _ (by simp [len]) (fun w hw => correct w (by simp [hw])) hm

theorem unique_position (xs : List Nat) (nd : xs.Nodup) (i j x : Nat)
    (hi : xs[i]? = some x) (hj : xs[j]? = some x) : i = j := by
  obtain ⟨hi,ei⟩ := List.getElem?_eq_some_iff.mp hi
  obtain ⟨hj,ej⟩ := List.getElem?_eq_some_iff.mp hj
  have pw := List.pairwise_iff_getElem.mp (List.nodup_iff_pairwise_ne.mp nd)
  by_cases h : i < j
  · exact False.elim (pw i j hi hj h (ei.trans ej.symm))
  · by_cases h' : j < i
    · exact False.elim (pw j i hj hi h' (ej.trans ei.symm))
    · omega

/-- Full scatter/copy-back, for any permutation of distinct initialized
    ordinals and any legal bucket count. The scratch can contain arbitrary
    previous values: every active slot is written. -/
theorem scatter_equals_buckets (digit : Nat → Nat) (k : Nat) (xs scratch : List Nat)
    (len : scratch.length = xs.length) (nd : xs.Nodup) (cap : ∀ x ∈ xs, digit x < k) :
    applyScatter scratch (scatterWrites digit xs [] xs) = buckets digit k xs := by
  have p := pass_perm digit k xs cap
  have hl := p.length_eq
  have ns := p.nodup_iff.mpr nd
  have correct := writes_correct digit k xs [] xs (by simp) cap
  apply List.ext_getElem?
  intro i
  by_cases hi : i < (buckets digit k xs).length
  · let x := (buckets digit k xs)[i]
    have he : (buckets digit k xs)[i]? = some x := List.getElem?_eq_getElem hi
    have hx : x ∈ xs := p.mem_iff.mp (List.getElem_mem hi)
    obtain ⟨before,after,eq⟩ := List.append_of_mem hx
    have hm : (target digit xs before x,x) ∈ scatterWrites digit xs [] xs := by
      rw [eq]
      simpa using writes_contains digit (before ++ x :: after) [] before after x
    have ht := correct _ hm
    have equal := unique_position _ ns _ _ x ht he
    change target digit xs before x = i at equal
    rw [equal] at hm
    rw [he]
    exact scatter_written _ _ _ (by omega) correct i x hm
  · rw [List.getElem?_eq_none (by rw [scatter_length]; omega),List.getElem?_eq_none (by omega)]

/-- Explicit histogram/scatter/copy-back pass (active prefix only). -/
def scatterPass (digit : Nat → Nat) (xs : List Nat) : List Nat :=
  applyScatter (List.replicate xs.length 0) (scatterWrites digit xs [] xs)

theorem scatter_pass_exact (digit : Nat → Nat) (k : Nat) (xs : List Nat)
    (nd : xs.Nodup) (cap : ∀ x ∈ xs, digit x < k) : scatterPass digit xs = buckets digit k xs := by
  exact scatter_equals_buckets digit k xs _ (by simp) nd cap


/-- The actual shift-and-mask expression in the two call sites. -/
theorem native_digit8 (x shift : Nat) : (x >>> shift) &&& 255 = x / 2^shift % 256 := by
  rw [Nat.shiftRight_eq_div_pow, show (255 : Nat) = 2^8-1 by decide, Nat.and_two_pow_sub_one_eq_mod]

theorem native_digit1 (x shift : Nat) : (x >>> shift) &&& 1 = x / 2^shift % 2 := by
  rw [Nat.shiftRight_eq_div_pow, show (1 : Nat) = 2^1-1 by decide, Nat.and_two_pow_sub_one_eq_mod]

def scatterSort16 (key : Nat → Nat) (xs : List Nat) : List Nat :=
  if xs.length < 2 then xs else scatterPass (high8 key) (scatterPass (low8 key) xs)

def scatterSort17 (key : Nat → Nat) (xs : List Nat) : List Nat :=
  if xs.length < 2 then xs else scatterPass (top1 key) (scatterSort16 key xs)

theorem scatter_sort16_exact (key : Nat → Nat) (xs : List Nat) (nd : xs.Nodup) :
    scatterSort16 key xs = sort16 key xs := by
  unfold scatterSort16
  split
  · exact (short_perm_eq _ _ (sort16_perm key xs) (by assumption)).symm
  · rw [scatter_pass_exact (low8 key) 256 xs nd (fun _ _ => Nat.mod_lt _ (by decide))]
    exact scatter_pass_exact _ 256 _ ((pass_perm _ 256 _ (fun _ _ => Nat.mod_lt _ (by decide))).nodup_iff.mpr nd) (fun _ _ => Nat.mod_lt _ (by decide))

theorem scatter_sort17_exact (key : Nat → Nat) (xs : List Nat) (nd : xs.Nodup) :
    scatterSort17 key xs = sort17 key xs := by
  unfold scatterSort17
  split
  · exact (short_perm_eq _ _ (sort17_perm key xs) (by assumption)).symm
  · rw [scatter_sort16_exact key xs nd]
    exact scatter_pass_exact _ 2 _ ((sort16_perm key xs).nodup_iff.mpr nd) (fun _ _ => Nat.mod_lt _ (by decide))

end Hibana.ConstRadixIndex

namespace Hibana.ConstRadixIndex

-- RoleImageBytes::emit writes the sorted local row ordinals as little-endian
-- u16s. RoleImageRef reads them relative to the following route-index column.
private def writeOrdinal (bytes : List Nat) (offset ordinal : Nat) : List Nat :=
  (bytes.set offset (ordinal % 256)).set (offset + 1) (ordinal / 256 % 256)

private def readOrdinal (bytes : List Nat) (offset : Nat) : Option Nat := do
  let low ← bytes[offset]?
  let high ← bytes[offset + 1]?
  pure (low + high * 256)

private theorem read_written_ordinal (bytes : List Nat) (offset ordinal : Nat)
    (fits : offset + 1 < bytes.length) (word : ordinal < 65536) :
    readOrdinal (writeOrdinal bytes offset ordinal) offset = some ordinal := by
  have different : offset ≠ offset + 1 := by omega
  have lowFits : offset < bytes.length := by omega
  have highFits : offset + 1 < (bytes.set offset (ordinal % 256)).length := by
    simpa using fits
  unfold writeOrdinal readOrdinal
  rw [List.getElem?_set_ne different.symm, List.getElem?_set_self lowFits,
      List.getElem?_set_self highFits]
  change some (ordinal % 256 + (ordinal / 256 % 256) * 256) = some ordinal
  rw [Nat.mod_eq_of_lt (show ordinal / 256 < 256 by omega)]
  congr 1
  omega

private theorem read_set_of_disjoint (bytes : List Nat) (offset addr byte : Nat)
    (low : offset ≠ addr) (high : offset + 1 ≠ addr) :
    readOrdinal (bytes.set addr byte) offset = readOrdinal bytes offset := by
  simp only [readOrdinal, List.getElem?_set_ne low.symm, List.getElem?_set_ne high.symm]

private def writeOrdinals (bytes : List Nat) (offset : Nat) : List Nat → List Nat
  | [] => bytes
  | ordinal :: rest => writeOrdinals (writeOrdinal bytes offset ordinal) (offset + 2) rest

private theorem write_ordinals_preserve_prior
    (bytes : List Nat) (start offset : Nat) (ordinals : List Nat) (prior : offset + 1 < start) :
    readOrdinal (writeOrdinals bytes start ordinals) offset = readOrdinal bytes offset := by
  induction ordinals generalizing bytes start with
  | nil => rfl
  | cons ordinal rest ih =>
      rw [writeOrdinals, ih _ _ (by omega)]
      unfold writeOrdinal
      rw [read_set_of_disjoint _ _ _ _ (by omega) (by omega),
        read_set_of_disjoint _ _ _ _ (by omega) (by omega)]

private theorem read_ordinals (bytes : List Nat) (start : Nat) (ordinals : List Nat)
    (fit : start + 2 * ordinals.length ≤ bytes.length)
    (words : ∀ x ∈ ordinals, x < 65536) (slot : Nat) (inRange : slot < ordinals.length) :
    readOrdinal (writeOrdinals bytes start ordinals) (start + 2 * slot) = ordinals[slot]? := by
  induction ordinals generalizing bytes start slot with
  | nil => simp at inRange
  | cons ordinal rest ih =>
      simp only [List.length_cons] at fit inRange
      cases slot with
      | zero =>
          simp only [Nat.mul_zero, Nat.add_zero, List.getElem?_cons_zero, writeOrdinals]
          rw [write_ordinals_preserve_prior _ _ _ _ (by omega)]
          exact read_written_ordinal _ _ _ (by omega) (words _ (by simp))
      | succ slot =>
          have addr : start + 2 * (slot + 1) = start + 2 + 2 * slot := by omega
          rw [addr, writeOrdinals, List.getElem?_cons_succ]
          apply ih
          · simpa [writeOrdinal] using (show start + 2 + 2 * rest.length ≤ bytes.length by omega)
          · intro x hx
            exact words x (by simp [hx])
          · omega

private theorem read_after_suffix_writes (bytes : List Nat) (offset suffixBase : Nat)
    (writes : List (Nat × Nat)) (prior : offset + 1 < suffixBase)
    (suffix : ∀ w ∈ writes, suffixBase ≤ w.1) :
    readOrdinal (writes.foldl (fun image w => image.set w.1 w.2) bytes) offset =
      readOrdinal bytes offset := by
  induction writes generalizing bytes with
  | nil => rfl
  | cons write rest ih =>
      have afterWord := suffix write (by simp)
      rw [List.foldl_cons, ih _ (fun w hw => suffix w (by simp [hw]))]
      exact read_set_of_disjoint _ _ _ _ (by omega) (by omega)

/-- The writer and the route-relative accessor use the same byte addresses.
    Reading after the route index and topology writes returns the exact sorted
    permutation, including stable local-row order for equal message keys. -/
theorem packed_operation_index_exact
    (key : Nat → Nat) (count start routeBase : Nat) (bytes : List Nat)
    (laterWrites : List (Nat × Nat)) (adjacent : routeBase = start + 2 * count)
    (fit : routeBase ≤ bytes.length) (wordOrdinals : count ≤ 65536)
    (keysFit : ∀ row < count, key row < 131072)
    (suffix : ∀ w ∈ laterWrites, routeBase ≤ w.1) :
    let ordinals := scatterSort17 key (List.range count)
    let image := laterWrites.foldl (fun image w => image.set w.1 w.2)
      (writeOrdinals bytes start ordinals)
    ordinals.Perm (List.range count) ∧ Strict key ordinals ∧
      ∀ slot < count,
        readOrdinal image (routeBase - 2 * count + 2 * slot) = ordinals[slot]? := by
  simp only [scatter_sort17_exact key _ List.nodup_range]
  obtain ⟨perm, sorted⟩ := operation_index_exact key count keysFit
  have size : (sort17 key (List.range count)).length = count := by
    simpa using perm.length_eq
  refine ⟨perm, sorted, ?_⟩
  intro slot inRange
  have addr : routeBase - 2 * count + 2 * slot = start + 2 * slot := by omega
  rw [addr, read_after_suffix_writes _ _ _ _ (by omega) suffix]
  apply read_ordinals
  · omega
  · intro x hx
    have below := List.mem_range.mp (perm.mem_iff.mp hx)
    omega
  · omega

end Hibana.ConstRadixIndex

namespace Hibana.ConstRadixIndex

private def selectorByte (key : Nat → Nat) (digit row : Nat) : Nat :=
  key row / 256 ^ digit % 256

/-- Every addition to the histogram is in the same bucket. Stable scatter
    leaves the input slots in exactly their original order. -/
theorem constant_bucket_pass (digit : Nat → Nat) (xs : List Nat) (value : Nat)
    (same : ∀ x ∈ xs, digit x = value) (capacity : Nat) (fits : value < capacity) :
    buckets digit capacity xs = xs := by
  have selected (i : Nat) :
      xs.filter (fun x => digit x == i) = if value = i then xs else [] := by
    induction xs with
    | nil => simp
    | cons row rest ih =>
      have head : digit row = value := same row (by simp)
      have tail : ∀ x ∈ rest, digit x = value := fun x hx => same x (by simp [hx])
      simp only [List.filter_cons, head, ih tail]
      by_cases equal : value = i <;> simp [equal]
  have atSize (size : Nat) : buckets digit size xs = if value < size then xs else [] := by
    induction size with
    | zero => simp [buckets]
    | succ size ih =>
      rw [buckets, ih, selected]
      by_cases lower : value < size
      · simp [lower, Nat.ne_of_lt lower, Nat.lt_succ_of_lt lower]
      · by_cases equal : value = size
        · simp [equal]
        · have beyond : ¬ value < size + 1 := by omega
          simp [lower, equal, beyond]
  simpa [fits] using atSize capacity

private def selectorDifferences (key : Nat → Nat) (pivot : Nat) : List Nat → Nat
  | [] => 0
  | row :: rest => (key row ^^^ pivot) ||| selectorDifferences key pivot rest

private theorem zero_or_parts (a b : Nat) (h : a ||| b = 0) : a = 0 ∧ b = 0 := by
  have atBit (i : Nat) := congrArg (fun word : Nat => word.testBit i) h
  simp only [Nat.testBit_or, Nat.zero_testBit, Bool.or_eq_false_iff] at atBit
  exact ⟨Nat.eq_of_testBit_eq (fun i => by simpa using (atBit i).1),
    Nat.eq_of_testBit_eq (fun i => by simpa using (atBit i).2)⟩

private theorem zero_difference_means_constant
    (key : Nat → Nat) (pivot shift : Nat) (xs : List Nat)
    (unchanged : selectorDifferences key pivot xs / 2 ^ shift % 256 = 0) :
    ∀ row ∈ xs, key row / 2 ^ shift % 256 = pivot / 2 ^ shift % 256 := by
  induction xs with
  | nil => simp
  | cons head rest ih =>
    rw [selectorDifferences, Nat.or_div_two_pow,
      show (256 : Nat) = 2 ^ 8 by decide, Nat.or_mod_two_pow,
      Nat.xor_div_two_pow, Nat.xor_mod_two_pow] at unchanged
    obtain ⟨same, tail⟩ := zero_or_parts _ _ unchanged
    intro row member
    rcases List.mem_cons.mp member with rfl | inRest
    · have cleared := congrArg (fun word => word ^^^ (pivot / 2 ^ shift % 256)) same
      simpa [Nat.xor_assoc] using cleared
    · exact ih tail row inRest

/-- The Rust change mask can skip an entire byte without changing the
    permutation or the order of equal keys. -/
theorem skip_unchanged_selector_byte (key : Nat → Nat) (pivot n : Nat) (xs : List Nat)
    (unchanged : (selectorDifferences key pivot xs >>> (8 * n)) &&& 255 = 0) :
    buckets (selectorByte key n) 256 xs = xs := by
  rw [native_digit8] at unchanged
  have same := zero_difference_means_constant key pivot (8 * n) xs unchanged
  apply constant_bucket_pass (value := pivot / 256 ^ n % 256)
  · intro row member
    simpa [selectorByte, Nat.pow_mul] using same row member
  · exact Nat.mod_lt _ (by decide)

private def selectorBytes (key : Nat → Nat) (xs : List Nat) : Nat → List Nat
  | 0 => xs
  | n + 1 => buckets (selectorByte key n) 256 (selectorBytes key xs n)

theorem selector_bytes_preserve_occurrences (key : Nat → Nat) (xs : List Nat) (n : Nat) :
    (selectorBytes key xs n).Perm xs := by
  induction n with
  | zero => exact List.Perm.refl xs
  | succ n ih =>
    exact (pass_perm _ _ _ (fun _ _ => Nat.mod_lt _ (by decide))).trans ih

theorem selector_bytes_retain_source_ties (key : Nat → Nat) (xs : List Nat) (n : Nat)
    (initial : xs.Pairwise (· ≤ ·)) :
    Ordered (fun row => key row % 256 ^ n) (selectorBytes key xs n) := by
  induction n with
  | zero =>
    unfold selectorBytes Ordered
    exact initial.imp (fun h => by simpa only [Nat.pow_zero, Nat.mod_one, Nat.le_refl, true_and, true_implies] using h)
  | succ n ih =>
    have pass := buckets_ordered (selectorByte key n) (fun row => key row % 256 ^ n)
      (256 ^ n) 256 (selectorBytes key xs n) ih
      (fun _ _ => Nat.mod_lt _ (Nat.pow_pos (by decide)))
    change Ordered (fun row => key row % 256 ^ (n + 1))
      (buckets (selectorByte key n) 256 (selectorBytes key xs n))
    have composed : (fun row => key row % 256 ^ (n + 1)) =
        (fun row => selectorByte key n row * 256 ^ n + key row % 256 ^ n) := by
      funext row
      rw [Nat.pow_succ, Nat.mod_mul]
      unfold selectorByte
      ac_rfl
    rw [composed]
    exact pass

#print axioms skip_unchanged_selector_byte
#print axioms constant_bucket_pass
#print axioms selector_bytes_preserve_occurrences
#print axioms selector_bytes_retain_source_ties

end Hibana.ConstRadixIndex
