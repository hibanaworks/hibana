import Hibana.SourceResourceOrder

namespace Hibana.EndpointDelegation

/-- A characterization of compile-time symbolic ownership for one resource.
It is not an execution schedule or a new runtime ownership record. -/
def ownerAfterBindings (key : EndpointKey) : OwnerExpr → List (Nat × SymbolicBinding) → OwnerExpr
  | owner, [] => owner
  | owner, (_, binding) :: rest =>
      ownerAfterBindings key
        (if binding.message.payload = .endpoint key then binding.receiver else owner) rest

end Hibana.EndpointDelegation

namespace Hibana
open EndpointDelegation

theorem symbolic_owner_flow_composes
    (key : EndpointKey) (owner : OwnerExpr) (first second : List (Nat × SymbolicBinding)) :
    ownerAfterBindings key owner (first ++ second) =
      ownerAfterBindings key (ownerAfterBindings key owner first) second := by
  induction first generalizing owner with
  | nil => rfl
  | cons head tail ih => exact ih _

theorem symbolic_owner_flow_preserves_an_untouched_resource
    {key : EndpointKey} {owner : OwnerExpr} {bindings : List (Nat × SymbolicBinding)}
    (untouched : ∀ entry ∈ bindings, entry.2.message.payload ≠ .endpoint key) :
    ownerAfterBindings key owner bindings = owner := by
  induction bindings generalizing owner with
  | nil => rfl
  | cons head tail ih =>
      have atHead := untouched head (by simp)
      have atTail : ∀ entry ∈ tail, entry.2.message.payload ≠ .endpoint key := by
        intro entry member
        exact untouched entry (List.mem_cons_of_mem head member)
      simpa only [ownerAfterBindings, if_neg atHead] using (ih (owner := owner) atTail)

/-- On a selected path the last transfer supplies the owner of its resource.
An earlier prefix matters only when the rest never transfers that key. -/
theorem symbolic_owner_flow_uses_last_transfer
    (key : EndpointKey) (owner : OwnerExpr) (bindings : List (Nat × SymbolicBinding)) :
    ownerAfterBindings key owner bindings =
      (bindings.reverse.findSome? fun (_, binding) =>
        if binding.message.payload = .endpoint key then some binding.receiver else none).getD owner := by
  induction bindings generalizing owner with
  | nil => rfl
  | cons head tail ih =>
      rw [List.reverse_cons, List.findSome?_append]
      simp only [ownerAfterBindings, ih]
      cases tail.reverse.findSome? (fun (_, binding) =>
        if binding.message.payload = .endpoint key then some binding.receiver else none) <;>
        by_cases transferred : head.2.message.payload = .endpoint key <;>
        simp [transferred]

/-- A projected concrete receiver can replace the ownership query at its
transfer. Folding those bindings retains the physical owner after every
selected prefix, even if a receiving endpoint is itself delegated later. -/
theorem projected_transfer_receivers_preserve_owner
    (key : EndpointKey) (assignment : EndpointKey → Nat) (owner : OwnerExpr)
    (bindings : List (Nat × SymbolicBinding)) (receiver : Nat → Nat)
    (projected : ∀ entry ∈ bindings, receiver entry.1 = entry.2.receiver.eval assignment) :
    bindings.foldl (fun holder entry =>
      if entry.2.message.payload = .endpoint key then receiver entry.1 else holder)
      (owner.eval assignment) = (ownerAfterBindings key owner bindings).eval assignment := by
  induction bindings generalizing owner with
  | nil => rfl
  | cons entry rest ih =>
      have atHead := projected entry List.mem_cons_self
      have atTail : ∀ next ∈ rest, receiver next.1 = next.2.receiver.eval assignment :=
        fun next member => projected next (List.mem_cons_of_mem _ member)
      by_cases transferred : entry.2.message.payload = .endpoint key
      · simpa only [List.foldl_cons, ownerAfterBindings, if_pos transferred, atHead] using
          ih entry.2.receiver atTail
      · simpa only [List.foldl_cons, ownerAfterBindings, if_neg transferred] using ih owner atTail

/-- A selected suffix that restores the entry owner after a departure must
contain a return of that exact resource. This uses the source transfer fold,
including the instantiated owner of the receiver, rather than its role. -/
theorem restored_owner_requires_a_selected_return
    (key : EndpointKey) (assignment : EndpointKey → Nat) (entry : Nat)
    (remaining : List (Nat × SymbolicBinding)) (departed : OwnerExpr)
    (away : departed.eval assignment ≠ entry)
    (restored : (ownerAfterBindings key departed remaining).eval assignment = entry) :
    ∃ transfer ∈ remaining, transfer.2.message.payload = .endpoint key ∧
      transfer.2.receiver.eval assignment = entry := by
  induction remaining generalizing departed with
  | nil => exact False.elim (away restored)
  | cons head tail ih =>
      by_cases moves : head.2.message.payload = .endpoint key
      · by_cases returns : head.2.receiver.eval assignment = entry
        · exact ⟨head, List.mem_cons_self, moves, returns⟩
        · have rest : (ownerAfterBindings key head.2.receiver tail).eval assignment = entry := by
            simpa only [ownerAfterBindings, if_pos moves] using restored
          obtain ⟨transfer, member, payload, receiver⟩ := ih _ returns rest
          exact ⟨transfer, List.mem_cons_of_mem _ member, payload, receiver⟩
      · have rest : (ownerAfterBindings key departed tail).eval assignment = entry := by
          simpa only [ownerAfterBindings, if_neg moves] using restored
        obtain ⟨transfer, member, payload, receiver⟩ := ih _ away rest
        exact ⟨transfer, List.mem_cons_of_mem _ member, payload, receiver⟩

/-- Past the last possible use of another outgoing resource, a temporary
departure has a return and no such use can occur in its return interval.
The bound may include unselected arms and other components of the same role. -/
theorem late_temporary_departure_cannot_seed_obstruction
    (key : EndpointKey) (assignment : EndpointKey → Nat) (entry departure : Nat)
    (remaining : List (Nat × SymbolicBinding)) (departed : OwnerExpr)
    (possibleUses : List Nat) (beforeDeparture : ∀ use ∈ possibleUses, use < departure)
    (away : departed.eval assignment ≠ entry)
    (restored : (ownerAfterBindings key departed remaining).eval assignment = entry) :
    ∃ transfer ∈ remaining, transfer.2.message.payload = .endpoint key ∧
      transfer.2.receiver.eval assignment = entry ∧
      ∀ use ∈ possibleUses, ¬ (departure ≤ use ∧ use ≤ transfer.1) := by
  obtain ⟨transfer, member, payload, receiver⟩ :=
    restored_owner_requires_a_selected_return key assignment entry remaining departed away restored
  exact ⟨transfer, member, payload, receiver,
    fun use member range => (Nat.not_le_of_gt (beforeDeparture use member)) range.1⟩

/-- Once a resource reaches a sink, a source-conformant suffix cannot hand it
off again. `legal` ties each handoff's sender to the preceding ownership fold;
`sink` excludes that actor from every possible outgoing handoff in the suffix.
The runtime uses a mandatory causal notice to observe entry into this suffix.
That Rust/observation correspondence is a separate obligation. -/
theorem a_terminal_resource_owner_cannot_have_a_later_handoff
    {key : EndpointKey} {owner : OwnerExpr} {bindings : List (Nat × SymbolicBinding)}
    (assignment : EndpointKey → Nat) (actor : Nat)
    (initial : owner.eval assignment = actor)
    (legal : ∀ earlier entry suffix, bindings = earlier ++ entry :: suffix →
      entry.2.message.payload = .endpoint key →
      entry.2.sender.eval assignment = (ownerAfterBindings key owner earlier).eval assignment)
    (sink : ∀ entry ∈ bindings, entry.2.message.payload = .endpoint key →
      entry.2.sender.eval assignment ≠ actor) :
    (∀ entry ∈ bindings, entry.2.message.payload ≠ .endpoint key) ∧
      (ownerAfterBindings key owner bindings).eval assignment = actor := by
  induction bindings with
  | nil => exact ⟨by simp, initial⟩
  | cons head tail ih =>
      have untouched : head.2.message.payload ≠ .endpoint key := by
        intro moved
        have sender := legal [] head tail rfl moved
        exact sink head (by simp) moved (sender.trans initial)
      have tailLegal : ∀ earlier entry suffix, tail = earlier ++ entry :: suffix →
          entry.2.message.payload = .endpoint key →
          entry.2.sender.eval assignment = (ownerAfterBindings key owner earlier).eval assignment := by
        intro earlier entry suffix equal moved
        have sender := legal (head :: earlier) entry suffix (by simp [equal]) moved
        simpa only [ownerAfterBindings, if_neg untouched] using sender
      have tailSink : ∀ entry ∈ tail, entry.2.message.payload = .endpoint key →
          entry.2.sender.eval assignment ≠ actor := by
        intro entry member
        exact sink entry (List.mem_cons_of_mem head member)
      obtain ⟨rest, final⟩ := ih tailLegal tailSink
      refine ⟨?_, ?_⟩
      · intro entry member
        rcases List.mem_cons.mp member with same | member
        · simpa only [same] using untouched
        · exact rest entry member
      · simpa only [ownerAfterBindings, if_neg untouched] using final

/-- The normalizer's owner expression is exactly the source's per-resource
transfer fold. Independent parallel changes commute because the branches
cannot transfer/use the same resource. This adds no ordering between them. -/
theorem elaborated_owner_is_the_symbolic_binding_flow
    {source : Source} {resources : List EndpointKey} {owners : OwnerMap}
    {path : List Selection} {start : Nat} {run : Elaboration} (key : EndpointKey)
    (accepted : elaborate resources owners path source start = some run) :
    run.owners key = ownerAfterBindings key (owners key) run.bindings := by
  induction source generalizing owners start run with
  | send message =>
      simp only [elaborate] at accepted
      split at accepted
      next invalid => simp at accepted
      next valid =>
        cases payload : message.payload with
        | wire schema =>
            simp only [payload] at accepted
            have same := Option.some.inj accepted
            subst run
            simp [ownerAfterBindings, payload]
        | endpoint resource =>
            simp only [payload] at accepted
            have same := Option.some.inj accepted
            subst run
            simp [ownerAfterBindings, withOwner, payload, eq_comm]
  | seq left right leftIH rightIH =>
      change (elaborate resources owners path left start).bind _ = some run at accepted
      obtain ⟨leftRun, leftAt, tail⟩ := Option.bind_eq_some_iff.mp accepted
      obtain ⟨rightRun, rightAt, result⟩ := Option.bind_eq_some_iff.mp tail
      have same := Option.some.inj result
      subst run
      have leftFlow := leftIH leftAt
      have rightFlow := rightIH rightAt
      simpa only [symbolic_owner_flow_composes, ← leftFlow] using rightFlow
  | par left right leftIH rightIH =>
      obtain ⟨leftRun, rightRun, leftAt, rightAt, separated, rfl⟩ :=
        accepted_parallel_elaboration_has_separated_children accepted
      by_cases inLeft : key ∈ leftRun.resources
      · have excluded := separated_elaborations_forbid_transfer_use_overlap separated inLeft
        have noRight : ∀ entry ∈ rightRun.bindings, entry.2.message.payload ≠ .endpoint key := by
          intro ⟨event, binding⟩ member transfer
          exact excluded (selected_use_is_an_elaboration_use member (.inr (.inr transfer)))
        have ignores : ∀ owner, ownerAfterBindings key owner rightRun.bindings = owner := by
          intro owner
          exact symbolic_owner_flow_preserves_an_untouched_resource noRight
        have contains : leftRun.resources.contains key = true := by simpa using inLeft
        simpa only [contains, Bool.true_eq, if_true, symbolic_owner_flow_composes, ignores]
          using leftIH leftAt
      · have noLeft : ∀ entry ∈ leftRun.bindings, entry.2.message.payload ≠ .endpoint key := by
          intro ⟨event, binding⟩ member transfer
          exact inLeft (selected_transfer_is_an_elaboration_resource member transfer)
        have ignores : ownerAfterBindings key (owners key) leftRun.bindings = owners key :=
          symbolic_owner_flow_preserves_an_untouched_resource noLeft
        have contains : leftRun.resources.contains key = false := by simpa using inLeft
        simpa only [contains, Bool.false_eq, if_false, symbolic_owner_flow_composes, ignores]
          using rightIH rightAt
  | route resolver left right leftIH rightIH =>
      simp only [elaborate] at accepted
      split at accepted
      next invalid => simp at accepted
      next valid =>
        obtain ⟨arm, armAt, selected⟩ := Option.bind_eq_some_iff.mp accepted
        cases arm with
        | left => exact leftIH selected
        | right => exact rightIH selected
  | roll body bodyIH =>
      change (elaborate resources owners path body start).bind _ = some run at accepted
      obtain ⟨inner, innerAt, result⟩ := Option.bind_eq_some_iff.mp accepted
      have same := Option.some.inj result
      subst run
      have innerFlow : inner.owners key = ownerAfterBindings key (owners key) inner.bindings :=
        bodyIH innerAt
      exact innerFlow

theorem elaboration_cannot_change_an_untouched_owner
    {source : Source} {resources : List EndpointKey} {owners : OwnerMap}
    {path : List Selection} {start : Nat} {run : Elaboration} {key : EndpointKey}
    (accepted : elaborate resources owners path source start = some run)
    (untouched : key ∉ source.resources) : run.owners key = owners key := by
  have noTransfer : ∀ entry ∈ run.bindings, entry.2.message.payload ≠ .endpoint key := by
    intro entry member transfer
    rcases entry with ⟨event, binding⟩
    have fromSource : (event, binding.message) ∈ source.messageEntries start := by
      apply (elaboration_retains_exact_source_message_occurrences accepted).subset
      exact List.mem_map.mpr ⟨(event, binding), member, rfl⟩
    exact untouched (source_message_transfer_is_a_source_resource fromSource transfer)
  rw [elaborated_owner_is_the_symbolic_binding_flow key accepted]
  exact symbolic_owner_flow_preserves_an_untouched_resource noTransfer

end Hibana
