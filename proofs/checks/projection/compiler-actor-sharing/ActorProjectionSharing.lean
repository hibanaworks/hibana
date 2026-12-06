import Hibana.ActorMeasuredExecution

/-!
Actor-keyed immutable construction, after fixing the source and source capacity.
The builder is arbitrary, so its entire result is retained, including resident
columns, counts, bytes, validation verdicts, and failures represented by Except.
No theorem equates different sources or capacities. Concrete corollaries use the
existing RustDescriptorImage, commit checker, and measured-history relation.
They preserve content-dependent predicates, not pointer addresses or the Rust
EventProgram::contains_row origin checks. Rust-to-Lean correspondence, CTFE
counts, and origin-sensitive behavior require the separate source review,
output comparison, and Rust regression evidence.
-/

namespace Hibana.ActorProjectionSharing

structure Context (Source : Type) where
  source : Source
  capacity : Nat

/-- The requested logical role is retained independently of the shared value. -/
structure RequestedProjection (Value : Type) where
  requestedRole : Nat
  artifact : Value

/-- One key for each demanded actor. Runtime state is absent from this table. -/
def demandedActors (resolve : Nat → Nat) : List Nat → List Nat
  | [] => []
  | role :: rest =>
      let tail := demandedActors resolve rest
      if resolve role ∈ tail then tail else resolve role :: tail

theorem every_requested_actor_is_demanded
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) : resolve role ∈ demandedActors resolve roles := by
  induction roles with
  | nil => simp at requested
  | cons head tail ih =>
      simp only [List.mem_cons] at requested
      rcases requested with rfl | inTail
      · by_cases already : resolve role ∈ demandedActors resolve tail
        · simpa only [demandedActors, if_pos already] using already
        · simp [demandedActors, already]
      · have found := ih inTail
        by_cases already : resolve head ∈ demandedActors resolve tail
        · simpa only [demandedActors, if_pos already] using found
        · simp [demandedActors, already, found]

theorem each_actor_is_built_at_most_once
    (resolve : Nat → Nat) (roles : List Nat) :
    (demandedActors resolve roles).Nodup := by
  induction roles with
  | nil => simp [demandedActors]
  | cons head tail ih =>
      simp only [demandedActors]
      split
      · exact ih
      · exact List.nodup_cons.mpr ⟨by assumption, ih⟩

theorem actor_build_count_does_not_exceed_requested_roles
    (resolve : Nat → Nat) (roles : List Nat) :
    (demandedActors resolve roles).length ≤ roles.length := by
  induction roles with
  | nil => simp [demandedActors]
  | cons head tail ih =>
      simp only [demandedActors]
      split <;> simp only [List.length_cons] <;> omega

def lookupActor {Value : Type} (actor : Nat) : List (Nat × Value) → Option Value
  | [] => none
  | (key, value) :: rest =>
      if actor = key then some value else lookupActor actor rest

def buildActorTable {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) : List (Nat × Value) :=
  (demandedActors resolve roles).map fun actor => (actor, build context actor)

theorem lookup_built_actor_is_exact {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (actors : List Nat) (actor : Nat) (present : actor ∈ actors) :
    lookupActor actor (actors.map fun key => (key, build context key)) =
      some (build context actor) := by
  induction actors with
  | nil => simp at present
  | cons head tail ih =>
      by_cases same : actor = head
      · subst head
        simp [lookupActor]
      · have inTail : actor ∈ tail := by
          simpa only [List.mem_cons, same, false_or] using present
        simpa [lookupActor, same] using ih inTail

def originalProjection {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (role : Nat) : RequestedProjection Value :=
  { requestedRole := role, artifact := build context (resolve role) }

def sharedProjection? {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat) :
    Option (RequestedProjection Value) :=
  (lookupActor (resolve role) (buildActorTable build context resolve roles)).map
    fun artifact => { requestedRole := role, artifact }

/-- Complete results are equal, including any Except failure or failed verdict. -/
theorem sharing_preserves_the_complete_construction {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) :
    sharedProjection? build context resolve roles role =
      some (originalProjection build context resolve role) := by
  unfold sharedProjection? buildActorTable
  rw [lookup_built_actor_is_exact build context (demandedActors resolve roles)
    (resolve role) (every_requested_actor_is_demanded resolve roles role requested)]
  rfl

theorem selected_projection_is_the_original {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) (selected : RequestedProjection Value)
    (found : sharedProjection? build context resolve roles role = some selected) :
    selected = originalProjection build context resolve role := by
  have exactResult := sharing_preserves_the_complete_construction
    build context resolve roles role requested
  exact Option.some.inj (found.symm.trans exactResult)

theorem the_requested_logical_role_is_preserved {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) (selected : RequestedProjection Value)
    (found : sharedProjection? build context resolve roles role = some selected) :
    selected.requestedRole = role := by
  rw [selected_projection_is_the_original build context resolve roles role requested selected found]
  rfl

theorem aliases_share_the_complete_value {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (left right : Nat) (same : resolve left = resolve right) :
    (originalProjection build context resolve left).artifact =
      (originalProjection build context resolve right).artifact := by
  exact congrArg (build context) same

/-- Sharing an actor does not merge distinct logical endpoint wrappers. -/
theorem different_logical_roles_remain_distinct {Source Value : Type}
    (build : Context Source → Nat → Value) (context : Context Source)
    (resolve : Nat → Nat) (left right : Nat) (different : left ≠ right) :
    originalProjection build context resolve left ≠
      originalProjection build context resolve right := by
  intro equal
  exact different (congrArg RequestedProjection.requestedRole equal)

/-- Observed results of the two retained validation stages, not new authority.
Operational claims below still use the existing source-derived checkers. -/
structure CheckedArtifact where
  image : RustDescriptorImage
  residentValidation : Bool
  sourceOrderValidation : Bool

/-- Whole-record equality includes global/local bytes, columns, counts, and
both retained validation verdicts. -/
theorem checked_artifact_and_validation_are_preserved {Source : Type}
    (build : Context Source → Nat → CheckedArtifact) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) (selected : RequestedProjection CheckedArtifact)
    (found : sharedProjection? build context resolve roles role = some selected) :
    selected.artifact = build context (resolve role) := by
  rw [selected_projection_is_the_original build context resolve roles role requested selected found]
  rfl

theorem existing_commit_predicate_is_preserved {Source : Type}
    (build : Context Source → Nat → CheckedArtifact) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) (selected : RequestedProjection CheckedArtifact)
    (found : sharedProjection? build context resolve roles role = some selected)
    (sample : ActorCommitObservation) (choreo : Choreo) :
    sample.check selected.artifact.image choreo =
      sample.check (build context (resolve role)).image choreo := by
  rw [checked_artifact_and_validation_are_preserved
    build context resolve roles role requested selected found]

theorem existing_commit_history_checker_is_preserved {Source : Type}
    (build : Context Source → Nat → CheckedArtifact) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) (selected : RequestedProjection CheckedArtifact)
    (found : sharedProjection? build context resolve roles role = some selected)
    (choreo : Choreo) (session : Nat)
    (first final : ActorProgressObservation) (records : List ActorCommitRecord) :
    actorCommitHistoryCheck selected.artifact.image choreo session first final records =
      actorCommitHistoryCheck (build context (resolve role)).image
        choreo session first final records := by
  rw [checked_artifact_and_validation_are_preserved
    build context resolve roles role requested selected found]

/-- Existing finite histories, reentry clears, and commit counts are admitted
under exactly the same content-dependent relation. Pointer origins and Rust
heap allocation are outside this statement. -/
theorem existing_measured_endpoint_histories_are_preserved {Source : Type}
    (build : Context Source → Nat → CheckedArtifact) (context : Context Source)
    (resolve : Nat → Nat) (roles : List Nat) (role : Nat)
    (requested : role ∈ roles) (selected : RequestedProjection CheckedArtifact)
    (found : sharedProjection? build context resolve roles role = some selected)
    (choreo : Choreo) (session : Nat)
    (first final : ActorProgressObservation × Nat) (cleared : List Nat) (writes : Nat) :
    ActorMeasuredHistory selected.artifact.image choreo session first final cleared writes ↔
      ActorMeasuredHistory (build context (resolve role)).image
        choreo session first final cleared writes := by
  rw [checked_artifact_and_validation_are_preserved
    build context resolve roles role requested selected found]

end Hibana.ActorProjectionSharing
