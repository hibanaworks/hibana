import Init

/-!
A pure model of the fixed-owner compiler pass. Keys include the complete
component/role identity; the theorems are polymorphic in that key type.

`query` recursively asks the earlier prefix for the receiver of the last
transfer. `forward` evaluates that same history once. The fixed emitter is a
conservative abstraction: an unknown operation actor fails, rather than
selecting an actor or creating a conditional decision.

The parallel theorem explicitly requires the validated noninterference/frame
facts. The roll theorem explicitly requires entry/exit owner preservation.
These assumptions are not discharged here for arbitrary Rust source bytes.
-/
namespace Hibana.FixedOwnerPrefixes

variable {Key Actor : Type} [DecidableEq Key]

abbrev State (Key Actor : Type) := Key → Actor
abbrev Abstract (Key Actor : Type) := Key → Option Actor

def Represents (known : Abstract Key Actor) (actual : State Key Actor) : Prop :=
  ∀ key actor, known key = some actor → actual key = actor

def write (state : State Key Actor) (key : Key) (actor : Actor) : State Key Actor :=
  fun target => if target = key then actor else state target

def writeKnown (state : Abstract Key Actor) (key : Key) (actor : Actor) : Abstract Key Actor :=
  fun target => if target = key then some actor else state target

structure Message (Key : Type) where
  sender : Key
  receiver : Key
  carried : Option Key

inductive History (Key : Type) where
  | empty
  | snoc (before : History Key) (message : Message Key)

def step (state : State Key Actor) (message : Message Key) : State Key Actor :=
  match message.carried with
  | none => state
  | some key => write state key (state message.receiver)

def forward (initial : State Key Actor) : History Key → State Key Actor
  | .empty => initial
  | .snoc before message => step (forward initial before) message

def query (initial : State Key Actor) : History Key → Key → Actor
  | .empty, key => initial key
  | .snoc before message, key =>
    match message.carried with
    | none => query initial before key
    | some carried =>
      if key = carried then query initial before message.receiver
      else query initial before key

theorem forward_equals_prefix_query (initial : State Key Actor) (history : History Key) :
    forward initial history = query initial history := by
  induction history with
  | empty => rfl
  | snoc before message ih =>
    funext key
    cases h : message.carried <;> simp [forward, query, step, write, h, ih]

def append : History Key → History Key → History Key
  | before, .empty => before
  | before, .snoc rest message => .snoc (append before rest) message

theorem forward_append (initial : State Key Actor) (before after : History Key) :
    forward initial (append before after) = forward (forward initial before) after := by
  induction after with
  | empty => rfl
  | snoc rest message ih => simp [append, forward, ih]

theorem query_append (initial : State Key Actor) (before after : History Key) :
    query initial (append before after) = query (query initial before) after := by
  rw [← forward_equals_prefix_query, forward_append]
  rw [forward_equals_prefix_query, forward_equals_prefix_query]

theorem write_known_sound (known : Abstract Key Actor) (actual : State Key Actor)
    (sound : Represents known actual) (key : Key) (actor : Actor) :
    Represents (writeKnown known key actor) (write actual key actor) := by
  intro target value found
  by_cases equal : target = key
  · simp [writeKnown, equal] at found
    simp [write, equal, found]
  · simp [writeKnown, equal] at found
    simpa [write, equal] using sound target value found

def knownStep (known : Abstract Key Actor) (message : Message Key)
    (receiver : Actor) : Abstract Key Actor :=
  match message.carried with
  | none => known
  | some key => writeKnown known key receiver

theorem known_step_sound (known : Abstract Key Actor) (actual : State Key Actor)
    (message : Message Key) (receiver : Actor)
    (sound : Represents known actual) (found : known message.receiver = some receiver) :
    Represents (knownStep known message receiver) (step actual message) := by
  have actual_receiver := sound message.receiver receiver found
  cases carried : message.carried with
  | none => simpa [knownStep, step, carried] using sound
  | some key =>
    simpa [knownStep, step, carried, actual_receiver] using
      write_known_sound known actual sound key receiver

def emit (known : Abstract Key Actor) : List (Message Key) →
    Option (Abstract Key Actor × List (Actor × Actor))
  | [] => some (known, [])
  | message :: rest =>
    match known message.sender, known message.receiver with
    | some sender, some receiver =>
      match emit (knownStep known message receiver) rest with
      | none => none
      | some (after, pairs) => some (after, (sender, receiver) :: pairs)
    | _, _ => none

def observe (actual : State Key Actor) : List (Message Key) →
    State Key Actor × List (Actor × Actor)
  | [] => (actual, [])
  | message :: rest =>
    let following := observe (step actual message) rest
    (following.1, (actual message.sender, actual message.receiver) :: following.2)

theorem successful_fixed_emission_preserves_all_pairs
    (messages : List (Message Key)) (known : Abstract Key Actor) (actual : State Key Actor)
    (after : Abstract Key Actor) (pairs : List (Actor × Actor))
    (sound : Represents known actual) (success : emit known messages = some (after, pairs)) :
    Represents after (observe actual messages).1 ∧ pairs = (observe actual messages).2 := by
  induction messages generalizing known actual after pairs with
  | nil =>
    simp [emit] at success
    rcases success with ⟨rfl, rfl⟩
    exact ⟨sound, rfl⟩
  | cons message rest ih =>
    cases sender : known message.sender with
    | none => simp [emit, sender] at success
    | some senderActor =>
      cases receiver : known message.receiver with
      | none => simp [emit, receiver] at success
      | some receiverActor =>
        cases following : emit (knownStep known message receiverActor) rest with
        | none => simp [emit, sender, receiver, following] at success
        | some result =>
          rcases result with ⟨afterRest, restPairs⟩
          simp [emit, sender, receiver, following] at success
          rcases success with ⟨rfl, rfl⟩
          have tail := ih (knownStep known message receiverActor) (step actual message)
            afterRest restPairs (known_step_sound known actual message receiverActor sound receiver)
            following
          refine ⟨tail.1, ?_⟩
          simp [observe, sound message.sender senderActor sender,
            sound message.receiver receiverActor receiver, tail.2]

theorem unknown_sender_fails (known : Abstract Key Actor) (message : Message Key)
    (rest : List (Message Key)) (unknown : known message.sender = none) :
    emit known (message :: rest) = none := by
  simp [emit, unknown]

theorem unknown_receiver_fails (known : Abstract Key Actor) (message : Message Key)
    (rest : List (Message Key)) (unknown : known message.receiver = none) :
    emit known (message :: rest) = none := by
  cases h : known message.sender <;> simp [emit, h, unknown]

def choose (fixed : Option α) (fallback : α) : α :=
  match fixed with
  | some value => value
  | none => fallback

theorem unknown_pass_uses_exact_fallback (fallback : α) :
    choose none fallback = fallback := rfl

theorem successful_pass_uses_exact_result (result fallback : α) :
    choose (some result) fallback = result := rfl

variable [DecidableEq Actor]

def agree (left right : Option Actor) : Option Actor :=
  if left = right then left else none

theorem agreement_some_requires_both (left right : Option Actor) (actor : Actor)
    (known : agree left right = some actor) : left = some actor ∧ right = some actor := by
  by_cases equal : left = right
  · simp [agree, equal] at known
    exact ⟨equal.trans known, known⟩
  · simp [agree, equal] at known

def join (left right : Abstract Key Actor) : Abstract Key Actor :=
  fun key => agree (left key) (right key)

omit [DecidableEq Key] in
theorem route_join_preserves_both_arms
    (left right : Abstract Key Actor) (actualLeft actualRight : State Key Actor)
    (leftSound : Represents left actualLeft) (rightSound : Represents right actualRight) :
    Represents (join left right) actualLeft ∧ Represents (join left right) actualRight := by
  constructor
  · intro key actor known
    exact leftSound key actor (agreement_some_requires_both _ _ _ known).1
  · intro key actor known
    exact rightSound key actor (agreement_some_requires_both _ _ _ known).2

def mergeValue (entry left right : Option Actor) : Option Actor :=
  if left = entry then right else if right = entry then left else agree left right

theorem parallel_left_frame (entry right : Option Actor) :
    mergeValue entry entry right = right := by simp [mergeValue]

theorem parallel_right_frame (entry left : Option Actor) :
    mergeValue entry left entry = left := by
  by_cases equal : left = entry <;> simp [mergeValue, equal]

def merge (entry left right : Abstract Key Actor) : Abstract Key Actor :=
  fun key => mergeValue (entry key) (left key) (right key)

def parallelState (writesLeft writesRight : Key → Prop)
    [DecidablePred writesLeft] [DecidablePred writesRight]
    (entry left right : State Key Actor) : State Key Actor :=
  fun key => if writesLeft key then left key else if writesRight key then right key else entry key

omit [DecidableEq Key] in
theorem parallel_merge_uses_validated_noninterference
    (writesLeft writesRight : Key → Prop)
    [DecidablePred writesLeft] [DecidablePred writesRight]
    (entry left right : Abstract Key Actor) (actualEntry actualLeft actualRight : State Key Actor)
    (disjoint : ∀ key, ¬ (writesLeft key ∧ writesRight key))
    (leftFrame : ∀ key, ¬ writesLeft key → left key = entry key)
    (rightFrame : ∀ key, ¬ writesRight key → right key = entry key)
    (entrySound : Represents entry actualEntry)
    (leftSound : Represents left actualLeft) (rightSound : Represents right actualRight) :
    Represents (merge entry left right)
      (parallelState writesLeft writesRight actualEntry actualLeft actualRight) := by
  intro key actor known
  by_cases inLeft : writesLeft key
  · have notRight : ¬ writesRight key := fun inRight => disjoint key ⟨inLeft, inRight⟩
    have rightEntry := rightFrame key notRight
    simp only [merge, rightEntry, parallel_right_frame] at known
    simpa [parallelState, inLeft] using leftSound key actor known
  · have leftEntry := leftFrame key inLeft
    simp only [merge, leftEntry, parallel_left_frame] at known
    by_cases inRight : writesRight key
    · simpa [parallelState, inLeft, inRight] using rightSound key actor known
    · rw [rightFrame key inRight] at known
      simpa [parallelState, inLeft, inRight] using entrySound key actor known

omit [DecidableEq Key] [DecidableEq Actor] in
theorem roll_restoration_uses_validated_owner_equality
    (entry : Abstract Key Actor) (actualEntry actualExit : State Key Actor)
    (sound : Represents entry actualEntry) (closed : actualExit = actualEntry) :
    Represents entry actualExit := by
  simpa [closed] using sound

omit [DecidableEq Actor] in
theorem known_operation_at_a_prefix_matches_backward_query
    (initial : State Key Actor) (history : History Key) (known : Abstract Key Actor)
    (key : Key) (actor : Actor) (sound : Represents known (forward initial history))
    (found : known key = some actor) : query initial history key = actor := by
  have correct := sound key actor found
  simpa [forward_equals_prefix_query] using correct

end Hibana.FixedOwnerPrefixes
