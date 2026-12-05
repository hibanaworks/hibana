import Std

namespace Hibana.CanonicalRouteChain

/-- For a validated route word, comparison of the packed decision after
clearing the reentry bit is exactly equality of the scope and arm. -/
theorem packedDecisionEquality (left right : BitVec 16)
    (leftRoute : left.getLsbD 15 = false) (rightRoute : right.getLsbD 15 = false) :
    (left &&& 0xBFFF = right &&& 0xBFFF) ↔
    (left.extractLsb' 1 13 = right.extractLsb' 1 13 ∧
      left.getLsbD 0 = right.getLsbD 0) := by
  have maskLower : ∀ (i : Fin 14), (0xBFFF : BitVec 16).getLsbD i.val = true := by
    decide
  rw [BitVec.eq_of_getLsbD_eq_iff]
  constructor
  · intro same
    refine ⟨BitVec.eq_of_getLsbD_eq_iff.mpr ?_, ?_⟩
    · intro i hi
      have bit := same (1 + i) (by omega)
      have mask := maskLower ⟨1 + i, by omega⟩
      simp only [BitVec.getLsbD_and, mask, Bool.and_true] at bit
      simp [hi, bit]
    · simpa using same 0 (by decide)
  · rintro ⟨scope, arm⟩ i hi
    simp only [BitVec.getLsbD_and]
    by_cases low : i < 14
    · have mask := maskLower ⟨i, low⟩
      simp only [mask, Bool.and_true]
      cases i with
      | zero => exact arm
      | succ i =>
        have smaller : i < 13 := by omega
        have bit := BitVec.eq_of_getLsbD_eq_iff.mp scope i smaller
        simpa [BitVec.getLsbD_extractLsb', smaller, Nat.add_comm] using bit
    · have markOrTag : i = 14 ∨ i = 15 := by omega
      rcases markOrTag with rfl | rfl
      · simp
      · rw [leftRoute, rightRoute]

#print axioms packedDecisionEquality

/-- A descriptor chain follows one parent at every row and ends at a root. -/
inductive ToRoot (parent : Nat → Option Nat) : Nat → List Nat → Prop where
  | root {node} : parent node = none → ToRoot parent node [node]
  | cons {node next tail} : parent node = some next →
      ToRoot parent next tail → ToRoot parent node (node :: tail)

theorem unique (left : ToRoot parent node xs) (right : ToRoot parent node ys) :
    xs = ys := by
  induction left generalizing ys with
  | root atRoot =>
      cases right with
      | root => rfl
      | cons edge _ => simp [atRoot] at edge
  | @cons node next tail edge path ih =>
      cases right with
      | root atRoot => simp [atRoot] at edge
      | @cons _ other rest otherEdge otherPath =>
          have same : next = other := Option.some.inj (edge.symm.trans otherEdge)
          subst other
          rw [ih otherPath]

theorem member_path (path : ToRoot parent node chain) (member : key ∈ chain) :
    ∃ suffix, ToRoot parent key suffix ∧ suffix.length ≤ chain.length := by
  induction path with
  | @root node atRoot =>
      have same : key = node := by simpa using member
      subst key
      exact ⟨[node], .root atRoot, Nat.le_refl _⟩
  | @cons node next tail edge path ih =>
      rcases List.mem_cons.mp member with same | inside
      · subst key
        exact ⟨node :: tail, .cons edge path, Nat.le_refl _⟩
      · obtain ⟨suffix, valid, bound⟩ := ih inside
        exact ⟨suffix, valid, by simp only [List.length_cons]; omega⟩

/-- A complete chain cannot contain a duplicate scope: a repeated scope would
have both the full path and a strictly shorter path to the same root. -/
theorem no_duplicate_scope (path : ToRoot parent node chain) : chain.Nodup := by
  induction path with
  | root => simp
  | @cons node next tail edge path ih =>
      apply List.nodup_cons.mpr
      constructor
      · intro repeated
        obtain ⟨suffix, valid, bound⟩ := member_path path repeated
        have same := unique (ToRoot.cons edge path) valid
        have length := congrArg List.length same
        simp only [List.length_cons] at length
        omega
      · exact ih

theorem suffix_path (path : ToRoot parent node chain)
    (split : chain = earlier ++ key :: suffix) :
    ToRoot parent key (key :: suffix) := by
  induction path generalizing earlier with
  | @root node atRoot =>
      cases earlier with
      | nil =>
          simp only [List.nil_append, List.cons.injEq] at split
          rcases split with ⟨same, tail⟩
          subst key
          subst suffix
          exact .root atRoot
      | cons head rest =>
          have length := congrArg List.length split
          simp only [List.length_cons, List.length_append, List.length_nil] at length
          exfalso
          omega
  | @cons node next tail edge path ih =>
      cases earlier with
      | nil =>
          simp only [List.nil_append, List.cons.injEq] at split
          rcases split with ⟨same, tail⟩
          subst key
          subst suffix
          exact .cons edge path
      | cons head rest =>
          simp only [List.cons_append, List.cons.injEq] at split
          exact ih split.2

/-- Reversing a root-first descriptor chain puts every row after a cut
before that cut's root. Each such row's own path contains the cut root. -/
theorem rows_above_cut_retain_its_root
    (path : ToRoot parent node (earlier ++ root :: tail)) (member : key ∈ earlier) :
    ∃ chain, ToRoot parent key chain ∧ root ∈ chain := by
  obtain ⟨before, after, split⟩ := List.append_of_mem member
  subst earlier
  have kept : ToRoot parent key (key :: (after ++ root :: tail)) :=
    suffix_path path (earlier := before) (by simp [List.append_assoc])
  exact ⟨_, kept, by simp⟩

#print axioms unique
#print axioms member_path
#print axioms no_duplicate_scope
#print axioms suffix_path
#print axioms rows_above_cut_retain_its_root

theorem root_first_offset_from_own_path_length
    (path : ToRoot parent node chain)
    (split : chain = earlier ++ key :: suffix)
    (own : ToRoot parent key ownChain) :
    chain.reverse[ownChain.length - 1]? = some key := by
  have ownSuffix := suffix_path path split
  have same := unique own ownSuffix
  rw [same, split]
  simp [List.reverse_append, List.reverse_cons]

#print axioms root_first_offset_from_own_path_length

/-- Validation of a complete parent path implicitly bounds its length by the
number of local scopes: every row names a distinct member of those slots. -/
private theorem nodup_length_le_slots (chain slots : List Nat)
    (distinct : chain.Nodup) (resident : ∀ node ∈ chain, node ∈ slots) :
    chain.length ≤ slots.length := by
  induction chain generalizing slots with
  | nil => simp
  | cons head tail ih =>
      obtain ⟨headFresh, tailDistinct⟩ := List.nodup_cons.mp distinct
      have headResident := resident head (by simp)
      have remaining : ∀ node ∈ tail, node ∈ slots.erase head := by
        intro node member
        have different : node ≠ head := by
          intro eq
          subst node
          exact headFresh member
        apply (List.mem_erase_of_ne different).mpr
        exact resident node (List.mem_cons_of_mem _ member)
      have bound := ih (slots.erase head) tailDistinct remaining
      have erased := List.length_erase_of_mem headResident
      have nonempty := List.length_pos_of_mem headResident
      simp only [List.length_cons]
      omega

theorem sealed_chain_fits_local_scopes (slots : List Nat) (path : ToRoot parent node chain)
    (resident : ∀ key ∈ chain, key ∈ slots) :
    chain.length ≤ slots.length :=
  nodup_length_le_slots chain slots (no_duplicate_scope path) resident

/-- The old iterator limits the supplied decision, ancestors and terminal
marker to one plus the local scope count. A sealed span has room for all of
them. Without a span, a raw decision consumes the only step in an empty image. -/
theorem sealed_guard_rows_need_no_per_row_bound (supplied : α)
    (ancestors : List α) (scopes : Nat) (localSpan : Bool)
    (certified : if localSpan then ancestors.length + 1 ≤ scopes else ancestors = []) :
    ((some supplied :: ancestors.map some) ++ [none]).take (scopes + 1) =
      (some supplied :: ancestors.map some) ++
        (if localSpan || decide (0 < scopes) then [none] else []) := by
  cases localSpan
  · simp only [Bool.false_eq_true, ↓reduceIte] at certified
    subst ancestors
    cases scopes <;> simp
  · simp only [↓reduceIte] at certified
    have within :
        ((some supplied :: ancestors.map some) ++ [none]).length ≤ scopes + 1 := by
      simp only [List.length_append, List.length_cons, List.length_map, List.length_nil]
      omega
    rw [List.take_of_length_le within]
    simp

#print axioms sealed_chain_fits_local_scopes
#print axioms sealed_guard_rows_need_no_per_row_bound

/-- Visit the outer-to-inner chain, preserving query errors at every level.
A successful result remembers the target returned by the selected query. -/
def deepestDispatch (probe : Nat → Except ε (Option α)) :
    List Nat → Except ε (Option (Nat × α))
  | [] => .ok none
  | scope :: tail => do
      let target ← probe scope
      let inner ← deepestDispatch probe tail
      .ok (inner.or (target.map (fun value => (scope, value))))

theorem deepest_dispatch_remembers_target (probe : Nat → Except ε (Option α))
    (chain : List Nat) (scope : Nat) (target : α)
    (selected : deepestDispatch probe chain = .ok (some (scope, target))) :
    probe scope = .ok (some target) := by
  induction chain with
  | nil => simp [deepestDispatch] at selected
  | cons root tail ih =>
      cases query : probe root with
      | error problem => simp [deepestDispatch, query, bind, Except.bind] at selected
      | ok outer =>
          cases descent : deepestDispatch probe tail with
          | error problem =>
              simp [deepestDispatch, query, descent, bind, Except.bind] at selected
          | ok inner =>
              cases inner with
              | none =>
                  cases outer with
                  | none =>
                      simp [deepestDispatch, query, descent, bind, Except.bind] at selected
                  | some outerTarget =>
                      simp [deepestDispatch, query, descent, bind, Except.bind] at selected
                      rcases selected with ⟨rfl, rfl⟩
                      exact query
              | some choice =>
                  have same : choice = (scope, target) := by
                    simpa [deepestDispatch, query, descent, bind, Except.bind] using selected
                  exact ih (by simp [descent, same])

def deepestDispatchAcc (probe : Nat → Except ε (Option α)) :
    List Nat → Option (Nat × α) → Except ε (Option (Nat × α))
  | [], kept => .ok kept
  | scope :: tail, kept => do
      let target ← probe scope
      deepestDispatchAcc probe tail ((target.map (fun value => (scope, value))).or kept)

theorem deepest_dispatch_accumulator (probe : Nat → Except ε (Option α))
    (chain : List Nat) (kept : Option (Nat × α)) :
    deepestDispatchAcc probe chain kept = (do
      let inner ← deepestDispatch probe chain
      .ok (inner.or kept)) := by
  induction chain generalizing kept with
  | nil => rfl
  | cons scope tail ih =>
      cases query : probe scope with
      | error problem => simp [deepestDispatchAcc, deepestDispatch, query, bind, Except.bind]
      | ok target =>
          simp only [deepestDispatchAcc, deepestDispatch, query, bind, Except.bind]
          rw [ih]
          cases result : deepestDispatch probe tail with
          | error problem => rfl
          | ok found =>
              cases found <;> cases target <;> rfl

/-- Reusing the stored result gives the same success and error as the outer
scan followed by reading the selected route's dispatch a second time. -/
theorem enclosing_dispatch_uses_sealed_chain (probe : Nat → Except ε (Option α))
    (slots chain : List Nat) (covers : Nat → Bool)
    (checked : slots.filter covers = chain) :
    (do
      match ← deepestDispatch probe (slots.filter covers) with
      | none => .ok none
      | some (scope, _) =>
          let verified ← probe scope
          .ok (verified.map (fun target => (scope, target)))) =
      deepestDispatchAcc probe chain none := by
  rw [checked, deepest_dispatch_accumulator]
  cases result : deepestDispatch probe chain with
  | error problem => rfl
  | ok found =>
      cases found with
      | none => rfl
      | some choice =>
          rcases choice with ⟨scope, target⟩
          have exactProbe := deepest_dispatch_remembers_target probe chain scope target result
          simp [exactProbe, bind, Except.bind]

#print axioms deepest_dispatch_remembers_target
#print axioms deepest_dispatch_accumulator
#print axioms enclosing_dispatch_uses_sealed_chain

/-- Taking a row at the requested depth cannot grant an absent scope.
The identity check is still required when different branches have the same depth. -/
theorem absent_scope_has_no_direct_hit (chain : List Nat) (offset requested : Nat)
    (absent : requested ∉ chain) :
    (chain[offset]?).filter (· == requested) = none := by
  cases indexed : chain[offset]? with
  | none => rfl
  | some found =>
    have member := List.mem_of_getElem? indexed
    have different : found ≠ requested := fun same => absent (same ▸ member)
    simp [different]

#print axioms absent_scope_has_no_direct_hit

end Hibana.CanonicalRouteChain
