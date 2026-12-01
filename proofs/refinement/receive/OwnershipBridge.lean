import Image
import AccessOwners

/-!
Connect the checked ClosingViews admission slice to the existing owner model.

BorrowProjection is one field of the still-open concrete heap relation at the
entry cut: it must identify the same live allocation and RefCell as the
owner-model actor. No projection of the final borrow flag is assumed. A checked
run reaching actorDrop rules out a nonzero entry flag, so the entry snapshot's
free condition is derived. The model destruction event constructed below is
admissible on that entry snapshot, not an execution of the intervening metadata
updates. These lemmas do not establish the whole heap relation's preservation,
allocation provenance, every callback's ScopeTrace, the optional pre-drain, or
the effects of ResidentActor::drop after its invocation.
-/

namespace Hibana.ActorRetentionOwnership
open Hibana.ActorRetention Hibana.AccessOwners

def BorrowProjection {Value : Type} (world : World Value) (actor : Nat) (flag : Int) : Prop :=
  world.held actor = none ↔ flag = 0

abbrev ClosingRun (views : Nat) (flag : Int) (last : Config) : Prop :=
  Run Hibana.RetentionImage.program (entry Hibana.RetentionImage.start views flag) last

/-- The actual emitted instruction image supplies the successful probe and its
release. A successful probe is not incorrectly retained through actor Drop. -/
theorem source_drop_cut_has_no_live_view_or_borrow
    {views : Nat} {flag : Int} {last : Config}
    (run : ClosingRun views flag last)
    (atDrop : Hibana.RetentionImage.program[last.pc]? = some .actorDrop) :
    last.state.liveViews = 0 ∧ last.state.borrowFlag = 0 ∧ last.state.probe = .releasedOk :=
  actor_drop_requires_zero_and_released_probe Hibana.RetentionImage.checked run atDrop

/-- Applies even when the actual live-view count is zero. The state is taken
after the optional drain; proving that drain preserves the enclosing owner is
a separate obligation rather than a stuttering hypothesis here. -/
theorem source_held_actor_cannot_reach_drop
    {Value : Type} {world : World Value} {actor ticket views : Nat}
    {flag : Int} {last : Config}
    (projection : BorrowProjection world actor flag)
    (held : world.held actor = some ticket)
    (run : ClosingRun views flag last) :
    Hibana.RetentionImage.program[last.pc]? ≠ some .actorDrop := by
  have borrowed : flag ≠ 0 := by
    intro zeroFlag
    have free := projection.mpr zeroFlag
    rw [held] at free
    cases free
  exact borrowed_actor_never_reaches_drop Hibana.RetentionImage.checked borrowed run

/-- Supply the free premise for Step.destroy on the entry ownership snapshot.
A nonzero entry flag would prevent the checked run from reaching actorDrop.
This uses no final-state BorrowProjection or assumed whole-heap preservation. -/
theorem source_drop_supplies_destroy_free
    {Value : Type} {world : World Value} {actor views : Nat}
    {flag : Int} {last : Config}
    (projection : BorrowProjection world actor flag)
    (run : ClosingRun views flag last)
    (atDrop : Hibana.RetentionImage.program[last.pc]? = some .actorDrop) :
    world.held actor = none := by
  have initiallyFree : flag = 0 := by
    by_cases free : flag = 0
    · exact free
    · exact False.elim
        (borrowed_actor_never_reaches_drop Hibana.RetentionImage.checked free run atDrop)
  exact projection.mpr initiallyFree

def destroyed {Value : Type} (owner : Nat → Nat) (world : World Value)
    (actor : Nat) (replacement : Nat → Value) : World Value :=
  { world with memory := fun address => if owner address = actor then replacement address else world.memory address }

/-- An admissible primitive event on the entry ownership snapshot. This is not
a refinement of all intervening metadata updates or of an entire Rust destructor
including nested callbacks. Those actual worlds still require the common R. -/
theorem source_drop_admits_owner_destruction
    {Value : Type} (owner : Nat → Nat) (world : World Value)
    (actor : Nat) (replacement : Nat → Value)
    {views : Nat} {flag : Int} {last : Config}
    (projection : BorrowProjection world actor flag)
    (run : ClosingRun views flag last)
    (atDrop : Hibana.RetentionImage.program[last.pc]? = some .actorDrop) :
    Step owner world (destroyed owner world actor replacement) := by
  exact Step.destroy (owner := owner) world actor replacement
    (source_drop_supplies_destroy_free projection run atDrop)

/-- The admitted model event composes with existing protected-field preservation.
This establishes no actual-Rust History or ScopeTrace: both the metadata prefix
and destructor effects still need their own concrete field projection. -/
theorem admitted_destruction_preserves_existing_protected_fields
    {Value : Type} (owner : Nat → Nat) (world : World Value)
    (actor : Nat) (replacement : Nat → Value)
    {root outerTicket boundary views : Nat} {flag : Int} {last : Config}
    (projection : BorrowProjection world actor flag)
    (run : ClosingRun views flag last)
    (atDrop : Hibana.RetentionImage.program[last.pc]? = some .actorDrop)
    (outerProtection : Protected root outerTicket boundary world) :
    Protected root outerTicket boundary (destroyed owner world actor replacement) ∧
      ∀ address, owner address = root →
        (destroyed owner world actor replacement).memory address = world.memory address := by
  have step := source_drop_admits_owner_destruction owner world actor replacement
    projection run atDrop
  exact ⟨step_preserves_outer_guard step outerProtection,
    fun address belongs => step_preserves_outer_fields step outerProtection belongs⟩

end Hibana.ActorRetentionOwnership
