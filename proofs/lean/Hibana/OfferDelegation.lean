import Hibana.EndpointTransfer

namespace Hibana.OfferDelegation
open EndpointTransfer

/-- Consecutive successful previews followed by ordinary requeue on this
carrier. Internal carrier states may differ after requeue. There is no
intervening receive, discard, close, abort, or other modeled operation. -/
inductive Requeues (c : CarrierSemantics) : c.State → List TransportFrame → c.State → Prop where
  | done (start) : Requeues c start [] start
  | more : c.pollReceive start = .delivered f borrowed →
      c.resolve borrowed .requeue = some restored → Requeues c restored fs last →
      Requeues c start (f :: fs) last

private theorem abstract_poll {c : CarrierSemantics} {abs : c.State → TransportBoundaryState}
    {fair : Prop} (order : CarrierProfile.ordered.Holds c abs fair)
    {atState offered} {f : TransportFrame} (polled : c.pollReceive atState = .delivered f offered) :
    (abs atState).pollReceive = .delivered f (abs offered) := by
  have h := order.2.1.pollExact atState
  rw [polled] at h
  simpa [CarrierPoll.map] using h.symm

theorem requeues_restore_and_expose_one_head {c : CarrierSemantics}
    {abs : c.State → TransportBoundaryState} {fair : Prop}
    (order : CarrierProfile.ordered.Holds c abs fair)
    {start last frames} (run : Requeues c start frames last) :
    abs last = abs start ∧
    ∀ f ∈ frames, ∃ borrowed, (abs last).pollReceive = .delivered f borrowed := by
  induction run with
  | done start => exact ⟨rfl,by simp⟩
  | more poll back _ ih =>
    have restored := ordered_profile_requeue_restores_abstract_state order poll back
    have same := ih.1.trans restored
    refine ⟨same, ?_⟩
    intro f mem
    rcases List.mem_cons.mp mem with rfl | old
    · exact ⟨_, same ▸ abstract_poll order poll⟩
    · exact ih.2 f old

/-- For a single issued binding whose in-flight frame matches the terminal
committed receipt, arbitrary successful preview/requeue cycles preserve the
FIFO head. Publication yields exactly one usable receiver value, no residual
in-flight authority for the binding, and no second receipt-based publication
without an intervening send. An accepted sender's private witness may persist. -/
theorem commit_after_requeues {c : CarrierSemantics} {abs : c.State → TransportBoundaryState}
    {fair : Prop} (order : CarrierProfile.ordered.Holds c abs fair)
    {start last offered committed frames} {f : TransportFrame} {before : TransportState}
    {s : Observation V TransportFrame} {remaining : List TransportFrame} (initialView receiver : V)
    (exec : Execution (initial initialView) s)
    (atStart : abs start = .idle before) (wf : before.WellFormed)
    (retried : Requeues c start frames last) (poll : c.pollReceive last = .delivered f offered)
    (commit : c.resolve offered .commit = some committed) (tracked : s.inFlight = f :: remaining) :
    (∀ previous ∈ frames, previous = f) ∧ s.usable = [] ∧
    ∃ next after, Step .receive s next ∧ next.usable = [receiver] ∧ next.inFlight = [] ∧
      abs committed = .idle after ∧ before.delivered < after.delivered ∧
      f.channel = before.channel ∧ f.sequence = before.delivered ∧
      ∀ (transport : TransportState) (another : V), observeReceive? next transport another = none := by
  obtain ⟨unchanged, heads⟩ := requeues_restore_and_expose_one_head order retried
  have exactPoll := abstract_poll order poll
  have allSame : ∀ previous ∈ frames, previous = f := by
    intro previous member
    obtain ⟨_, earlier⟩ := heads previous member
    exact (CarrierPoll.delivered.inj (earlier.symm.trans exactPoll)).1
  have bound := one_binding_has_at_most_one_transferable_authority exec
  simp only [Observation.authorityCount, tracked, List.length_cons] at bound
  have noOwner : s.usable = [] := List.length_eq_zero_iff.mp (by omega)
  have noOther : remaining = [] := List.length_eq_zero_iff.mp (by omega)
  obtain ⟨next, after, step, _, us, queue, dest, advances, ch, seqN⟩ :=
    ordered_carrier_commit_preserves_unique_authority order initialView receiver exec
      (unchanged.trans atStart) wf poll commit tracked
  have empty := queue.trans noOther
  refine ⟨allSame,noOwner,next,after,step,by simpa [noOwner] using us,empty,
    dest,advances,ch,seqN,?_⟩
  intro transport another
  cases hp : transport.pollReceive <;> simp [observeReceive?,hp,empty]

end Hibana.OfferDelegation
