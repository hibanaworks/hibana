import Std.Tactic

/-!
# Completed-visit credit: source parents cover the old resident-row search

`roll_reset_retains_credit` used to inspect every resident roll row. The new
reader follows the immutable source roll-parent links of the entering child.
The completion, actor, conflict and parallel-entry predicates remain the same.

This proof constructs both candidate sets from one structured source. A source
event carries an arbitrary number of projected local facets: zero permits an
absent actor, and two or more permit duplicate local rows for one source event.
Binary nodes cover the interval behavior shared by seq, par and route. The
independence test itself is an unchanged predicate, not inferred from this
binary node. Roll IDs may be sparse. `Ordered` is the ascending retained-roll
check performed by `RoleImageRef::validate_roll_projection`; it is not assumed
of arbitrary `SourceOrderIndex` tables, which may have unsorted IDs.

The constructor also checks every retained row against the source interval's
exact projected bounds and rejects empty retained rows. Its source-order index
is reconstructed and compared byte for byte. This module proves the structured
value model. The Rust constructor, packed-parent reader and same-image cursor
comparisons remain the explicit implementation correspondence checks; the
module does not interpret arbitrary Rust or prove native allocation provenance.

The result theorem uses one immutable selection snapshot. It does not claim
observational equivalence for arbitrary `FnMut` callbacks, changed profiling
counters, counter overflow, or arbitrary native execution histories.
-/

namespace Hibana.RollCreditAncestors

inductive Source where
  | event (localFacets : Nat)
  | binary (left right : Source)
  | roll (scope : Nat) (body : Source)
  deriving DecidableEq, Repr

def Source.eventCount : Source → Nat
  | .event _ => 1
  | .binary left right => left.eventCount + right.eventCount
  | .roll _ body => body.eventCount

def Source.rowCount : Source → Nat
  | .event facets => facets
  | .binary left right => left.rowCount + right.rowCount
  | .roll _ body => body.rowCount

theorem source_has_an_event (source : Source) : 0 < source.eventCount := by
  induction source with
  | event => simp [Source.eventCount]
  | binary left right leftIH rightIH =>
      simp only [Source.eventCount]
      omega
  | roll scope body ih => simpa [Source.eventCount] using ih

structure RollRow where
  scope : Nat
  sourceStart : Nat
  sourceStop : Nat
  first : Nat
  stop : Nat
  deriving DecidableEq, Repr

def rollRow (scope : Nat) (body : Source) (sourceBase rowBase : Nat) : RollRow :=
  { scope
    sourceStart := sourceBase
    sourceStop := sourceBase + body.eventCount
    first := rowBase
    stop := rowBase + body.rowCount }

/-- The source compiler's projected ranges, in source-marker order. An empty
local projection contributes no resident roll row. No desired parent set is an
input to this construction. -/
def Source.rowsFrom : Source → Nat → Nat → List RollRow
  | .event _, _, _ => []
  | .binary left right, sourceBase, rowBase =>
      left.rowsFrom sourceBase rowBase ++
        right.rowsFrom (sourceBase + left.eventCount) (rowBase + left.rowCount)
  | .roll scope body, sourceBase, rowBase =>
      let rest := body.rowsFrom sourceBase rowBase
      if body.rowCount = 0 then rest
      else rollRow scope body sourceBase rowBase :: rest

def Ordered (rows : List RollRow) : Prop :=
  rows.Pairwise (fun earlier later => earlier.scope < later.scope)

instance (rows : List RollRow) : Decidable (Ordered rows) := by
  unfold Ordered
  infer_instance

/-- The validator's successive `previous < current` checks, with an empty
initial previous slot. Empty input is permitted. -/
def scopeOrderAfter (previous : Nat) : List RollRow → Bool
  | [] => true
  | first :: rest => decide (previous < first.scope) && scopeOrderAfter first.scope rest

def scopeOrderCheck : List RollRow → Bool
  | [] => true
  | first :: rest => scopeOrderAfter first.scope rest

private theorem scope_order_after_sound (previous : Nat) (rows : List RollRow)
    (accepted : scopeOrderAfter previous rows = true) :
    (∀ row ∈ rows, previous < row.scope) ∧ Ordered rows := by
  induction rows generalizing previous with
  | nil => simp [Ordered]
  | cons first rest ih =>
      have fields : previous < first.scope ∧ scopeOrderAfter first.scope rest = true := by
        simpa [scopeOrderAfter] using accepted
      have tail := ih first.scope fields.2
      constructor
      · intro row member
        rcases List.mem_cons.mp member with same | inside
        · subst row
          exact fields.1
        · exact Nat.lt_trans fields.1 (tail.1 row inside)
      · exact List.pairwise_cons.mpr ⟨tail.1, tail.2⟩

theorem checked_retained_scope_order_is_ordered (rows : List RollRow)
    (accepted : scopeOrderCheck rows = true) : Ordered rows := by
  cases rows with
  | nil => simp [Ordered]
  | cons first rest =>
      have tail := scope_order_after_sound first.scope rest accepted
      exact List.pairwise_cons.mpr tail

/-- The unchanged Rust nesting test, including the equal-local-span ordinal
tie break. The source interval is intentionally not consulted here. -/
def LocalParent (child parent : RollRow) : Prop :=
  parent.scope ≠ child.scope ∧
    parent.first ≤ child.first ∧ child.stop ≤ parent.stop ∧
      (parent.first ≠ child.first ∨ parent.stop ≠ child.stop ∨
        parent.scope < child.scope)

instance (child parent : RollRow) : Decidable (LocalParent child parent) := by
  unfold LocalParent
  infer_instance

@[simp] theorem no_self_parent (row : RollRow) : ¬ LocalParent row row := by
  simp [LocalParent]

/-- Every retained row is nonempty and lies inside the same source subtree's
projected interval. This includes arbitrary zero and duplicate facets. -/
theorem retained_row_bounds
    (source : Source) (sourceBase rowBase : Nat) (row : RollRow)
    (member : row ∈ source.rowsFrom sourceBase rowBase) :
    rowBase ≤ row.first ∧ row.first < row.stop ∧
      row.stop ≤ rowBase + source.rowCount := by
  induction source generalizing sourceBase rowBase with
  | event => simp [Source.rowsFrom] at member
  | binary left right leftIH rightIH =>
      simp only [Source.rowsFrom, List.mem_append] at member
      rcases member with inLeft | inRight
      · have bounds := leftIH sourceBase rowBase inLeft
        simp only [Source.rowCount]
        omega
      · have bounds := rightIH (sourceBase + left.eventCount)
          (rowBase + left.rowCount) inRight
        simp only [Source.rowCount]
        omega
  | roll scope body ih =>
      simp only [Source.rowsFrom] at member
      split at member
      · simpa only [Source.rowCount] using ih sourceBase rowBase member
      · simp only [List.mem_cons] at member
        rcases member with same | nested
        · subst row
          simp only [rollRow, Source.rowCount]
          omega
        · simpa only [Source.rowCount] using ih sourceBase rowBase nested

theorem retained_row_source_bounds
    (source : Source) (sourceBase rowBase : Nat) (row : RollRow)
    (member : row ∈ source.rowsFrom sourceBase rowBase) :
    sourceBase ≤ row.sourceStart ∧ row.sourceStart < row.sourceStop ∧
      row.sourceStop ≤ sourceBase + source.eventCount := by
  induction source generalizing sourceBase rowBase with
  | event => simp [Source.rowsFrom] at member
  | binary left right leftIH rightIH =>
      simp only [Source.rowsFrom, List.mem_append] at member
      rcases member with inLeft | inRight
      · have bounds := leftIH sourceBase rowBase inLeft
        simp only [Source.eventCount]
        omega
      · have bounds := rightIH (sourceBase + left.eventCount)
          (rowBase + left.rowCount) inRight
        simp only [Source.eventCount]
        omega
  | roll scope body ih =>
      simp only [Source.rowsFrom] at member
      split at member
      · simpa only [Source.eventCount] using ih sourceBase rowBase member
      · simp only [List.mem_cons] at member
        rcases member with same | nested
        · subst row
          have positive := source_has_an_event body
          simp only [rollRow, Source.eventCount]
          omega
        · simpa only [Source.eventCount] using ih sourceBase rowBase nested

theorem empty_projection_has_no_retained_rolls
    (source : Source) (sourceBase rowBase : Nat) (empty : source.rowCount = 0) :
    source.rowsFrom sourceBase rowBase = [] := by
  cases rows : source.rowsFrom sourceBase rowBase with
  | nil => rfl
  | cons first rest =>
      have member : first ∈ source.rowsFrom sourceBase rowBase := by simp [rows]
      have bounds := retained_row_bounds source sourceBase rowBase first member
      omega

/-- Proper source ancestors, in outer-to-inner order. A roll contributes itself
exactly when the child is in its body, never merely because two projected
intervals happen to be equal. Reversing this list is the source parent-link
traversal's inner-to-outer order. -/
def Source.ancestorsFrom : Source → Nat → Nat → RollRow → List RollRow
  | .event _, _, _, _ => []
  | .binary left right, sourceBase, rowBase, child =>
      left.ancestorsFrom sourceBase rowBase child ++
        right.ancestorsFrom (sourceBase + left.eventCount)
          (rowBase + left.rowCount) child
  | .roll scope body, sourceBase, rowBase, child =>
      let rest := body.ancestorsFrom sourceBase rowBase child
      if child ∈ body.rowsFrom sourceBase rowBase then
        rollRow scope body sourceBase rowBase :: rest
      else rest

theorem absent_child_has_no_source_parents
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (absent : child ∉ source.rowsFrom sourceBase rowBase) :
    source.ancestorsFrom sourceBase rowBase child = [] := by
  induction source generalizing sourceBase rowBase with
  | event => rfl
  | binary left right leftIH rightIH =>
      have absentLeft : child ∉ left.rowsFrom sourceBase rowBase := by
        intro member
        exact absent (List.mem_append_left _ member)
      have absentRight : child ∉ right.rowsFrom (sourceBase + left.eventCount)
          (rowBase + left.rowCount) := by
        intro member
        exact absent (List.mem_append_right _ member)
      simp [Source.ancestorsFrom, leftIH sourceBase rowBase absentLeft,
        rightIH (sourceBase + left.eventCount) (rowBase + left.rowCount) absentRight]
  | roll scope body ih =>
      have absentBody : child ∉ body.rowsFrom sourceBase rowBase := by
        intro member
        apply absent
        simp only [Source.rowsFrom]
        split
        · exact member
        · exact List.mem_cons_of_mem _ member
      simp [Source.ancestorsFrom, absentBody, ih sourceBase rowBase absentBody]

private theorem filter_empty_of_rejected {α : Type} (rows : List α)
    (predicate : α → Bool) (rejected : ∀ row ∈ rows, predicate row = false) :
    rows.filter predicate = [] := by
  induction rows with
  | nil => rfl
  | cons first rest ih =>
      have head := rejected first (by simp)
      have tail : ∀ row ∈ rest, predicate row = false := by
        intro row member
        exact rejected row (by simp [member])
      simp [head, ih tail]

private theorem opposite_branch_cannot_contain_left
    {child parent : RollRow} {boundary : Nat}
    (childNonempty : child.first < child.stop)
    (left : child.stop ≤ boundary) (right : boundary ≤ parent.first) :
    ¬ LocalParent child parent := by
  intro nested
  obtain ⟨_, contains, _, _⟩ := nested
  omega

private theorem opposite_branch_cannot_contain_right
    {child parent : RollRow} {boundary : Nat}
    (childNonempty : child.first < child.stop)
    (right : boundary ≤ child.first) (left : parent.stop ≤ boundary) :
    ¬ LocalParent child parent := by
  intro nested
  obtain ⟨_, _, contains, _⟩ := nested
  omega

/-- The key coverage premise is derived, not supplied: filtering the complete
resident roll population by the existing local nesting test yields exactly the
proper source ancestors of that same child. Equal spans are resolved using the
constructor's checked retained-row ordering. -/
theorem resident_parent_filter_is_source_ancestry
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    (source.rowsFrom sourceBase rowBase).filter
        (fun parent => decide (LocalParent child parent)) =
      source.ancestorsFrom sourceBase rowBase child := by
  induction source generalizing sourceBase rowBase with
  | event => simp [Source.rowsFrom] at present
  | binary left right leftIH rightIH =>
      have orderParts := List.pairwise_append.mp ordered
      simp only [Source.rowsFrom, List.mem_append] at present
      rcases present with inLeft | inRight
      · have childBounds := retained_row_bounds left sourceBase rowBase child inLeft
        have absentRight : child ∉ right.rowsFrom (sourceBase + left.eventCount)
            (rowBase + left.rowCount) := by
          intro member
          have otherBounds := retained_row_bounds right (sourceBase + left.eventCount)
            (rowBase + left.rowCount) child member
          omega
        have noRight :
            (right.rowsFrom (sourceBase + left.eventCount) (rowBase + left.rowCount)).filter
              (fun parent => decide (LocalParent child parent)) = [] := by
          apply filter_empty_of_rejected
          intro parent member
          have parentBounds := retained_row_bounds right (sourceBase + left.eventCount)
            (rowBase + left.rowCount) parent member
          have excluded := opposite_branch_cannot_contain_left
            childBounds.2.1 childBounds.2.2 parentBounds.1
          simp [excluded]
        simp only [Source.rowsFrom, List.filter_append, Source.ancestorsFrom,
          leftIH sourceBase rowBase inLeft orderParts.1, noRight,
          absent_child_has_no_source_parents right (sourceBase + left.eventCount)
            (rowBase + left.rowCount) child absentRight, List.append_nil]
      · have childBounds := retained_row_bounds right (sourceBase + left.eventCount)
          (rowBase + left.rowCount) child inRight
        have absentLeft : child ∉ left.rowsFrom sourceBase rowBase := by
          intro member
          have otherBounds := retained_row_bounds left sourceBase rowBase child member
          omega
        have noLeft : (left.rowsFrom sourceBase rowBase).filter
              (fun parent => decide (LocalParent child parent)) = [] := by
          apply filter_empty_of_rejected
          intro parent member
          have parentBounds := retained_row_bounds left sourceBase rowBase parent member
          have excluded := opposite_branch_cannot_contain_right
            childBounds.2.1 childBounds.1 parentBounds.2.2
          simp [excluded]
        simp only [Source.rowsFrom, List.filter_append, Source.ancestorsFrom,
          rightIH (sourceBase + left.eventCount) (rowBase + left.rowCount)
            inRight orderParts.2.1, noLeft,
          absent_child_has_no_source_parents left sourceBase rowBase child absentLeft,
          List.nil_append]
  | roll scope body ih =>
      by_cases empty : body.rowCount = 0
      · have absent := empty_projection_has_no_retained_rolls body sourceBase rowBase empty
        simp [Source.rowsFrom, empty, absent] at present
      · have orderParts := List.pairwise_cons.mp (show
            (rollRow scope body sourceBase rowBase :: body.rowsFrom sourceBase rowBase).Pairwise
              (fun earlier later => earlier.scope < later.scope) from by
            simpa only [Ordered, Source.rowsFrom, empty, ↓reduceIte] using ordered)
        have members : child = rollRow scope body sourceBase rowBase ∨
            child ∈ body.rowsFrom sourceBase rowBase := by
          simpa only [Source.rowsFrom, empty, ↓reduceIte, List.mem_cons] using present
        rcases members with root | inBody
        · subst child
          have rootAbsent : rollRow scope body sourceBase rowBase ∉
              body.rowsFrom sourceBase rowBase := by
            intro member
            have earlier := orderParts.1 _ member
            omega
          have noBody : (body.rowsFrom sourceBase rowBase).filter
                (fun parent => decide (LocalParent
                  (rollRow scope body sourceBase rowBase) parent)) = [] := by
            apply filter_empty_of_rejected
            intro parent member
            have bounds := retained_row_bounds body sourceBase rowBase parent member
            have earlier := orderParts.1 parent member
            have excluded : ¬ LocalParent (rollRow scope body sourceBase rowBase) parent := by
              intro nested
              simp only [LocalParent, rollRow] at nested earlier
              rcases nested with ⟨_, lower, upper, different | different | reversed⟩ <;> omega
            simp [excluded]
          simp [Source.rowsFrom, empty, Source.ancestorsFrom, rootAbsent,
            absent_child_has_no_source_parents body sourceBase rowBase _ rootAbsent, noBody]
        · have bounds := retained_row_bounds body sourceBase rowBase child inBody
          have earlier := orderParts.1 child inBody
          have rootParent : LocalParent child (rollRow scope body sourceBase rowBase) := by
            simp only [LocalParent, rollRow] at *
            exact ⟨by omega, bounds.1, bounds.2.2, Or.inr (Or.inr earlier)⟩
          simp only [Source.rowsFrom, empty, ↓reduceIte, List.filter_cons,
            rootParent, decide_true, ↓reduceIte, Source.ancestorsFrom,
            inBody, ih sourceBase rowBase inBody orderParts.2]

/-- Every old candidate is reached by the proper-parent traversal. The theorem
also proves the converse, so an unrelated local interval cannot be introduced. -/
theorem old_candidate_iff_proper_source_parent
    (source : Source) (sourceBase rowBase : Nat) (child parent : RollRow)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    parent ∈ source.ancestorsFrom sourceBase rowBase child ↔
      parent ∈ source.rowsFrom sourceBase rowBase ∧ LocalParent child parent := by
  rw [← resident_parent_filter_is_source_ancestry source sourceBase rowBase child present ordered]
  simp

def Source.parentTraversal (source : Source) (sourceBase rowBase : Nat)
    (child : RollRow) : List RollRow :=
  (source.ancestorsFrom sourceBase rowBase child).reverse

/-- A source parent has a resident row and already passes the old identity and
local-range checks. This supplies both facts before the live cursor evaluates
its completion or independence guard. -/
theorem traversed_parent_is_resident_and_nested
    (source : Source) (sourceBase rowBase : Nat) (child parent : RollRow)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase))
    (reached : parent ∈ source.parentTraversal sourceBase rowBase child) :
    parent ∈ source.rowsFrom sourceBase rowBase ∧ LocalParent child parent := by
  have ancestor : parent ∈ source.ancestorsFrom sourceBase rowBase child := by
    simpa only [Source.parentTraversal, List.mem_reverse] using reached
  exact (old_candidate_iff_proper_source_parent
    source sourceBase rowBase child parent present ordered).mp ancestor

def fullSearch (rows : List RollRow) (child : RollRow) (guard : RollRow → Bool) : Bool :=
  rows.any fun parent => decide (LocalParent child parent) && guard parent

def indexedSearch (source : Source) (sourceBase rowBase : Nat)
    (child : RollRow) (guard : RollRow → Bool) : Bool :=
  (source.parentTraversal sourceBase rowBase child).any guard

private theorem any_filter_is_the_guarded_search {α : Type}
    (rows : List α) (candidate guard : α → Bool) :
    (rows.filter candidate).any guard =
      rows.any (fun row => candidate row && guard row) := by
  induction rows with
  | nil => rfl
  | cons first rest ih =>
      cases selected : candidate first <;> simp [selected, ih]

private theorem any_already_true_guard_is_redundant {α : Type}
    (rows : List α) (candidate guard : α → Bool)
    (known : ∀ row ∈ rows, candidate row = true) :
    rows.any (fun row => candidate row && guard row) = rows.any guard := by
  induction rows with
  | nil => rfl
  | cons first rest ih =>
      have head := known first (by simp)
      have tail : ∀ row ∈ rest, candidate row = true := by
        intro row member
        exact known row (by simp [member])
      simp [head, ih tail]

/-- The proper-source-parent invariant also justifies deleting the repeated
`!parent.same(child) && roll_rows_nested_within(...)` conditions in the new
loop. Their truth is derived for every visited row, not assumed per query. -/
theorem repeated_parent_nesting_guard_is_redundant
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (guard : RollRow → Bool)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    (source.parentTraversal sourceBase rowBase child).any
        (fun parent => decide (LocalParent child parent) && guard parent) =
      indexedSearch source sourceBase rowBase child guard := by
  apply any_already_true_guard_is_redundant
  intro parent reached
  have nested := (traversed_parent_is_resident_and_nested
    source sourceBase rowBase child parent present ordered reached).2
  simp [nested]

/-- For the same immutable selection snapshot, the complete old search and
the proper-parent traversal return the same Boolean for every completion,
actor, conflict and parallel-entry guard. Traversal order may differ. -/
theorem immutable_parent_search_exact
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (guard : RollRow → Bool)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    indexedSearch source sourceBase rowBase child guard =
      fullSearch (source.rowsFrom sourceBase rowBase) child guard := by
  simp only [indexedSearch, Source.parentTraversal, List.any_reverse, fullSearch]
  rw [← resident_parent_filter_is_source_ancestry source sourceBase rowBase child present ordered]
  exact any_filter_is_the_guarded_search _ _ guard

theorem unchanged_credit_fast_paths_preserve_the_result
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (guard : RollRow → Bool) (hasCreditStorage priorCredit : Bool)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    (hasCreditStorage && (priorCredit || indexedSearch source sourceBase rowBase child guard)) =
      (hasCreditStorage && (priorCredit ||
        fullSearch (source.rowsFrom sourceBase rowBase) child guard)) := by
  rw [immutable_parent_search_exact source sourceBase rowBase child guard present ordered]

/-- The checked source-order predicate supplies the ordinal premise; callers
need not provide a separate proof of pairwise ordering. -/
theorem checked_immutable_parent_search_exact
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (guard : RollRow → Bool)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (checked : scopeOrderCheck (source.rowsFrom sourceBase rowBase) = true) :
    indexedSearch source sourceBase rowBase child guard =
      fullSearch (source.rowsFrom sourceBase rowBase) child guard :=
  immutable_parent_search_exact source sourceBase rowBase child guard present
    (checked_retained_scope_order_is_ordered _ checked)

/-- Number of candidate-loop iterations, including rejected candidates.
This measures source-level work, not elapsed time or machine instructions. -/
def searchWork {α : Type} (accepts : α → Bool) : List α → Nat
  | [] => 0
  | first :: rest => if accepts first then 1 else 1 + searchWork accepts rest

theorem exhausted_search_visits_every_candidate {α : Type}
    (rows : List α) (accepts : α → Bool) (exhausted : rows.any accepts = false) :
    searchWork accepts rows = rows.length := by
  induction rows with
  | nil => rfl
  | cons first rest ih =>
      have rejected : accepts first = false ∧ rest.any accepts = false := by
        simpa using exhausted
      simp [searchWork, rejected.1, ih rejected.2, Nat.add_comm]

theorem source_parent_population_is_bounded
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    (source.parentTraversal sourceBase rowBase child).length ≤
      (source.rowsFrom sourceBase rowBase).length := by
  simp only [Source.parentTraversal, List.length_reverse]
  rw [← resident_parent_filter_is_source_ancestry source sourceBase rowBase child present ordered]
  exact List.length_filter_le _ _

private theorem rejecting_a_member_strictly_shortens_filter {α : Type}
    (rows : List α) (predicate : α → Bool) (removed : α)
    (present : removed ∈ rows) (rejected : predicate removed = false) :
    (rows.filter predicate).length < rows.length := by
  induction rows with
  | nil => simp at present
  | cons first rest ih =>
      rcases List.mem_cons.mp present with same | inside
      · subst removed
        have bound := List.length_filter_le predicate rest
        simp only [List.filter_cons, rejected, Bool.false_eq_true, ↓reduceIte,
          List.length_cons]
        omega
      · have smaller : (rest.filter predicate).length < rest.length := ih inside
        cases selected : predicate first with
        | false =>
            have bound := List.length_filter_le predicate rest
            simp only [List.filter_cons, selected, Bool.false_eq_true, ↓reduceIte,
              List.length_cons]
            omega
        | true =>
            simpa only [List.filter_cons, selected, ↓reduceIte, List.length_cons]
              using Nat.succ_lt_succ smaller

/-- The child itself is always a discarded old candidate, even when every
other retained row is its proper parent. Thus the complete indexed population
is strictly smaller, not merely bounded by the old population. -/
theorem source_parent_population_is_strictly_smaller
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase)) :
    (source.parentTraversal sourceBase rowBase child).length <
      (source.rowsFrom sourceBase rowBase).length := by
  simp only [Source.parentTraversal, List.length_reverse]
  rw [← resident_parent_filter_is_source_ancestry source sourceBase rowBase child present ordered]
  exact rejecting_a_member_strictly_shortens_filter _ _ child present (by simp)

/-- When no parent supplies credit, the old loop visits every resident roll
and the new loop visits exactly the proper parents. The general theorem does
not claim that reversing successful short-circuit searches always costs less. -/
theorem exhausted_parent_search_work_bound
    (source : Source) (sourceBase rowBase : Nat) (child : RollRow)
    (guard : RollRow → Bool)
    (present : child ∈ source.rowsFrom sourceBase rowBase)
    (ordered : Ordered (source.rowsFrom sourceBase rowBase))
    (exhausted : fullSearch (source.rowsFrom sourceBase rowBase) child guard = false) :
    searchWork guard
        (source.parentTraversal sourceBase rowBase child) <
      searchWork (fun parent => decide (LocalParent child parent) && guard parent)
        (source.rowsFrom sourceBase rowBase) := by
  have indexedExhausted : indexedSearch source sourceBase rowBase child guard = false := by
    rw [immutable_parent_search_exact source sourceBase rowBase child guard present ordered]
    exact exhausted
  rw [exhausted_search_visits_every_candidate _ _ indexedExhausted,
    exhausted_search_visits_every_candidate _ _ exhausted]
  exact source_parent_population_is_strictly_smaller source sourceBase rowBase child present ordered

/-- Two local facets of one source event give identical local intervals to
nested rolls. The retained ordinal order still keeps only the proper parent. -/
theorem duplicate_facets_and_equal_spans_keep_the_parent :
    let source : Source := .roll 3 (.roll 19 (.event 2))
    let child : RollRow := ⟨19, 0, 1, 0, 2⟩
    source.rowsFrom 0 0 = [⟨3, 0, 1, 0, 2⟩, child] ∧
      Ordered (source.rowsFrom 0 0) ∧
      source.parentTraversal 0 0 child = [⟨3, 0, 1, 0, 2⟩] ∧
      ¬ LocalParent ⟨3, 0, 1, 0, 2⟩ child := by
  decide

theorem a_source_empty_local_roll_is_omitted :
    let source : Source := .binary (.roll 2 (.event 0)) (.roll 17 (.event 2))
    source.rowsFrom 0 0 = [⟨17, 1, 2, 0, 2⟩] ∧
      source.parentTraversal 0 0 ⟨17, 1, 2, 0, 2⟩ = [] := by
  decide

/-- A successful outer-only witness is the complementary cost case. The
outer roll has a sibling event outside the child's equal-span inner rolls.
An outer-first scan can stop immediately, while the parent-link order first
rejects the inner parent. Both results are true, but the new loop takes two
candidate iterations instead of one. -/
theorem successful_outer_only_search_can_visit_more_candidates :
    let source : Source :=
      .roll 0 (.binary (.roll 1 (.roll 2 (.event 2))) (.event 1))
    let child : RollRow := ⟨2, 0, 1, 0, 2⟩
    let guard := fun parent : RollRow => parent.scope == 0
    let accepts := fun parent => decide (LocalParent child parent) && guard parent
    Ordered (source.rowsFrom 0 0) ∧
      fullSearch (source.rowsFrom 0 0) child guard = true ∧
      indexedSearch source 0 0 child guard = true ∧
      searchWork accepts (source.rowsFrom 0 0) = 1 ∧
      searchWork guard (source.parentTraversal 0 0 child) = 2 := by
  decide

/-- A deliberately stateful callback demonstrates the exact excluded claim.
Its result depends on the visit counter, so reversing the same two candidates
changes even the returned Boolean. Real selected-arm reads use one shared
immutable kernel snapshot and have no such state update. -/
def statefulSearch : List Nat → Nat → Bool × Nat
  | [], counter => (false, counter)
  | first :: rest, counter =>
      if first == counter then (true, counter + 1)
      else statefulSearch rest (counter + 1)

theorem arbitrary_stateful_callbacks_are_not_order_invariant :
    statefulSearch [0, 1] 0 = (true, 1) ∧
      statefulSearch [1, 0] 0 = (false, 2) := by
  decide

end Hibana.RollCreditAncestors
