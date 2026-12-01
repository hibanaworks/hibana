import Std
namespace Hibana.SerialRetirement
structure Slot where
  role : Nat
  lane : Nat
  deriving DecidableEq, Repr
inductive Target where
  | operation (s : Slot)
  | view (role : Nat)
  deriving DecidableEq, Repr

def admissible (root : Slot) : Target → Prop
  | .operation s => s ≠ root
  | .view r => r ≠ root.role
structure State where
  pending : List Target
  active : Option Target
  deriving DecidableEq, Repr
def valid (root : Slot) (s : State) : Prop :=
  ∀ t, s.active = some t → admissible root t
inductive Step (root : Slot) : State → State → Prop where
  | enqueue (s : State) (t : Target) :
      Step root s {s with pending := t :: s.pending}
  | begin (q : List Target) (t : Target) (h : admissible root t) :
      Step root ⟨t :: q, none⟩ ⟨q, some t⟩
  | finish (q : List Target) (t : Target) :
      Step root ⟨q, some t⟩ ⟨q, none⟩
inductive Trace (root : Slot) : State → State → Prop where
  | nil (s : State) : Trace root s s
  | snoc {a b c} : Trace root a b → Step root b c → Trace root a c

theorem step_valid {r : Slot} {a b : State} (h : Step r a b) (v : valid r a) : valid r b := by
  cases h with
  | enqueue s t => exact v
  | begin q t ok => intro x e; cases e; exact ok
  | finish q t => intro x e; contradiction
theorem trace_valid {r : Slot} {a b : State} (h : Trace r a b) (v : valid r a) : valid r b := by
  induction h with
  | nil => exact v
  | snoc _ step ih => exact step_valid step ih
theorem active_operation_distinct {r s : Slot} {st : State}
    (h : valid r st) (a : st.active = some (.operation s)) : s ≠ r := h _ a
theorem active_view_distinct {r : Slot} {v : Nat} {st : State}
    (h : valid r st) (a : st.active = some (.view v)) : v ≠ r.role := h _ a
theorem active_step {r : Slot} {a b : State} {t : Target}
    (h : Step r a b) (old : a.active = some t) :
    (b.active = some t ∧ ∃ x, b.pending = x :: a.pending) ∨
    (b.active = none ∧ b.pending = a.pending) := by
  cases h with
  | enqueue s x => exact Or.inl ⟨old, x, rfl⟩
  | begin q x ok => contradiction
  | finish q x => exact Or.inr ⟨rfl,rfl⟩
def enqueueAll (s : State) (xs : List Target) : State :=
  xs.foldl (fun st x => {st with pending := x :: st.pending}) s
theorem enqueue_all_shape (s : State) (xs : List Target) :
    enqueueAll s xs = ⟨xs.reverse ++ s.pending, s.active⟩ := by
  induction xs generalizing s with
  | nil => cases s; rfl
  | cons x xs ih =>
      simp only [enqueueAll, List.foldl_cons]
      change enqueueAll {s with pending := x :: s.pending} xs = _
      rw [ih]
      simp [List.reverse_cons, List.append_assoc]
theorem callback_keeps_active (q xs : List Target) (t : Target) :
    (enqueueAll ⟨q, some t⟩ xs).active = some t := by rw [enqueue_all_shape]
theorem callback_keeps_pending (q xs : List Target) (t : Target) (x : Target)
    (h : x ∈ q) : x ∈ (enqueueAll ⟨q, some t⟩ xs).pending := by
  rw [enqueue_all_shape]; exact List.mem_append_right _ h
theorem callback_records_new (q xs : List Target) (t : Target) (x : Target)
    (h : x ∈ xs) : x ∈ (enqueueAll ⟨q, some t⟩ xs).pending := by
  rw [enqueue_all_shape]; exact List.mem_append_left _ (List.mem_reverse.mpr h)
theorem local_check_counterexample (root sibling : Slot) (different : root.role ≠ sibling.role) :
    ¬ admissible sibling (.view sibling.role) ∧ admissible root (.view sibling.role) := by
  exact ⟨fun h => h rfl, Ne.symm different⟩
theorem ancestor_view_counterexample (root sibling other : Slot)
    (roles : root.role ≠ sibling.role) (same : root.role = other.role)
    (slots : other ≠ root) :
    admissible sibling (.operation other) ∧ other.role = root.role ∧ admissible root (.operation other) := by
  refine ⟨?_,same.symm,slots⟩
  intro e; apply roles; rw [same,e]
end Hibana.SerialRetirement
