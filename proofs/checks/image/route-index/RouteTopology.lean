import Std

namespace Hibana.RouteTopology

/- One source unfolding, independently defined by the source grammar. Parallel
   and choice siblings have no causal edge; rolls preserve their body's order.
   This is not an extraction or a proof of Rust marker decoding. -/
inductive Composition where
  | sequential | parallel | choice
  deriving DecidableEq

inductive Source where
  | atom
  | binary (kind : Composition) (left right : Source)
  | roll (body : Source)

def width : Source → Nat
  | .atom => 1
  | .binary _ left right => width left + width right
  | .roll body => width body

def precedes : Source → Nat → Nat → Prop
  | .atom, _, _ => False
  | .binary kind left right, before, after =>
      if after < width left then precedes left before after
      else if before < width left then kind = .sequential
      else precedes right (before - width left) (after - width left)
  | .roll body, before, after => precedes body before after

/-- A separating sibling excludes its whole prefix, not just one row. -/
def predecessorCut : Source → Nat → Nat → Option Nat
  | .atom, _, _ => none
  | .roll body, before, after => predecessorCut body before after
  | .binary kind left right, before, after =>
      if after < width left then predecessorCut left before after
      else if before < width left then
        if kind = .sequential then none else some 0
      else (predecessorCut right (before - width left) (after - width left)).map
        (width left + ·)

/-- Jumping before the returned cut preserves every possible predecessor,
    including views that skip some source occurrences. -/
theorem cut_excludes_the_entire_skipped_interval (source : Source) (before after cut : Nat)
    (ordered : before < after) (inside : after < width source)
    (found : predecessorCut source before after = some cut) :
    cut ≤ before ∧ ∀ candidate, cut ≤ candidate → candidate ≤ before →
      ¬ precedes source candidate after := by
  induction source generalizing before after cut with
  | atom => simp [predecessorCut] at found
  | roll body ih => exact ih before after cut ordered inside found
  | binary kind left right leftIH rightIH =>
      by_cases afterLeft : after < width left
      · simp only [predecessorCut, afterLeft, ↓reduceIte] at found
        obtain ⟨bound, excluded⟩ := leftIH before after cut ordered afterLeft found
        refine ⟨bound, ?_⟩
        intro candidate lower upper
        simpa only [precedes, afterLeft, ↓reduceIte] using excluded candidate lower upper
      · by_cases beforeLeft : before < width left
        · by_cases sequential : kind = .sequential
          · simp [predecessorCut, afterLeft, beforeLeft, sequential] at found
          · simp only [predecessorCut, afterLeft, beforeLeft, sequential, ↓reduceIte,
              Option.some.injEq] at found
            subst cut
            refine ⟨Nat.zero_le _, ?_⟩
            intro candidate _ upper
            have candidateLeft : candidate < width left := by omega
            simpa only [precedes, afterLeft, candidateLeft, ↓reduceIte] using sequential
        · cases next : predecessorCut right (before - width left) (after - width left) with
          | none => simp [predecessorCut, afterLeft, beforeLeft, next] at found
          | some localCut =>
            have equal : width left + localCut = cut := by
              simpa only [predecessorCut, afterLeft, beforeLeft, ↓reduceIte, next,
                Option.map_some, Option.some.injEq] using found
            have rightInside : after - width left < width right := by
              simp only [width] at inside
              omega
            obtain ⟨bound, excluded⟩ := rightIH (before - width left) (after - width left)
              localCut (by omega) rightInside next
            refine ⟨by omega, ?_⟩
            intro candidate lower upper
            have candidateRight : ¬ candidate < width left := by omega
            have result := excluded (candidate - width left) (by omega) (by omega)
            simpa only [precedes, afterLeft, candidateRight, ↓reduceIte] using result

/-- An earlier applicable predecessor remains on the causal chain of a skipped
    nonpreceding sibling. This property follows from the grammar, rather than
    being assumed of an arbitrary partial order. -/
theorem source_order_interpolation (source : Source) (a q b : Nat)
    (ordered : a < q ∧ q < b) (inside : b < width source)
    (applicable : precedes source a b) (skipped : ¬ precedes source q b) :
    precedes source a q := by
  induction source generalizing a q b with
  | atom => exact False.elim applicable
  | roll body ih => exact ih a q b ordered inside applicable skipped
  | binary kind left right leftIH rightIH =>
      by_cases bLeft : b < width left
      · have qLeft : q < width left := by omega
        simp only [precedes, bLeft, qLeft, ↓reduceIte] at applicable skipped ⊢
        exact leftIH a q b ordered bLeft applicable skipped
      · by_cases qLeft : q < width left
        · have aLeft : a < width left := by omega
          simp only [precedes, bLeft, qLeft, aLeft, ↓reduceIte] at applicable skipped
          exact False.elim (skipped applicable)
        · by_cases aLeft : a < width left
          · simpa only [precedes, bLeft, qLeft, aLeft, ↓reduceIte] using applicable
          · simp only [precedes, bLeft, qLeft, aLeft, ↓reduceIte] at applicable skipped ⊢
            apply rightIH (a - width left) (q - width left) (b - width left)
            · constructor <;> omega
            · simp only [width] at inside
              omega
            · exact applicable
            · exact skipped

def SameViewPredecessor (source : Source) (view : Nat → Nat) (step prior : Nat) : Prop :=
  prior < step ∧ view prior = view step ∧ precedes source prior step

/- This invariant is the specification of the compiler-produced link, not an
   assumption claimed to have been proved about the Rust image. The finite
   independent grammar checker exercises its actual chain-building algorithm;
   decoded Rust/source correspondence is checked separately. -/
def GreatestPredecessor (source : Source) (view : Nat → Nat) (step : Nat) : Option Nat → Prop
  | none => ∀ prior, ¬ SameViewPredecessor source view step prior
  | some prior => SameViewPredecessor source view step prior ∧
      ∀ candidate, SameViewPredecessor source view step candidate → candidate ≤ prior

/-- One chain traversal step preserves every applicable predecessor in its
    search interval. Iterating cannot jump over a later applicable witness. -/
theorem skip_preserves_predecessors
    (source : Source) (view : Nat → Nat) (a q b : Nat) (link : Option Nat)
    (ordered : q < b) (inside : b < width source) (sameView : view q = view b)
    (skipped : ¬ precedes source q b)
    (greatest : GreatestPredecessor source view q link) :
    (a ≤ q ∧ SameViewPredecessor source view b a) ↔
      ((∃ prior, link = some prior ∧ a ≤ prior) ∧
        SameViewPredecessor source view b a) := by
  constructor
  · rintro ⟨below, applicable⟩
    have before : a < q := by
      have different : a ≠ q := by
        intro equal
        subst a
        exact skipped applicable.2.2
      omega
    have prior : SameViewPredecessor source view q a :=
      ⟨before, applicable.2.1.trans sameView.symm,
        source_order_interpolation source a q b ⟨before, ordered⟩ inside
          applicable.2.2 skipped⟩
    cases link with
    | none => exact False.elim (greatest a prior)
    | some p => exact ⟨⟨p, rfl, greatest.2 a prior⟩, applicable⟩
  · rintro ⟨⟨p, equal, below⟩, applicable⟩
    subst link
    exact ⟨by have := greatest.1.1; omega, applicable⟩

def CompressedEntry (start : Nat) : Option Nat → Prop
  | none => True
  | some prior => prior < start

/-- Given the same first view/lane candidate, the compressed predecessor test
    is exactly the original absence-of-a-predecessor test in its contiguous arm.
    Sorted lookup and correctness of the produced link remain separate claims. -/
theorem compressed_entry_exact (source : Source) (view : Nat → Nat)
    (start stop step : Nat) (link : Option Nat) (inside : start ≤ step ∧ step < stop)
    (greatest : GreatestPredecessor source view step link) :
    CompressedEntry start link ↔
      ¬ ∃ prior, start ≤ prior ∧ prior < stop ∧
        SameViewPredecessor source view step prior := by
  cases link with
  | none =>
      constructor
      · intro _ ⟨prior, _, _, candidate⟩
        exact greatest prior candidate
      · intro _
        trivial
  | some p =>
      constructor
      · intro outside ⟨prior, lower, _, candidate⟩
        have upper := greatest.2 prior candidate
        change p < start at outside
        omega
      · intro absent
        change p < start
        apply Nat.lt_of_not_ge
        intro notBefore
        exact absent ⟨p, by omega, by have := greatest.1.1; omega, greatest.1⟩

#print axioms source_order_interpolation
#print axioms skip_preserves_predecessors
#print axioms compressed_entry_exact
#print axioms cut_excludes_the_entire_skipped_interval

/-- The original arm scan treats every non-receive row as send-side. -/
def directionHead (receiveAt : Nat → Bool) (wanted : Bool) (start : Nat) :
    Nat → Option Nat
  | 0 => none
  | len + 1 =>
      if receiveAt start = wanted then some start
      else directionHead receiveAt wanted (start + 1) len

def beforeLimit (limit : Nat) : Option Nat → Option Nat
  | none => none
  | some row => if row < limit then some row else none

theorem direction_head_lower_bound (receiveAt : Nat → Bool) (wanted : Bool)
    (len start row : Nat) (hit : directionHead receiveAt wanted start len = some row) :
    start ≤ row := by
  induction len generalizing start with
  | zero => simp [directionHead] at hit
  | succ len ih =>
      by_cases here : receiveAt start = wanted
      · simp [directionHead, here] at hit
        omega
      · simp [directionHead, here] at hit
        have after := ih (start + 1) hit
        omega

/-- A suffix head clipped to the half-open arm has the same result as a scan
    confined to that arm, even when the first matching row lies beyond it. -/
theorem direction_head_clipping (receiveAt : Nat → Bool) (wanted : Bool)
    (arm suffix start : Nat) (inside : arm ≤ suffix) :
    beforeLimit (start + arm) (directionHead receiveAt wanted start suffix) =
      directionHead receiveAt wanted start arm := by
  induction arm generalizing start suffix with
  | zero =>
      cases hit : directionHead receiveAt wanted start suffix with
      | none => rfl
      | some row =>
          have lower := direction_head_lower_bound receiveAt wanted suffix start row hit
          simp [beforeLimit, directionHead, show ¬ row < start by omega]
  | succ arm ih =>
      cases suffix with
      | zero => omega
      | succ suffix =>
          by_cases here : receiveAt start = wanted
          · simp [directionHead, here, beforeLimit, show start < start + (arm + 1) by omega]
          · have endEq : start + (arm + 1) = start + 1 + arm := by omega
            simpa only [directionHead, here, if_false, endEq] using
              ih suffix (start + 1) (by omega)

/-- The reverse sweep records the opposite direction before updating the
    current direction. The arm starts with one of the two directions. -/
theorem route_arm_entry_from_suffix (receiveAt : Nat → Bool) (wanted : Bool)
    (arm suffix start : Nat) (inside : arm ≤ suffix) :
    (if receiveAt start = wanted then some start
     else beforeLimit (start + 1 + arm)
       (directionHead receiveAt wanted (start + 1) suffix)) =
      directionHead receiveAt wanted start (arm + 1) := by
  by_cases here : receiveAt start = wanted
  · simp [directionHead, here]
  · simpa only [directionHead, here, if_false] using
      direction_head_clipping receiveAt wanted arm suffix (start + 1) inside

#print axioms route_arm_entry_from_suffix

structure BinaryInterval where
  start : Nat
  split : Nat
  stop : Nat

def FitsInArm (inner outer : BinaryInterval) : Prop :=
  outer.start ≤ inner.start ∧ inner.stop ≤ outer.stop ∧
    (inner.stop ≤ outer.split ∨ outer.split ≤ inner.start)

def CoversPair (before after : Nat) (row : BinaryInterval) : Prop :=
  row.start ≤ before ∧ after < row.stop

def CutsPair (before after : Nat) (row : BinaryInterval) : Prop :=
  before < row.split ∧ row.split ≤ after ∧ after < row.stop

theorem parent_contains_without_cut (inner outer : BinaryInterval) (before after : Nat)
    (fits : FitsInArm inner outer) (covered : CoversPair before after inner) :
    CoversPair before after outer ∧ ¬ CutsPair before after outer := by
  rcases fits with ⟨left, right, arm⟩
  rcases covered with ⟨first, last⟩
  refine ⟨⟨by omega, by omega⟩, ?_⟩
  intro ⟨cutBefore, cutAfter, _⟩
  rcases arm with inLeft | inRight <;> omega

def OuterChain (inner : BinaryInterval) : List BinaryInterval → Prop
  | [] => True
  | outer :: rest => FitsInArm inner outer ∧ OuterChain outer rest

def allCuts (before after : Nat) : List BinaryInterval → Option BinaryInterval
  | [] => none
  | row :: rest =>
      if before < row.split ∧ row.split ≤ after ∧ after < row.stop then some row
      else allCuts before after rest

def firstCommonCut (before after : Nat) : List BinaryInterval → Option BinaryInterval
  | [] => none
  | row :: rest =>
      if after < row.stop then
        if before < row.split ∧ row.split ≤ after then some row else none
      else firstCommonCut before after rest

theorem outer_chain_excludes_cuts (before after : Nat) (inner : BinaryInterval)
    (rest : List BinaryInterval) (nested : OuterChain inner rest)
    (covered : CoversPair before after inner) : allCuts before after rest = none := by
  induction rest generalizing inner with
  | nil => rfl
  | cons outer rest ih =>
      obtain ⟨parentCovers, noCut⟩ :=
        parent_contains_without_cut inner outer before after nested.1 covered
      change ¬ (before < outer.split ∧ outer.split ≤ after ∧ after < outer.stop) at noCut
      rw [allCuts, if_neg noCut]
      exact ih outer nested.2 parentCovers

/-- Climb binary ancestors of the earlier event only until the later event
    also belongs to the current interval. An outer ancestor cannot cut them. -/
theorem first_common_cut_exact (before after : Nat) (inner : BinaryInterval)
    (rest : List BinaryInterval) (nested : OuterChain inner rest)
    (starts : ∀ row ∈ inner :: rest, row.start ≤ before) :
    firstCommonCut before after (inner :: rest) = allCuts before after (inner :: rest) := by
  induction rest generalizing inner with
  | nil =>
      by_cases covered : after < inner.stop <;> simp [firstCommonCut, allCuts, covered]
  | cons outer rest ih =>
      by_cases covered : after < inner.stop
      · have outerCuts := outer_chain_excludes_cuts before after inner (outer :: rest)
          nested ⟨starts inner (by simp), covered⟩
        simp only [firstCommonCut, covered, if_true]
        rw [allCuts, outerCuts]
        simp [covered]
      · simp [firstCommonCut, allCuts, covered]
        exact ih outer nested.2 (fun row present => starts row (by simp [present]))

#print axioms first_common_cut_exact

/-- A chain drops an unreachable prefix and retains the first usable head. -/
def pruneAlternative (leftContains : Nat → Bool) : List Nat → List Nat
  | [] => []
  | target :: outer =>
      if leftContains target then target :: outer else pruneAlternative leftContains outer

theorem prune_alternative_idempotent (leftContains : Nat → Bool) (chain : List Nat) :
    pruneAlternative leftContains (pruneAlternative leftContains chain) =
      pruneAlternative leftContains chain := by
  induction chain with
  | nil => rfl
  | cons target outer ih =>
      by_cases reachable : leftContains target = true
      · simp [pruneAlternative, reachable]
      · simpa only [pruneAlternative, reachable, if_false] using ih

/-- The preceding iteration prunes for the upcoming source row and can then
    prepend a fork only when that upcoming row is its left witness. -/
theorem offer_next_head_pruned (leftContains : Nat → Bool) (chain : List Nat)
    (sameKey : Bool) (newFork : Option Nat)
    (hasWitness : ∀ target, newFork = some target → leftContains target = true) :
    let next := if sameKey then
      match newFork with
      | none => pruneAlternative leftContains chain
      | some target => target :: pruneAlternative leftContains chain
      else []
    pruneAlternative leftContains next = next := by
  cases sameKey <;> cases newFork with
  | none => simp [pruneAlternative, prune_alternative_idempotent]
  | some target => simp [pruneAlternative, hasWitness target rfl]

#print axioms offer_next_head_pruned

/-- After validating the target as a right-arm witness, every later lookup
    needs only the cached source interval of the left arm. -/
theorem checked_target_reduces_route_separation
    (start split stop candidate target : Nat) (right : split ≤ target ∧ target < stop) :
    ((start ≤ candidate ∧ candidate < split ∧ split ≤ target ∧ target < stop) ∨
      (start ≤ target ∧ target < split ∧ split ≤ candidate ∧ candidate < stop)) ↔
      start ≤ candidate ∧ candidate < split := by
  constructor
  · rintro (⟨lower, upper, _, _⟩ | ⟨_, beforeSplit, _, _⟩)
    · exact ⟨lower, upper⟩
    · exact (Nat.not_lt_of_ge right.1 beforeSplit).elim
  · rintro ⟨lower, upper⟩
    exact Or.inl ⟨lower, upper, right.1, right.2⟩

#print axioms checked_target_reduces_route_separation

/-- The selected row is the first enclosing repetition in inner-to-outer
    order. A cut includes both of its endpoint events. -/
def InnermostRollCut (first stop : Nat → Nat) (before current selected : Nat) : Prop :=
  (first selected ≤ before ∧ current < stop selected) ∧
    ∀ inner, inner < selected → ¬ (first inner ≤ before ∧ current < stop inner)

/-- A younger roll containing an earlier-to-current cut would already contain
    the current event. Its known innermost roll therefore needs one check. -/
theorem innermost_roll_entry_uses_start (first stop : Nat → Nat)
    (before current selected : Nat) (ordered : before ≤ current)
    (innermost : InnermostRollCut first stop current current selected) :
    InnermostRollCut first stop before current selected ↔ first selected ≤ before := by
  constructor
  · intro covers
    exact covers.1.1
  · intro lower
    refine ⟨⟨lower, innermost.1.2⟩, ?_⟩
    intro inner younger covers
    exact innermost.2 inner younger ⟨Nat.le_trans covers.1 ordered, covers.2⟩

#print axioms innermost_roll_entry_uses_start

end Hibana.RouteTopology
