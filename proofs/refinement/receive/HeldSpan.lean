import LayoutHistory

namespace Hibana.HeldSpan
open Hibana.ParkedBytes

/-- Geometric separation of a retained span from the current occupied list. -/
def FreeOf (held : Span) (rows : List Span) : Prop :=
  ∀ busy ∈ rows, Separate held busy

structure BoundedFree (lo hi : Nat) (held : Span) (rows : List Span) : Prop where
  lower : lo ≤ held.low
  ordered : held.low ≤ held.high
  upper : held.high ≤ hi
  free : FreeOf held rows

theorem removeIndex_member {index : Nat} {rows : List Span} {span : Span}
    (member : span ∈ removeIndex index rows) : span ∈ rows := by
  induction rows generalizing index with
  | nil => simp [removeIndex] at member
  | cons first rest ih =>
      cases index with
      | zero => exact List.mem_cons_of_mem _ (by simpa [removeIndex] using member)
      | succ index =>
          simp only [removeIndex, List.mem_cons] at member ⊢
          exact member.imp_right (fun retained => ih retained)

theorem freeOf_subset {held : Span} {before after : List Span}
    (free : FreeOf held before) (subset : ∀ span ∈ after, span ∈ before) :
    FreeOf held after := by
  intro span member
  exact free span (subset span member)

theorem freeOf_removeIndex {held : Span} {rows : List Span}
    (free : FreeOf held rows) (index : Nat) : FreeOf held (removeIndex index rows) :=
  freeOf_subset free (fun _ member => removeIndex_member member)

theorem boundedFree_removeIndex {lo hi : Nat} {held : Span} {rows : List Span}
    (free : BoundedFree lo hi held rows) (index : Nat) :
    BoundedFree lo hi held (removeIndex index rows) :=
  ⟨free.lower, free.ordered, free.upper, freeOf_removeIndex free.free index⟩

theorem selected_gap_is_bounded_free {lo hi : Nat} {rows : List Span}
    (layout : Layout lo hi rows) {held : Span} (selected : held ∈ gaps lo hi rows) :
    BoundedFree lo hi held rows := by
  obtain ⟨lower, ordered, upper, free⟩ := every_gap_free layout held selected
  exact ⟨lower, ordered, upper, free⟩

/-- A retained free span can lie inside a newly merged gap. -/
theorem bounded_free_inside_gap {lo hi : Nat} {rows : List Span}
    (layout : Layout lo hi rows) {held : Span} (free : BoundedFree lo hi held rows) :
    ∃ gap, gap ∈ gaps lo hi rows ∧ gap.low ≤ held.low ∧ held.high ≤ gap.high := by
  induction layout with
  | @empty hi bound =>
      exact ⟨⟨lo, hi⟩, by simp [gaps], free.lower, free.upper⟩
  | @push hi first rest width upper below ih =>
      have apart := free.free first (by simp)
      rcases apart with under | over
      · have retained : BoundedFree lo first.low held rest :=
          ⟨free.lower, free.ordered, under, fun busy member =>
            free.free busy (List.mem_cons_of_mem _ member)⟩
        obtain ⟨gap, member, lower, high⟩ := ih retained
        exact ⟨gap, by simp [gaps, member], lower, high⟩
      · exact ⟨⟨first.high, hi⟩, by simp [gaps], over, free.upper⟩

def releaseAll : List Nat → List Span → List Span
  | [], rows => rows
  | index :: rest, rows => releaseAll rest (removeIndex index rows)

theorem releaseAll_layout {lo hi : Nat} {rows : List Span}
    (layout : Layout lo hi rows) (indices : List Nat) :
    Layout lo hi (releaseAll indices rows) := by
  induction indices generalizing rows with
  | nil => exact layout
  | cons index rest ih => exact ih (remove_at_preserves layout index)

theorem boundedFree_releaseAll {lo hi : Nat} {held : Span} {rows : List Span}
    (free : BoundedFree lo hi held rows) (indices : List Nat) :
    BoundedFree lo hi held (releaseAll indices rows) := by
  induction indices generalizing rows with
  | nil => exact free
  | cons index rest ih => exact ih (boundedFree_removeIndex free index)

theorem held_span_has_gap_after_releases {lo hi : Nat} {held : Span} {rows : List Span}
    (layout : Layout lo hi rows) (free : BoundedFree lo hi held rows) (indices : List Nat) :
    ∃ gap, gap ∈ gaps lo hi (releaseAll indices rows) ∧
      gap.low ≤ held.low ∧ held.high ≤ gap.high :=
  bounded_free_inside_gap (releaseAll_layout layout indices) (boundedFree_releaseAll free indices)

/-- Insertion uses a containing current gap, preserving the held span's exact
bounds. The packet must be positive and fit within that retained span. -/
theorem insert_within_held_span {lo hi : Nat} {held packet : Span} {rows : List Span}
    (layout : Layout lo hi rows) (free : BoundedFree lo hi held rows)
    (lower : held.low ≤ packet.low) (width : packet.low < packet.high)
    (upper : packet.high ≤ held.high) :
    Layout lo hi (insertSorted packet rows) ∧ (insertSorted packet rows).Perm (packet :: rows) := by
  obtain ⟨gap, member, gapLow, gapHigh⟩ := bounded_free_inside_gap layout free
  exact ⟨sorted_insertion layout member (Nat.le_trans gapLow lower) width
    (Nat.le_trans upper gapHigh), inserted_members packet rows⟩

theorem insert_after_arbitrary_releases {lo hi : Nat} {held packet : Span} {rows : List Span}
    (layout : Layout lo hi rows) (free : BoundedFree lo hi held rows) (indices : List Nat)
    (lower : held.low ≤ packet.low) (width : packet.low < packet.high)
    (upper : packet.high ≤ held.high) :
    Layout lo hi (insertSorted packet (releaseAll indices rows)) ∧
      (insertSorted packet (releaseAll indices rows)).Perm (packet :: releaseAll indices rows) :=
  insert_within_held_span (releaseAll_layout layout indices) (boundedFree_releaseAll free indices)
    lower width upper

/-- Deleting a neighbor can remove the old gap from the enumeration even
though the retained slice is still contained in the new free gap. -/
theorem selected_gap_can_merge :
    (⟨6, 10⟩ : Span) ∈ gaps 0 10 [⟨4, 6⟩] ∧
    (⟨6, 10⟩ : Span) ∉ gaps 0 10 (removeIndex 0 [⟨4, 6⟩]) ∧
    (⟨0, 10⟩ : Span) ∈ gaps 0 10 (removeIndex 0 [⟨4, 6⟩]) := by
  decide

end Hibana.HeldSpan
