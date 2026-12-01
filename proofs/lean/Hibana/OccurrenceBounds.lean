import Hibana.SourceOccurrenceTrace

namespace Hibana.OccurrenceBounds
open EndpointDelegation

/-- These are the actual occurrence-cut constructors. An accepted or committed
    point may enter the history only when it is present and still pending. -/
theorem execution_points {source : Source} {initial last : SourceOccurrenceCut source}
    {points : List SourcePoint} (run : SourceOccurrenceExecution initial last points) :
    last.path = initial.path ∧ points.Nodup ∧
      ∀ q ∈ points, q ∈ sourceVisitPoints initial.path.bindings ∧ last.observed q = true := by
  induction run with
  | nil => simp
  | @tail before xs p after previous step ih =>
    obtain ⟨same,unique,seen⟩ := ih
    cases step with
    | advance member unobserved requires =>
      have fresh : p ∉ xs := by
        intro old
        have present := (seen p old).2
        rw [present] at unobserved
        contradiction
      refine ⟨same,List.nodup_append.mpr ⟨unique,by simp,?_⟩,?_⟩
      · intro a ha b hb
        obtain rfl := List.mem_singleton.mp hb
        rintro rfl
        exact fresh ha
      · intro q included
        rcases List.mem_append.mp included with old | added
        · obtain ⟨inDomain,observed⟩ := seen q old
          exact ⟨inDomain,by simp [observed]⟩
        · obtain rfl := List.mem_singleton.mp added
          exact ⟨by simpa [same] using member, by simp⟩

private theorem capacity {xs ys : List SourcePoint} (unique : xs.Nodup) (included : xs ⊆ ys) :
    xs.length ≤ ys.length := by
  induction xs generalizing ys with
  | nil => simp
  | cons a tail ih =>
    obtain ⟨fresh,uniq⟩ := List.nodup_cons.mp unique
    have present : a ∈ ys := included (by simp)
    obtain ⟨left, right, rfl⟩ := List.append_of_mem present
    have shrunk : tail ⊆ left ++ right := by
      intro b member
      have elsewhere := List.mem_append.mp (included (List.mem_cons_of_mem a member))
      rcases elsewhere with h | h
      · exact List.mem_append_left _ h
      · rcases List.mem_cons.mp h with rfl | later
        · exact False.elim (fresh member)
        · exact List.mem_append_right _ later
    have bound := Nat.succ_le_succ (ih uniq shrunk)
    simpa [List.length_append, Nat.add_assoc] using bound

theorem finite_plan_bound {source : Source} {initial last : SourceOccurrenceCut source}
    {points : List SourcePoint} (run : SourceOccurrenceExecution initial last points) :
    points.Nodup ∧ points.length ≤ (sourceVisitPoints initial.path.bindings).length := by
  obtain ⟨_,unique,row⟩ := execution_points run
  exact ⟨unique,capacity unique (fun _ mem => (row _ mem).1)⟩

/-- Quantifier order matters: one fixed finite plan cannot realize an unbounded
    family of histories. A different expansion may still be used per prefix. -/
theorem no_fixed_plan_for_all_lengths {source : Source} (plan : SourceOccurrenceCut source) :
    ¬ ∀ n, ∃ points last, SourceOccurrenceExecution (occurrenceCut plan []) last points ∧ n ≤ points.length := by
  intro allN
  obtain ⟨points,last,run,len⟩ := allN ((sourceVisitPoints plan.path.bindings).length+1)
  have bound := (finite_plan_bound run).2
  change points.length ≤ (sourceVisitPoints plan.path.bindings).length at bound
  omega

end Hibana.OccurrenceBounds
