import Hibana.ProtocolArtifact

namespace Hibana.RouteObserverMask

/-- First local selector kind. Self-sends retain sender-first priority. -/
inductive HeadKind where
  | absent
  | inbound
  | outbound
  deriving DecidableEq, Repr

def firstKind : List StaticEndpointSelector → HeadKind
  | [] => .absent
  | .inbound _ :: _ => .inbound
  | .outbound _ _ _ :: _ => .outbound

def headsMerge : HeadKind → HeadKind → Bool
  | .absent, .absent | .inbound, .inbound => true
  | _, _ => false

def choose : HeadKind → HeadKind → HeadKind
  | .absent, next => next
  | .inbound, _ => .inbound
  | .outbound, _ => .outbound

theorem choose_assoc (a b c : HeadKind) :
    choose (choose a b) c = choose a (choose b c) := by
  cases a <;> rfl

theorem first_kind_append (left right : List StaticEndpointSelector) :
    firstKind (left ++ right) = choose (firstKind left) (firstKind right) := by
  cases left with
  | nil => rfl
  | cons head tail => cases head <;> rfl

abbrev Endpoints := Nat × Nat

def eventKind (role : Nat) (event : Endpoints) : HeadKind :=
  if role = event.1 then .outbound
  else if role = event.2 then .inbound else .absent

def wordFirst (role : Nat) : List Endpoints → HeadKind
  | [] => .absent
  | event :: rest => choose (eventKind role event) (wordFirst role rest)

theorem word_first_append (role : Nat) (left right : List Endpoints) :
    wordFirst role (left ++ right) = choose (wordFirst role left) (wordFirst role right) := by
  induction left with
  | nil => rfl
  | cons event rest ih => simp [wordFirst, ih, choose_assoc]

def sourceEndpoints : Choreo → List Endpoints
  | .send sender receiver _ _ => [(sender, receiver)]
  | .seq left right | .par left right | .route _ left right =>
      sourceEndpoints left ++ sourceEndpoints right
  | .roll body => sourceEndpoints body

/-- Lane allocation cannot change the endpoint word used by the collector. -/
theorem compiled_endpoints_exact (choreo : Choreo) :
    choreo.compiledOccurrences.occurrences.map (fun event => (event.sender, event.receiver)) =
      sourceEndpoints choreo := by
  induction choreo with
  | send => simp [Choreo.compiledOccurrences, compiledSourceFrom, sourceEndpoints]
  | seq left right leftIH rightIH =>
      simp [Choreo.compiledOccurrences, compiledSourceFrom, sourceEndpoints, leftIH, rightIH]
  | par left right leftIH rightIH =>
      simp [Choreo.compiledOccurrences, mergeParallelOccurrences, compiledSourceFrom,
        sourceEndpoints, List.map_map, leftIH, rightIH, Function.comp_def]
  | route authority left right leftIH rightIH =>
      simp [Choreo.compiledOccurrences, mergeRouteOccurrences, compiledSourceFrom,
        sourceEndpoints, leftIH, rightIH]
  | roll body bodyIH => simpa [Choreo.compiledOccurrences, sourceEndpoints] using bodyIH

theorem global_endpoints_exact (choreo : Choreo) :
    choreo.globalEvents.map (fun event => (event.sender, event.receiver)) =
      sourceEndpoints choreo := by
  simpa [Choreo.globalEvents, Choreo.globalEventsFrom, List.map_map,
    CompiledOccurrence.globalEventFrom, Function.comp_def] using compiled_endpoints_exact choreo

/-- The summary is the first selector of the existing projection for every
base and role, including roles absent from this arm. -/
theorem first_kind_source (choreo : Choreo) (role base : Nat) :
    firstKind (choreo.roleEndpointSelectorsFrom role base) =
      wordFirst role (sourceEndpoints choreo) := by
  induction choreo generalizing base with
  | send sender receiver label schema =>
      by_cases senderHere : role = sender <;>
        by_cases receiverHere : role = receiver <;>
        simp_all [Choreo.roleEndpointSelectorsFrom, sourceEndpoints, wordFirst,
          eventKind, firstKind, choose]
  | seq left right leftIH rightIH =>
      simp [Choreo.roleEndpointSelectorsFrom, sourceEndpoints, first_kind_append,
        word_first_append, leftIH, rightIH]
  | par left right leftIH rightIH =>
      simp [Choreo.roleEndpointSelectorsFrom, sourceEndpoints, first_kind_append,
        word_first_append, leftIH, rightIH]
  | route authority left right leftIH rightIH =>
      simp [Choreo.roleEndpointSelectorsFrom, sourceEndpoints, first_kind_append,
        word_first_append, leftIH, rightIH]
  | roll body bodyIH =>
      simpa [Choreo.roleEndpointSelectorsFrom, sourceEndpoints] using bodyIH base

abbrev Facts := Nat → HeadKind

def record (facts : Facts) (event : Endpoints) : Facts :=
  fun role => choose (facts role) (eventKind role event)

def collect (events : List Endpoints) (facts : Facts) : Facts :=
  events.foldl record facts

theorem collector_exact (events : List Endpoints) (facts : Facts) (role : Nat) :
    collect events facts role = choose (facts role) (wordFirst role events) := by
  induction events generalizing facts with
  | nil =>
      change facts role = choose (facts role) .absent
      cases facts role <;> rfl
  | cons event rest ih =>
      simpa [collect, List.foldl_cons, wordFirst, record, choose_assoc] using
        ih (record facts event)

/-- One traversal of the canonical endpoint word supplies the first selector
required by the original source observer checker. -/
theorem canonical_collector_supplies_source_selector (choreo : Choreo) (role base : Nat) :
    collect (choreo.globalEvents.map (fun event => (event.sender, event.receiver)))
        (fun _ => .absent) role =
      firstKind (choreo.roleEndpointSelectorsFrom role base) := by
  rw [global_endpoints_exact, collector_exact, first_kind_source]
  rfl

def pairedCollect : List Endpoints → List Endpoints → Facts → Facts → Facts × Facts
  | [], right, leftFacts, rightFacts => (leftFacts, collect right rightFacts)
  | left, [], leftFacts, rightFacts => (collect left leftFacts, rightFacts)
  | left :: leftRest, right :: rightRest, leftFacts, rightFacts =>
      pairedCollect leftRest rightRest (record leftFacts left) (record rightFacts right)

/-- Alternating arm steps compute the same independent summaries. Each arm's
saturated suffix may then be omitted by `saturated_collector_exact`. -/
theorem paired_collectors_exact (left right : List Endpoints) (leftFacts rightFacts : Facts) :
    pairedCollect left right leftFacts rightFacts =
      (collect left leftFacts, collect right rightFacts) := by
  induction left generalizing right leftFacts rightFacts with
  | nil => rfl
  | cons head rest ih =>
      cases right with
      | nil => rfl
      | cons other rightRest =>
          simp only [pairedCollect]
          rw [ih]
          rfl

theorem fresh_sender_records_outbound (facts : Facts) (sender receiver : Nat)
    (fresh : facts sender = .absent) :
    record facts (sender, receiver) sender = .outbound := by
  simp [record, eventKind, fresh, choose]

theorem collector_outbound_head_persists (events : List Endpoints) (facts : Facts) (role : Nat)
    (head : facts role = .outbound) :
    collect events facts role = .outbound := by
  rw [collector_exact, head]
  rfl

theorem outbound_prefix_persists (inspected suffix : List Endpoints) (role : Nat)
    (head : wordFirst role inspected = .outbound) :
    wordFirst role (inspected ++ suffix) = .outbound := by
  rw [word_first_append, head]
  rfl

/-- Inbound evidence names the source occurrence, including under parallel,
choice and repetition syntax. Labels and lane recoloring do not alter bounds. -/
theorem role_inbound_source_bounds
    (choreo : Choreo) (role base globalId : Nat)
    (member : .inbound globalId ∈ choreo.roleEndpointSelectorsFrom role base) :
    base ≤ globalId ∧ globalId < base + choreo.globalEvents.length := by
  induction choreo generalizing base with
  | send sender receiver label schema =>
      simp only [Choreo.roleEndpointSelectorsFrom] at member
      split at member
      · simp at member
      · split at member
        · have same : globalId = base := by simpa using member
          subst globalId
          simp [global_events_length, Choreo.eventCount]
        · simp at member
  | seq left right leftIH rightIH
  | par left right leftIH rightIH
  | route authority left right leftIH rightIH =>
      simp only [Choreo.roleEndpointSelectorsFrom, List.mem_append] at member
      rcases member with inLeft | inRight
      · have bounds := leftIH base inLeft
        simp only [global_events_length, Choreo.eventCount] at *
        omega
      · have bounds := rightIH (base + left.globalEvents.length) inRight
        simp only [global_events_length, Choreo.eventCount] at *
        omega
  | roll body bodyIH =>
      simpa only [Choreo.roleEndpointSelectorsFrom, global_events_length,
        Choreo.eventCount] using bodyIH base member

/-- Opposite route ranges cannot enter the old observer's Continue branch.
This specializes the existing model predicate, without replacing it. -/
theorem observer_is_first_pair
    (left right : Choreo) (role leftBase rightBase : Nat)
    (separated : leftBase + left.globalEvents.length ≤ rightBase) :
    headsMerge (firstKind (left.roleEndpointSelectorsFrom role leftBase))
        (firstKind (right.roleEndpointSelectorsFrom role rightBase)) =
      left.observerPathsMergeable role leftBase rightBase right := by
  unfold Choreo.observerPathsMergeable
  cases leftRows : left.roleEndpointSelectorsFrom role leftBase with
  | nil =>
      cases rightRows : right.roleEndpointSelectorsFrom role rightBase with
      | nil => rfl
      | cons first rest => cases first <;> rfl
  | cons first leftRest =>
      cases rightRows : right.roleEndpointSelectorsFrom role rightBase with
      | nil => cases first <;> rfl
      | cons second rightRest =>
          cases first with
          | outbound sender label schema =>
              cases second with
              | inbound id => rfl
              | outbound otherSender otherLabel otherSchema =>
                  change false = (if
                    StaticEndpointSelector.outbound sender label schema ==
                      StaticEndpointSelector.outbound otherSender otherLabel otherSchema
                    then false else false)
                  split <;> rfl
          | inbound a =>
              cases second with
              | outbound sender label schema => rfl
              | inbound b =>
                  have leftBounds := role_inbound_source_bounds left role leftBase a
                    (by simp [leftRows])
                  have rightBounds := role_inbound_source_bounds right role rightBase b
                    (by simp [rightRows])
                  have different : a ≠ b := by omega
                  change true = (if a == b then _ else true)
                  simp [different]

/-- Constructor offsets make the ranges contiguous and nonempty. The source
image's existing length check then puts every inbound position below the
65535 sentinel; the byte collector needs no new capacity assumption. -/
theorem emitted_route_ranges_are_disjoint_and_representable
    (start leftLength rightLength total : Nat)
    (leftNonempty : 0 < leftLength) (rightNonempty : 0 < rightLength)
    (inside : start + leftLength + rightLength ≤ total)
    (compact : total ≤ 65535) :
    start < start + leftLength ∧
      start + leftLength < start + leftLength + rightLength ∧
      (∀ a b, start ≤ a → a < start + leftLength →
        start + leftLength ≤ b → b < start + leftLength + rightLength →
        a ≠ b ∧ a < 65535 ∧ b < 65535) := by
  constructor
  · omega
  constructor
  · omega
  intro a b _ _ _ _
  omega

theorem source_event_count_positive (choreo : Choreo) :
    0 < choreo.globalEvents.length := by
  induction choreo <;> simp_all [global_events_length, Choreo.eventCount] <;> omega

/-- The actual normalized route constructor supplies the nonempty-range
premises. Only its enclosing source image's compact length bound is assumed. -/
theorem route_constructor_supplies_range_premises
    (base : Nat) (authority : RouteAuthority) (left right : Choreo)
    (compact : base + (Choreo.route authority left right).globalEvents.length ≤ 65535) :
    base < base + left.globalEvents.length ∧
      base + left.globalEvents.length <
        base + left.globalEvents.length + right.globalEvents.length ∧
      (∀ a b, base ≤ a → a < base + left.globalEvents.length →
        base + left.globalEvents.length ≤ b →
        b < base + left.globalEvents.length + right.globalEvents.length →
        a ≠ b ∧ a < 65535 ∧ b < 65535) := by
  apply emitted_route_ranges_are_disjoint_and_representable
    base left.globalEvents.length right.globalEvents.length
    (base + left.globalEvents.length + right.globalEvents.length)
    (source_event_count_positive left) (source_event_count_positive right) (Nat.le_refl _)
  simpa [global_events_length, Choreo.eventCount, Nat.add_assoc] using compact

/-- Without disjoint source intervals the same inbound identity can Continue
to an outbound pair; retaining only first kinds would then be unsound. -/
theorem overlapping_arms_need_the_separation_premise :
    let arm : Choreo := .seq (.send 0 1 1 0) (.send 1 2 2 0)
    headsMerge (firstKind (arm.roleEndpointSelectorsFrom 1 0))
        (firstKind (arm.roleEndpointSelectorsFrom 1 0)) = true ∧
      arm.observerPathsMergeable 1 0 0 arm = false := by
  decide

def present : HeadKind → Bool
  | .absent => false
  | .inbound | .outbound => true

def outbound : HeadKind → Bool
  | .outbound => true
  | .absent | .inbound => false

theorem present_record (facts : Facts) (event : Endpoints) (role : Nat) :
    present (record facts event role) =
      (present (facts role) || decide (role = event.1) || decide (role = event.2)) := by
  cases prior : facts role <;>
    by_cases sender : role = event.1 <;>
    by_cases receiver : role = event.2 <;>
    simp_all [record, eventKind, present, choose]

theorem record_covered_is_stable (facts : Facts) (event : Endpoints)
    (sender : present (facts event.1) = true)
    (receiver : present (facts event.2) = true) :
    record facts event = facts := by
  funext role
  by_cases sends : role = event.1
  · subst role
    cases prior : facts event.1 <;> simp_all [present, record, eventKind, choose]
  · by_cases receives : role = event.2
    · subst role
      cases prior : facts event.2 <;> simp_all [present, record, eventKind, choose]
    · cases prior : facts role <;>
        simp [record, eventKind, choose, prior, sends, receives]

theorem collector_covered_suffix_is_stable (events : List Endpoints) (facts : Facts)
    (covered : ∀ event ∈ events,
      present (facts event.1) = true ∧ present (facts event.2) = true) :
    collect events facts = facts := by
  induction events with
  | nil => rfl
  | cons event rest ih =>
      have head := covered event (by simp)
      have tail : ∀ entry ∈ rest,
          present (facts entry.1) = true ∧ present (facts entry.2) = true := by
        intro entry member
        exact covered entry (by simp [member])
      change collect rest (record facts event) = facts
      rw [record_covered_is_stable facts event head.1 head.2]
      exact ih tail

def markedCount (roles : List Nat) (mask : Nat → Bool) : Nat :=
  (roles.filter mask).length

def insertRole (mask : Nat → Bool) (key : Nat) : Nat → Bool :=
  fun role => mask role || decide (key = role)

/-- Incrementing only for a formerly clear bit maintains the exact census.
The same invariant applies to the arm's `seen` counter. -/
theorem marked_count_insert (roles : List Nat) (mask : Nat → Bool) (key : Nat)
    (unique : roles.Nodup) (member : key ∈ roles) :
    markedCount roles (insertRole mask key) =
      markedCount roles mask + (if mask key then 0 else 1) := by
  induction roles with
  | nil => simp at member
  | cons head rest ih =>
      have distinct := List.nodup_cons.mp unique
      by_cases same : head = key
      · subst head
        have restMask : rest.filter (insertRole mask key) = rest.filter mask := by
          apply List.filter_congr
          intro role inside
          have different : key ≠ role := by
            intro equal
            subst role
            exact distinct.1 inside
          simp [insertRole, different]
        cases marked : mask key <;>
          simp [markedCount, insertRole, marked, restMask]
      · have inRest : key ∈ rest := by simpa [same, Ne.symm same] using member
        have tail := ih distinct.2 inRest
        cases marked : mask head <;>
          simp [markedCount, insertRole, Ne.symm same,
            marked] at tail ⊢ <;> omega

theorem sender_receiver_counter_exact
    (roles : List Nat) (mask : Nat → Bool) (sender receiver : Nat)
    (unique : roles.Nodup) (senderMember : sender ∈ roles) (receiverMember : receiver ∈ roles) :
    markedCount roles (insertRole (insertRole mask sender) receiver) =
      markedCount roles mask + (if mask sender then 0 else 1) +
        (if insertRole mask sender receiver then 0 else 1) := by
  rw [marked_count_insert roles (insertRole mask sender) receiver unique receiverMember,
    marked_count_insert roles mask sender unique senderMember]

theorem marked_count_mono (roles : List Nat) (seen global : Nat → Bool)
    (subset : ∀ role ∈ roles, seen role = true → global role = true) :
    markedCount roles seen ≤ markedCount roles global := by
  induction roles with
  | nil => exact Nat.le_refl _
  | cons role rest ih =>
      have tail : ∀ entry ∈ rest, seen entry = true → global entry = true := by
        intro entry member
        exact subset entry (by simp [member])
      have bound := ih tail
      have head := subset role (by simp)
      cases first : seen role <;> cases second : global role <;>
        simp_all [markedCount] <;> omega

/-- A subset with the same count is saturated. This validates the arm scan's
early exit against the global census, including globally absent roles. -/
theorem equal_count_subset_is_exact (roles : List Nat) (seen global : Nat → Bool)
    (subset : ∀ role ∈ roles, seen role = true → global role = true)
    (counts : markedCount roles seen = markedCount roles global) :
    ∀ role ∈ roles, seen role = global role := by
  induction roles with
  | nil => simp
  | cons role rest ih =>
      have tail : ∀ entry ∈ rest, seen entry = true → global entry = true := by
        intro entry member
        exact subset entry (by simp [member])
      have bound := marked_count_mono rest seen global tail
      have head := subset role (by simp)
      have sameHead : seen role = global role := by
        cases first : seen role <;> cases second : global role <;>
          simp_all [markedCount] <;> omega
      have sameTail : markedCount rest seen = markedCount rest global := by
        cases first : seen role <;>
          simp_all [markedCount]
      intro query member
      simp only [List.mem_cons] at member
      rcases member with rfl | later
      · exact sameHead
      · exact ih tail sameTail query later

def collectUntil (roles : List Nat) (limit : Nat) : List Endpoints → Facts → Facts
  | [], facts => facts
  | event :: rest, facts =>
      if limit ≤ markedCount roles (fun role => present (facts role)) then facts
      else collectUntil roles limit rest (record facts event)

/-- The early exit is exact for every bounded source suffix, rather than just
for the two-role performance fixture. The coverage premise is supplied by the
same global endpoint word whose count is passed to each contained arm. -/
theorem saturated_collector_exact (roles : List Nat) (global : Nat → Bool)
    (events : List Endpoints) (facts : Facts)
    (subset : ∀ role ∈ roles, present (facts role) = true → global role = true)
    (covered : ∀ event ∈ events,
      event.1 ∈ roles ∧ event.2 ∈ roles ∧ global event.1 = true ∧ global event.2 = true) :
    collectUntil roles (markedCount roles global) events facts = collect events facts := by
  induction events generalizing facts with
  | nil => rfl
  | cons event rest ih =>
      have head := covered event (by simp)
      have tail : ∀ entry ∈ rest,
          entry.1 ∈ roles ∧ entry.2 ∈ roles ∧
            global entry.1 = true ∧ global entry.2 = true := by
        intro entry member
        exact covered entry (by simp [member])
      unfold collectUntil
      split
      · have counts : markedCount roles (fun role => present (facts role)) =
            markedCount roles global := by
          have bound := marked_count_mono roles (fun role => present (facts role)) global subset
          omega
        have saturated := equal_count_subset_is_exact roles
          (fun role => present (facts role)) global subset counts
        symm
        apply collector_covered_suffix_is_stable
        intro entry member
        have present := covered entry member
        exact ⟨(saturated entry.1 present.1).trans present.2.2.1,
          (saturated entry.2 present.2.1).trans present.2.2.2⟩
      · change collectUntil roles (markedCount roles global) rest (record facts event) =
          collect rest (record facts event)
        apply ih (record facts event) _ tail
        intro role member marked
        rw [present_record] at marked
        simp only [Bool.or_eq_true, decide_eq_true_eq] at marked
        rcases marked with (prior | sender) | receiver
        · exact subset role member prior
        · simpa [sender] using head.2.2.1
        · simpa [receiver] using head.2.2.2

/-- Exact scalar recurrence of the Rust arm scan: mark an unseen sender as
outbound, then record both endpoints. Later sends preserve an inbound head. -/
theorem collector_mask_step (old : HeadKind) (sender receiver : Bool) :
    let next := choose old (if sender then .outbound else if receiver then .inbound else .absent)
    (present old || sender || receiver, outbound old || (!present old && sender)) =
      (present next, outbound next) := by
  cases old <;> cases sender <;> cases receiver <;> rfl

theorem invalid_bit_exact (left right : HeadKind) :
    ((present left ^^ present right) || outbound left || outbound right) =
      !headsMerge left right := by
  cases left <;> cases right <;> rfl

theorem invalid_except_controller_exact (left right : HeadKind) (isController : Bool) :
    !(((present left ^^ present right) || outbound left || outbound right) && !isController) =
      (isController || headsMerge left right) := by
  cases left <;> cases right <;> cases isController <;> rfl

def invalidWord (leftPresent rightPresent leftOutbound rightOutbound : BitVec 8) : BitVec 8 :=
  (leftPresent ^^^ rightPresent) ||| leftOutbound ||| rightOutbound

theorem invalid_word_bits
    (leftPresent rightPresent leftOutbound rightOutbound : BitVec 8) (bit : Fin 8) :
    (invalidWord leftPresent rightPresent leftOutbound rightOutbound).getLsbD bit.val =
      ((leftPresent.getLsbD bit.val ^^ rightPresent.getLsbD bit.val) ||
        leftOutbound.getLsbD bit.val || rightOutbound.getLsbD bit.val) := by
  simp [invalidWord]

theorem byte_zero_iff_all_bits_clear (value : BitVec 8) :
    value = 0 ↔ ∀ bit : Fin 8, value.getLsbD bit.val = false := by
  constructor
  · intro zero bit
    simp [zero]
  · intro clear
    apply BitVec.eq_of_getLsbD_eq
    intro index bound
    simpa using clear ⟨index, bound⟩

theorem clear_controller_word_exact (value : BitVec 8) (controller query : Fin 8) :
    (value &&& ~~~(BitVec.twoPow 8 controller.val)).getLsbD query.val =
      (value.getLsbD query.val && !decide (controller = query)) := by
  simp [Fin.ext_iff, eq_comm]

abbrev Role := Fin 256
abbrev Bytes := Nat → BitVec 8

def byteMember (bytes : Bytes) (role : Role) : Bool :=
  (bytes (role.val / 8)).getLsbD (role.val % 8)

def byteInsert (bytes : Bytes) (role : Role) : Bytes :=
  fun word => if word = role.val / 8 then
    bytes word ||| BitVec.twoPow 8 (role.val % 8) else bytes word

theorem byte_insert_exact (bytes : Bytes) (role query : Role) :
    byteMember (byteInsert bytes role) query =
      (byteMember bytes query || decide (role = query)) := by
  by_cases word : query.val / 8 = role.val / 8
  · have inside : role.val % 8 < 8 := Nat.mod_lt _ (by decide)
    have same : (role.val % 8 = query.val % 8) ↔ role = query := by
      constructor
      · intro bit
        apply Fin.ext
        omega
      · intro equal
        subst query
        rfl
    simp [byteMember, byteInsert, word, BitVec.getLsbD_or,
      BitVec.getLsbD_twoPow, inside, same]
  · have different : role ≠ query := by
      intro equal
      subst query
      exact word rfl
    simp [byteMember, byteInsert, word, different]

theorem byte_mask_test_exact (value : BitVec 8) (bit : Fin 8) :
    (value &&& BitVec.twoPow 8 bit.val ≠ 0) ↔ value.getLsbD bit.val = true := by
  have zero_iff : value &&& BitVec.twoPow 8 bit.val = 0 ↔
      value.getLsbD bit.val = false := by
    constructor
    · intro zero
      have atBit := congrArg (fun word : BitVec 8 => word.getLsbD bit.val) zero
      simpa [BitVec.getLsbD_and, BitVec.getLsbD_twoPow, bit.isLt] using atBit
    · intro clear
      apply BitVec.eq_of_getLsbD_eq
      intro index _
      by_cases same : bit.val = index
      · subst index
        simp only [BitVec.getLsbD_and, clear, Bool.false_and]
        exact (BitVec.getLsbD_zero (w := 8) (i := bit.val)).symm
      · simp only [BitVec.getLsbD_and, BitVec.getLsbD_twoPow, same, decide_false,
          Bool.and_false]
        exact (BitVec.getLsbD_zero (w := 8) (i := index)).symm
  rw [Ne, zero_iff]
  cases value.getLsbD bit.val <;> decide

def outboundInsert (seen sent : Bytes) (sender : Role) : Bytes :=
  if byteMember seen sender then sent else byteInsert sent sender

theorem outbound_insert_exact (seen sent : Bytes) (sender query : Role) :
    byteMember (outboundInsert seen sent sender) query =
      (byteMember sent query || (!byteMember seen query && decide (sender = query))) := by
  by_cases same : sender = query
  · subst query
    cases marked : byteMember seen sender <;>
      simp [outboundInsert, marked, byte_insert_exact]
  · cases marked : byteMember seen sender <;>
      simp [outboundInsert, marked, byte_insert_exact, same]

theorem first_role_mask_bounds (role : Role) :
    role.val / 8 < 32 ∧ role.val % 8 < 8 := by
  have bound := role.isLt
  omega

/-- Every partial final byte. Rust shifts only for widths below eight. -/
theorem prefix_mask_bits :
    ∀ (width : Fin 9) (bit : Fin 8),
      (((1 : BitVec 8) <<< width.val) - 1).getLsbD bit.val =
        decide (bit.val < width.val) := by
  decide

def armFacts (choreo : Choreo) : Facts :=
  collect (choreo.globalEvents.map (fun event => (event.sender, event.receiver)))
    (fun _ => .absent)

theorem arm_prefix_outbound (arm : Choreo) (role : Nat) (inspected suffix : List Endpoints)
    (split : sourceEndpoints arm = inspected ++ suffix)
    (head : wordFirst role inspected = .outbound) :
    armFacts arm role = .outbound := by
  unfold armFacts
  rw [global_endpoints_exact, collector_exact, split]
  exact outbound_prefix_persists inspected suffix role head

def participant (events : List Endpoints) (role : Nat) : Bool :=
  events.any fun event => decide (role = event.1) || decide (role = event.2)

def saturatedArmFacts (whole : List Endpoints) (arm : Choreo) : Facts :=
  collectUntil (List.range 256) (markedCount (List.range 256) (participant whole))
    (sourceEndpoints arm) (fun _ => .absent)

/-- Every source arm is a range in the same global event word. Its u8
endpoints supply the bound below. Thus the production saturation test does
not add an assumption about a local role or about the selected route arm. -/
theorem contained_arm_saturation_exact (whole : List Endpoints) (arm : Choreo)
    (contained : ∀ event ∈ sourceEndpoints arm, event ∈ whole)
    (bounded : ∀ event ∈ whole, event.1 < 256 ∧ event.2 < 256) :
    saturatedArmFacts whole arm = armFacts arm := by
  unfold saturatedArmFacts armFacts
  rw [global_endpoints_exact]
  apply saturated_collector_exact
  · intro role _ absent
    simp [present] at absent
  · intro event member
    have globalMember := contained event member
    have limits := bounded event globalMember
    refine ⟨by simpa using limits.1, by simpa using limits.2, ?_, ?_⟩
    · apply List.any_eq_true.mpr
      exact ⟨event, globalMember, by simp⟩
    · apply List.any_eq_true.mpr
      exact ⟨event, globalMember, by simp⟩

/-- The same controller and intrinsic selector checks run before observer
facts are used. Only the repeated observer traversals are replaced. -/
def checkRouteSite
    (roleCount : Nat) (authority : RouteAuthority) (leftBase rightBase : Nat)
    (left right : Choreo) : Bool :=
  match Choreo.routeController? left right with
  | none => false
  | some controller =>
      let observersKnow := (List.range roleCount).all fun role =>
        role == controller || headsMerge (armFacts left role) (armFacts right role)
      match authority with
      | .dynamic _ => observersKnow
      | .intrinsic =>
          staticSelectorsDisjoint
              (left.firstEndpointSelectorsFrom leftBase)
              (right.firstEndpointSelectorsFrom rightBase) && observersKnow

/-- The source summary bounds all actual Rust senders. Keeping the range in
this predicate also proves exactness for arbitrary model role counts. -/
def earlyOutbound (roleCount controller : Nat) (left right : Choreo) : Bool :=
  (List.range roleCount).any fun role =>
    decide (role ≠ controller) &&
      (decide (armFacts left role = .outbound) || decide (armFacts right role = .outbound))

theorem early_outbound_rejects_observers (roleCount controller : Nat) (left right : Choreo)
    (early : earlyOutbound roleCount controller left right = true) :
    (List.range roleCount).all (fun role =>
      role == controller || headsMerge (armFacts left role) (armFacts right role)) = false := by
  rcases List.any_eq_true.mp early with ⟨role, member, bad⟩
  simp only [Bool.and_eq_true, decide_eq_true_eq, Bool.or_eq_true] at bad
  cases accepted : (List.range roleCount).all (fun role =>
      role == controller || headsMerge (armFacts left role) (armFacts right role)) with
  | false => rfl
  | true =>
      have one := List.all_eq_true.mp accepted role member
      rcases bad with ⟨other, leftBad | rightBad⟩
      · simp [other, leftBad, headsMerge] at one
      · cases armFacts left role <;> simp [other, rightBad, headsMerge] at one

/-- An early exit is used only after the original controller/selector guards
in Rust. As a Bool it is the same source predicate for every role count. -/
def checkRouteSiteEarly
    (roleCount : Nat) (authority : RouteAuthority) (leftBase rightBase : Nat)
    (left right : Choreo) : Bool :=
  match Choreo.routeController? left right with
  | none => false
  | some controller =>
      if earlyOutbound roleCount controller left right then false
      else checkRouteSite roleCount authority leftBase rightBase left right

theorem route_site_early_exact
    (roleCount : Nat) (authority : RouteAuthority) (leftBase rightBase : Nat)
    (left right : Choreo) :
    checkRouteSiteEarly roleCount authority leftBase rightBase left right =
      checkRouteSite roleCount authority leftBase rightBase left right := by
  unfold checkRouteSiteEarly
  cases controllerCase : Choreo.routeController? left right with
  | none => simp [checkRouteSite, controllerCase]
  | some controller =>
      cases early : earlyOutbound roleCount controller left right with
      | false => simp [early]
      | true =>
          have rejected := early_outbound_rejects_observers roleCount controller left right early
          cases authority <;> simp [checkRouteSite, controllerCase, rejected]

/-- Any inspected prefix with an outbound head outside the controller fixes
the final rejection. Thus alternating arm scans need not inspect either tail.
The explicit role bound prevents rejecting a role omitted by the old loop. -/
theorem outbound_prefix_rejects_route
    (roleCount controller role leftBase rightBase : Nat) (authority : RouteAuthority)
    (left right : Choreo) (inspected suffix : List Endpoints)
    (controllerCase : Choreo.routeController? left right = some controller)
    (bounded : role < roleCount) (other : role ≠ controller)
    (head : wordFirst role inspected = .outbound)
    (split : sourceEndpoints left = inspected ++ suffix ∨
      sourceEndpoints right = inspected ++ suffix) :
    checkRouteSite roleCount authority leftBase rightBase left right = false := by
  have early : earlyOutbound roleCount controller left right = true := by
    apply List.any_eq_true.mpr
    refine ⟨role, by simpa using bounded, ?_⟩
    rcases split with inLeft | inRight
    · have bad := arm_prefix_outbound left role inspected suffix inLeft head
      simp [other, bad]
    · have bad := arm_prefix_outbound right role inspected suffix inRight head
      simp [other, bad]
  have rejected := early_outbound_rejects_observers roleCount controller left right early
  cases authority <;> simp [checkRouteSite, controllerCase, rejected]

theorem route_site_exact
    (roleCount : Nat) (authority : RouteAuthority) (leftBase rightBase : Nat)
    (left right : Choreo)
    (separated : leftBase + left.globalEvents.length ≤ rightBase) :
    checkRouteSite roleCount authority leftBase rightBase left right =
      checkRouteSiteProjectability roleCount authority leftBase rightBase left right := by
  unfold checkRouteSite checkRouteSiteProjectability
  cases controllerCase : Choreo.routeController? left right with
  | none => rfl
  | some owner =>
      have same :
          (fun role : Nat => role == owner || headsMerge (armFacts left role) (armFacts right role)) =
          (fun role : Nat => role == owner ||
            left.observerPathsMergeable role leftBase rightBase right) := by
        funext role
        unfold armFacts
        rw [canonical_collector_supplies_source_selector left role leftBase,
          canonical_collector_supplies_source_selector right role rightBase,
          observer_is_first_pair left right role leftBase rightBase separated]
      dsimp only
      rw [same]
      cases authority <;> rfl

theorem route_site_contiguous_exact
    (roleCount : Nat) (authority : RouteAuthority) (base : Nat) (left right : Choreo) :
    checkRouteSite roleCount authority base (base + left.globalEvents.length) left right =
      checkRouteSiteProjectability roleCount authority base
        (base + left.globalEvents.length) left right :=
  route_site_exact roleCount authority base (base + left.globalEvents.length) left right
    (Nat.le_refl _)

def checkRouteKnowledge (roleCount base : Nat) : Choreo → Bool
  | .send _ _ _ _ => true
  | .seq left right | .par left right =>
      checkRouteKnowledge roleCount base left &&
        checkRouteKnowledge roleCount (base + left.globalEvents.length) right
  | .route authority left right =>
      checkRouteSiteEarly roleCount authority base (base + left.globalEvents.length) left right &&
        checkRouteKnowledge roleCount base left &&
        checkRouteKnowledge roleCount (base + left.globalEvents.length) right
  | .roll body => checkRouteKnowledge roleCount base body

/-- Exact acceptance over the complete source syntax, not a generic filtering
lemma. Every route produced by the traversal satisfies the separation premise. -/
theorem route_knowledge_exact (choreo : Choreo) (roleCount base : Nat) :
    checkRouteKnowledge roleCount base choreo = choreo.checkRouteKnowledgeFrom roleCount base := by
  induction choreo generalizing base with
  | send => rfl
  | seq left right leftIH rightIH =>
      simp [checkRouteKnowledge, Choreo.checkRouteKnowledgeFrom, leftIH, rightIH]
  | par left right leftIH rightIH =>
      simp [checkRouteKnowledge, Choreo.checkRouteKnowledgeFrom, leftIH, rightIH]
  | route authority left right leftIH rightIH =>
      simp only [checkRouteKnowledge, Choreo.checkRouteKnowledgeFrom]
      rw [route_site_early_exact, route_site_contiguous_exact, leftIH, rightIH]
  | roll body bodyIH =>
      simpa [checkRouteKnowledge, Choreo.checkRouteKnowledgeFrom] using bodyIH base

def checkStatic (roleCount : Nat) (choreo : Choreo) : Bool :=
  choreo.checkInboundOccurrenceColoring &&
    choreo.checkReceiveLaneCausality roleCount &&
    choreo.checkRollReceiveLaneCausality roleCount &&
    choreo.checkReceiveReentrySeparation &&
    choreo.checkParallelEndpointLinearityFrom 0 &&
    checkRouteKnowledge roleCount 0 choreo &&
    choreo.checkRollReentryLinearityFrom 0 []

theorem static_projectability_exact (roleCount : Nat) (choreo : Choreo) :
    checkStatic roleCount choreo = checkStaticProjectability roleCount choreo := by
  simp [checkStatic, checkStaticProjectability, route_knowledge_exact]

theorem accepted_masks_establish_static_projectability
    {roleCount : Nat} {choreo : Choreo} (accepted : checkStatic roleCount choreo = true) :
    choreo.StaticProjectable roleCount := by
  rw [static_projectability_exact] at accepted
  exact static_projectability_checker_sound accepted

/-- The optimized route still supplies the existing endpoint knowledge
premise: every non-controller role has occurrence-identified inbound evidence. -/
theorem accepted_masks_knowledge_is_controller_or_inbound
    {roleCount resolver leftBase rightBase : Nat} {left right : Choreo}
    (separated : leftBase + left.globalEvents.length ≤ rightBase)
    (accepted : checkRouteSiteEarly roleCount (.dynamic resolver) leftBase rightBase left right = true) :
    ∃ controller,
      Choreo.routeController? left right = some controller ∧
      ∀ role, role < roleCount → role = controller ∨
        left.observerPathsMergeable role leftBase rightBase right = true := by
  rw [route_site_early_exact,
    route_site_exact roleCount (.dynamic resolver) leftBase rightBase left right separated]
    at accepted
  exact accepted_dynamic_route_knowledge_is_controller_or_inbound accepted

def projectabilityCheck (certificate : ProjectabilityCertificate)
    (session roleCount : Nat) (choreo : Choreo) : Bool :=
  certificate.global.check session roleCount choreo &&
    (decide (certificate.localCertificates.length = roleCount) &&
      (checkRoleProgressCertificates choreo 0 certificate.localCertificates &&
        checkStatic roleCount choreo))

theorem projectability_certificate_exact (certificate : ProjectabilityCertificate)
    (session roleCount : Nat) (choreo : Choreo) :
    projectabilityCheck certificate session roleCount choreo =
      certificate.check session roleCount choreo := by
  simp [projectabilityCheck, ProjectabilityCertificate.check, static_projectability_exact]

def verifiedCheck (certificate : VerifiedProtocolCertificate)
    (session roleCount : Nat) (choreo : Choreo) : Bool :=
  projectabilityCheck certificate.projectability session roleCount choreo &&
    (certificate.distributedProgress.check session roleCount choreo &&
      (decide (certificate.descriptors.length = roleCount) &&
        checkDescriptorCertificates choreo 0 certificate.descriptors))

theorem verified_certificate_exact (certificate : VerifiedProtocolCertificate)
    (session roleCount : Nat) (choreo : Choreo) :
    verifiedCheck certificate session roleCount choreo = certificate.check session roleCount choreo := by
  simp [verifiedCheck, VerifiedProtocolCertificate.check, projectability_certificate_exact]

/-- This discharges the replaced static-route premise of the same verified
descriptor artifact. It neither invents a Rust-to-model refinement premise nor
changes the progress, descriptor or physical-runtime obligations. -/
theorem accepted_masks_preserve_protocol_execution_guarantees
    {certificate : VerifiedProtocolCertificate} {session roleCount : Nat} {choreo : Choreo}
    (accepted : verifiedCheck certificate session roleCount choreo = true) :
    ProtocolExecutionGuarantees certificate session roleCount choreo := by
  rw [verified_certificate_exact] at accepted
  exact verified_protocol_establishes_execution_guarantees accepted

theorem accepted_masks_bind_same_descriptor_actions
    {certificate : VerifiedProtocolCertificate} {session roleCount : Nat} {choreo : Choreo}
    (accepted : verifiedCheck certificate session roleCount choreo = true)
    {role : Nat} {descriptor : ExactDescriptorCertificate}
    (member : certificate.descriptors[role]? = some descriptor) :
    descriptor.image.decodeActions? =
      some ((projectGraph role choreo).events.map Event.action) := by
  rw [verified_certificate_exact] at accepted
  exact verified_protocol_descriptor_actions_match_projection accepted member

theorem accepted_masks_bind_same_route_participants
    {certificate : VerifiedProtocolCertificate} {session roleCount : Nat} {choreo : Choreo}
    (accepted : verifiedCheck certificate session roleCount choreo = true)
    {role : Nat} {descriptor : ExactDescriptorCertificate}
    (member : certificate.descriptors[role]? = some descriptor) :
    descriptor.image.decodeRouteResolvers? = some choreo.canonicalRouteResolvers := by
  rw [verified_certificate_exact] at accepted
  exact verified_protocol_descriptor_route_participants_match_choreography accepted member

end Hibana.RouteObserverMask

#check Hibana.RouteObserverMask.observer_is_first_pair
#check Hibana.RouteObserverMask.contained_arm_saturation_exact
#check Hibana.RouteObserverMask.static_projectability_exact
#check Hibana.RouteObserverMask.accepted_masks_preserve_protocol_execution_guarantees
#print axioms Hibana.RouteObserverMask.canonical_collector_supplies_source_selector
#print axioms Hibana.RouteObserverMask.observer_is_first_pair
#print axioms Hibana.RouteObserverMask.marked_count_insert
#print axioms Hibana.RouteObserverMask.saturated_collector_exact
#print axioms Hibana.RouteObserverMask.paired_collectors_exact
#print axioms Hibana.RouteObserverMask.outbound_prefix_rejects_route
#print axioms Hibana.RouteObserverMask.route_site_early_exact
#print axioms Hibana.RouteObserverMask.route_knowledge_exact
#print axioms Hibana.RouteObserverMask.static_projectability_exact
#print axioms Hibana.RouteObserverMask.verified_certificate_exact
#print axioms Hibana.RouteObserverMask.accepted_masks_preserve_protocol_execution_guarantees
#print axioms Hibana.RouteObserverMask.accepted_masks_bind_same_descriptor_actions
#print axioms Hibana.RouteObserverMask.accepted_masks_bind_same_route_participants
