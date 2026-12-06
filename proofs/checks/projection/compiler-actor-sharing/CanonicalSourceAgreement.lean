import Hibana.DescriptorImage

/-! Pure-value factoring of the source-agreement stage. The cached entry point
accepts local data and constructs its image with the fixed program. The general
checker reads an arbitrary image's own program. Mapping these constructors to
Rust is a source correspondence obligation. No pointer identity or arbitrary
Rust image is certified by this model alone. -/
namespace Hibana.CanonicalSourceAgreement

structure Context (Source Program : Type) where
  source : Source
  capacity : Nat
  program : Program
  hasActorData : Bool

structure Image (Program Local : Type) where
  program : Program
  localRows : Local

def canonicalImage {Program Local : Type} (program : Program) (localRows : Local) :
    Image Program Local := { program, localRows }

theorem canonical_constructor_retains_the_exact_program {Program Local : Type}
    (program : Program) (localRows : Local) :
    (canonicalImage program localRows).program = program := rfl

theorem canonical_constructor_retains_local_data {Program Local : Type}
    (program : Program) (localRows : Local) :
    (canonicalImage program localRows).localRows = localRows := rfl

/-- The non-owned case keeps its guard inside the shared constant. -/
def sharedAgreement {Source Program : Type}
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool) : Bool :=
  if context.hasActorData then agreement context.source context.capacity context.program
  else true

/-- Result may include failures. The complete local-check result is retained. -/
def generalCheck {Source Program Local Result : Type}
    (accepted rejected : Result) (localCheck : Image Program Local → Result)
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (image : Image Program Local) : Result :=
  if context.hasActorData then
    if agreement context.source context.capacity image.program then localCheck image
    else rejected
  else accepted

/-- No arbitrary image can be supplied to this entry point. -/
def canonicalCheck {Source Program Local Result : Type}
    (accepted rejected : Result) (localCheck : Image Program Local → Result)
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (localRows : Local) : Result :=
  if context.hasActorData then
    if sharedAgreement context agreement then
      localCheck (canonicalImage context.program localRows)
    else rejected
  else accepted

theorem caching_source_agreement_preserves_the_complete_result
    {Source Program Local Result : Type}
    (accepted rejected : Result) (localCheck : Image Program Local → Result)
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (localRows : Local) :
    canonicalCheck accepted rejected localCheck context agreement localRows =
      generalCheck accepted rejected localCheck context agreement
        (canonicalImage context.program localRows) := by
  unfold canonicalCheck generalCheck sharedAgreement
  cases context.hasActorData <;> rfl

theorem ordinary_sources_preserve_the_existing_success_case
    {Source Program Local Result : Type}
    (accepted rejected : Result) (localCheck : Image Program Local → Result)
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (image : Image Program Local) (ordinary : context.hasActorData = false) :
    generalCheck accepted rejected localCheck context agreement image = accepted := by
  unfold generalCheck
  simp [ordinary]

theorem ordinary_source_shared_constant_is_guarded {Source Program : Type}
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (ordinary : context.hasActorData = false) :
    sharedAgreement context agreement = true := by
  unfold sharedAgreement
  simp [ordinary]

theorem an_agreeing_canonical_image_still_runs_its_local_check
    {Source Program Local Result : Type}
    (accepted rejected : Result) (localCheck : Image Program Local → Result)
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (localRows : Local) (owned : context.hasActorData = true)
    (agrees : agreement context.source context.capacity context.program = true) :
    canonicalCheck accepted rejected localCheck context agreement localRows =
      localCheck (canonicalImage context.program localRows) := by
  unfold canonicalCheck sharedAgreement
  simp [owned, agrees]

theorem a_foreign_image_is_checked_against_its_own_program
    {Source Program Local Result : Type}
    (accepted rejected : Result) (localCheck : Image Program Local → Result)
    (context : Context Source Program) (agreement : Source → Nat → Program → Bool)
    (image : Image Program Local) (owned : context.hasActorData = true)
    (disagrees : agreement context.source context.capacity image.program = false) :
    generalCheck accepted rejected localCheck context agreement image = rejected := by
  unfold generalCheck
  simp [owned, disagrees]

end Hibana.CanonicalSourceAgreement
