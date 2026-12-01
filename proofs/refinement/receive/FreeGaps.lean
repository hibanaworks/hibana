import Std

namespace Hibana.ParkedBytes

structure Span where
  low : Nat
  high : Nat
  deriving DecidableEq, Repr

def Span.size (r : Span) := r.high - r.low
def Separate (r s : Span) := r.high ≤ s.low ∨ s.high ≤ r.low

/-- The allocation invariant, in descending start order as selected by last_occupied_range. -/
inductive Layout : Nat → Nat → List Span → Prop where
  | empty {lo hi} : lo ≤ hi → Layout lo hi []
  | push {lo hi r rest} : r.low < r.high → r.high ≤ hi →
      Layout lo r.low rest → Layout lo hi (r :: rest)

def gaps (lo hi : Nat) : List Span → List Span
  | [] => [⟨lo, hi⟩]
  | r :: rest => ⟨r.high,hi⟩ :: gaps lo r.low rest

theorem within_layout {lo hi rs} (ok : Layout lo hi rs) :
    lo ≤ hi ∧ ∀ s ∈ rs, lo ≤ s.low ∧ s.high ≤ hi := by
  induction ok with
  | empty h => exact ⟨h,by simp⟩
  | push size bound _ ih =>
      refine ⟨by omega, ?_⟩
      intro s member
      rcases List.mem_cons.mp member with eq | tail
      · subst s; exact ⟨ih.1,bound⟩
      · obtain ⟨a,b⟩ := ih.2 s tail
        exact ⟨a,by omega⟩

theorem every_gap_free {lo hi rs} (ok : Layout lo hi rs) :
    ∀ gap ∈ gaps lo hi rs, lo ≤ gap.low ∧ gap.low ≤ gap.high ∧ gap.high ≤ hi ∧
      ∀ busy ∈ rs, Separate gap busy := by
  induction ok with
  | empty h => simpa [gaps] using h
  | @push hi r rs width upper below ih =>
      intro gap member
      rcases List.mem_cons.mp member with eq | tail
      · subst gap
        refine ⟨by have := (within_layout below).1; simp; omega,upper,Nat.le_refl _,?_⟩
        intro busy b
        rcases List.mem_cons.mp b with e | rest
        · subst busy; exact Or.inr (Nat.le_refl _)
        · have := ((within_layout below).2 busy rest).2
          exact Or.inr (by simp; omega)
      · obtain ⟨a,b,c,safe⟩ := ih gap tail
        refine ⟨a,b,by omega,?_⟩
        intro busy busy_mem
        rcases List.mem_cons.mp busy_mem with e | rest
        · subst busy; exact Or.inl c
        · exact safe _ rest

def best (current : Span) : List Span → Span
  | [] => current
  | r :: rs => best (if current.size ≤ r.size then r else current) rs

theorem best_spec (s : Span) (rs : List Span) :
    (best s rs = s ∨ best s rs ∈ rs) ∧ s.size ≤ (best s rs).size ∧
      ∀ r ∈ rs, r.size ≤ (best s rs).size := by
  induction rs generalizing s with
  | nil => simp [best]
  | cons a rest ih =>
      simp only [best]
      split <;> rename_i cmp
      · have ⟨member,large,others⟩ := ih a
        refine ⟨?_,Nat.le_trans cmp large,?_⟩
        · rcases member with eq | inRest
          · exact Or.inr (List.mem_cons.mpr (Or.inl eq))
          · exact Or.inr (List.mem_cons_of_mem _ inRest)
        · intro r h
          rcases List.mem_cons.mp h with eq | inRest
          · subst r; exact large
          · exact others _ inRest
      · have ⟨member,large,others⟩ := ih s
        refine ⟨member.imp_right (List.mem_cons_of_mem _),large,?_⟩
        intro r h
        rcases List.mem_cons.mp h with eq | inRest
        · subst r; omega
        · exact others _ inRest

/-- Any successfully parked interval sits inside the chosen free gap, including
its header. It is disjoint from every live packet and actor regardless of count. -/
theorem parked_span_disjoint {lo hi rs} (ok : Layout lo hi rs) {gap : Span}
    (chosen : gap ∈ gaps lo hi rs) {used : Nat} (room : used + 8 ≤ gap.size) :
    let packet : Span := ⟨gap.high - (used + 8), gap.high⟩
    gap.low ≤ packet.low ∧ packet.size = used + 8 ∧
      ∀ busy ∈ rs, Separate packet busy := by
  obtain ⟨_,g,_,safe⟩ := every_gap_free ok _ chosen
  dsimp [Span.size] at room ⊢
  refine ⟨by omega,by omega,?_⟩
  intro busy h
  rcases safe busy h with l | r
  · exact Or.inl l
  · exact Or.inr (by dsimp; omega)
end Hibana.ParkedBytes
