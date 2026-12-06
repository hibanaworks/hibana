import Std

/-!
The resolved-owner refinement law used by the Roll-local cache.

`OwnerTree` is a pure decision-tree model of prefix ownership. This file proves
the refinement law for its executable partial resolver, and separately proves
that a component-checked role cache preserves an arbitrary query's complete
`Except` result when that query satisfies the law.

The source-prefix Rust Query, its closed-roll treatment, and its correspondence
to this model are an explicit implementation boundary. This is not a proof of
the Rust interpreter, array bounds, ownership validation, or its resource cost.
-/

namespace Hibana.EntryOwnerRefinement

def PartialPath (Scope : Type) := Scope → Option Bool

def Refines {Scope : Type} (after before : PartialPath Scope) : Prop :=
  ∀ scope arm, before scope = some arm → after scope = some arm

theorem refines_refl {Scope : Type} (path : PartialPath Scope) : Refines path path := by
  intro scope arm selected
  exact selected

theorem refines_trans {Scope : Type} {first second third : PartialPath Scope}
    (later : Refines third second) (earlier : Refines second first) :
    Refines third first := by
  intro scope arm selected
  exact later scope arm (earlier scope arm selected)

theorem selecting_an_unselected_scope_refines {Scope : Type} [DecidableEq Scope]
    (path : PartialPath Scope) (scope : Scope) (arm : Bool)
    (unselected : path scope = none) :
    Refines (fun candidate => if candidate = scope then some arm else path candidate) path := by
  intro candidate selected present
  by_cases same : candidate = scope
  · subst candidate
    rw [unselected] at present
    cases present
  · simpa only [if_neg same] using present

inductive OwnerTree (Scope Actor : Type) where
  | actor : Actor → OwnerTree Scope Actor
  | choice : Scope → OwnerTree Scope Actor → OwnerTree Scope Actor → OwnerTree Scope Actor

def resolve {Scope Actor : Type} [DecidableEq Actor] :
    OwnerTree Scope Actor → PartialPath Scope → Option Actor
  | .actor actor, _ => some actor
  | .choice scope left right, path =>
      match path scope with
      | some false => resolve left path
      | some true => resolve right path
      | none =>
          match resolve left path, resolve right path with
          | some leftActor, some rightActor =>
              if leftActor = rightActor then some leftActor else none
          | _, _ => none

theorem resolved_owner_refines {Scope Actor : Type} [DecidableEq Actor]
    (tree : OwnerTree Scope Actor) (before after : PartialPath Scope) (actor : Actor)
    (refinement : Refines after before) (known : resolve tree before = some actor) :
    resolve tree after = some actor := by
  induction tree generalizing before after actor with
  | actor value =>
      simpa only [resolve] using known
  | choice scope left right leftIH rightIH =>
      cases beforeScope : before scope with
      | none =>
          cases leftBefore : resolve left before with
          | none => simp [resolve, beforeScope, leftBefore] at known
          | some leftActor =>
              cases rightBefore : resolve right before with
              | none => simp [resolve, beforeScope, leftBefore, rightBefore] at known
              | some rightActor =>
                  by_cases same : leftActor = rightActor
                  · subst rightActor
                    have actorEq : leftActor = actor := by
                      simpa [resolve, beforeScope, leftBefore, rightBefore] using known
                    subst actor
                    have leftAfter := leftIH before after leftActor refinement leftBefore
                    have rightAfter := rightIH before after leftActor refinement rightBefore
                    cases afterScope : after scope with
                    | none => simp [resolve, afterScope, leftAfter, rightAfter]
                    | some arm =>
                        cases arm <;> simp [resolve, afterScope, leftAfter, rightAfter]
                  · simp [resolve, beforeScope, leftBefore, rightBefore, same] at known
      | some arm =>
          have afterScope := refinement scope arm beforeScope
          cases arm with
          | false =>
              have leftBefore : resolve left before = some actor := by
                simpa [resolve, beforeScope] using known
              simpa [resolve, afterScope] using
                leftIH before after actor refinement leftBefore
          | true =>
              have rightBefore : resolve right before = some actor := by
                simpa [resolve, beforeScope] using known
              simpa [resolve, afterScope] using
                rightIH before after actor refinement rightBefore

structure EndpointKey where
  component : Nat
  role : Nat
  deriving DecidableEq

structure Entry (Actor : Type) where
  component : Nat
  actor : Actor

def Cache (Actor : Type) := Nat → Option (Entry Actor)

def lookup {Actor : Type} (cache : Cache Actor) (key : EndpointKey) : Option Actor :=
  match cache key.role with
  | some entry => if entry.component = key.component then some entry.actor else none
  | none => none

def insert {Actor : Type} (cache : Cache Actor) (key : EndpointKey) (actor : Actor) :
    Cache Actor :=
  fun role => if role = key.role then some ⟨key.component, actor⟩ else cache role

theorem inserted_full_key_is_found {Actor : Type}
    (cache : Cache Actor) (key : EndpointKey) (actor : Actor) :
    lookup (insert cache key actor) key = some actor := by
  simp [lookup, insert]

theorem same_role_different_component_is_a_miss {Actor : Type}
    (cache : Cache Actor) (key other : EndpointKey) (actor : Actor)
    (sameRole : other.role = key.role) (different : key.component ≠ other.component) :
    lookup (insert cache key actor) other = none := by
  simp [lookup, insert, sameRole, different]

theorem another_role_is_unchanged {Actor : Type}
    (cache : Cache Actor) (key other : EndpointKey) (actor : Actor)
    (different : other.role ≠ key.role) :
    lookup (insert cache key actor) other = lookup cache other := by
  simp [lookup, insert, different]

def QueryRefines {Scope Actor Error : Type}
    (query : EndpointKey → PartialPath Scope → Except Error Actor) : Prop :=
  ∀ key before after actor, Refines after before →
    query key before = .ok actor → query key after = .ok actor

def CacheSound {Scope Actor Error : Type} (cache : Cache Actor)
    (before : PartialPath Scope)
    (query : EndpointKey → PartialPath Scope → Except Error Actor) : Prop :=
  ∀ key actor, lookup cache key = some actor → query key before = .ok actor

theorem inserting_a_resolved_query_preserves_cache_soundness {Scope Actor Error : Type}
    (cache : Cache Actor) (before : PartialPath Scope)
    (query : EndpointKey → PartialPath Scope → Except Error Actor)
    (sound : CacheSound cache before query) (key : EndpointKey) (actor : Actor)
    (known : query key before = .ok actor) :
    CacheSound (insert cache key actor) before query := by
  intro other observed found
  by_cases sameRole : other.role = key.role
  · by_cases sameComponent : key.component = other.component
    · have sameKey : other = key := by
        cases other
        cases key
        simp_all
      subst other
      have sameActor : actor = observed := by
        simpa [lookup, insert] using found
      simpa only [sameActor] using known
    · simp [lookup, insert, sameRole, sameComponent] at found
  · apply sound other observed
    simpa [lookup, insert, sameRole] using found

def cachedQuery {Scope Actor Error : Type} (cache : Cache Actor)
    (query : EndpointKey → PartialPath Scope → Except Error Actor)
    (key : EndpointKey) (path : PartialPath Scope) : Except Error Actor :=
  match lookup cache key with
  | some actor => .ok actor
  | none => query key path

theorem cache_preserves_the_complete_query_result {Scope Actor Error : Type}
    (cache : Cache Actor) (query : EndpointKey → PartialPath Scope → Except Error Actor)
    (before after : PartialPath Scope) (key : EndpointKey)
    (queryLaw : QueryRefines query) (sound : CacheSound cache before query)
    (refinement : Refines after before) :
    cachedQuery cache query key after = query key after := by
  cases hit : lookup cache key with
  | none => simp [cachedQuery, hit]
  | some actor =>
      have known := queryLaw key before after actor refinement (sound key actor hit)
      simp [cachedQuery, hit, known]

theorem cache_miss_uses_the_original_query {Scope Actor Error : Type}
    (cache : Cache Actor) (query : EndpointKey → PartialPath Scope → Except Error Actor)
    (key : EndpointKey) (path : PartialPath Scope) (miss : lookup cache key = none) :
    cachedQuery cache query key path = query key path := by
  simp [cachedQuery, miss]

end Hibana.EntryOwnerRefinement
