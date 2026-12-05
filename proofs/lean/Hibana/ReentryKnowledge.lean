import Hibana.ActorSourceProgress

namespace Hibana
open EndpointDelegation

private def forwardExclusions : Source → Nat → Nat → List (Nat × Nat)
  | .send _, _, _ => []
  | .seq left right, base, first =>
      let split := base + left.eventCount
      if first < split then forwardExclusions left base first
      else forwardExclusions right split first
  | .par left right, base, first | .route _ left right, base, first =>
      let split := base + left.eventCount
      if first < split then
        forwardExclusions left base first ++ [(split, split + right.eventCount)]
      else forwardExclusions right split first
  | .roll body, base, first => forwardExclusions body base first

private def outsideInterval (target : Nat) (interval : Nat × Nat) : Bool :=
  !(decide (interval.1 ≤ target) && decide (target < interval.2))

private theorem forward_exclusions_end_at_the_source (source : Source)
    (base first target : Nat) (outside : base + source.eventCount ≤ target) :
    (forwardExclusions source base first).all (outsideInterval target) = true := by
  induction source generalizing base with
  | send => rfl
  | roll body ih => exact ih base outside
  | seq left right leftIH rightIH =>
      simp only [forwardExclusions]
      split
      · exact leftIH base (by simp only [Source.eventCount] at outside; omega)
      · exact rightIH (base + left.eventCount) (by simp only [Source.eventCount] at outside; omega)
  | par left right leftIH rightIH | route _ left right leftIH rightIH =>
      simp only [forwardExclusions]
      split
      · have afterLeft : base + left.eventCount ≤ target := by
          simp only [Source.eventCount] at outside
          omega
        have afterRight : ¬target < base + left.eventCount + right.eventCount := by
          simp only [Source.eventCount] at outside
          omega
        simp [leftIH base afterLeft, outsideInterval, afterRight]
      · exact rightIH (base + left.eventCount) (by simp only [Source.eventCount] at outside; omega)

/-- Strict source order can be checked from the earlier leaf's enclosing
right arms of par and route alone. Every seq and roll is absent from the index. -/
theorem source_order_matches_forward_exclusions (source : Source)
    (base first second : Nat) (ordered : first < second)
    (inSource : second < source.eventCount) :
    source.before first second =
      (forwardExclusions source base (base + first)).all (outsideInterval (base + second)) := by
  induction source generalizing base first second with
  | send message => simp [Source.eventCount] at inSource; omega
  | roll body ih =>
      simpa [Source.before, forwardExclusions, Nat.not_le.mpr ordered] using
        ih base first second ordered inSource
  | seq left right leftIH rightIH =>
      simp only [Source.before, forwardExclusions]
      by_cases firstLeft : first < left.eventCount
      · have absoluteLeft : base + first < base + left.eventCount := by omega
        by_cases secondLeft : second < left.eventCount
        · simpa [firstLeft, secondLeft, Nat.not_le.mpr firstLeft, absoluteLeft] using
            leftIH base first second ordered secondLeft
        · simpa [firstLeft, secondLeft, Nat.not_le.mpr firstLeft, Nat.le_of_not_gt secondLeft, absoluteLeft] using
            (forward_exclusions_end_at_the_source left base (base + first) (base + second)
            (by omega)).symm
      · have absoluteRight : ¬base + first < base + left.eventCount := by omega
        have secondRight : ¬second < left.eventCount := by omega
        have firstShift : base + left.eventCount + (first - left.eventCount) = base + first := by omega
        have secondShift : base + left.eventCount + (second - left.eventCount) = base + second := by omega
        have inside : second - left.eventCount < right.eventCount := by
          simp only [Source.eventCount] at inSource; omega
        simpa [firstLeft, secondRight, Nat.le_of_not_gt firstLeft, Nat.le_of_not_gt secondRight, absoluteRight, firstShift, secondShift] using
          rightIH (base + left.eventCount) (first - left.eventCount) (second - left.eventCount)
            (by omega) inside
  | par left right leftIH rightIH | route _ left right leftIH rightIH =>
      simp only [Source.before, forwardExclusions]
      by_cases firstLeft : first < left.eventCount
      · have absoluteLeft : base + first < base + left.eventCount := by omega
        by_cases secondLeft : second < left.eventCount
        · have beforeRight : ¬base + left.eventCount ≤ base + second := by omega
          simpa [firstLeft, secondLeft, Nat.not_le.mpr firstLeft, absoluteLeft, outsideInterval, beforeRight] using
            leftIH base first second ordered secondLeft
        · have afterLeft : base + left.eventCount ≤ base + second := by omega
          have beforeEnd : base + second < base + left.eventCount + right.eventCount := by
            simp only [Source.eventCount] at inSource; omega
          simp [firstLeft, secondLeft, Nat.not_le.mpr firstLeft, absoluteLeft, outsideInterval, afterLeft, beforeEnd]
      · have absoluteRight : ¬base + first < base + left.eventCount := by omega
        have secondRight : ¬second < left.eventCount := by omega
        have firstShift : base + left.eventCount + (first - left.eventCount) = base + first := by omega
        have secondShift : base + left.eventCount + (second - left.eventCount) = base + second := by omega
        have inside : second - left.eventCount < right.eventCount := by
          simp only [Source.eventCount] at inSource; omega
        simpa [firstLeft, secondRight, Nat.le_of_not_gt firstLeft, Nat.le_of_not_gt secondRight, absoluteRight, firstShift, secondShift] using
          rightIH (base + left.eventCount) (first - left.eventCount) (second - left.eventCount)
            (by omega) inside

/-- Enclosing composition preserves all order edges internal to a child.
An interval already contained in a selected arm uses that child's edges,
with its original offset, for the entire backward closure. -/
theorem source_order_inside_a_child_is_unchanged (left right : Source)
    (resolver : Option Nat) (first second : Nat) (ordered : first < second) :
    (second < left.eventCount →
      (Source.seq left right).before first second = left.before first second ∧
      (Source.par left right).before first second = left.before first second ∧
      (Source.route resolver left right).before first second = left.before first second) ∧
    ((Source.seq left right).before (left.eventCount + first) (left.eventCount + second) =
        right.before first second ∧
      (Source.par left right).before (left.eventCount + first) (left.eventCount + second) =
        right.before first second ∧
      (Source.route resolver left right).before (left.eventCount + first) (left.eventCount + second) =
        right.before first second) := by
  constructor
  · intro inside
    have firstInside : first < left.eventCount := Nat.lt_trans ordered inside
    simp [Source.before, firstInside, inside]
  · have firstOnRight : ¬left.eventCount + first < left.eventCount := by omega
    have secondOnRight : ¬left.eventCount + second < left.eventCount := by omega
    simp [Source.before, firstOnRight, secondOnRight]

/-- A causally enclosing local resource stays absent throughout the remote
resource's absence before return acceptance. This uses only a causally closed cut: there is no shared
owner table, global clock or requirement to serialize independent actions.
Rust checks the two causal edges on selected source actions. -/
theorem a_causal_resource_guard_covers_the_remote_absence
    {Action : Type} {before : Action → Action → Prop} {occurred : Action → Prop}
    {guardSend resourceSend resourceReturn guardReceive : Action}
    (closed : ∀ {earlier later}, before earlier later → occurred later → occurred earlier)
    (departure : before guardSend resourceSend)
    (returned : before resourceReturn guardReceive)
    (away : occurred resourceSend ∧ ¬occurred resourceReturn) :
    occurred guardSend ∧ ¬occurred guardReceive := by
  exact ⟨closed departure away.1, fun guardBack => away.2 (closed returned guardBack)⟩

/-- When the selected path never restores a guard, its enclosing departure
edge suffices. The location or even existence of the other return is immaterial. -/
theorem permanent_guard_needs_only_the_departure
    {Action : Type} {before : Action → Action → Prop} {occurred : Action → Prop}
    {guardSend resourceSend : Action} {restored : Prop}
    (closed : ∀ {earlier later}, before earlier later → occurred later → occurred earlier)
    (departure : before guardSend resourceSend)
    (permanent : ¬restored) (away : occurred resourceSend) :
    occurred guardSend ∧ ¬restored :=
  ⟨closed departure away, permanent⟩

/-- The guard search needs a split only when no candidate is already proven
and a candidate remains undecided. A proven candidate covers every completion
of the current choices; one undecided candidate cannot invalidate it. -/
theorem guard_search_uses_known_choices
    {Guard Completion : Type} (guards : List Guard) (known : Guard → Option Bool)
    (covers : Guard → Completion → Bool)
    (stable : ∀ guard value, known guard = some value → ∀ path, covers guard path = value) :
    ((∃ guard ∈ guards, known guard = some true) →
      ∀ path, ∃ guard ∈ guards, covers guard path = true) ∧
    ((∀ guard ∈ guards, known guard = some false) →
      ∀ path guard, guard ∈ guards → covers guard path = false) := by
  constructor
  · rintro ⟨guard, member, accepted⟩ path
    exact ⟨guard, member, stable guard true accepted path⟩
  · intro refused path guard member
    exact stable guard false (refused guard member) path

/-- Permission flows from the entry owner through this visit's actual messages
and strict actor-local source order. It is proof evidence, not runtime state. -/
inductive ReentryAuthority (source : Source) (sender receiver : Nat → Nat)
    (owner : Nat) : Nat → Prop where
  | owner {event : Nat} (owns : sender event = owner) :
      ReentryAuthority source sender receiver owner event
  | message {earlier event : Nat}
      (order : source.before earlier event = true)
      (recipient : receiver earlier = sender event)
      (prior : ReentryAuthority source sender receiver owner earlier) :
      ReentryAuthority source sender receiver owner event

/-- A repeated parent joins the actions of each participating physical actor,
including actions through distinct logical views. Sharing an actor couples
the required visit; it does not supply a causal permission to start it. -/
inductive ReentryComponent (active resourceUse : Nat → Prop) (sender receiver : Nat → Nat) :
    Nat → Prop where
  | resource {event} (present : active event) (uses : resourceUse event) :
      ReentryComponent active resourceUse sender receiver event
  | shared {earlier event}
      (prior : ReentryComponent active resourceUse sender receiver earlier) (present : active event)
      (actor : sender earlier = sender event ∨ sender earlier = receiver event ∨
        receiver earlier = sender event ∨ receiver earlier = receiver event) :
      ReentryComponent active resourceUse sender receiver event

/-- Resource seeding and closure over shared actors include every action in
the required component, even through a chain of ordinary parallel messages.
No relation to an actor outside that component is assumed. -/
theorem resource_and_shared_actor_closure_cover_the_reentry_component
    {active resourceUse needed : Nat → Prop} {sender receiver : Nat → Nat}
    (seeds : ∀ event, active event → resourceUse event → needed event)
    (closed : ∀ earlier event, needed earlier → active event →
      (sender earlier = sender event ∨ sender earlier = receiver event ∨
        receiver earlier = sender event ∨ receiver earlier = receiver event) → needed event)
    {event} (member : ReentryComponent active resourceUse sender receiver event) : needed event := by
  induction member with
  | resource present uses => exact seeds _ present uses
  | shared _ present actor prior => exact closed _ _ prior present actor

/-- An ordinary message received by a resource participant belongs to that
participant's next parent visit. It cannot be omitted merely because its
logical endpoints do not name the delegated resource. -/
theorem a_shared_receiver_couples_an_ordinary_parallel_origin
    {active resourceUse : Nat → Prop} {sender receiver : Nat → Nat} {resource event}
    (resourcePresent : active resource) (eventPresent : active event)
    (uses : resourceUse resource) (same : sender resource = receiver event) :
    ReentryComponent active resourceUse sender receiver event :=
  .shared (.resource resourcePresent uses) eventPresent (Or.inr (Or.inl same))

/-- Connectivity cannot manufacture permission. In particular a remote
ordinary sender parallel to a resource use needs an actual incoming causal
permission; sharing that use's receiver/holder is insufficient. -/
theorem a_remote_parallel_origin_has_no_fresh_reentry_authority
    (resource control : Message) (sender receiver : Nat → Nat) (owner : Nat)
    (remote : sender 1 ≠ owner) :
    ¬ ReentryAuthority (.par (.send resource) (.send control)) sender receiver owner 1 := by
  intro authority
  cases authority with
  | owner owns => exact remote owns
  | @message earlier _ order _ _ =>
      by_cases left : earlier < 1
      · simp [Source.before, Source.eventCount, left] at order
      · simp [Source.before, Source.eventCount, left] at order

/-- The source check follows receive-to-send edges backwards too. Thus every
incoming witness below also has its originating send in the same needed set.
An outside prefix is absent from both sets for the fresh visit. -/
theorem accepted_reentry_origins_have_owner_authority
    {source : Source} {sender receiver : Nat → Nat} {owner : Nat}
    {neededSend neededReceive : Nat → Prop}
    (wireClosed : ∀ event, neededReceive event → neededSend event)
    (origins : ∀ event, neededSend event → sender event = owner ∨
      ∃ earlier, neededReceive earlier ∧ source.before earlier event = true ∧
        receiver earlier = sender event) :
    ∀ event, neededSend event → ReentryAuthority source sender receiver owner event := by
  intro event
  induction event using Nat.strongRecOn with
  | ind event earlierIH =>
      intro needed
      rcases origins event needed with owns | ⟨earlier, incoming, order, recipient⟩
      · exact .owner owns
      · exact .message order recipient
          (earlierIH earlier (source_order_strictly_increases_event order)
            (wireClosed earlier incoming))

/-- Merely declaring a sibling permit in par gives no causal permission to
an independently enabled send. Sequencing an actual relay supplies that order. -/
theorem a_parallel_sibling_cannot_supply_reentry_authority
    (left right : Source) {earlier event : Nat}
    (inLeft : earlier < left.eventCount) (inRight : left.eventCount ≤ event) :
    (Source.par left right).before earlier event = false := by
  have notLeft : ¬event < left.eventCount := by omega
  have notRight : ¬left.eventCount ≤ earlier := by omega
  simp [Source.before, inLeft, notLeft, notRight]

/-- If no earlier incoming message can reach this actor, an accepted causal
origin must be the owner itself. A one-time prefix cannot grant a later visit. -/
theorem an_uninformed_reentry_origin_is_the_entry_owner
    {source : Source} {sender receiver : Nat → Nat} {owner event : Nat}
    (origin : sender event = owner ∨
      ∃ earlier, source.before earlier event = true ∧ receiver earlier = sender event)
    (uninformed : ∀ earlier, source.before earlier event = true →
      receiver earlier ≠ sender event) : sender event = owner := by
  rcases origin with owns | ⟨earlier, order, recipient⟩
  · exact owns
  · exact False.elim (uninformed earlier order recipient)

/-- Source-order edges increase the event number, and the wire edge keeps it.
Every intermediate point in a causal path therefore lies between its endpoints. -/
theorem causal_path_event_positions_are_monotone
    {Point : Type} {edge : Point → Point → Prop} (position : Point → Nat)
    (monotone : ∀ {a b}, edge a b → position a ≤ position b)
    {a b : Point} (path : Relation.TransGen edge a b) : position a ≤ position b := by
  induction path with
  | single step => exact monotone step
  | tail path step ih => exact Nat.le_trans ih (monotone step)

/-- Same-message edges preserve the source event. Actor-local edges follow
the structural order. A complete dependency path therefore cannot connect
distinct, unordered events. -/
theorem causal_path_follows_structural_source_order
    {Point : Type} {edge : Point → Point → Prop} (source : Source)
    (position : Point → Nat)
    (ordered : ∀ {a b}, edge a b →
      position a = position b ∨ source.before (position a) (position b) = true)
    {a b : Point} (path : Relation.TransGen edge a b) :
    position a = position b ∨ source.before (position a) (position b) = true := by
  induction path with
  | single step => exact ordered step
  | tail prior step ih =>
      rcases ih with same | before
      · simpa only [same] using ordered step
      · rcases ordered step with same | after
        · exact .inr (by simpa only [same] using before)
        · exact .inr (source_order_is_transitive before after)

/-- A query about two actions needs no predecessor before its first event or
after its last event. This is a graph statement; Rust's bounded closure is
also compared with the complete scan over selected seq/par/route/roll sources. -/
theorem restricting_a_causal_query_to_its_event_interval_preserves_paths
    {Point : Type} {edge : Point → Point → Prop} (position : Point → Nat)
    (monotone : ∀ {a b}, edge a b → position a ≤ position b)
    (lower upper : Nat) {a b : Point}
    (starts : lower ≤ position a) (ends : position b ≤ upper) :
    Relation.TransGen edge a b ↔
      Relation.TransGen (fun x y => edge x y ∧ lower ≤ position x ∧ position y ≤ upper) a b := by
  constructor
  · intro path
    have restrict : ∀ {x y}, Relation.TransGen edge x y →
        lower ≤ position x → position y ≤ upper →
        Relation.TransGen (fun p q => edge p q ∧ lower ≤ position p ∧ position q ≤ upper) x y := by
      intro x y history
      induction history with
      | single step =>
          intro first last
          exact .single ⟨step, first, last⟩
      | tail priorPath step ih =>
          intro first last
          exact .tail (ih first (Nat.le_trans (monotone step) last))
            ⟨step, Nat.le_trans first (causal_path_event_positions_are_monotone position monotone priorPath), last⟩
    exact restrict path starts ends
  · intro path
    have forgetBounds : ∀ {x y},
        Relation.TransGen (fun p q => edge p q ∧ lower ≤ position p ∧ position q ≤ upper) x y →
        Relation.TransGen edge x y := by
      intro x y history
      induction history with
      | single step => exact .single step.1
      | tail _ step ih => exact .tail ih step.1
    exact forgetBounds path

/-- An inner-to-outer walk can overwrite an obstacle whenever an enclosing
route introduces one. The result is the first obstacle in source order,
including the distinction between an unknown choice and an excluded arm. -/
theorem enclosing_routes_preserve_the_outermost_obstacle {Scope Obstacle : Type}
    (obstacle : Scope → Option Obstacle) (innerFirst : List Scope)
    (inner : Option Obstacle) :
    innerFirst.foldl (fun result scope => (obstacle scope).or result) inner =
      (innerFirst.reverse.findSome? obstacle).or inner := by
  induction innerFirst generalizing inner with
  | nil => rfl
  | cons scope ancestors ih =>
      rw [List.foldl_cons, ih, List.reverse_cons, List.findSome?_append]
      cases ancestors.reverse.findSome? obstacle <;>
        cases current : obstacle scope <;> simp [current]

/-- Without any incoming dependency, a backward closure starts at its last
seed. Every predecessor path to any seed lies below the same exclusive bound. -/
theorem backward_closure_stays_below_its_seed_bound
    {Point : Type} {edge : Point → Point → Prop} {seed : Point → Prop}
    (position : Point → Nat) (limit : Nat)
    (monotone : ∀ {a b}, edge a b → position a ≤ position b)
    (bounded : ∀ b, seed b → position b < limit)
    {a} (needed : seed a ∨ ∃ b, seed b ∧ Relation.TransGen edge a b) :
    position a < limit := by
  rcases needed with direct | ⟨b, last, path⟩
  · exact bounded a direct
  · exact Nat.lt_of_le_of_lt (causal_path_event_positions_are_monotone position monotone path)
      (bounded b last)

/-- A fragment contributes no predecessor if it includes no seed and there
is no boundary demand. This applies to an independent sibling even when an
earlier source position could precede the seed's ordinal. -/
theorem unseeded_fragment_without_boundary_demand_is_empty
    {Point : Type} {edge : Point → Point → Prop} {seed : Point → Prop}
    (inside : Point → Bool)
    (empty : ∀ p, inside p = true → ¬seed p)
    (silent : ∀ {x y}, edge x y → inside x = true → inside y = false →
      ¬(seed y ∨ ∃ z, seed z ∧ Relation.TransGen edge y z))
    {a} (member : inside a = true) :
    ¬(seed a ∨ ∃ b, seed b ∧ Relation.TransGen edge a b) := by
  have pull : ∀ {x y}, edge x y →
      (seed y ∨ ∃ z, seed z ∧ Relation.TransGen edge y z) →
      (seed x ∨ ∃ z, seed z ∧ Relation.TransGen edge x z) := by
    intro x y step needed
    rcases needed with target | ⟨z, target, path⟩
    · exact .inr ⟨y, target, .single step⟩
    · exact .inr ⟨z, target, (Relation.TransGen.single step).trans path⟩
  have stays : ∀ {x y}, Relation.TransGen edge x y → inside x = true →
      (seed y ∨ ∃ z, seed z ∧ Relation.TransGen edge y z) → inside y = true := by
    intro x y path
    induction path with
    | single step =>
        intro here needed
        cases there : inside _ with
        | true => rfl
        | false => exact False.elim (silent step here there needed)
    | tail previous step ih =>
        intro here needed
        have middle := ih here (pull step needed)
        cases there : inside _ with
        | true => rfl
        | false => exact False.elim (silent step middle there needed)
  rintro (seeded | ⟨b, seeded, path⟩)
  · exact empty a member seeded
  · exact empty b (stays path member (.inl seeded)) seeded

/-- Two boundary demands that agree on the actors in the earlier fragment
seed the same predecessor closure there. The two arms' internal seeds and
rows remain separate. -/
theorem backward_demands_indistinguishable_to_the_prefix_preserve_closure
    {Point Actor : Type} (actor : Point → Actor) (earlier : Point → Prop)
    (edge : Point → Point → Prop) (seed : Point → Prop) (left right : Actor → Prop)
    (agree : ∀ p, earlier p → (left (actor p) ↔ right (actor p))) (p : Point) :
    ((seed p ∨ (earlier p ∧ left (actor p))) ∨
      ∃ q, (seed q ∨ (earlier q ∧ left (actor q))) ∧ Relation.TransGen edge p q) ↔
    ((seed p ∨ (earlier p ∧ right (actor p))) ∨
      ∃ q, (seed q ∨ (earlier q ∧ right (actor q))) ∧ Relation.TransGen edge p q) := by
  have relevant : ∀ q, (earlier q ∧ left (actor q)) ↔ (earlier q ∧ right (actor q)) := by
    intro q
    constructor
    · rintro ⟨inside, requested⟩
      exact ⟨inside, (agree q inside).mp requested⟩
    · rintro ⟨inside, requested⟩
      exact ⟨inside, (agree q inside).mpr requested⟩
  simp only [relevant]

/-- A route's inactive occurrences never seed its selected predecessor graph.
The seed scan may keep candidates from both arms until the structural walk
selects an arm. This holds for every selection and arbitrary causal edges. -/
theorem selecting_during_closure_preserves_outgoing_seeds
    {Action : Type} (active candidate : Action → Prop) (edge : Action → Action → Prop)
    (selectedEdge : ∀ {x y}, edge x y → active y) {a} (present : active a) :
    (candidate a ∨ ∃ b, candidate b ∧ Relation.TransGen edge a b) ↔
    ((candidate a ∧ active a) ∨
      ∃ b, (candidate b ∧ active b) ∧ Relation.TransGen edge a b) := by
  constructor
  · rintro (seed | ⟨b, seed, history⟩)
    · exact .inl ⟨seed, present⟩
    · have selected : active b := by
        cases history with
        | single final => exact selectedEdge final
        | tail _ final => exact selectedEdge final
      exact .inr ⟨b, ⟨seed, selected⟩, history⟩
  · rintro (⟨seed, _⟩ | ⟨b, ⟨seed, _⟩, history⟩)
    · exact .inl seed
    · exact .inr ⟨b, seed, history⟩

/-- A return closure is needed only if it can add a seed on the selected path.
Its dependencies can be overapproximated when deciding whether to run it. -/
theorem return_with_no_new_active_seed_preserves_the_seed_set
    {Seed : Type} (needed : Seed → Bool) (selected dependency possible : Seed → Prop)
    (covered : ∀ seed, selected seed → dependency seed → possible seed)
    (noNew : ¬ ∃ seed, selected seed ∧ needed seed = false ∧ possible seed)
    (seed : Seed) (active : selected seed) :
    (needed seed = true ∨ dependency seed) ↔ needed seed = true := by
  constructor
  · rintro (already | depends)
    · exact already
    · cases fresh : needed seed with
      | true => rfl
      | false => exact False.elim (noNew ⟨seed, active, fresh, covered seed active depends⟩)
  · exact Or.inl

/-- Skipping the already inspected prefix preserves the set of required
outgoing operations when no completion of the choices can add a seed there.
A prefix with merely conditional seeds is not covered by this theorem. -/
theorem empty_departure_prefix_preserves_permission_inputs
    {Departure Seed Completion : Type} (settled remaining : List Departure)
    (possible : Departure → Seed → Prop) (seeds : Completion → Departure → Seed → Prop)
    (covered : ∀ path departure seed, seeds path departure seed → possible departure seed)
    (empty : ∀ departure ∈ settled, ∀ seed, ¬possible departure seed)
    (path : Completion) (seed : Seed) :
    (∃ departure ∈ settled ++ remaining, seeds path departure seed) ↔
    (∃ departure ∈ remaining, seeds path departure seed) := by
  constructor
  · rintro ⟨departure, member, needed⟩
    rcases List.mem_append.mp member with prior | later
    · exact False.elim (empty departure prior seed (covered path departure seed needed))
    · exact ⟨departure, later, needed⟩
  · rintro ⟨departure, later, needed⟩
    exact ⟨departure, List.mem_append.mpr (.inr later), needed⟩

/-- Rechecking the same resource under the same source path changes no verdict.
The representative retains the full endpoint key, including its component. -/
theorem checking_one_representative_per_resource_preserves_the_verdict
    {Index Key : Type} (key : Index → Key) (first : Index → Index)
    (same : ∀ i, key (first i) = key i)
    (stable : ∀ i, first (first i) = first i) (accepts : Key → Prop) :
    (∀ i, accepts (key i)) ↔ (∀ i, first i = i → accepts (key i)) := by
  constructor
  · intro all i _
    exact all i
  · intro representatives i
    have accepted := representatives (first i) (stable i)
    exact (same i) ▸ accepted

end Hibana
