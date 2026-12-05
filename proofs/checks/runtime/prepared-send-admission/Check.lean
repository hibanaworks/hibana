import Std

namespace EndpointSendAdmission

/-- Under the same actor lease an external callback can queue a retirement
    or publish a session fault. Another kernel entry cannot advance the actor. -/
inductive CallbackEffect (Facts Fault : Type)
  | retire (change : Facts → Facts)
  | fault (cause : Fault)

structure AdmissionState (Facts Fault : Type) where
  facts : Facts
  retired : Bool
  fault : Option Fault

def CallbackEffect.apply (state : AdmissionState Facts Fault) :
    CallbackEffect Facts Fault → AdmissionState Facts Fault
  | .retire change => { state with facts := change state.facts, retired := true }
  | .fault cause => { state with fault := state.fault.or (some cause) }

theorem fold_retirements_mark_changes (effects : List (CallbackEffect Facts Fault))
    (before : AdmissionState Facts Fault)
    (clean : (effects.foldl CallbackEffect.apply before).retired = false) :
    (effects.foldl CallbackEffect.apply before).facts = before.facts ∧
      before.retired = false := by
  induction effects generalizing before with
  | nil => exact ⟨rfl, clean⟩
  | cons effect rest ih =>
    have stable := ih (CallbackEffect.apply before effect) clean
    cases effect with
    | retire change => exact Bool.noConfusion stable.2
    | fault cause => exact stable

def revalidateAfterCallback (check : Facts → Verdict)
    (state : AdmissionState Facts Fault) : Except Fault Verdict :=
  match state.fault with
  | some cause => .error cause
  | none => .ok (check state.facts)

def reuseAfterCallback (check : Facts → Verdict) (prepared : Verdict)
    (state : AdmissionState Facts Fault) : Except Fault Verdict :=
  if state.retired then revalidateAfterCallback check state
  else
    match state.fault with
    | some cause => .error cause
    | none => .ok prepared

/-- Reuse is equivalent to rechecking for every callback sequence, given
    the original verdict and the actor lease's permitted effects. The
    argument also covers pending admission and terminal errors. -/
theorem reuse_preserves_admission (check : Facts → Verdict) (prepared : Verdict)
    (before : AdmissionState Facts Fault) (known : prepared = check before.facts)
    (effects : List (CallbackEffect Facts Fault)) :
    reuseAfterCallback check prepared (effects.foldl CallbackEffect.apply before) =
      revalidateAfterCallback check (effects.foldl CallbackEffect.apply before) := by
  cases dirty : (effects.foldl CallbackEffect.apply before).retired with
  | true => simp [reuseAfterCallback, dirty]
  | false =>
    rw [reuseAfterCallback, if_neg (by simp [dirty]), revalidateAfterCallback,
      (fold_retirements_mark_changes effects before dirty).1, known]

#print axioms fold_retirements_mark_changes
#print axioms reuse_preserves_admission

end EndpointSendAdmission
