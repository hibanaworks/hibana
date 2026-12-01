import Hibana.SourceOccurrenceTrace

namespace Hibana.OccurrenceReplay
open EndpointDelegation

private theorem step_checked {before after : SourceOccurrenceCut s}
    (step : SourceOccurrenceStep before p after) : before.ready p = true := by
  cases step with
  | advance present pending ready =>
    unfold SourceOccurrenceCut.ready
    apply Bool.and_eq_true_iff.mpr
    refine ⟨Bool.and_eq_true_iff.mpr ⟨List.contains_iff_mem.mpr present, by simp [pending]⟩, ?_⟩
    apply List.all_eq_true.mpr
    intro prior _
    cases dep : sourcePointDepends before.expanded before.path.bindings prior p with
    | false => simp
    | true => simp [ready prior (source_point_dependency_check_is_exact.mp dep)]

private theorem step_unique {a b c : SourceOccurrenceCut s}
    (left : SourceOccurrenceStep a p b) (right : SourceOccurrenceStep a p c) : b = c := by
  cases left
  cases right
  rfl

/-- All candidate assignments are tried. The caller supplies only the observed
labels. Repeated labels need not determine their source occurrence. -/
def recognises {L : Type} [DecidableEq L] (plan : SourceOccurrenceCut s)
    (view : SourcePoint → L) (history : List SourcePoint) : List L → Bool
  | [] => true
  | label :: rest =>
    (sourceVisitPoints plan.path.bindings).any fun p =>
      decide (view p = label) && (occurrenceCut plan history).ready p &&
      recognises plan view (history ++ [p]) rest

private inductive Forward {s : Source} : SourceOccurrenceCut s → List SourcePoint → Prop where
  | nil (c) : Forward c []
  | cons : SourceOccurrenceStep c p d → Forward d ps → Forward c (p :: ps)

private theorem prepend_step {c d e : SourceOccurrenceCut s}
    (step : SourceOccurrenceStep c p d) (rest : SourceOccurrenceExecution d e ps) :
    SourceOccurrenceExecution c e (p :: ps) := by
  induction rest with
  | nil => exact .tail .nil step
  | tail earlier more ih => exact .tail ih more

private theorem forward_end {c : SourceOccurrenceCut s} (path : Forward c ps) :
    ∃ d, SourceOccurrenceExecution c d ps := by
  induction path with
  | nil => exact ⟨_, .nil⟩
  | cons step _ ih =>
    obtain ⟨_, rest⟩ := ih
    exact ⟨_, prepend_step step rest⟩

private theorem exec_prefix {c d : SourceOccurrenceCut s}
    (run : SourceOccurrenceExecution c d ps) (tail : Forward d qs) :
    Forward c (ps ++ qs) := by
  induction run generalizing qs with
  | nil => exact tail
  | tail earlier step ih =>
    simpa only [List.append_assoc, List.singleton_append] using ih (.cons step tail)

private theorem recognises_iff_forward {L : Type} [DecidableEq L]
    (plan : SourceOccurrenceCut s) (view : SourcePoint → L)
    (history : List SourcePoint) (word : List L) :
    recognises plan view history word = true ↔
    ∃ ps, ps.map view = word ∧ Forward (occurrenceCut plan history) ps := by
  induction word generalizing history with
  | nil =>
    constructor
    · intro _; exact ⟨[], rfl, .nil _⟩
    · intro _; rfl
  | cons label rest ih =>
    constructor
    · intro yes
      obtain ⟨p, _, ok⟩ := List.any_eq_true.mp yes
      obtain ⟨head, tail⟩ := Bool.and_eq_true_iff.mp ok
      obtain ⟨matchedLabel, ready⟩ := Bool.and_eq_true_iff.mp head
      obtain ⟨ps, labels, path⟩ := (ih _).mp tail
      exact ⟨p :: ps, by simp [of_decide_eq_true matchedLabel, labels],
        .cons (a_checked_occurrence_call_appends_exactly_its_source_point _ _ _ ready) path⟩
    · rintro ⟨ps, labels, path⟩
      cases path with
      | nil => cases labels
      | @cons _ p d ps step tail =>
        obtain ⟨atLabel, atRest⟩ := List.cons.inj labels
        have ready := step_checked step
        have canonical := a_checked_occurrence_call_appends_exactly_its_source_point _ _ _ ready
        have same := step_unique step canonical
        subst d
        apply List.any_eq_true.mpr
        have fields := Bool.and_eq_true_iff.mp (Bool.and_eq_true_iff.mp ready).1
        refine ⟨p, List.contains_iff_mem.mp fields.1, Bool.and_eq_true_iff.mpr ⟨?_, ?_⟩⟩
        · exact Bool.and_eq_true_iff.mpr ⟨decide_eq_true atLabel, ready⟩
        · exact (ih _).mpr ⟨ps, atRest, tail⟩

/-- Exact finite-word reconstruction for the original repository semantics, with
arbitrary label erasure, history and selected finite unfolding. No guessed
iteration indices or asserted source transitions are inputs to the checker. -/
theorem recognises_iff_original_execution {L : Type} [DecidableEq L]
    (plan : SourceOccurrenceCut s) (view : SourcePoint → L)
    (history : List SourcePoint) (word : List L) :
    recognises plan view history word = true ↔
    ∃ ps final, ps.map view = word ∧
      SourceOccurrenceExecution (occurrenceCut plan history) final ps := by
  rw [recognises_iff_forward]
  constructor
  · rintro ⟨ps, labels, path⟩
    obtain ⟨final, run⟩ := forward_end path
    exact ⟨ps, final, labels, run⟩
  · rintro ⟨ps, final, labels, run⟩
    exact ⟨ps, labels, by simpa using exec_prefix run (.nil _)⟩

end Hibana.OccurrenceReplay
