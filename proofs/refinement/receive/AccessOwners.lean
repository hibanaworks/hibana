namespace Hibana.AccessOwners

/-- Ghost identities distinguish successive RefMut guards at one actor. -/
structure Token where
  actor : Nat
  ticket : Nat
  deriving DecidableEq

structure World (Value : Type) where
  next : Nat
  held : Nat → Option Nat
  issued : List Token
  memory : Nat → Value

def put {Value : Type} (m : Nat → Value) (index : Nat) (value : Value) : Nat → Value :=
  fun address => if address = index then value else m address

/-- Callback tokens start after the outer guard's identity. Memory projects
actor-private operation and port fields. Queue links are separate fields. -/
structure Protected {Value : Type} (root outerTicket boundary : Nat)
    (s : World Value) : Prop where
  oldGuard : outerTicket < boundary
  nextFresh : boundary ≤ s.next
  outerHeld : s.held root = some outerTicket
  tokensFresh : ∀ token ∈ s.issued, boundary ≤ token.ticket

/-- Old tokens are retained as an overapproximation. Access still requires
the current guard identity. The owner map describes initialized fields. -/
inductive Step {Value : Type} (owner : Nat → Nat) : World Value → World Value → Prop
  | acquire (s : World Value) (actor : Nat) (free : s.held actor = none) :
      Step owner s { s with
        next := s.next + 1
        held := put s.held actor (some s.next)
        issued := ⟨actor, s.next⟩ :: s.issued }
  | release (s : World Value) (token : Token)
      (issued : token ∈ s.issued) (live : s.held token.actor = some token.ticket) :
      Step owner s { s with held := put s.held token.actor none }
  | write (s : World Value) (token : Token) (address : Nat) (value : Value)
      (issued : token ∈ s.issued) (live : s.held token.actor = some token.ticket)
      (owns : owner address = token.actor) :
      Step owner s { s with memory := put s.memory address value }
  | destroy (s : World Value) (actor : Nat) (replacement : Nat → Value)
      (free : s.held actor = none) :
      Step owner s { s with
        memory := fun address => if owner address = actor then replacement address else s.memory address }
  | outside (s : World Value) : Step owner s s

private theorem free_actor_differs {Value : Type} {s : World Value}
    (p : Protected root outerTicket boundary s) (free : s.held actor = none) : actor ≠ root := by
  intro same
  subst actor
  rw [p.outerHeld] at free
  cases free

private theorem live_callback_token_differs {Value : Type} {s : World Value}
    (p : Protected root outerTicket boundary s) (issued : token ∈ s.issued)
    (live : s.held token.actor = some token.ticket) : token.actor ≠ root := by
  intro same
  rw [same, p.outerHeld] at live
  have ticketEq : outerTicket = token.ticket := Option.some.inj live
  have fresh := p.tokensFresh token issued
  have old := p.oldGuard
  omega

theorem step_preserves_outer_guard {Value : Type} {s t : World Value}
    (step : Step owner s t) (p : Protected root outerTicket boundary s) :
    Protected root outerTicket boundary t := by
  cases step with
  | acquire actor free =>
      have different := free_actor_differs p free
      constructor
      · exact p.oldGuard
      · exact Nat.le_trans p.nextFresh (Nat.le_succ _)
      · simp [put, Ne.symm different, p.outerHeld]
      · intro token member
        rcases List.mem_cons.mp member with same | old
        · subst token
          exact p.nextFresh
        · exact p.tokensFresh token old
  | release token issued live =>
      have different := live_callback_token_differs p issued live
      exact ⟨p.oldGuard, p.nextFresh, by simpa [put, Ne.symm different] using p.outerHeld,
        p.tokensFresh⟩
  | write token address value issued live owns =>
      exact ⟨p.oldGuard, p.nextFresh, p.outerHeld, p.tokensFresh⟩
  | destroy actor replacement free =>
      exact ⟨p.oldGuard, p.nextFresh, p.outerHeld, p.tokensFresh⟩
  | outside => exact p

theorem step_preserves_outer_fields {Value : Type} {s t : World Value}
    (step : Step owner s t) (p : Protected root outerTicket boundary s)
    (belongs : owner address = root) : t.memory address = s.memory address := by
  cases step with
  | acquire actor free => rfl
  | release token issued live => rfl
  | write token changed value issued live owns =>
      have different := live_callback_token_differs p issued live
      have apart : address ≠ changed := by
        intro same
        subst changed
        exact different (owns.symm.trans belongs)
      simp [put, apart]
  | destroy actor replacement free =>
      have different := free_actor_differs p free
      simp [belongs, Ne.symm different]
  | outside => rfl

inductive History {Value : Type} (owner : Nat → Nat) : World Value → World Value → Prop
  | nil (s : World Value) : History owner s s
  | next (first : Step owner s t) (tail : History owner t u) : History owner s u

theorem finite_callback_history_preserves_guard_and_fields {Value : Type}
    {s t : World Value} (history : History owner s t)
    (p : Protected root outerTicket boundary s) :
    Protected root outerTicket boundary t ∧
    ∀ address, owner address = root → t.memory address = s.memory address := by
  induction history with
  | nil => exact ⟨p, fun _ _ => rfl⟩
  | next first tail ih =>
      have middle := step_preserves_outer_guard first p
      obtain ⟨last, fields⟩ := ih middle
      refine ⟨last, ?_⟩
      intro address belongs
      exact (fields address belongs).trans (step_preserves_outer_fields first p belongs)

theorem callback_entry_has_protection {Value : Type} (s : World Value)
    (held : s.held root = some outerTicket) (fresh : outerTicket < s.next) :
    Protected root outerTicket s.next { s with issued := [] } := by
  exact ⟨fresh, Nat.le_refl _, held, by simp⟩

/-- A callback acquires, writes and releases a different actor. -/
theorem foreign_callback_is_nonempty :
    ∃ s t : World Nat,
      Protected 0 0 1 s ∧ History (fun address => address) s t ∧
      t.memory 1 = 7 ∧ t.memory 0 = s.memory 0 ∧ t.held 1 = none := by
  let s : World Nat := ⟨1, fun actor => if actor = 0 then some 0 else none, [], fun _ => 0⟩
  let acquired : World Nat := { s with
    next := 2, held := put s.held 1 (some 1), issued := [⟨1,1⟩] }
  let written : World Nat := { acquired with memory := put acquired.memory 1 7 }
  let finished : World Nat := { written with held := put written.held 1 none }
  have first : Step (fun address => address) s acquired := .acquire s 1 rfl
  have second : Step (fun address => address) acquired written :=
    .write acquired ⟨1,1⟩ 1 7 (by simp [acquired]) rfl rfl
  have third : Step (fun address => address) written finished :=
    .release written ⟨1,1⟩ (by simp [written, acquired]) rfl
  refine ⟨s, finished, ?_, .next first (.next second (.next third (.nil _))), ?_, ?_, ?_⟩
  · exact ⟨by decide, by decide, rfl, by simp [s]⟩
  all_goals rfl

end Hibana.AccessOwners
