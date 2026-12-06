import Std.Tactic

/-!
The cache retains only a decoded preview and its immutable source interval,
including absence, within one guard walk. Resident/source maps are arbitrary;
no parent coverage or source/descriptor coherence is assumed. The two residency
tests commute because both read the same snapshot. Selected callbacks and the
invalid terminal result remain part of the actual stateful guard traversal.
-/
namespace Hibana.PreviewMetadata

structure Bounds where
  first : Nat
  split : Nat
  last : Nat
  deriving DecidableEq

structure Decision where
  scope : Nat
  arm : Nat
  deriving DecidableEq

structure Snapshot where
  resident : Nat → Bool
  bounds : Nat → Option Bounds

abbrev Interval := Nat × Nat
abbrev Cache := Option (Option Interval)
def interval (bounds : Bounds) : Interval := (bounds.first, bounds.last)

def containsArm (source : Interval) (target : Bounds) : Option Nat :=
  if target.first ≤ source.1 ∧ source.2 ≤ target.split then some 0
  else if target.split ≤ source.1 ∧ source.2 ≤ target.last then some 1
  else none

def finish (snapshot : Snapshot) (target : Nat) (source : Option Interval) : Option Nat := do
  let source ← source
  let target ← snapshot.bounds target
  containsArm source target

def load (snapshot : Snapshot) : Option Decision → Option Interval
  | none => none
  | some decision =>
      if snapshot.resident decision.scope then (snapshot.bounds decision.scope).map interval else none

def loadReads (snapshot : Snapshot) : Option Decision → Nat
  | none => 0
  | some decision => if snapshot.resident decision.scope then 1 else 0

/-- The frozen query handles its own scope before either residency lookup. -/
def oldQuery (snapshot : Snapshot) (preview : Option Decision) (target : Option Nat) : Option Nat :=
  match preview, target with
  | some decision, some target =>
      if decision.scope = target then some decision.arm
      else if snapshot.resident decision.scope then
        if snapshot.resident target then
          finish snapshot target ((snapshot.bounds decision.scope).map interval)
        else none
      else none
  | _, _ => none

inductive Query where
  | direct (answer : Option Nat)
  | source (target : Nat)

def plan (snapshot : Snapshot) (preview : Option Decision) (target : Option Nat) : Query :=
  match preview, target with
  | some decision, some target =>
      if decision.scope = target then .direct (some decision.arm)
      else if snapshot.resident target then .source target else .direct none
  | _, _ => .direct none

def referenceQuery (snapshot : Snapshot) (preview : Option Decision) : Query → Option Nat
  | .direct answer => answer
  | .source target => finish snapshot target (load snapshot preview)

theorem reordered_immutable_residency_is_exact
    (snapshot : Snapshot) (preview : Option Decision) (target : Option Nat) :
    referenceQuery snapshot preview (plan snapshot preview target) = oldQuery snapshot preview target := by
  cases preview with
  | none => cases target <;> rfl
  | some decision =>
      cases target with
      | none => rfl
      | some target =>
          by_cases same : decision.scope = target
          · simp [referenceQuery, plan, oldQuery, same]
          · cases own : snapshot.resident decision.scope <;>
              cases other : snapshot.resident target <;>
              simp [referenceQuery, plan, oldQuery, load, finish, same, own, other]

def Coherent (snapshot : Snapshot) (preview : Option Decision) (cache : Cache) : Prop :=
  cache = none ∨ cache = some (load snapshot preview)

structure QueryResult where
  answer : Option Nat
  cache : Cache
  reads : Nat

def cachedQuery (snapshot : Snapshot) (preview : Option Decision) (cache : Cache) : Query → QueryResult
  | .direct answer => ⟨answer, cache, 0⟩
  | .source target =>
      match cache with
      | none => ⟨finish snapshot target (load snapshot preview), some (load snapshot preview),
          loadReads snapshot preview⟩
      | some source => ⟨finish snapshot target source, cache, 0⟩

def referenceReads (snapshot : Snapshot) (preview : Option Decision) : Query → Nat
  | .direct _ => 0
  | .source _ => loadReads snapshot preview

theorem cache_step_preserves_the_actual_query
    (snapshot : Snapshot) (preview : Option Decision) (cache : Cache) (query : Query)
    (coherent : Coherent snapshot preview cache) :
    (cachedQuery snapshot preview cache query).answer = referenceQuery snapshot preview query ∧
    Coherent snapshot preview (cachedQuery snapshot preview cache query).cache ∧
    (cachedQuery snapshot preview cache query).reads ≤ referenceReads snapshot preview query := by
  cases query with
  | direct answer => simpa [cachedQuery, referenceQuery, referenceReads] using coherent
  | source target =>
      rcases coherent with rfl | rfl <;>
        simp [cachedQuery, referenceQuery, referenceReads, Coherent]

def replyQuery (snapshot : Snapshot) (preview : Option Decision) (scope : Nat) : Option Nat → Query
  | some arm => .direct (some arm)
  | none => plan snapshot preview (some scope)

theorem selected_or_else_is_the_frozen_query
    (snapshot : Snapshot) (preview : Option Decision) (scope : Nat) (reply : Option Nat) :
    referenceQuery snapshot preview (replyQuery snapshot preview scope reply) =
      reply.orElse (fun _ => oldQuery snapshot preview (some scope)) := by
  cases reply with
  | none => exact reordered_immutable_residency_is_exact snapshot preview (some scope)
  | some arm => rfl

def rejected (required : Nat) (answer : Option Nat) : Bool :=
  match answer with
  | none => false
  | some actual => actual != required

def oldInspect (snapshot : Snapshot) (preview : Option Decision)
    (select : State → Nat → State × Option Nat) (state : State) (guard : Decision) : State × Bool :=
  let (next, answer) := select state guard.scope
  (next, rejected guard.arm (referenceQuery snapshot preview
    (replyQuery snapshot preview guard.scope answer)))

def cachedInspect (snapshot : Snapshot) (preview : Option Decision)
    (select : State → Nat → State × Option Nat) (state : State × Cache) (guard : Decision) :
    (State × Cache) × Bool :=
  let (next, answer) := select state.1 guard.scope
  let query := cachedQuery snapshot preview state.2 (replyQuery snapshot preview guard.scope answer)
  ((next, query.cache), rejected guard.arm query.answer)

theorem stateful_inspection_preserves_answer_and_state
    (snapshot : Snapshot) (preview : Option Decision)
    (select : State → Nat → State × Option Nat) (state : State) (cache : Cache) (guard : Decision)
    (coherent : Coherent snapshot preview cache) :
    (cachedInspect snapshot preview select (state, cache) guard).1.1 =
        (oldInspect snapshot preview select state guard).1 ∧
    (cachedInspect snapshot preview select (state, cache) guard).2 =
        (oldInspect snapshot preview select state guard).2 ∧
    Coherent snapshot preview (cachedInspect snapshot preview select (state, cache) guard).1.2 := by
  cases selected : select state guard.scope with
  | mk next answer =>
      have checked := cache_step_preserves_the_actual_query snapshot preview cache
        (replyQuery snapshot preview guard.scope answer) coherent
      simp only [cachedInspect, oldInspect, selected]
      exact ⟨True.intro, congrArg (rejected guard.arm) checked.1, checked.2.1⟩

inductive Verdict where
  | allowed
  | invalid
  | excluded (scope arm : Nat)
  deriving DecidableEq

structure WalkResult (State : Type) where
  state : State
  verdict : Verdict
  calls : List Nat

def walk (inspect : State → Decision → State × Bool)
    (complete : Bool) (state : State) : List Decision → WalkResult State
  | [] => ⟨state, if complete then .allowed else .invalid, []⟩
  | guard :: rest =>
      let (next, stop) := inspect state guard
      if stop then ⟨next, .excluded guard.scope guard.arm, [guard.scope]⟩
      else
        let tail := walk inspect complete next rest
        ⟨tail.state, tail.verdict, guard.scope :: tail.calls⟩

def forgetCache (result : WalkResult (State × Cache)) : WalkResult State :=
  ⟨result.state.1, result.verdict, result.calls⟩

/-- Arbitrary stateful selected callbacks keep their state, exact query order,
short circuit witness, and the invalid/complete terminal distinction. -/
theorem walk_preserves_state_decision_and_callback_trace
    (snapshot : Snapshot) (preview : Option Decision)
    (select : State → Nat → State × Option Nat) (complete : Bool)
    (guards : List Decision) (state : State) (cache : Cache)
    (coherent : Coherent snapshot preview cache) :
    let actual := walk (cachedInspect snapshot preview select) complete (state, cache) guards
    let expected := walk (oldInspect snapshot preview select) complete state guards
    actual.state.1 = expected.state ∧ actual.verdict = expected.verdict ∧
      actual.calls = expected.calls ∧ Coherent snapshot preview actual.state.2 := by
  induction guards generalizing state cache with
  | nil => simpa [walk] using coherent
  | cons guard rest ih =>
      have checked := stateful_inspection_preserves_answer_and_state
        snapshot preview select state cache guard coherent
      cases oldAt : oldInspect snapshot preview select state guard with
      | mk next stop =>
          cases newAt : cachedInspect snapshot preview select (state, cache) guard with
          | mk nextPair stopped =>
              rcases nextPair with ⟨nextState, nextCache⟩
              have same : nextState = next ∧ stopped = stop ∧ Coherent snapshot preview nextCache := by
                simpa [oldAt, newAt] using checked
              rcases same with ⟨rfl, rfl, valid⟩
              cases stopped with
              | true => simpa [walk, oldAt, newAt] using valid
              | false =>
                  have tail := ih nextState nextCache valid
                  simpa only [walk, oldAt, newAt, Bool.false_eq_true, ↓reduceIte] using
                    (And.intro tail.1 (And.intro tail.2.1
                      (And.intro (congrArg (List.cons guard.scope) tail.2.2.1) tail.2.2.2)))

theorem fresh_walk_is_exact
    (snapshot : Snapshot) (preview : Option Decision)
    (select : State → Nat → State × Option Nat) (complete : Bool)
    (guards : List Decision) (state : State) :
    let actual := walk (cachedInspect snapshot preview select) complete (state, none) guards
    let expected := walk (oldInspect snapshot preview select) complete state guards
    actual.state.1 = expected.state ∧ actual.verdict = expected.verdict ∧ actual.calls = expected.calls := by
  have checked := walk_preserves_state_decision_and_callback_trace snapshot preview select
    complete guards state none (Or.inl rfl)
  exact ⟨checked.1, checked.2.1, checked.2.2.1⟩

def cachedReads (snapshot : Snapshot) (preview : Option Decision) (cache : Cache) : List Query → Nat
  | [] => 0
  | query :: rest =>
      let result := cachedQuery snapshot preview cache query
      result.reads + cachedReads snapshot preview result.cache rest

def oldReads (snapshot : Snapshot) (preview : Option Decision) : List Query → Nat
  | [] => 0
  | query :: rest => referenceReads snapshot preview query + oldReads snapshot preview rest

/-- This counts preview-side source interval reads only. Target reads, cache
branches, and all other runtime operations are intentionally excluded. -/
theorem caching_never_adds_a_preview_source_read
    (snapshot : Snapshot) (preview : Option Decision) (cache : Cache) (queries : List Query)
    (coherent : Coherent snapshot preview cache) :
    cachedReads snapshot preview cache queries ≤ oldReads snapshot preview queries := by
  induction queries generalizing cache with
  | nil => exact Nat.le_refl 0
  | cons query rest ih =>
      have checked := cache_step_preserves_the_actual_query snapshot preview cache query coherent
      exact Nat.add_le_add checked.2.2 (ih _ checked.2.1)

theorem selected_reply_never_loads_preview
    (snapshot : Snapshot) (preview : Option Decision) (cache : Cache) (scope arm : Nat) :
    cachedQuery snapshot preview cache (replyQuery snapshot preview scope (some arm)) =
      ⟨some arm, cache, 0⟩ := rfl

private def sample : Snapshot :=
  ⟨fun _ => true, fun scope =>
    if scope = 9 then some ⟨4, 5, 6⟩
    else if scope = 1 then some ⟨0, 8, 12⟩
    else if scope = 2 then some ⟨2, 7, 9⟩
    else if scope = 3 then some ⟨3, 7, 8⟩ else none⟩

private def examplePreview : Option Decision := some ⟨9, 0⟩

theorem four_unknown_queries_share_one_source_read :
    let queries := [9, 1, 2, 3].map (fun scope => plan sample examplePreview (some scope))
    oldReads sample examplePreview queries = 3 ∧
      cachedReads sample examplePreview none queries = 1 := by decide

theorem absent_source_metadata_is_cached_too :
    let snapshot : Snapshot := ⟨fun _ => true, fun _ => none⟩
    let queries : List Query := [.source 1, .source 2, .source 3]
    oldReads snapshot examplePreview queries = 3 ∧
      cachedReads snapshot examplePreview none queries = 1 ∧
      (cachedQuery snapshot examplePreview (some none) (.source 2)).answer = none := by decide

theorem own_scope_keeps_its_arm_even_when_nonresident :
    let snapshot : Snapshot := ⟨fun _ => false, fun _ => none⟩
    oldQuery snapshot examplePreview (some 9) = some 0 ∧
      (cachedQuery snapshot examplePreview none (plan snapshot examplePreview (some 9))).answer = some 0 ∧
      (cachedQuery snapshot examplePreview none (plan snapshot examplePreview (some 9))).cache = none := by decide

private def changedSample : Snapshot :=
  ⟨sample.resident, fun scope => if scope = 9 then some ⟨9, 10, 11⟩ else sample.bounds scope⟩

/-- Negative control: this is why the cache cannot escape its immutable-image
borrow and be reused for another artifact. No live result is retained either. -/
theorem reusing_metadata_from_another_image_is_unsound :
    oldQuery changedSample examplePreview (some 1) = some 1 ∧
      (cachedQuery changedSample examplePreview (some (load sample examplePreview))
        (plan changedSample examplePreview (some 1))).answer = some 0 := by decide

#print axioms reordered_immutable_residency_is_exact
#print axioms cache_step_preserves_the_actual_query
#print axioms fresh_walk_is_exact
#print axioms caching_never_adds_a_preview_source_read

end Hibana.PreviewMetadata
