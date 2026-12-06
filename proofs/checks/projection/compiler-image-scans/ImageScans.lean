import Std

/-!
Finite scan eliminations for compact image construction. This model proves
candidate-value and first-source-ordinal equality, not Rust CTFE or byte
decoding. See README.md for the implementation correspondence and premises.
-/
namespace Hibana.ImageScans

abbrev Lane := Fin 256

structure Candidate where
  marker : Nat
  first : Nat
  finish : Nat
  deriving DecidableEq

/-- The full candidate is preserved, including the first local-row ordinal. -/
def later (current incoming : Option Candidate) : Option Candidate :=
  match incoming with
  | none => current
  | some candidate =>
    match current with
    | none => some candidate
    | some previous =>
      if previous.finish < candidate.finish ∨
          (candidate.finish = previous.finish ∧ candidate.marker < previous.marker)
      then some candidate else some previous

theorem later_same (candidate : Option Candidate) :
    later candidate candidate = candidate := by
  cases candidate <;> simp [later]

theorem later_idempotent (current incoming : Option Candidate) :
    later (later current incoming) incoming = later current incoming := by
  cases incoming with
  | none => rfl
  | some candidate =>
    cases current with
    | none => simp [later]
    | some previous =>
      by_cases priority : previous.finish < candidate.finish ∨
          (candidate.finish = previous.finish ∧ candidate.marker < previous.marker)
      · simp [later, priority]
      · simp [later, priority]

/-- The original repeated-event update, observed at one lane. -/
def scanLane (query : Lane) (incoming : Option Candidate) :
    List Lane → Option Candidate → Option Candidate
  | [], current => current
  | lane :: rest, current =>
      scanLane query incoming rest
        (if lane = query then later current incoming else current)

theorem scan_lane_eq_membership (query : Lane) (incoming : Option Candidate)
    (lanes : List Lane) (current : Option Candidate) :
    scanLane query incoming lanes current =
      if query ∈ lanes then later current incoming else current := by
  induction lanes generalizing current with
  | nil => simp [scanLane]
  | cons lane rest ih =>
      rw [scanLane, ih]
      by_cases hit : lane = query
      · subst lane
        simp [later_idempotent]
      · by_cases member : query ∈ rest
        · simp [hit, Ne.symm hit, member]
        · simp [hit, Ne.symm hit, member]

abbrev Summary := Lane → Prop
def empty : Summary := fun _ => False
def insert (summary : Summary) (lane : Lane) : Summary :=
  fun query => summary query ∨ query = lane
def merge (saved inside : Summary) : Summary :=
  fun query => saved query ∨ inside query

/-- A composition may be either Par or Route: both source arms contribute.
Local facets are reduced only for lane membership, never for row ordinals. -/
inductive Source where
  | event (lane : Lane) (isLocal : Bool)
  | sequential (left right : Source)
  | composition (left right : Source)
  | roll (body : Source)

def Source.localLanes : Source → List Lane
  | .event lane true => [lane]
  | .event _ false => []
  | .sequential left right => left.localLanes ++ right.localLanes
  | .composition left right => left.localLanes ++ right.localLanes
  | .roll body => body.localLanes

/-- Composition entry saves the outer summary and resets to empty. The sibling
retains the first arm's summary; the final join restores by union. -/
def collect : Source → Summary → Summary
  | .event lane true, outer => insert outer lane
  | .event _ false, outer => outer
  | .sequential left right, outer => collect right (collect left outer)
  | .composition left right, outer =>
      merge outer (collect right (collect left empty))
  | .roll body, outer => collect body outer

theorem collect_membership (source : Source) (outer : Summary) (query : Lane) :
    collect source outer query ↔ outer query ∨ query ∈ source.localLanes := by
  induction source generalizing outer with
  | event lane isLocal =>
      cases isLocal <;> simp [collect, Source.localLanes, insert]
  | sequential left right ihLeft ihRight =>
      simp only [collect, Source.localLanes, List.mem_append]
      rw [ihRight, ihLeft]
      simp [or_assoc]
  | composition left right ihLeft ihRight =>
      simp only [collect, Source.localLanes, List.mem_append, merge]
      rw [ihRight, ihLeft]
      simp [empty]
  | roll body ih => exact ih outer

theorem joined_summary_membership (left right : Source) (query : Lane) :
    collect right (collect left empty) query ↔
      query ∈ (left.localLanes ++ right.localLanes) := by
  rw [collect_membership, collect_membership]
  simp [empty]

theorem empty_local_source_restores_outer (source : Source) (outer : Summary)
    (noLocal : source.localLanes = []) : collect source outer = outer := by
  funext query
  apply propext
  rw [collect_membership, noLocal]
  simp

/-- Exact membership permits replacement of every repeated lane update. -/
theorem summary_update_eq_source_scan (source : Source) (summary : Summary)
    [DecidablePred summary]
    (exactSummary : ∀ lane, summary lane ↔ lane ∈ source.localLanes)
    (initial : Lane → Option Candidate) (incoming : Option Candidate) :
    (fun lane => if summary lane then later (initial lane) incoming else initial lane) =
      (fun lane => scanLane lane incoming source.localLanes (initial lane)) := by
  funext lane
  rw [scan_lane_eq_membership]
  simp only [exactSummary lane]

theorem bitmap_lane_bounds (lane : Lane) :
    lane.val / 64 < 4 ∧ lane.val % 64 < 64 ∧
      64 * (lane.val / 64) + lane.val % 64 = lane.val := by
  have bound := lane.isLt
  constructor
  · omega
  constructor
  · omega
  · omega

theorem bitmap_lane_injective (a b : Lane)
    (word : a.val / 64 = b.val / 64)
    (bit : a.val % 64 = b.val % 64) : a = b := by
  apply Fin.ext
  have aParts := (bitmap_lane_bounds a).2.2
  have bParts := (bitmap_lane_bounds b).2.2
  omega

def first (earlier later : Option Nat) : Option Nat :=
  match earlier with
  | none => later
  | some ordinal => some ordinal

abbrev Catalog := Lane → Option Nat

def remember (catalog : Catalog) (event : Nat) (payload : Option Lane) : Catalog :=
  fun role => if payload = some role then first (catalog role) (some event) else catalog role

def catalogFrom : List (Option Lane) → Nat → Catalog → Catalog
  | [], _, catalog => catalog
  | payload :: rest, event, catalog =>
      catalogFrom rest (event + 1) (remember catalog event payload)

/-- Independent original per-resource prefix search. -/
def prefixFirst : List (Option Lane) → Nat → Lane → Option Nat
  | [], _, _ => none
  | payload :: rest, event, role =>
      if payload = some role then some event else prefixFirst rest (event + 1) role

theorem catalog_eq_independent_prefix (events : List (Option Lane))
    (event : Nat) (initial : Catalog) (role : Lane) :
    catalogFrom events event initial role = first (initial role) (prefixFirst events event role) := by
  induction events generalizing event initial with
  | nil =>
      simp only [catalogFrom, prefixFirst]
      cases initial role <;> rfl
  | cons payload rest ih =>
      simp only [catalogFrom]
      rw [ih]
      by_cases hit : payload = some role
      · cases recorded : initial role <;> simp [remember, prefixFirst, hit, first, recorded]
      · simp [remember, prefixFirst, hit]

theorem empty_catalog_eq_prefix (events : List (Option Lane)) (role : Lane) :
    catalogFrom events 0 (fun _ => none) role = prefixFirst events 0 role := by
  rw [catalog_eq_independent_prefix]
  rfl

theorem registered_first_is_stable (events : List (Option Lane))
    (event old : Nat) (initial : Catalog) (role : Lane)
    (registered : initial role = some old) :
    catalogFrom events event initial role = some old := by
  rw [catalog_eq_independent_prefix, registered]
  rfl

theorem prefix_first_bounds (events : List (Option Lane)) (start ordinal : Nat)
    (role : Lane) (found : prefixFirst events start role = some ordinal) :
    start ≤ ordinal ∧ ordinal < start + events.length := by
  induction events generalizing start with
  | nil => simp [prefixFirst] at found
  | cons payload rest ih =>
      by_cases hit : payload = some role
      · simp [prefixFirst, hit] at found
        simp only [List.length_cons]
        omega
      · simp [prefixFirst, hit] at found
        have bounds := ih (start + 1) found
        simp only [List.length_cons]
        omega

def compactOrdinal : Option Nat → Nat
  | none => 65535
  | some ordinal => ordinal

theorem compact_absence_is_unambiguous (events : List (Option Lane)) (role : Lane)
    (compact : events.length ≤ 65535) :
    compactOrdinal (prefixFirst events 0 role) = 65535 ↔ prefixFirst events 0 role = none := by
  cases result : prefixFirst events 0 role with
  | none => simp [compactOrdinal]
  | some ordinal =>
      have bounds := prefix_first_bounds events 0 ordinal role result
      simp only [compactOrdinal, Option.some_ne_none, iff_false]
      omega

end Hibana.ImageScans
