import Std

namespace Hibana.AttachRollback

inductive Phase | reserved | published deriving DecidableEq
structure Entry where
  generation : Nat
  phase : Phase
  deriving DecidableEq

structure Table where
  high : Nat
  atSlot : Nat → Option Entry

def write (f : Nat → α) (i : Nat) (x : α) : Nat → α := fun j => if j = i then x else f j

def reserve (t : Table) (i : Nat) : Table := ⟨t.high+1,write t.atSlot i (some ⟨t.high+1,.reserved⟩)⟩

def publish (t : Table) (i g : Nat) :=
  { t with atSlot := write t.atSlot i (some ⟨g,.published⟩) }

def release (t : Table) (i : Nat) := { t with atSlot := write t.atSlot i none }

/-- This is the logical occupied-slot table. Unoccupied records in the Rust
    backing store may keep a historical generation or be trimmed. -/
def abort (t : Table) (i g : Nat) : Table := ⟨g-1,write t.atSlot i none⟩

def Valid (t : Table) : Prop :=
  (∀ i e, t.atSlot i = some e → 0 < e.generation ∧ e.generation ≤ t.high) ∧
  ∀ i j e f, t.atSlot i = some e → t.atSlot j = some f → e.generation = f.generation → i=j

theorem reserve_valid {t} (v : Valid t) (i : Nat) : Valid (reserve t i) := by
  constructor
  · intro j e h
    by_cases eq : j = i
    · simp [reserve,write,eq] at h; subst e; simp [reserve]
    · exact ⟨(v.1 j e (by simpa [reserve,write,eq] using h)).1,
        Nat.le_trans (v.1 j e (by simpa [reserve,write,eq] using h)).2 (Nat.le_succ _)⟩
  · intro j k e f hj hk same
    by_cases a : j=i <;> by_cases b : k=i
    · exact a.trans b.symm
    · simp [reserve,write,a] at hj; subst e
      have bound := (v.1 k f (by simpa [reserve,write,b] using hk)).2
      simp at same; omega
    · simp [reserve,write,b] at hk; subst f
      have bound := (v.1 j e (by simpa [reserve,write,a] using hj)).2
      simp at same; omega
    · exact v.2 j k e f (by simpa [reserve,write,a] using hj)
        (by simpa [reserve,write,b] using hk) same

theorem publish_valid {t i g} (v : Valid t) (has : t.atSlot i = some ⟨g,.reserved⟩) :
    Valid (publish t i g) := by
  have previous : ∀ j e, (publish t i g).atSlot j = some e →
      ∃ old, t.atSlot j = some old ∧ old.generation = e.generation := by
    intro j e he
    by_cases eq : j=i
    · subst j; simp [publish,write] at he; subst e; exact ⟨_,has,rfl⟩
    · exact ⟨e,by simpa [publish,write,eq] using he,rfl⟩
  constructor
  · intro j e he; obtain ⟨old,ho,gen⟩ := previous j e he
    exact gen ▸ v.1 j old ho
  · intro j k e f he hf gen
    obtain ⟨je,hj,ge⟩ := previous j e he; obtain ⟨kf,hk,gf⟩ := previous k f hf
    exact v.2 j k je kf hj hk (ge.trans (gen.trans gf.symm))

theorem abort_valid {t i g} (v : Valid t) (has : t.atSlot i = some ⟨g,.reserved⟩)
    (latest : t.high = g) :
    Valid (abort t i g) := by
  have previous : ∀ j e, (abort t i g).atSlot j = some e →
      j ≠ i ∧ t.atSlot j = some e := by
    intro j e he
    by_cases eq : j=i
    · simp [abort,write,eq] at he
    · exact ⟨eq,by simpa [abort,write,eq] using he⟩
  constructor
  · intro j e he
    obtain ⟨different,old⟩ := previous j e he
    obtain ⟨positive,bound⟩ := v.1 j e old
    refine ⟨positive,?_⟩
    change e.generation ≤ g-1
    have ng : e.generation ≠ g := fun bad => different (v.2 _ _ _ _ old has bad)
    omega
  · intro j k e f ej fk gen
    exact v.2 j k e f (previous _ _ ej).2 (previous _ _ fk).2 gen

theorem release_valid {t} (v : Valid t) (i : Nat) : Valid (release t i) := by
  have old : ∀ j e, (release t i).atSlot j = some e → t.atSlot j = some e := by
    intro j e he; by_cases h : j = i
    · simp [release,write,h] at he
    · simpa [release,write,h] using he
  exact ⟨fun j e he => v.1 j e (old _ _ he),
    fun j k e f he hf eq => v.2 j k e f (old _ _ he) (old _ _ hf) eq⟩

inductive Step : Table → Table → Prop where
  | reserveAt {t} (i) (empty : t.atSlot i = none) (noWrap : t.high < 4294967295) :
      Step t (reserve t i)
  | publishAt {t i g} (owned : t.atSlot i = some ⟨g,.reserved⟩) : Step t (publish t i g)
  | releaseAt {t i g} (owned : t.atSlot i = some ⟨g,.published⟩) : Step t (release t i)
  | abortAt {t i g} (owned : t.atSlot i = some ⟨g,.reserved⟩) (latest : t.high = g) : Step t (abort t i g)
  | pure (t) : Step t t

inductive Runs : Table → Table → Prop where
  | nil (t) : Runs t t
  | snoc {s m t} : Runs s m → Step m t → Runs s t

theorem run_valid {s t} (v : Valid s) (h : Runs s t) : Valid t := by
  induction h with
  | nil => exact v
  | snoc _ step ih =>
    cases step with
    | reserveAt i _ _ => exact reserve_valid ih i
    | publishAt yes => exact publish_valid ih yes
    | releaseAt _ => exact release_valid ih _
    | abortAt yes latest => exact abort_valid ih yes latest
    | pure => exact ih

/-- During callbacks the held registry/scratch barrier forbids new arena
    allocations. A callback may still drop a peer which was already published.
    Logical operations without slot-table mutations are represented by stutter. -/
inductive UnderBarrier : Table → Table → Prop where
  | nil (t) : UnderBarrier t t
  | unchanged {s t} : UnderBarrier s t → UnderBarrier s t
  | retirePeer {s t j g} : UnderBarrier s t → t.atSlot j = some ⟨g,.published⟩ →
      UnderBarrier s (release t j)

theorem barrier_preserves_reservation {s t i g} (h : UnderBarrier s t)
    (own : s.atSlot i = some ⟨g,.reserved⟩) :
    t.atSlot i = some ⟨g,.reserved⟩ ∧ t.high = s.high := by
  induction h with
  | nil => exact ⟨own,rfl⟩
  | unchanged _ ih => exact ih
  | @retirePeer t j newer h pub ih =>
    have different : i ≠ j := by
      intro eq; subst j; rw [ih.1] at pub; cases pub
    exact ⟨by simpa [release,write,different] using ih.1,ih.2⟩

theorem barrier_valid {s t} (v : Valid s) (h : UnderBarrier s t) : Valid t := by
  induction h with
  | nil => exact v
  | unchanged _ ih => exact ih
  | retirePeer _ _ ih => exact release_valid ih _

/-- Other occupied entries are preserved from the actual rollback boundary;
    a peer already dropped inside a callback is not resurrected. -/
theorem reentrant_abort {start middle i generation} (v : Valid start)
    (callbacks : UnderBarrier start middle)
    (own : start.atSlot i = some ⟨generation,.reserved⟩) (last : start.high = generation) :
    Valid (abort middle i generation) ∧ (abort middle i generation).atSlot i = none ∧
    (abort middle i generation).high = generation-1 ∧
    ∀ j, j ≠ i → (abort middle i generation).atSlot j = middle.atSlot j := by
  obtain ⟨keep,same⟩ := barrier_preserves_reservation callbacks own
  exact ⟨abort_valid (barrier_valid v callbacks) keep (same.trans last),
    by simp [abort,write],rfl,by intro j ne; simp [abort,write,ne]⟩

/-- Backward scan in shrink_endpoint_lease_capacity, interpreting both
    Reserved and Published as occupied. The row value may contain arbitrary
    per-slot metadata, including the session, role, byte range and generation. -/
def requiredSlots (s : Nat → Option α) : Nat → Nat
  | 0 => 0
  | n+1 => if (s n).isSome then n+1 else requiredSlots s n

theorem trimmed_only_unoccupied (s : Nat → Option α) (n) :
    requiredSlots s n ≤ n ∧ ∀ i, i < n → requiredSlots s n ≤ i → s i = none := by
  induction n with
  | zero => simp [requiredSlots]
  | succ n ih =>
    cases last : s n with
    | none =>
      simp only [requiredSlots,last,Option.isSome_none,Bool.false_eq_true,if_false]
      refine ⟨Nat.le_trans ih.1 (Nat.le_succ _),?_⟩
      intro i within cut
      by_cases h : i=n
      · simpa [h] using last
      · exact ih.2 i (by omega) cut
    | some x => simp [requiredSlots,last]; intro i small large; omega

theorem shrink_preserves_occupied_metadata (s : Nat → Option α) {n i x}
    (inside : i < n) (live : s i = some x) :
    i < requiredSlots s n ∧ (if i < requiredSlots s n then s i else none) = some x := by
  have keep : i < requiredSlots s n := by
    apply Nat.lt_of_not_ge
    intro outside
    have empty := (trimmed_only_unoccupied s n).2 i inside outside
    simp_all
  simp [keep,live]

end Hibana.AttachRollback
