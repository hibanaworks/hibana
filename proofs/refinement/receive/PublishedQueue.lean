import Std

namespace Hibana.PublishedQueue

structure Obs (K : Type) where
  key : K
  active : Bool
  complete : Bool

structure State (K : Type) where
  enqueued : List K
  pending : List K
  seen : List (Obs K)
  fault : Bool

def empty : State K := ⟨[], [], [], false⟩

/-- The phase and projection are sampled when the view reaches the kernel.
    The callback may have changed either since the view was queued. -/
inductive Run {K : Type} (decision : Bool → Bool → Bool) : State K → Prop
  | start : Run decision empty
  | push {s} (h : Run decision s) (k : K) :
    Run decision {s with enqueued := k::s.enqueued, pending := k::s.pending}
  | visit {s} (h : Run decision s) (o : Obs K) (rest : List K) (head : s.pending = o.key::rest) :
    Run decision {s with pending := rest, seen := o::s.seen, fault := s.fault || decision o.active o.complete}
  | peerFault {s} (h : Run decision s) : Run decision {s with fault := true}

theorem conservation [DecidableEq K] {dec s} (h : @Run K dec s) (k : K) :
    s.enqueued.count k = s.pending.count k + (s.seen.map Obs.key).count k := by
  induction h with
  | start => rfl
  | push h x ih => simp only [List.count_cons]; omega
  | visit h o rest head ih =>
    rw [head, List.count_cons] at ih
    simp only [List.map_cons, List.count_cons]
    omega
  | peerFault h ih => exact ih

theorem sampled_fault {dec s} (h : @Run K dec s) {o} (mem : o ∈ s.seen)
    (need : dec o.active o.complete = true) : s.fault = true := by
  induction h with
  | start => cases mem
  | push h k ih => exact ih mem
  | visit h v rest head ih =>
    simp only [List.mem_cons] at mem
    rcases mem with rfl | m
    · simp [need]
    · simp [ih m]
  | peerFault => rfl

theorem drained_counts [DecidableEq K] {dec s} (h : @Run K dec s)
    (done : s.pending = []) (k : K) :
    s.enqueued.count k = (s.seen.map Obs.key).count k := by
  have v := conservation h k
  simpa [done] using v

end Hibana.PublishedQueue
