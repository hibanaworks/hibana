import FreeGaps

namespace Hibana.ParkedBytes

theorem widen_ceiling {lo hi outer rs} (ok : Layout lo hi rs) (larger : hi ≤ outer) :
    Layout lo outer rs := by
  cases ok with
  | empty h => exact Layout.empty (Nat.le_trans h larger)
  | push width upper below => exact Layout.push width (Nat.le_trans upper larger) below

theorem insert_into_gap {lo hi rs} (ok : Layout lo hi rs) {gap p : Span}
    (member : gap ∈ gaps lo hi rs) (low : gap.low ≤ p.low)
    (width : p.low < p.high) (high : p.high ≤ gap.high) :
    ∃ more, Layout lo hi more ∧ more.Perm (p :: rs) := by
  induction ok with
  | @empty ceiling span =>
    have same : gap = ⟨lo,ceiling⟩ := by simpa [gaps] using member
    subst gap
    exact ⟨[p],Layout.push width high (Layout.empty low),List.Perm.refl _⟩
  | @push hi r rs rwidth upper below ih =>
    rcases List.mem_cons.mp member with eq | tail
    · subst gap
      refine ⟨p :: r :: rs,Layout.push width high (Layout.push rwidth low below),List.Perm.refl _⟩
    · obtain ⟨more,layout,perm⟩ := ih tail
      refine ⟨r :: more,Layout.push rwidth upper layout,?_⟩
      exact (List.Perm.cons r perm).trans (List.Perm.swap p r rs)

def insertSorted (p : Span) : List Span → List Span
  | [] => [p]
  | r :: rest => if r.high ≤ p.low then p :: r :: rest else r :: insertSorted p rest

theorem sorted_insertion {lo hi rs} (ok : Layout lo hi rs) {gap p : Span}
    (member : gap ∈ gaps lo hi rs) (low : gap.low ≤ p.low)
    (width : p.low < p.high) (high : p.high ≤ gap.high) :
    Layout lo hi (insertSorted p rs) := by
  induction ok with
  | @empty ceiling span =>
    have same : gap = ⟨lo,ceiling⟩ := by simpa [gaps] using member
    subst gap
    exact Layout.push width high (Layout.empty low)
  | @push hi r rs rwidth upper below ih =>
    rcases List.mem_cons.mp member with eq | tail
    · subst gap
      simp only [insertSorted,low,if_true]
      exact Layout.push width high (Layout.push rwidth low below)
    · have free := every_gap_free below gap tail
      have bound : p.high ≤ r.low := Nat.le_trans high free.2.2.1
      have before : ¬ r.high ≤ p.low := by omega
      simp only [insertSorted,before,if_false]
      exact Layout.push rwidth upper (ih tail)

theorem inserted_members (p : Span) (rs : List Span) :
    (insertSorted p rs).Perm (p :: rs) := by
  induction rs with
  | nil => exact List.Perm.refl _
  | cons r rest ih =>
    unfold insertSorted
    split
    · exact List.Perm.refl _
    · exact (List.Perm.cons r ih).trans (List.Perm.swap p r rest)

def removeIndex : Nat → List Span → List Span
  | _, [] => []
  | 0, _ :: rest => rest
  | n+1, r :: rest => r :: removeIndex n rest

theorem remove_at_preserves {lo hi rs} (ok : Layout lo hi rs) (index : Nat) :
    Layout lo hi (removeIndex index rs) := by
  induction ok generalizing index with
  | empty h => cases index <;> exact Layout.empty h
  | @push hi r rs width upper below ih =>
    cases index with
    | zero =>
      exact widen_ceiling below (Nat.le_trans (Nat.le_of_lt width) upper)
    | succ n =>
      exact Layout.push width upper (ih n)

theorem raise_floor {lo hi rs} (ok : Layout lo hi rs) (floor : Nat)
    (bound : floor ≤ hi) (under : ∀ r ∈ rs, floor ≤ r.low) :
    Layout floor hi rs := by
  induction ok with
  | empty => exact Layout.empty bound
  | @push hi r rs width upper below ih =>
    exact Layout.push width upper (ih (under r (by simp)) (fun s h => under s (by simp [h])))

/-- The normalized occupied intervals may include actors and parked packets.
All endpoints are byte offsets. Image-frontier growth consumes a prefix. -/
inductive AllocationHistory (capacity : Nat) : Nat → List Span → Prop where
  | empty : AllocationHistory capacity 0 []
  | allocate {floor rs gap packet}
      (prior : AllocationHistory capacity floor rs) (member : gap ∈ gaps floor capacity rs)
      (lower : gap.low ≤ packet.low) (width : packet.low < packet.high)
      (upper : packet.high ≤ gap.high) :
      AllocationHistory capacity floor (insertSorted packet rs)
  | release {floor rs} (prior : AllocationHistory capacity floor rs) (index : Nat) :
      AllocationHistory capacity floor (removeIndex index rs)
  | grow_front {floor rs} (prior : AllocationHistory capacity floor rs) (newFloor : Nat)
      (bound : newFloor ≤ capacity) (under : ∀ r ∈ rs, newFloor ≤ r.low) :
      AllocationHistory capacity newFloor rs

theorem all_intervals_valid {capacity floor rs} (history : AllocationHistory capacity floor rs) :
    Layout floor capacity rs := by
  induction history with
  | empty => exact Layout.empty (Nat.zero_le _)
  | allocate _ member lower width upper ih => exact sorted_insertion ih member lower width upper
  | release _ index ih => exact remove_at_preserves ih index
  | grow_front _ newFloor bound under ih => exact raise_floor ih newFloor bound under

theorem occupied_pairwise {lo hi rs} (ok : Layout lo hi rs) : rs.Pairwise Separate := by
  induction ok with
  | empty => simp
  | @push hi r rs width bound below ih =>
    exact List.pairwise_cons.mpr ⟨fun s h => Or.inr ((within_layout below).2 s h).2,ih⟩

theorem all_histories_disjoint {capacity floor rs} (history : AllocationHistory capacity floor rs) :
    rs.Pairwise Separate := occupied_pairwise (all_intervals_valid history)

theorem parked_after_arbitrary_history {capacity floor rs}
    (history : AllocationHistory capacity floor rs) {gap : Span}
    (selected : gap ∈ gaps floor capacity rs) {used : Nat} (fits : used + 8 ≤ gap.size) :
    let packet : Span := ⟨gap.high - (used + 8),gap.high⟩
    gap.low ≤ packet.low ∧ packet.size = used + 8 ∧ ∀ busy ∈ rs, Separate packet busy :=
  parked_span_disjoint (all_intervals_valid history) selected fits

end Hibana.ParkedBytes
