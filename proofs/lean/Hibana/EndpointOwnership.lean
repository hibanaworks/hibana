import Hibana.Syntax

namespace Hibana.EndpointDelegation

structure EndpointKey where
  component : Nat
  role : Nat
  deriving Repr, DecidableEq

instance : BEq EndpointKey := ⟨fun left right => decide (left = right)⟩
instance : ReflBEq EndpointKey where
  rfl := by intro value; exact decide_eq_true rfl
instance : LawfulBEq EndpointKey where
  eq_of_beq := by intro left right equal; exact of_decide_eq_true equal

inductive Payload where
  | wire (schema : Nat)
  | endpoint (key : EndpointKey)
  deriving Repr, DecidableEq, BEq

structure Message where
  sender : EndpointKey
  receiver : EndpointKey
  label : Nat
  payload : Payload
  deriving Repr, DecidableEq, BEq

inductive Source where
  | send (message : Message)
  | seq (left right : Source)
  | par (left right : Source)
  | route (resolver : Option Nat) (left right : Source)
  | roll (body : Source)
  deriving Repr, DecidableEq

def Source.eventCount : Source → Nat
  | .send _ => 1
  | .seq left right | .par left right | .route _ left right =>
      left.eventCount + right.eventCount
  | .roll body => body.eventCount

def Source.resources : Source → List EndpointKey
  | .send message => match message.payload with
      | .wire _ => []
      | .endpoint key => [key]
  | .seq left right | .par left right | .route _ left right =>
      (left.resources ++ right.resources).eraseDups
  | .roll body => body.resources

/-- The compile-time transfer mask remembers payload roles only. -/
def Source.transferredRoles : Source → List Nat
  | .send message => match message.payload with
      | .wire _ => []
      | .endpoint key => [key.role]
  | .seq left right | .par left right | .route _ left right =>
      (left.transferredRoles ++ right.transferredRoles).eraseDups
  | .roll body => body.transferredRoles

def Source.uses : Source → List EndpointKey
  | .send message =>
      [message.sender, message.receiver] ++ match message.payload with
        | .wire _ => []
        | .endpoint key => [key]
  | .seq left right | .par left right | .route _ left right =>
      (left.uses ++ right.uses).eraseDups
  | .roll body => body.uses

/-- Constructor summaries may forget components only to exclude an absent
role. A present role still needs the original full-key test. -/
def Source.usedRoles : Source → List Nat
  | .send message =>
      [message.sender.role, message.receiver.role] ++ match message.payload with
        | .wire _ => []
        | .endpoint key => [key.role]
  | .seq left right | .par left right | .route _ left right =>
      (left.usedRoles ++ right.usedRoles).eraseDups
  | .roll body => body.usedRoles


inductive OwnerExpr where
  | actor (actor : Nat)
  | initial (endpoint : EndpointKey)
  deriving Repr, DecidableEq

instance : BEq OwnerExpr := ⟨fun left right => decide (left = right)⟩
instance : ReflBEq OwnerExpr where
  rfl := by intro value; exact decide_eq_true rfl
instance : LawfulBEq OwnerExpr where
  eq_of_beq := by intro left right equal; exact of_decide_eq_true equal

abbrev OwnerMap := EndpointKey → OwnerExpr
abbrev Equation := OwnerExpr × OwnerExpr

def initialOwners (resources : List EndpointKey) : OwnerMap := fun key =>
  if resources.contains key then .initial key else .actor key.role

def withOwner (owners : OwnerMap) (key : EndpointKey) (owner : OwnerExpr) : OwnerMap :=
  fun candidate => if candidate = key then owner else owners candidate

structure SymbolicBinding where
  message : Message
  sender : OwnerExpr
  receiver : OwnerExpr
  deriving Repr, DecidableEq

structure Scope where
  start : Nat
  split : Nat
  stop : Nat
  deriving Repr, DecidableEq

instance : BEq Scope := ⟨fun left right => decide (left = right)⟩
instance : ReflBEq Scope where
  rfl := by intro value; exact decide_eq_true rfl
instance : LawfulBEq Scope where
  eq_of_beq := by intro left right equal; exact of_decide_eq_true equal

structure Selection where
  scope : Scope
  arm : RouteArm
  deriving Repr, DecidableEq, BEq

def Source.scopes : Source → Nat → List Scope
  | .send _, _ => []
  | .seq left right, start | .par left right, start =>
      left.scopes start ++ right.scopes (start + left.eventCount)
  | .route _ left right, start =>
      let split := start + left.eventCount
      { start, split, stop := split + right.eventCount } ::
        (left.scopes start ++ right.scopes split)
  | .roll body, start => body.scopes start

def paths : List Scope → List (List Selection)
  | [] => [[]]
  | scope :: rest =>
      let suffixes := paths rest
      (suffixes.map fun tail => { scope, arm := .left } :: tail) ++
        (suffixes.map fun tail => { scope, arm := .right } :: tail)

def chosen? (path : List Selection) (scope : Scope) : Option RouteArm :=
  (path.find? fun selection => selection.scope == scope).map Selection.arm

private theorem source_event_count_positive (source : Source) : 0 < source.eventCount := by
  induction source <;> simp only [Source.eventCount] <;> omega

private theorem scope_split_bounds (source : Source) {start : Nat} {scope : Scope}
    (occurs : scope ∈ source.scopes start) :
    start < scope.split ∧ scope.split < start + source.eventCount := by
  induction source generalizing start with
  | send => simp [Source.scopes] at occurs
  | seq left right leftIH rightIH | par left right leftIH rightIH =>
      simp only [Source.scopes, List.mem_append] at occurs
      simp only [Source.eventCount]
      rcases occurs with found | found
      · have := leftIH found
        constructor <;> omega
      · have := rightIH found
        constructor <;> omega
  | route _ left right leftIH rightIH =>
      simp only [Source.scopes, List.mem_cons, List.mem_append] at occurs
      simp only [Source.eventCount]
      rcases occurs with rfl | found | found
      · have := source_event_count_positive left
        have := source_event_count_positive right
        simp only
        constructor <;> omega
      · have := leftIH found
        constructor <;> omega
      · have := rightIH found
        constructor <;> omega
  | roll _ ih => exact ih occurs

/-- Different routes in a source cannot write the same selection slot.
Each route's split is between its two operands, whose own splits are interior. -/
theorem source_scope_split_identifies_route (source : Source) {start : Nat} {a b : Scope}
    (aOccurs : a ∈ source.scopes start) (bOccurs : b ∈ source.scopes start)
    (sameSplit : a.split = b.split) : a = b := by
  induction source generalizing start with
  | send => simp [Source.scopes] at aOccurs
  | seq left right leftIH rightIH | par left right leftIH rightIH =>
      simp only [Source.scopes, List.mem_append] at aOccurs bOccurs
      rcases aOccurs with aa | aa <;> rcases bOccurs with bb | bb
      · exact leftIH aa bb
      · have := scope_split_bounds left aa
        have := scope_split_bounds right bb
        exfalso
        omega
      · have := scope_split_bounds right aa
        have := scope_split_bounds left bb
        exfalso
        omega
      · exact rightIH aa bb
  | route _ left right leftIH rightIH =>
      simp only [Source.scopes, List.mem_cons, List.mem_append] at aOccurs bOccurs
      rcases aOccurs with rfl | aa | aa <;> rcases bOccurs with root | bb | bb
      · exact root.symm
      · have := scope_split_bounds left bb
        simp only at sameSplit
        exfalso
        omega
      · have := scope_split_bounds right bb
        simp only at sameSplit
        exfalso
        omega
      · subst b
        have := scope_split_bounds left aa
        simp only at sameSplit
        exfalso
        omega
      · exact leftIH aa bb
      · have := scope_split_bounds left aa
        have := scope_split_bounds right bb
        exfalso
        omega
      · subst b
        have := scope_split_bounds right aa
        simp only at sameSplit
        exfalso
        omega
      · have := scope_split_bounds right aa
        have := scope_split_bounds left bb
        exfalso
        omega
      · exact rightIH aa bb
  | roll _ ih => exact ih aOccurs bOccurs

private def indexedChoice (path : List Selection) (slot : Nat) : Option RouteArm :=
  match path with
  | [] => none
  | selection :: earlier =>
      if slot = selection.scope.split then some selection.arm else indexedChoice earlier slot

/-- Maintaining the split-indexed path while entering a route gives the same
decision as searching the original path by complete scope identity. -/
theorem indexed_source_choice_matches_path (source : Source) (start : Nat)
    (path : List Selection) (scope : Scope)
    (actual : scope ∈ source.scopes start)
    (valid : ∀ selection ∈ path, selection.scope ∈ source.scopes start) :
    indexedChoice path scope.split = chosen? path scope := by
  induction path with
  | nil => rfl
  | cons first rest ih =>
      have firstActual := valid first (by simp)
      have restValid : ∀ selection ∈ rest, selection.scope ∈ source.scopes start :=
        fun selection present => valid selection (List.mem_cons_of_mem _ present)
      by_cases split : scope.split = first.scope.split
      · have same := source_scope_split_identifies_route source firstActual actual split.symm
        simp [indexedChoice, chosen?, same]
      · have different : first.scope ≠ scope := fun same => split (by rw [same])
        simpa [indexedChoice, chosen?, List.find?_cons, split, different] using ih restValid

/-- Descending either arm only writes its own slot. Clearing that slot on
return restores the parent path before another subtree is visited. -/
theorem clearing_source_choice_restores_parent (table : Nat → Option RouteArm)
    (scope : Scope) (arm : RouteArm) (unused : table scope.split = none) :
    (fun slot => if slot = scope.split then none else
      if slot = scope.split then some arm else table slot) = table := by
  funext slot
  by_cases same : slot = scope.split
  · simpa [same] using unused.symm
  · simp [same]

structure Elaboration where
  owners : OwnerMap
  bindings : List (Nat × SymbolicBinding)
  equations : List Equation

def Elaboration.resources (run : Elaboration) : List EndpointKey :=
  (run.bindings.flatMap fun entry => (Source.send entry.2.message).resources).eraseDups

def Elaboration.uses (run : Elaboration) : List EndpointKey :=
  (run.bindings.flatMap fun entry => (Source.send entry.2.message).uses).eraseDups

def incompatibleParallel (left right : Source) : Bool :=
  left.resources.any right.uses.contains || right.resources.any left.uses.contains

def Source.parallelSeparated : Source → Bool
  | .send _ => true
  | .seq left right | .route _ left right =>
      left.parallelSeparated && right.parallelSeparated
  | .par left right =>
      !incompatibleParallel left right && left.parallelSeparated && right.parallelSeparated
  | .roll body => body.parallelSeparated

def incompatibleElaborations (left right : Elaboration) : Bool :=
  left.resources.any right.uses.contains || right.resources.any left.uses.contains

def validKey (key : EndpointKey) : Bool := key.component < 65536 && key.role < 256

def validMessage (message : Message) : Bool :=
  validKey message.sender && validKey message.receiver && message.label < 256 &&
  match message.payload with
  | .wire schema => schema < 4294967296 &&
      (message.sender != message.receiver || schema == 0)
  | .endpoint key => validKey key && key != message.sender && key != message.receiver &&
      message.sender != message.receiver

/-- Independent functional execution along one complete source selection.
The reference explores source paths, whereas Rust queries ownership from
source prefixes and only splits equations on the decisions they need. -/
def elaborate (resources : List EndpointKey) (owners : OwnerMap)
    (path : List Selection) : Source → Nat → Option Elaboration
  | .send message, event => do
      if !validMessage message then none else
      let binding : SymbolicBinding := {
        message, sender := owners message.sender, receiver := owners message.receiver
      }
      match message.payload with
      | .wire _ => some { owners, bindings := [(event, binding)], equations := [] }
      | .endpoint key => some {
          owners := withOwner owners key binding.receiver
          bindings := [(event, binding)]
          equations := [(owners key, binding.sender)]
        }
  | .seq left right, start => do
      let first ← elaborate resources owners path left start
      let second ← elaborate resources first.owners path right (start + left.eventCount)
      some {
        owners := second.owners
        bindings := first.bindings ++ second.bindings
        equations := first.equations ++ second.equations
      }
  | .par left right, start => do
      let first ← elaborate resources owners path left start
      let second ← elaborate resources owners path right (start + left.eventCount)
      if incompatibleElaborations first second then none else
      some {
        owners := fun key =>
          if first.resources.contains key then first.owners key else second.owners key
        bindings := first.bindings ++ second.bindings
        equations := first.equations ++ second.equations
      }
  | .route resolver left right, start => do
      if resolver.any (fun value => value >= 65536) then none else
      let split := start + left.eventCount
      let arm ← chosen? path { start, split, stop := split + right.eventCount }
      match arm with
      | .left => elaborate resources owners path left start
      | .right => elaborate resources owners path right split
  | .roll body, start => do
      let inner ← elaborate resources owners path body start
      some {
        owners := inner.owners
        bindings := inner.bindings
        equations := inner.equations ++
          resources.map (fun key => (owners key, inner.owners key))
      }

def equationVertices (equations : List Equation) : List OwnerExpr :=
  (equations.flatMap (fun pair => [pair.1, pair.2])).eraseDups

def expand (equations : List Equation) (seen : List OwnerExpr) : List OwnerExpr :=
  (seen ++ equations.flatMap (fun pair =>
    (if seen.contains pair.1 then [pair.2] else []) ++
    (if seen.contains pair.2 then [pair.1] else []))).eraseDups

def closure (equations : List Equation) (start : OwnerExpr) : Nat → List OwnerExpr
  | 0 => [start]
  | fuel + 1 => expand equations (closure equations start fuel)

def singleActor? : List Nat → Option Nat
  | [actor] => some actor
  | _ => none

/-- An initial owner must be connected to exactly one concrete actor by the
global's equations. An unrelated actor elsewhere in the family is not a
default issuer. No actor is guessed for an unrooted component. -/
def initialActor? (equations : List Equation) (key : EndpointKey) : Option Nat :=
  let reached := closure equations (.initial key) ((equationVertices equations).length + 1)
  singleActor? ((reached.filterMap fun vertex => match vertex with
      | .actor actor => some actor
      | .initial _ => none).eraseDups)

structure Issuance where
  endpoint : EndpointKey
  actor : Nat
  deriving Repr, DecidableEq

def issuer? (issuance : List Issuance) (key : EndpointKey) : Option Nat :=
  (issuance.find? (fun entry => entry.endpoint == key)).map Issuance.actor

def instantiate (issuance : List Issuance) : OwnerExpr → Option Nat
  | .actor actor => some actor
  | .initial key => issuer? issuance key

def equationAccepted (issuance : List Issuance) (equation : Equation) : Bool :=
  match instantiate issuance equation.1, instantiate issuance equation.2 with
  | some left, some right => left == right
  | _, _ => false

structure Binding where
  message : Message
  senderActor : Nat
  receiverActor : Nat
  deriving Repr, DecidableEq

def instantiateBinding (issuance : List Issuance) (binding : SymbolicBinding) :
    Option Binding := do
  let senderActor ← instantiate issuance binding.sender
  let receiverActor ← instantiate issuance binding.receiver
  some { message := binding.message, senderActor, receiverActor }

structure NormalizedPath where
  selections : List Selection
  bindings : List (Nat × Binding)
  deriving Repr, DecidableEq

structure Normalization where
  issuance : List Issuance
  paths : List NormalizedPath
  deriving Repr, DecidableEq

def issuanceOrder (left right : Issuance) : Bool :=
  decide (left.endpoint.component < right.endpoint.component ∨
    (left.endpoint.component = right.endpoint.component ∧ left.endpoint.role ≤ right.endpoint.role))

def insertIssuance (value : Issuance) : List Issuance → List Issuance
  | [] => [value]
  | head :: tail =>
      if issuanceOrder value head then value :: head :: tail
      else head :: insertIssuance value tail

def sortIssuance : List Issuance → List Issuance
  | [] => []
  | head :: tail => insertIssuance head (sortIssuance tail)

/-- Compile all source paths against one initial issuance. Paths may differ in
their later holders; they cannot infer different initial owners. Functional
maps and graph closure are independent of Rust's source-prefix query engine. -/
def normalize (source : Source) : Option Normalization := do
  if !source.parallelSeparated then none else
  let resources := source.resources
  let runs ← (paths (source.scopes 0)).mapM fun selections => do
    let elaborated ← elaborate resources (initialOwners resources) selections source 0
    some (selections, elaborated)
  let equations := runs.flatMap fun run => run.2.equations
  let issuance ← resources.mapM fun endpoint => do
    let actor ← initialActor? equations endpoint
    some ({ endpoint, actor } : Issuance)
  if !(equations.all (equationAccepted issuance)) then none else
  let normalized ← runs.mapM fun (selections, elaborated) => do
    let bindings ← elaborated.bindings.mapM fun (event, symbolic) => do
      let binding ← instantiateBinding issuance symbolic
      some (event, binding)
    some ({ selections, bindings } : NormalizedPath)
  some { issuance := sortIssuance issuance, paths := normalized }

/-- Check a finite execution expansion against the original global's fixed
issuance. The expansion is a witness for one actual selection, so an invalid
unselected alternative does not erase its consistent paths. The original
global is still checked by `normalize`, including all its alternatives. -/
def normalizeExpansion (issuance : List Issuance) (source : Source) : Option Normalization :=
  let checked := (paths (source.scopes 0)).filterMap fun selections => do
    let run ← elaborate source.resources (initialOwners source.resources) selections source 0
    if !(run.equations.all (equationAccepted issuance)) then none else
    let bindings ← run.bindings.mapM fun (event, symbolic) => do
      let binding ← instantiateBinding issuance symbolic
      some (event, binding)
    some ({ selections, bindings } : NormalizedPath)
  if checked.isEmpty then none else some { issuance, paths := checked }

inductive Side where
  | send | receive | local
  deriving Repr, DecidableEq, BEq

structure ActionId where
  event : Nat
  side : Side
  deriving Repr, DecidableEq

structure Action where
  actor : Nat
  endpoint : EndpointKey
  side : Side
  deriving Repr, DecidableEq

def action? (bindings : List (Nat × Binding)) (id : ActionId) : Option Action := do
  let (_, binding) ← bindings.find? fun row => row.1 == id.event
  let isLocal := binding.message.sender == binding.message.receiver
  match id.side with
  | .send => if isLocal then none else some {
      actor := binding.senderActor, endpoint := binding.message.sender, side := id.side
    }
  | .receive => if isLocal then none else some {
      actor := binding.receiverActor, endpoint := binding.message.receiver, side := id.side
    }
  | .local =>
      if isLocal then
        some { actor := binding.senderActor, endpoint := binding.message.sender, side := id.side }
      else none

def Source.before : Source → Nat → Nat → Bool
  | .send _, _, _ => false
  | .seq left right, before, after =>
      if before < left.eventCount && after < left.eventCount then
        left.before before after
      else if before ≥ left.eventCount && after ≥ left.eventCount then
        right.before (before - left.eventCount) (after - left.eventCount)
      else before < left.eventCount && after ≥ left.eventCount
  | .par left right, before, after | .route _ left right, before, after =>
      if before < left.eventCount && after < left.eventCount then
        left.before before after
      else if before ≥ left.eventCount && after ≥ left.eventCount then
        right.before (before - left.eventCount) (after - left.eventCount)
      else false
  | .roll body, before, after => body.before before after

def precedes (source : Source) (bindings : List (Nat × Binding)) (before after : ActionId) : Bool :=
  match action? bindings before, action? bindings after with
  | some left, some right =>
      left.actor == right.actor &&
      if before.event == after.event then before.side == .send && after.side == .receive
      else source.before before.event after.event
  | _, _ => false

def decodeActionId (encoded : Nat) : ActionId := {
  event := encoded / 3
  side := match encoded % 3 with | 0 => .send | 1 => .receive | _ => .local
}

def orderEdges (source : Source) (bindings : List (Nat × Binding)) : List (Nat × Nat) :=
  let domain := List.range (3 * (source.eventCount + 1))
  domain.flatMap fun before => domain.filterMap fun after =>
    if precedes source bindings (decodeActionId before) (decodeActionId after)
    then some (before, after) else none

def OwnerExpr.eval (assignment : EndpointKey → Nat) : OwnerExpr → Nat
  | .actor value => value
  | .initial key => assignment key

def Solves (assignment : EndpointKey → Nat) (equations : List Equation) : Prop :=
  ∀ equation ∈ equations, equation.1.eval assignment = equation.2.eval assignment

def Edge (equations : List Equation) (left right : OwnerExpr) : Prop :=
  (left, right) ∈ equations ∨ (right, left) ∈ equations

inductive Connected (equations : List Equation) : OwnerExpr → OwnerExpr → Prop where
  | refl (value) : Connected equations value value
  | step {start middle stop} : Connected equations start middle →
      Edge equations middle stop → Connected equations start stop

end Hibana.EndpointDelegation

namespace Hibana
open EndpointDelegation

theorem EndpointDelegation.source_transfer_role_mem (source : Source) (key : EndpointKey)
    (present : key ∈ source.resources) : key.role ∈ source.transferredRoles := by
  induction source with
  | send message =>
      cases payload : message.payload with
      | wire => simp [Source.resources, payload] at present
      | endpoint resource =>
          have same : key = resource := by simpa [Source.resources, payload] using present
          simp [Source.transferredRoles, payload, same]
  | seq left right leftIH rightIH | par left right leftIH rightIH
  | route _ left right leftIH rightIH =>
      simp only [Source.resources, List.mem_eraseDups, List.mem_append] at present
      simp only [Source.transferredRoles, List.mem_eraseDups, List.mem_append]
      exact present.elim (fun h => Or.inl (leftIH h)) (fun h => Or.inr (rightIH h))
  | roll _ ih => exact ih present

/-- A role absent from the transfer mask resolves to the original control
actor without inspecting the full-key symbol table. -/
theorem EndpointDelegation.absent_transfer_role_is_control (source : Source) (key : EndpointKey)
    (absent : key.role ∉ source.transferredRoles) :
    key ∉ source.resources ∧ initialOwners source.resources key = .actor key.role := by
  have untransferred : key ∉ source.resources := fun present =>
    absent (source_transfer_role_mem source key present)
  exact ⟨untransferred, by simp [initialOwners, untransferred]⟩

/-- For a known choice, a transfer search may skip the rest of the inactive
arm, including all nested choices, before continuing at the arm's end. -/
theorem EndpointDelegation.skip_excluded_transfer_prefix {α : Type} (scope : Scope)
    (selected : RouteArm) (skipped remaining : List Nat) (transfer : Nat → Option α)
    (inactive : ∀ event ∈ skipped,
      if selected = .left then scope.split ≤ event ∧ event < scope.stop
      else scope.start ≤ event ∧ event < scope.split)
    (usesArm : ∀ event, transfer event ≠ none →
      if selected = .left then event < scope.split ∨ scope.stop ≤ event
      else event < scope.start ∨ scope.split ≤ event) :
    (skipped ++ remaining).findSome? transfer = remaining.findSome? transfer := by
  induction skipped with
  | nil => rfl
  | cons event rest ih =>
      have absent : transfer event = none := by
        cases found : transfer event with
        | none => rfl
        | some value =>
            have outside := usesArm event (by simp [found])
            have inside := inactive event (by simp)
            cases selected <;> simp at inside outside <;> omega
      have tail := ih (fun event mem => inactive event (List.mem_cons_of_mem _ mem))
      simp [absent, tail]

theorem EndpointDelegation.source_use_role_mem (source : Source) (key : EndpointKey)
    (present : key ∈ source.uses) : key.role ∈ source.usedRoles := by
  induction source with
  | send message =>
      have projected : key.role ∈ (Source.send message).uses.map EndpointKey.role :=
        List.mem_map.mpr ⟨key, present, rfl⟩
      cases payload : message.payload <;>
        simpa [Source.uses, Source.usedRoles, payload] using projected
  | seq left right leftIH rightIH =>
      have member : key ∈ left.uses ∨ key ∈ right.uses := by
        simpa [Source.uses] using present
      have role : key.role ∈ left.usedRoles ∨ key.role ∈ right.usedRoles :=
        member.elim (fun h => Or.inl (leftIH h)) (fun h => Or.inr (rightIH h))
      simpa [Source.usedRoles] using role
  | par left right leftIH rightIH =>
      have member : key ∈ left.uses ∨ key ∈ right.uses := by
        simpa [Source.uses] using present
      have role : key.role ∈ left.usedRoles ∨ key.role ∈ right.usedRoles :=
        member.elim (fun h => Or.inl (leftIH h)) (fun h => Or.inr (rightIH h))
      simpa [Source.usedRoles] using role
  | route resolver left right leftIH rightIH =>
      have member : key ∈ left.uses ∨ key ∈ right.uses := by
        simpa [Source.uses] using present
      have role : key.role ∈ left.usedRoles ∨ key.role ∈ right.usedRoles :=
        member.elim (fun h => Or.inl (leftIH h)) (fun h => Or.inr (rightIH h))
      simpa [Source.usedRoles] using role
  | roll body bodyIH => exact bodyIH present

theorem EndpointDelegation.source_absent_role_excludes_use (source : Source) (key : EndpointKey)
    (absent : key.role ∉ source.usedRoles) : key ∉ source.uses :=
  fun present => absent (source_use_role_mem source key present)

/-- The role index retains every full-key use on any completion of a partial
route path. A known excluded site can be omitted; an unresolved arm must
remain possible. -/
theorem EndpointDelegation.source_use_index_preserves_interval
    (key : EndpointKey) (messages : List (Nat × Message)) (start stop : Nat)
    (possible : Nat → Bool) (selected : Nat → Prop)
    (covers : ∀ event, selected event → possible event = true) :
    (∃ event ∈ messages.filter (fun event =>
          decide (key.role ∈ (Source.send event.2).usedRoles) && possible event.1),
        selected event.1 ∧ start ≤ event.1 ∧ event.1 ≤ stop ∧
          key ∈ (Source.send event.2).uses) ↔
      (∃ event ∈ messages,
        selected event.1 ∧ start ≤ event.1 ∧ event.1 ≤ stop ∧
          key ∈ (Source.send event.2).uses) := by
  constructor
  · rintro ⟨event, indexed, bounds⟩
    exact ⟨event, (List.mem_filter.mp indexed).1, bounds⟩
  · rintro ⟨event, member, bounds⟩
    have role := source_use_role_mem (.send event.2) key bounds.2.2.2
    exact ⟨event, List.mem_filter.mpr ⟨member, by simp [role, covers _ bounds.1]⟩, bounds⟩

/-- A role-indexed suffix retains the first witness for the complete key.
Other components sharing that role still have to pass the witness test. -/
theorem EndpointDelegation.source_transfer_bucket_retains_first_exact_witness
    {α : Type} (key : EndpointKey) (cut : Nat) (messages : List (Nat × Message))
    (witness : (Nat × Message) → Option α)
    (exactKey : ∀ entry, witness entry ≠ none →
      cut ≤ entry.1 ∧ entry.2.payload = .endpoint key) :
    (messages.filter (fun entry => decide (cut ≤ entry.1) &&
      match entry.2.payload with
      | .endpoint resource => decide (resource.role = key.role)
      | .wire _ => false)).findSome? witness = messages.findSome? witness := by
  induction messages with
  | nil => rfl
  | cons entry rest ih =>
      cases found : witness entry with
      | none =>
          by_cases after : cut ≤ entry.1
          · cases payload : entry.2.payload with
            | endpoint resource =>
                by_cases role : resource.role = key.role <;>
                  simp [after, payload, role, found, ih]
            | wire schema => simp [after, payload, found, ih]
          · simp [after, found, ih]
      | some result =>
          obtain ⟨after, payload⟩ := exactKey entry (by simp [found])
          simp [after, payload, found]

/-- A retirement witness needs an entry use of its resource. Filtering by the
roll body's roles preserves the first witness in source order. -/
theorem EndpointDelegation.roll_retirement_keeps_first_witness
    {α β : Type} (body : Source) (transfers : List α) (resource : α → EndpointKey)
    (witness : α → Option β)
    (entryUse : ∀ e ∈ transfers, witness e ≠ none → resource e ∈ body.uses) :
    (transfers.filter (fun e => decide ((resource e).role ∈ body.usedRoles))).findSome? witness
      = transfers.findSome? witness := by
  induction transfers with
  | nil => rfl
  | cons transfer rest ih =>
      have tail := ih (fun e mem present => entryUse e (List.mem_cons_of_mem _ mem) present)
      by_cases used : (resource transfer).role ∈ body.usedRoles
      · simp [used, List.findSome?_cons, tail]
      · have noWitness : witness transfer = none := by
          cases eq : witness transfer with
          | none => rfl
          | some value =>
              exact False.elim (source_absent_role_excludes_use body (resource transfer) used
                (entryUse transfer (by simp) (by simp [eq])))
        simp [used, noWitness, tail]

/-- Handoff knowledge begins at the handoff and travels through forward edges.
If every local receive is before the exclusive bound, no later handoff can
supply a witness. Truncating its search retains the first witness and its row. -/
theorem EndpointDelegation.roll_retirement_before_last_receive
    {α : Type} (transfers : List α) (ordinal : α → Nat)
    (isTransfer : α → Bool) (witness : α → Option Nat) (rollEnd receiveEnd : Nat)
    (follows : ∀ event ∈ transfers, ∀ receipt, witness event = some receipt →
      isTransfer event = true ∧ rollEnd ≤ ordinal event ∧
      ordinal event ≤ receipt ∧ receipt < receiveEnd) :
    (transfers.filter (fun e =>
      isTransfer e && decide (rollEnd ≤ ordinal e ∧ ordinal e < receiveEnd))).findSome? witness
      = transfers.findSome? witness := by
  induction transfers with
  | nil => rfl
  | cons transfer rest ih =>
      have tail := ih (fun e mem receipt accepted =>
        follows e (List.mem_cons_of_mem _ mem) receipt accepted)
      by_cases candidate : isTransfer transfer = true ∧
        (rollEnd ≤ ordinal transfer ∧ ordinal transfer < receiveEnd)
      · have included : (isTransfer transfer &&
            decide (rollEnd ≤ ordinal transfer ∧ ordinal transfer < receiveEnd)) = true := by
          simp [candidate.1, candidate.2]
        simp only [List.filter_cons, included, if_true, List.findSome?_cons, tail]
      · have noWitness : witness transfer = none := by
          cases eq : witness transfer with
          | none => rfl
          | some receipt =>
              rcases follows transfer (by simp) receipt eq with ⟨kind, afterRoll, handoff, bound⟩
              exact False.elim (candidate ⟨kind, afterRoll, Nat.lt_of_le_of_lt handoff bound⟩)
        have excluded : (isTransfer transfer &&
            decide (rollEnd ≤ ordinal transfer ∧ ordinal transfer < receiveEnd)) = false := by
          simpa using candidate
        simp only [List.filter_cons, excluded, Bool.false_eq_true, if_false,
          List.findSome?_cons, noWitness, tail]


@[simp] theorem EndpointDelegation.withOwner_same (owners : OwnerMap) (key : EndpointKey) (value : OwnerExpr) :
    withOwner owners key value key = value := by simp [withOwner]

theorem EndpointDelegation.withOwner_other (owners : OwnerMap) (key other : EndpointKey) (value : OwnerExpr)
    (different : other ≠ key) : withOwner owners key value other = owners other := by
  simp [withOwner, different]

theorem EndpointDelegation.independent_owner_moves_commute
    (owners : OwnerMap) (first second : EndpointKey) (left right : OwnerExpr)
    (different : first ≠ second) :
    withOwner (withOwner owners first left) second right =
      withOwner (withOwner owners second right) first left := by
  funext key
  by_cases atFirst : key = first
  · subst key
    simp [withOwner, different]
  · by_cases atSecond : key = second
    · subst key
      simp [withOwner, Ne.symm different]
    · simp [withOwner, atFirst, atSecond]

theorem EndpointDelegation.expand_preserves_connectivity (equations : List Equation) (seen : List OwnerExpr)
    (start : OwnerExpr)
    (connected : ∀ vertex ∈ seen, Connected equations start vertex) :
    ∀ vertex ∈ expand equations seen, Connected equations start vertex := by
  intro vertex member
  simp only [expand, List.mem_eraseDups, List.mem_append, List.mem_flatMap] at member
  rcases member with old | ⟨equation, inEquations, adjacent⟩
  · exact connected vertex old
  · rcases adjacent with forward | backward
    · split at forward
      next known =>
        simp only [List.mem_singleton] at forward
        subst vertex
        exact .step (connected equation.1 (by simpa using known)) (Or.inl inEquations)
      next => simp at forward
    · split at backward
      next known =>
        simp only [List.mem_singleton] at backward
        subst vertex
        exact .step (connected equation.2 (by simpa using known)) (Or.inr inEquations)
      next => simp at backward

theorem EndpointDelegation.closure_contains_only_connected_vertices (equations : List Equation)
    (start : OwnerExpr) (fuel : Nat) :
    ∀ vertex ∈ closure equations start fuel, Connected equations start vertex := by
  induction fuel with
  | zero =>
      intro vertex member
      simp only [closure, List.mem_singleton] at member
      subst vertex
      exact .refl start
  | succ fuel inductionHypothesis =>
      exact expand_preserves_connectivity equations _ start inductionHypothesis

theorem EndpointDelegation.inferred_initial_actor_is_connected (equations : List Equation)
    (key : EndpointKey) (actor : Nat) (accepted : initialActor? equations key = some actor) :
    Connected equations (.initial key) (.actor actor) := by
  have singleton_member : ∀ {values : List Nat}, singleActor? values = some actor →
      actor ∈ values := by
    intro values found
    cases values with
    | nil => simp [singleActor?] at found
    | cons first rest =>
        cases rest with
        | nil => simpa [singleActor?] using found.symm
        | cons second tail => simp [singleActor?] at found
  have member := singleton_member accepted
  simp only [List.mem_eraseDups, List.mem_filterMap] at member
  obtain ⟨vertex, reached, yields⟩ := member
  cases vertex with
  | initial _ => simp at yields
  | actor value =>
      simp only [Option.some.injEq] at yields
      subst value
      exact closure_contains_only_connected_vertices equations (.initial key) _ _ reached

theorem EndpointDelegation.connected_expressions_have_equal_owners
    {assignment : EndpointKey → Nat} {equations : List Equation}
    (solves : Solves assignment equations) {left right : OwnerExpr}
    (connected : Connected equations left right) :
    left.eval assignment = right.eval assignment := by
  induction connected with
  | refl => rfl
  | step prior edge inductionHypothesis =>
      rcases edge with forward | backward
      · exact inductionHypothesis.trans (solves _ forward)
      · exact inductionHypothesis.trans (solves _ backward).symm

theorem EndpointDelegation.rooted_initial_owner_is_forced_by_the_global
    {assignment : EndpointKey → Nat} {equations : List Equation}
    (solves : Solves assignment equations) {key : EndpointKey} {actor : Nat}
    (rooted : Connected equations (.initial key) (.actor actor)) :
    assignment key = actor := by
  simpa [OwnerExpr.eval] using connected_expressions_have_equal_owners solves rooted

theorem EndpointDelegation.inferred_initial_owner_is_forced_by_every_solution
    {assignment : EndpointKey → Nat} {equations : List Equation}
    (solves : Solves assignment equations) {key : EndpointKey} {actor : Nat}
    (accepted : initialActor? equations key = some actor) : assignment key = actor := by
  exact rooted_initial_owner_is_forced_by_the_global solves
    (inferred_initial_actor_is_connected equations key actor accepted)

theorem EndpointDelegation.distinct_roots_reject_every_initial_assignment
    {equations : List Equation} {key : EndpointKey} {left right : Nat}
    (first : Connected equations (.initial key) (.actor left))
    (second : Connected equations (.initial key) (.actor right))
    (different : left ≠ right) : ¬∃ assignment, Solves assignment equations := by
  rintro ⟨assignment, solves⟩
  exact different ((rooted_initial_owner_is_forced_by_the_global solves first).symm.trans
    (rooted_initial_owner_is_forced_by_the_global solves second))

theorem EndpointDelegation.binding_preserves_wire_identity
    {issuance : List Issuance} {symbolic : SymbolicBinding} {binding : Binding}
    (accepted : instantiateBinding issuance symbolic = some binding) :
    binding.message = symbolic.message := by
  unfold instantiateBinding at accepted
  cases senderCase : instantiate issuance symbolic.sender with
  | none => simp [senderCase] at accepted
  | some sender =>
      cases receiverCase : instantiate issuance symbolic.receiver with
      | none => simp [senderCase, receiverCase] at accepted
      | some receiver =>
          have exactBinding : binding =
              { message := symbolic.message
                senderActor := sender
                receiverActor := receiver } := by
            exact (Option.some.inj (by simpa [senderCase, receiverCase] using accepted)).symm
          simp [exactBinding]

theorem EndpointDelegation.sequential_actor_work_precedes_its_continuation
    (left right : Source) {before after : Nat}
    (inLeft : before < left.eventCount) (inRight : left.eventCount ≤ after) :
    (Source.seq left right).before before after = true := by
  simp [Source.before, inLeft, Nat.not_lt.mpr inRight, Nat.not_le.mpr inLeft, inRight]

theorem EndpointDelegation.independent_parallel_siblings_have_no_local_order
    (left right : Source) {before after : Nat}
    (inLeft : before < left.eventCount) (inRight : left.eventCount ≤ after) :
    (Source.par left right).before before after = false := by
  simp [Source.before, inLeft, Nat.not_lt.mpr inRight, Nat.not_le.mpr inLeft, inRight]

theorem EndpointDelegation.roll_keeps_visit_local_order (body : Source) (before after : Nat) :
    (Source.roll body).before before after = body.before before after := rfl

end Hibana
