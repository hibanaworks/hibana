import Std

/-! Origin-only pruning of the first-witness causal scan. The scope predicate
matches indexed source order. Rust representation correspondence is external. -/
namespace Hibana.OriginPrune

structure Scope where
  start : Nat
  split : Nat
  stop : Nat
  deriving DecidableEq

def Excludes (scope : Scope) (first last : Nat) : Prop :=
  scope.start ≤ first ∧ first < scope.split ∧ scope.split ≤ last ∧ last < scope.stop

def Before (scopes : List Scope) (first last : Nat) : Prop :=
  first < last ∧ ∀ scope ∈ scopes, ¬Excludes scope first last

instance (scopes : List Scope) (first last : Nat) : Decidable (Before scopes first last) := by
  unfold Before Excludes
  infer_instance

/-- No laminar-scope assumption is needed for this order law. -/
theorem before_transitive (scopes : List Scope) (first middle last : Nat)
    (left : Before scopes first middle) (right : Before scopes middle last) :
    Before scopes first last := by
  have firstMiddle := left.1
  have middleLast := right.1
  refine ⟨Nat.lt_trans firstMiddle middleLast, ?_⟩
  intro scope member excluded
  by_cases middleLeft : middle < scope.split
  · apply right.2 scope member
    rcases excluded with ⟨startFirst, firstSplit, splitLast, lastStop⟩
    exact ⟨by omega, middleLeft, splitLast, lastStop⟩
  · apply left.2 scope member
    rcases excluded with ⟨startFirst, firstSplit, splitLast, lastStop⟩
    exact ⟨startFirst, firstSplit, by omega, by omega⟩

theorem excluded_right_arm_is_unreachable (scopes : List Scope) (scope : Scope)
    (first event : Nat) (member : scope ∈ scopes)
    (originLeft : scope.start ≤ first ∧ first < scope.split)
    (eventRight : scope.split ≤ event ∧ event < scope.stop) :
    ¬Before scopes first event := by
  intro ordered
  exact ordered.2 scope member ⟨originLeft.1, originLeft.2, eventRight.1, eventRight.2⟩

abbrev Witnesses (Actor : Type) := Actor → Option Nat

def Reachable {Actor : Type} (scopes : List Scope) (first : Nat)
    (witnesses : Witnesses Actor) : Prop :=
  ∀ actor prior, witnesses actor = some prior → prior = first ∨ Before scopes first prior

def initial {Actor : Type} [DecidableEq Actor] (first : Nat)
    (origin : Actor) (receiver : Option Actor) : Witnesses Actor :=
  fun actor => if actor = origin ∨ some actor = receiver then some first else none

theorem initial_witnesses_are_reachable {Actor : Type} [DecidableEq Actor]
    (scopes : List Scope) (first : Nat) (origin : Actor) (receiver : Option Actor) :
    Reachable scopes first (initial first origin receiver) := by
  intro actor prior found
  simp only [initial] at found
  split at found
  · exact .inl (Option.some.inj found).symm
  · contradiction

theorem extending_a_witness_is_reachable {Actor : Type} (scopes : List Scope)
    (first event : Nat) (witnesses : Witnesses Actor)
    (reachable : Reachable scopes first witnesses) (actor : Actor) (prior : Nat)
    (found : witnesses actor = some prior) (edge : Before scopes prior event) :
    Before scopes first event := by
  rcases reachable actor prior found with same | earlier
  · simpa only [same] using edge
  · exact before_transitive scopes first prior event earlier edge

theorem no_witness_can_reach_a_pruned_event {Actor : Type} (scopes : List Scope)
    (first event : Nat) (witnesses : Witnesses Actor)
    (reachable : Reachable scopes first witnesses)
    (blocked : ¬Before scopes first event) (actor : Actor) (prior : Nat)
    (found : witnesses actor = some prior) : ¬Before scopes prior event := by
  intro edge
  exact blocked (extending_a_witness_is_reachable scopes first event witnesses
    reachable actor prior found edge)

/-- The existing first-witness retention rule is unchanged. -/
def record {Actor : Type} [DecidableEq Actor]
    (witnesses : Witnesses Actor) (receiver : Actor) (event : Nat) : Witnesses Actor :=
  if witnesses receiver = none then
    fun actor => if actor = receiver then some event else witnesses actor
  else witnesses

theorem recording_a_reachable_event_preserves_invariant {Actor : Type} [DecidableEq Actor]
    (scopes : List Scope) (first event : Nat) (witnesses : Witnesses Actor)
    (receiver : Actor) (reachable : Reachable scopes first witnesses)
    (eventReachable : Before scopes first event) :
    Reachable scopes first (record witnesses receiver event) := by
  intro actor prior found
  by_cases absent : witnesses receiver = none
  · by_cases same : actor = receiver
    · have equal : event = prior := by simpa [record, absent, same] using found
      exact .inr (by simpa only [equal] using eventReachable)
    · apply reachable actor prior
      simpa [record, absent, same] using found
  · apply reachable actor prior
    simpa [record, absent] using found

structure Event (Actor : Type) where
  sender : Option Actor
  receiver : Option Actor
  present : Bool
  terminal : Bool

/-- None is an early positive return; Some retains the exact witness table.
All context-dependent fields are arbitrary inputs to the model. -/
def step {Actor : Type} [DecidableEq Actor] (scopes : List Scope)
    (event : Nat) (message : Event Actor) (witnesses : Witnesses Actor) :
    Option (Witnesses Actor) :=
  match message.sender with
  | none => some witnesses
  | some actor =>
    match witnesses actor with
    | none => some witnesses
    | some prior =>
      if Before scopes prior event then
        if message.present then
          match message.receiver with
          | none => some witnesses
          | some receiver =>
            if message.terminal then none else some (record witnesses receiver event)
        else some witnesses
      else some witnesses

theorem pruned_event_is_exactly_inert {Actor : Type} [DecidableEq Actor]
    (scopes : List Scope) (first event : Nat) (message : Event Actor)
    (witnesses : Witnesses Actor) (reachable : Reachable scopes first witnesses)
    (blocked : ¬Before scopes first event) :
    step scopes event message witnesses = some witnesses := by
  cases sender : message.sender with
  | none => simp [step, sender]
  | some actor =>
    cases prior : witnesses actor with
    | none => simp [step, sender, prior]
    | some predecessor =>
      have impossible := no_witness_can_reach_a_pruned_event scopes first event witnesses
        reachable blocked actor predecessor prior
      simp [step, sender, prior, impossible]

def scan {Actor : Type} [DecidableEq Actor] (scopes : List Scope) :
    List (Nat × Event Actor) → Witnesses Actor → Option (Witnesses Actor)
  | [], witnesses => some witnesses
  | (event, message) :: rest, witnesses =>
      match step scopes event message witnesses with
      | none => none
      | some after => scan scopes rest after

/-- Replacing an unreachable contiguous block by a jump preserves the positive
return and the exact first-witness state supplied to every suffix. -/
theorem skip_unreachable_block_is_exact {Actor : Type} [DecidableEq Actor]
    (scopes : List Scope) (first : Nat) (block suffix : List (Nat × Event Actor))
    (witnesses : Witnesses Actor) (reachable : Reachable scopes first witnesses)
    (blocked : ∀ entry ∈ block, ¬Before scopes first entry.1) :
    scan scopes (block ++ suffix) witnesses = scan scopes suffix witnesses := by
  induction block with
  | nil => rfl
  | cons entry rest ih =>
      have inert := pruned_event_is_exactly_inert scopes first entry.1 entry.2 witnesses
        reachable (blocked entry (by simp))
      simp only [List.cons_append, scan, inert]
      apply ih
      intro item member
      exact blocked item (by simp [member])

theorem skip_exclusion_right_arm_is_exact {Actor : Type} [DecidableEq Actor]
    (scopes : List Scope) (scope : Scope) (first : Nat)
    (block suffix : List (Nat × Event Actor)) (witnesses : Witnesses Actor)
    (member : scope ∈ scopes)
    (originLeft : scope.start ≤ first ∧ first < scope.split)
    (within : ∀ entry ∈ block, scope.split ≤ entry.1 ∧ entry.1 < scope.stop)
    (reachable : Reachable scopes first witnesses) :
    scan scopes (block ++ suffix) witnesses = scan scopes suffix witnesses := by
  apply skip_unreachable_block_is_exact scopes first block suffix witnesses reachable
  intro entry included
  exact excluded_right_arm_is_unreachable scopes scope first entry.1 member
    originLeft (within entry included)

/-- Par and Route have the same exclusion geometry. Seq adds no excluded arm. -/
inductive Shape where
  | event
  | seq (left right : Shape)
  | branch (left right : Shape)
  | roll (body : Shape)

def Shape.events : Shape → Nat
  | .event => 1
  | .seq left right | .branch left right => left.events + right.events
  | .roll body => body.events

theorem events_positive (source : Shape) : 0 < source.events := by
  induction source <;> simp_all [Shape.events] <;> omega

/-- Innermost to outermost, matching event_scopes[first].1 and parent links. -/
def Shape.exclusions : Shape → Nat → Nat → List Scope
  | .event, _, _ => []
  | .seq left right, start, first =>
      if first < start + left.events then left.exclusions start first
      else right.exclusions (start + left.events) first
  | .branch left right, start, first =>
      if first < start + left.events then
        left.exclusions start first ++
          [⟨start, start + left.events, start + left.events + right.events⟩]
      else right.exclusions (start + left.events) first
  | .roll body, start, first => body.exclusions start first

theorem exclusion_bounds (source : Shape) (start first : Nat) (scope : Scope)
    (inside : start ≤ first ∧ first < start + source.events)
    (member : scope ∈ source.exclusions start first) :
    start ≤ scope.start ∧ scope.start ≤ first ∧ first < scope.split ∧
      scope.split < scope.stop ∧ scope.stop ≤ start + source.events := by
  induction source generalizing start with
  | event => simp [Shape.exclusions] at member
  | roll body ih => exact ih start inside member
  | seq left right ihLeft ihRight =>
      by_cases inLeft : first < start + left.events
      · simp [Shape.exclusions, inLeft] at member
        have bounds := ihLeft start ⟨inside.1, inLeft⟩ member
        simp only [Shape.events]
        omega
      · simp [Shape.exclusions, inLeft] at member
        have rightInside : start + left.events ≤ first ∧
            first < (start + left.events) + right.events := by
          simp only [Shape.events] at inside
          omega
        have bounds := ihRight (start + left.events) rightInside member
        simp only [Shape.events]
        omega
  | branch left right ihLeft ihRight =>
      by_cases inLeft : first < start + left.events
      · simp only [Shape.exclusions, if_pos inLeft, List.mem_append, List.mem_singleton] at member
        rcases member with child | own
        · have bounds := ihLeft start ⟨inside.1, inLeft⟩ child
          simp only [Shape.events]
          omega
        · subst scope
          have positive := events_positive right
          simp only [Shape.events]
          exact ⟨by omega, inside.1, inLeft, by omega, by omega⟩
      · simp [Shape.exclusions, inLeft] at member
        have rightInside : start + left.events ≤ first ∧
            first < (start + left.events) + right.events := by
          simp only [Shape.events] at inside
          omega
        have bounds := ihRight (start + left.events) rightInside member
        simp only [Shape.events]
        omega

theorem exclusion_chain_is_disjoint_and_increasing (source : Shape) (start first : Nat)
    (inside : start ≤ first ∧ first < start + source.events) :
    (source.exclusions start first).Pairwise (fun inner outer => inner.stop ≤ outer.split) := by
  induction source generalizing start with
  | event => simp [Shape.exclusions]
  | roll body ih => exact ih start inside
  | seq left right ihLeft ihRight =>
      by_cases inLeft : first < start + left.events
      · simpa [Shape.exclusions, inLeft] using ihLeft start ⟨inside.1, inLeft⟩
      · have rightInside : start + left.events ≤ first ∧
            first < (start + left.events) + right.events := by
          simp only [Shape.events] at inside
          omega
        simpa [Shape.exclusions, inLeft] using ihRight (start + left.events) rightInside
  | branch left right ihLeft ihRight =>
      by_cases inLeft : first < start + left.events
      · simp only [Shape.exclusions, if_pos inLeft, List.pairwise_append]
        refine ⟨ihLeft start ⟨inside.1, inLeft⟩, by simp, ?_⟩
        intro inner innerMember outer outerMember
        have same := List.mem_singleton.mp outerMember
        subst outer
        exact (exclusion_bounds left start first inner ⟨inside.1, inLeft⟩ innerMember).2.2.2.2
      · have rightInside : start + left.events ≤ first ∧
            first < (start + left.events) + right.events := by
          simp only [Shape.events] at inside
          omega
        simpa [Shape.exclusions, inLeft] using ihRight (start + left.events) rightInside

end Hibana.OriginPrune
