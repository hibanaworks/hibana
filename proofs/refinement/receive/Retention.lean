import Std

/-!
Value semantics for the callback-free ClosingViews destruction admission slice.

The source binder supplies the actual MIR program and a finite certificate. The
program starts after the optional retirement drain has normally returned. Its
live-view count and RefCell flag are actual input values, not hypotheses that
destruction is legal. Zero admits a fresh -1 flag; dropping that un-cloned probe
increments the flag. No instruction models an external callback as stuttering.
The binder must reject one between the probe and actorDrop.

The compiler, core RefCell semantics, MIR interpretation and validity of the
selected allocation remain trust/projection boundaries. actorDrop is the
invocation boundary, not a model of the destructor's callback effects.
-/

namespace Hibana.ActorRetention

inductive ProbePhase where
  | fresh | ok | error | releasedOk | releasedError
  deriving DecidableEq, Repr

inductive Instr where
  | liveBranch (zeroTarget nonzero : Nat)
  | probe (next : Nat)
  | errorBranch (error ok : Nat)
  | releaseProbe (next : Nat)
  | next (target : Nat)
  | choose (targets : List Nat)
  | actorDrop
  | stop
  deriving DecidableEq, Repr

abbrev Program := List Instr

structure State where
  liveViews : Nat
  borrowFlag : Int
  probe : ProbePhase
  deriving DecidableEq, Repr

structure Config where
  pc : Nat
  state : State
  deriving DecidableEq, Repr

/-- Exact finite abstraction for the comparisons performed in this slice. -/
structure AbstractConfig where
  pc : Nat
  liveZero : Bool
  free : Bool
  probe : ProbePhase
  deriving DecidableEq, Repr

def project (c : Config) : AbstractConfig :=
  ⟨c.pc, decide (c.state.liveViews = 0), decide (c.state.borrowFlag = 0), c.state.probe⟩

def targets (instruction : Instr) (s : State) : List Nat :=
  match instruction with
  | .liveBranch zeroTarget nonzero => [if s.liveViews = 0 then zeroTarget else nonzero]
  | .probe target => if s.probe = .fresh then [target] else []
  | .errorBranch error ok =>
      match s.probe with
      | .ok | .releasedOk => [ok]
      | .error | .releasedError => [error]
      | .fresh => []
  | .releaseProbe target =>
      match s.probe with
      | .ok | .error => [target]
      | _ => []
  | .next target => [target]
  | .choose successors => successors
  | .actorDrop | .stop => []

def update (instruction : Instr) (s : State) : State :=
  match instruction with
  | .probe _ =>
      if s.borrowFlag = 0 then { s with borrowFlag := -1, probe := .ok }
      else { s with probe := .error }
  | .releaseProbe _ =>
      match s.probe with
      | .ok => { s with borrowFlag := s.borrowFlag + 1, probe := .releasedOk }
      | .error => { s with probe := .releasedError }
      | _ => s
  | _ => s

def nextConcrete (program : Program) (c : Config) : List Config :=
  match program[c.pc]? with
  | none => []
  | some instruction =>
      (targets instruction c.state).map fun target => ⟨target, update instruction c.state⟩

def abstractTargets (instruction : Instr) (s : AbstractConfig) : List Nat :=
  match instruction with
  | .liveBranch zeroTarget nonzero => [if s.liveZero then zeroTarget else nonzero]
  | .probe target => if s.probe = .fresh then [target] else []
  | .errorBranch error ok =>
      match s.probe with
      | .ok | .releasedOk => [ok]
      | .error | .releasedError => [error]
      | .fresh => []
  | .releaseProbe target =>
      match s.probe with
      | .ok | .error => [target]
      | _ => []
  | .next target => [target]
  | .choose successors => successors
  | .actorDrop | .stop => []

def abstractUpdate (instruction : Instr) (s : AbstractConfig) : AbstractConfig :=
  match instruction with
  | .probe _ =>
      if s.free then { s with free := false, probe := .ok }
      else { s with probe := .error }
  | .releaseProbe _ =>
      match s.probe with
      | .ok => { s with free := true, probe := .releasedOk }
      | .error => { s with probe := .releasedError }
      | _ => s
  | _ => s

def nextAbstract (program : Program) (c : AbstractConfig) : List AbstractConfig :=
  match program[c.pc]? with
  | none => []
  | some instruction =>
      (abstractTargets instruction c).map fun target =>
        { abstractUpdate instruction c with pc := target }

/-- A successful probe owns one RefMut; this slice never clones its guard. -/
def Valid (s : State) : Prop := s.probe = .ok → s.borrowFlag = -1

theorem update_preserves_valid (instruction : Instr) (s : State) (valid : Valid s) :
    Valid (update instruction s) := by
  cases instruction <;> simp_all [update, Valid]
  · split <;> simp_all
  · cases s.probe <;> simp_all

theorem concrete_step_preserves_valid {program : Program} {c d : Config}
    (valid : Valid c.state) (step : d ∈ nextConcrete program c) : Valid d.state := by
  cases fetched : program[c.pc]? with
  | none => simp [nextConcrete, fetched] at step
  | some instruction =>
      simp only [nextConcrete, fetched] at step
      obtain ⟨target, _, equal⟩ := List.mem_map.mp step
      subst d
      exact update_preserves_valid instruction c.state valid

theorem targets_are_exact (instruction : Instr) (c : Config) :
    abstractTargets instruction (project c) = targets instruction c.state := by
  cases instruction <;> simp [abstractTargets, targets, project]

theorem update_projects (instruction : Instr) (c : Config) (valid : Valid c.state) :
    project ⟨c.pc, update instruction c.state⟩ = abstractUpdate instruction (project c) := by
  rcases c with ⟨pc, ⟨views, flag, phase⟩⟩
  cases instruction <;> cases phase <;> simp_all [update, abstractUpdate, project, Valid]
  all_goals split <;> simp_all

theorem concrete_step_projects {program : Program} {c d : Config}
    (valid : Valid c.state) (step : d ∈ nextConcrete program c) :
    project d ∈ nextAbstract program (project c) := by
  cases fetched : program[c.pc]? with
  | none => simp [nextConcrete, fetched] at step
  | some instruction =>
      simp only [nextConcrete, fetched] at step
      obtain ⟨target, member, equal⟩ := List.mem_map.mp step
      subst d
      simp only [nextAbstract, project, fetched]
      apply List.mem_map.mpr
      refine ⟨target, ?_, ?_⟩
      · change target ∈ abstractTargets instruction (project c)
        rw [targets_are_exact]
        exact member
      · change { abstractUpdate instruction (project c) with pc := target } =
          project ⟨target, update instruction c.state⟩
        rw [← update_projects instruction c valid]
        rfl

inductive Run (program : Program) : Config → Config → Prop where
  | nil (c : Config) : Run program c c
  | next {c d e : Config} (prior : Run program c d)
      (step : e ∈ nextConcrete program d) : Run program c e

theorem run_preserves_valid {program : Program} {c d : Config}
    (run : Run program c d) (valid : Valid c.state) : Valid d.state := by
  induction run with
  | nil => exact valid
  | next _ step ih => exact concrete_step_preserves_valid ih step

def entry (start views : Nat) (flag : Int) : Config :=
  ⟨start, ⟨views, flag, .fresh⟩⟩

theorem entry_is_valid (start views : Nat) (flag : Int) : Valid (entry start views flag).state := by
  simp [entry, Valid]

def abstractEntries (start : Nat) : List AbstractConfig :=
  [⟨start, false, false, .fresh⟩, ⟨start, false, true, .fresh⟩,
   ⟨start, true, false, .fresh⟩, ⟨start, true, true, .fresh⟩]

def dropSafe (program : Program) (c : AbstractConfig) : Bool :=
  match program[c.pc]? with
  | some .actorDrop => c.liveZero && (c.free && decide (c.probe = .releasedOk))
  | _ => true

/-- Check all input classes, every value-semantic successor, and the successful
released-probe fact at every actor-drop invocation boundary. -/
def verify (program : Program) (start : Nat) (certificate : List AbstractConfig) : Bool :=
  (abstractEntries start).all certificate.contains &&
    (certificate.all (fun c => (nextAbstract program c).all certificate.contains) &&
     certificate.all (dropSafe program))

theorem checked_entry {program : Program} {start : Nat} {certificate : List AbstractConfig}
    (checked : verify program start certificate = true) (views : Nat) (flag : Int) :
    project (entry start views flag) ∈ certificate := by
  have entries := (Bool.and_eq_true_iff.mp checked).1
  have member : project (entry start views flag) ∈ abstractEntries start := by
    by_cases hv : views = 0 <;> by_cases hf : flag = 0 <;>
      simp [project, entry, abstractEntries, hv, hf]
  have included := List.all_eq_true.mp entries _ member
  simpa using included

theorem checked_closed {program : Program} {start : Nat} {certificate : List AbstractConfig}
    (checked : verify program start certificate = true) {c d : AbstractConfig}
    (member : c ∈ certificate) (step : d ∈ nextAbstract program c) : d ∈ certificate := by
  have closed := (Bool.and_eq_true_iff.mp (Bool.and_eq_true_iff.mp checked).2).1
  have row := List.all_eq_true.mp closed _ member
  have included := List.all_eq_true.mp row _ step
  simpa using included

theorem checked_run {program : Program} {start views : Nat} {flag : Int}
    {certificate : List AbstractConfig} {last : Config}
    (checked : verify program start certificate = true)
    (run : Run program (entry start views flag) last) : project last ∈ certificate := by
  induction run with
  | nil => exact checked_entry checked views flag
  | next prior step ih =>
      exact checked_closed checked ih
        (concrete_step_projects (run_preserves_valid prior (entry_is_valid _ _ _)) step)

/-- This concludes values and a released successful probe, not just a CFG cut. -/
theorem actor_drop_requires_zero_and_released_probe
    {program : Program} {start views : Nat} {flag : Int}
    {certificate : List AbstractConfig} {last : Config}
    (checked : verify program start certificate = true)
    (run : Run program (entry start views flag) last)
    (atDrop : program[last.pc]? = some .actorDrop) :
    last.state.liveViews = 0 ∧ last.state.borrowFlag = 0 ∧ last.state.probe = .releasedOk := by
  have safe := (Bool.and_eq_true_iff.mp (Bool.and_eq_true_iff.mp checked).2).2
  have row := List.all_eq_true.mp safe _ (checked_run checked run)
  simpa [dropSafe, project, atDrop] using row

def Borrowed (s : State) : Prop :=
  s.borrowFlag ≠ 0 ∧ s.probe ≠ .ok ∧ s.probe ≠ .releasedOk

theorem update_preserves_borrowed (instruction : Instr) (s : State) (borrowed : Borrowed s) :
    Borrowed (update instruction s) := by
  cases instruction <;> simp_all [update, Borrowed]
  cases phase : s.probe <;> simp_all

theorem concrete_step_preserves_borrowed {program : Program} {c d : Config}
    (borrowed : Borrowed c.state) (step : d ∈ nextConcrete program c) : Borrowed d.state := by
  cases fetched : program[c.pc]? with
  | none => simp [nextConcrete, fetched] at step
  | some instruction =>
      simp only [nextConcrete, fetched] at step
      obtain ⟨target, _, equal⟩ := List.mem_map.mp step
      subst d
      exact update_preserves_borrowed instruction c.state borrowed

theorem run_preserves_borrowed {program : Program} {c d : Config}
    (run : Run program c d) (borrowed : Borrowed c.state) : Borrowed d.state := by
  induction run with
  | nil => exact borrowed
  | next _ step ih => exact concrete_step_preserves_borrowed ih step

/-- Zero live views do not authorize destruction while an outer mutable borrow
is held. All integer input flags, not finitely many concrete inputs, are covered. -/
theorem borrowed_actor_never_reaches_drop
    {program : Program} {start views : Nat} {flag : Int}
    {certificate : List AbstractConfig} {last : Config}
    (checked : verify program start certificate = true)
    (borrowed : flag ≠ 0)
    (run : Run program (entry start views flag) last) :
    program[last.pc]? ≠ some .actorDrop := by
  intro atDrop
  have initial : Borrowed (entry start views flag).state := by
    simp [Borrowed, entry, borrowed]
  have busy := run_preserves_borrowed run initial
  have free := (actor_drop_requires_zero_and_released_probe checked run atDrop).2.1
  exact busy.1 free

end Hibana.ActorRetention
