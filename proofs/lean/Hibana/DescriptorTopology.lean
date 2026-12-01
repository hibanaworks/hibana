import Hibana.DescriptorImage

namespace Hibana

private structure DecodedRoleEventRow where
  effIndex : Nat
  dependencyRow : Nat
  conflictRow : Nat
  scope : Nat
  flags : Nat

structure DecodedDependencyRow where
  start : Nat
  stop : Nat
  scope : Nat
  conflict : Nat
  deriving Repr, DecidableEq

private def canonicalRoleAtoms
    (source : CanonicalProgramSource) (role : Nat) : List DecodedProgramAtom :=
  (enumerateProgramAtoms 0 source.atoms).filter fun atom =>
    (atom.localAction? role).isSome

private def canonicalLocalEventRange
    (atoms : List DecodedProgramAtom)
    (startEff stopEff : Nat) : Nat × Nat :=
  let positions := (List.range atoms.length).filter fun index =>
    match atoms[index]? with
    | some atom => startEff ≤ atom.effIndex ∧ atom.effIndex < stopEff
    | none => false
  match positions.head? with
  | none => (0, 0)
  | some start => (start, positions.length)

private def scopeExitForEnter?
    (markers : List DecodedScopeMarker) (enterIndex : Nat) : Option Nat := do
  let enter ← markers[enterIndex]?
  if enter.scope / 8192 = 0 then
    let (_, stop) ← routeBounds? markers enter.scope
    pure stop
  else
    let exit ← (markers.drop (enterIndex + 1)).find? fun marker =>
      marker.scope = enter.scope && marker.tag % 4 = 2
    pure exit.offset

private def canonicalScopeDependencyBounds?
    (source : CanonicalProgramSource) (scope : Nat) : Option (Nat × Nat) := do
  if scope / 8192 = 0 then
    routeBounds? source.markers scope
  else
    let index ← (List.range source.markers.length).find? fun index =>
      match source.markers[index]? with
      | some marker => marker.scope = scope && marker.tag % 4 = 0
      | none => false
    let marker ← source.markers[index]?
    pure (marker.offset, scopeSegmentEnd source.markers index source.atoms.length marker)

private def canonicalPackedDependencyConflict
    (source : CanonicalProgramSource) (scope : Nat) : Nat :=
  match canonicalScopeDependencyBounds? source scope with
  | none => 0
  | some target =>
      match canonicalEnclosingRouteArm? source scope target with
      | none => 0
      | some arm => arm.scope % 8192 * 4 + arm.arm + 2

private def localRangeContainsLane
    (atoms : List DecodedProgramAtom)
    (start stop lane : Nat) : Bool :=
  (List.range (stop - start)).any fun offset =>
    match atoms[start + offset]? with
    | some atom => atom.lane = lane
    | none => false

private structure ParallelRegion where
  start : Nat
  split : Nat
  stop : Nat

private def parallelRegions (source : CanonicalProgramSource) : List ParallelRegion :=
  (List.range source.markers.length).filterMap fun index => do
    let marker ← source.markers[index]?
    if marker.tag % 4 = 0 && marker.scope / 8192 = 2 then
      let split ← source.markers.find? fun boundary =>
        boundary.scope = marker.scope && boundary.tag % 4 = 1
      let stop ← scopeExitForEnter? source.markers index
      some { start := marker.offset, split := split.offset, stop }
    else none

private def parallelRegionSeparates
    (region : ParallelRegion) (joinStart joinStop current : Nat) : Bool :=
  decide (region.start ≤ joinStart ∧ joinStop ≤ region.split ∧
    region.split ≤ current ∧ current < region.stop)

private def parallelJoinApplies
    (regions : List ParallelRegion) (joinStart joinStop current : Nat)
    (sharesLane : Bool) : Bool :=
  sharesLane || !(regions.any fun region =>
    parallelRegionSeparates region joinStart joinStop current)

/-- A left-arm join cannot become a dependency of a disjoint right-arm lane,
    even when the nested join ends exactly at its parent's split. -/
theorem independent_parallel_sibling_has_no_join_dependency
    (regions : List ParallelRegion) (region : ParallelRegion)
    (joinStart joinStop current : Nat) (member : region ∈ regions)
    (startsInside : region.start ≤ joinStart) (endsInLeft : joinStop ≤ region.split)
    (startsRight : region.split ≤ current) (insideParent : current < region.stop) :
    parallelJoinApplies regions joinStart joinStop current false = false := by
  have separated : parallelRegionSeparates region joinStart joinStop current = true := by
    simp [parallelRegionSeparates, startsInside, endsInLeft, startsRight, insideParent]
  have witness : (regions.any fun candidate =>
      parallelRegionSeparates candidate joinStart joinStop current) = true :=
    List.any_eq_true.mpr ⟨region, member, separated⟩
  simp [parallelJoinApplies, witness]

/-- After the enclosing parallel regions, the completed join remains required;
    isolation of siblings never erases a subsequent sequential join. -/
theorem parallel_join_remains_required_after_ancestors
    (regions : List ParallelRegion) (joinStart joinStop current : Nat)
    (pastAncestors : ∀ region ∈ regions, region.stop ≤ current) :
    parallelJoinApplies regions joinStart joinStop current false = true := by
  have noneSeparated : (regions.any fun region =>
      parallelRegionSeparates region joinStart joinStop current) = false := by
    apply List.any_eq_false.mpr
    intro region member
    have outside : ¬current < region.stop := Nat.not_lt.mpr (pastAncestors region member)
    simp [parallelRegionSeparates, outside]
  simp [parallelJoinApplies, noneSeparated]

/-- Compiler-only fork input, retained independently of the current join. -/
private structure ParallelDependencyInput (α : Type) where
  barrier : α
  inputs : Nat → Option α

private def restoreParallelInput (state : ParallelDependencyInput α) (scope : Nat) :
    Option (ParallelDependencyInput α) :=
  (state.inputs scope).map fun input => { state with barrier := input }

private def recordParallelInput (state : ParallelDependencyInput α) (scope : Nat) :
    ParallelDependencyInput α :=
  { state with inputs := fun candidate =>
      if candidate = scope then some state.barrier else state.inputs candidate }

/-- Finishing a nested left join cannot alter the input restored at its split. -/
theorem parallel_split_restores_saved_input_after_any_join
    (state : ParallelDependencyInput α) (scope : Nat) (saved joined : α)
    (recorded : state.inputs scope = some saved) :
    restoreParallelInput { state with barrier := joined } scope =
      some { state with barrier := saved } := by
  simp [restoreParallelInput, recorded]

/-- At a shared boundary, restoring the split before recording the newly
    entered child retains the parent's input, not the finished left join. -/
theorem parallel_split_then_enter_records_saved_input
    (state : ParallelDependencyInput α) (scope child : Nat) (saved joined : α)
    (recorded : state.inputs scope = some saved) :
    (restoreParallelInput { state with barrier := joined } scope).map
      (fun restored => (recordParallelInput restored child).inputs child) =
        some (some saved) := by
  simp [restoreParallelInput, recordParallelInput, recorded]

private def applyCanonicalDependency
    (source : CanonicalProgramSource) (atoms : List DecodedProgramAtom)
    (start stop : Nat) (sourceBounds : Nat × Nat)
    (dependency : DecodedDependencyRow)
    (dependencies : List (Option DecodedDependencyRow)) :
    List (Option DecodedDependencyRow) :=
  (List.range (atoms.length - stop)).foldl (fun current offset =>
    let step := stop + offset
    match atoms[step]? with
    | none => current
    | some atom =>
        let applies := parallelJoinApplies (parallelRegions source)
          sourceBounds.1 sourceBounds.2 atom.effIndex
          (localRangeContainsLane atoms start stop atom.lane)
        -- Source preorder puts an enclosing join before children. At an equal
        -- local end, preserve that whole row instead of replacing it by a child.
        let replaces := match current[step]? with
          | some (some prior) => prior.stop < stop
          | some none | none => true
        if applies && replaces then current.set step (some dependency) else current
  ) dependencies

private def compositionInputFloor
    (source : CanonicalProgramSource) (enterIndex enterOffset exitOffset : Nat) : Nat :=
  (List.range enterIndex).foldl (fun floor parentIndex =>
    match source.markers[parentIndex]? with
    | none => floor
    | some parent =>
      if parent.tag % 4 = 0 then
        let arms := if parent.scope / 8192 = 0 then
          routeArmRanges? source.markers parent.scope
        else if parent.scope / 8192 = 2 then do
          let split ← source.markers.find? (fun marker =>
            marker.scope = parent.scope && marker.tag % 4 = 1)
          let stop ← scopeExitForEnter? source.markers parentIndex
          pure ((parent.offset, split.offset), (split.offset, stop))
        else none
        match arms with
        | some (left, right) =>
            if left.1 ≤ enterOffset && exitOffset ≤ left.2 then max floor left.1
            else if right.1 ≤ enterOffset && exitOffset ≤ right.2 then max floor right.1
            else floor
        | none => floor
      else floor
  ) 0

private def parallelInputApplies (entry exit current : Nat) : Bool :=
  decide (entry ≤ current ∧ current < exit)

/-- Both fork arms retain the shared sequential prefix, including the right
arm's new lane. This imposes no dependency between the arms themselves. -/
theorem sequential_input_guards_both_parallel_arms
    (entry split exit left right : Nat)
    (leftStarts : entry ≤ left) (leftEnds : left < split)
    (rightStarts : split ≤ right) (rightEnds : right < exit) :
    parallelInputApplies entry exit left = true ∧
      parallelInputApplies entry exit right = true := by
  have leftBeforeExit : left < exit := by omega
  have entryBeforeRight : entry ≤ right := by omega
  simp [parallelInputApplies, leftStarts, leftBeforeExit, entryBeforeRight, rightEnds]

private def applyCanonicalInput
    (atoms : List DecodedProgramAtom) (entry exit : Nat)
    (dependency : DecodedDependencyRow)
    (dependencies : List (Option DecodedDependencyRow)) :
    List (Option DecodedDependencyRow) :=
  (List.range atoms.length).foldl (fun current step =>
    match atoms[step]? with
    | none => current
    | some atom =>
        let replaces := match current[step]? with
          | some (some prior) => prior.stop < dependency.stop
          | some none | none => true
        if parallelInputApplies entry exit atom.effIndex && replaces then
          current.set step (some dependency)
        else current
  ) dependencies

private def Choreo.canonicalRoleDependenciesByEvent
    (choreo : Choreo) (role : Nat) : List (Option DecodedDependencyRow) :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let hasParallel := source.markers.any fun marker => marker.scope / 8192 = 2
  (List.range source.markers.length).foldl (fun dependencies markerIndex =>
    match source.markers[markerIndex]? with
    | none => dependencies
    | some marker =>
        if hasParallel && marker.tag % 4 = 0 &&
            (marker.scope / 8192 = 0 || marker.scope / 8192 = 2) then
          match scopeExitForEnter? source.markers markerIndex with
          | none => dependencies
          | some exitEff =>
              let inputRange := canonicalLocalEventRange atoms
                (compositionInputFloor source markerIndex marker.offset exitEff) marker.offset
              let inputStart := inputRange.1
              let inputStop := inputStart + inputRange.2
              let primary := marker.scope / 8192 = 2 ||
                (routeBounds? source.markers marker.scope).map Prod.fst == some marker.offset
              let withInput := if primary && inputStart < inputStop then
                applyCanonicalInput atoms marker.offset exitEff {
                  start := inputStart
                  stop := inputStop
                  scope := marker.scope
                  conflict := canonicalPackedDependencyConflict source marker.scope
                } dependencies
              else dependencies
              let localRange := canonicalLocalEventRange atoms marker.offset exitEff
              let start := localRange.1
              let stop := start + localRange.2
              if start < stop then
                let dependency := {
                  start
                  stop
                  scope := marker.scope
                  conflict := canonicalPackedDependencyConflict source marker.scope
                }
                applyCanonicalDependency source atoms start stop (marker.offset, exitEff)
                  dependency withInput
              else
                withInput
        else
          dependencies
  ) (List.replicate atoms.length none)

def Choreo.canonicalRoleEventDependencyRows
    (choreo : Choreo) (role : Nat) : List Nat :=
  compactConflictReferences 0 (choreo.canonicalRoleDependenciesByEvent role)

def Choreo.canonicalRoleDependencies
    (choreo : Choreo) (role : Nat) : List DecodedDependencyRow :=
  (choreo.canonicalRoleDependenciesByEvent role).filterMap id

private structure DecodedRouteArmRow where
  eventStart : Nat
  eventLength : Nat
  childSlot : Nat
  laneStepStart : Nat
  laneStepLength : Nat
  deriving Repr, DecidableEq

private structure DecodedRouteArmLaneStep where
  lane : Nat
  firstStep : Nat
  lastStep : Nat
  deriving Repr, DecidableEq

private structure PassiveChildSelection where
  scope : Nat
  span : Nat

private def canonicalRouteSlot? (scope : Nat) :
    List DecodedRouteResolver -> Nat -> Option Nat
  | [], _ => none
  | resolver :: rest, slot =>
      if resolver.scope = scope then some slot
      else canonicalRouteSlot? scope rest (slot + 1)

private def canonicalPassiveChildScope?
    (source : CanonicalProgramSource)
    (route arm armStart armStop : Nat) : Option Nat :=
  let selected := source.resolvers.foldl (fun current resolver =>
    let startsAtArm := source.markers.any fun marker =>
      marker.scope = resolver.scope && marker.tag % 4 = 0 && marker.offset = armStart
    if resolver.scope = route || !startsAtArm then current
    else
      match canonicalParentRouteArm? source resolver.scope,
          routeBounds? source.markers resolver.scope with
      | some parent, some bounds =>
          if parent.scope = route && parent.arm = arm &&
              armStart < bounds.2 && bounds.2 ≤ armStop then
            let candidate := { scope := resolver.scope, span := bounds.2 - armStart }
            match current with
            | none => some candidate
            | some prior => if prior.span < candidate.span then some candidate else current
          else
            current
      | _, _ => current) none
  selected.map PassiveChildSelection.scope

/-- Role-local retention starts from the unchanged global authority atlas,
nonempty local arms, and exact dependency conflicts. Scope identities remain
global; only resident column slots are compacted. -/
private def Choreo.canonicalRoleRouteSeeds
    (choreo : Choreo) (role : Nat) : List Nat :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let dependencies := choreo.canonicalRoleDependencies role
  (source.resolvers.filter fun resolver =>
    let nonempty := match routeArmRanges? source.markers resolver.scope with
      | none => false
      | some (left, right) =>
          (canonicalLocalEventRange atoms left.1 left.2).2 != 0 ||
            (canonicalLocalEventRange atoms right.1 right.2).2 != 0
    let authority := resolver.controller == some role ||
      resolver.leftParticipants.contains role || resolver.rightParticipants.contains role
    let dependency := dependencies.any fun row =>
      2 ≤ row.conflict % 4 && row.conflict / 4 == resolver.scope
    nonempty || authority || dependency).map DecodedRouteResolver.scope

private def retainRouteIdentity (retained : List Nat) (scope : Nat) : List Nat :=
  if retained.contains scope then retained else retained ++ [scope]

private def closeRetainedRouteStep
    (source : CanonicalProgramSource) (retained : List Nat) : List Nat :=
  source.resolvers.foldl (fun retained resolver =>
    if retained.contains resolver.scope then
      let withParent := match canonicalParentRouteArm? source resolver.scope with
        | none => retained
        | some parent => retainRouteIdentity retained parent.scope
      match routeArmRanges? source.markers resolver.scope with
      | none => withParent
      | some (left, right) =>
          let withLeft := match canonicalPassiveChildScope?
              source resolver.scope 0 left.1 left.2 with
            | none => withParent
            | some child => retainRouteIdentity withParent child
          match canonicalPassiveChildScope? source resolver.scope 1 right.1 right.2 with
          | none => withLeft
          | some child => retainRouteIdentity withLeft child
    else retained) retained

/-- Bounded monotone reference closure over the finite global route domain.
The final filter preserves source order and never renumbers ScopeId. This is
independent of the Rust implementation's reverse/forward traversal schedule. -/
private def Choreo.canonicalRoleRetainedResolvers
    (choreo : Choreo) (role : Nat) : List DecodedRouteResolver :=
  let source := canonicalProgramSource choreo
  let retained := (List.range (source.resolvers.length + 1)).foldl
    (fun retained _ => closeRetainedRouteStep source retained)
    (choreo.canonicalRoleRouteSeeds role)
  source.resolvers.filter fun resolver => retained.contains resolver.scope

def Choreo.canonicalRetainedRoleRouteScopes
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.canonicalRoleRetainedResolvers role).map DecodedRouteResolver.scope

def Choreo.canonicalRetainedRoleRouteScopeConflicts
    (choreo : Choreo) (role : Nat) : List Nat :=
  let source := canonicalProgramSource choreo
  (choreo.canonicalRoleRetainedResolvers role).map fun resolver =>
    canonicalRouteScopeConflict source resolver.scope

private structure CanonicalRouteArmSpec where
  eventStart : Nat
  eventLength : Nat
  childSlot : Nat

private def canonicalRouteArmSpecsFrom
    (source : CanonicalProgramSource)
    (atoms : List DecodedProgramAtom)
    (residentResolvers : List DecodedRouteResolver) :
    List DecodedRouteResolver -> Nat -> List CanonicalRouteArmSpec
  | [], _ => []
  | resolver :: rest, slot =>
      match routeArmRanges? source.markers resolver.scope with
      | none => canonicalRouteArmSpecsFrom source atoms residentResolvers rest (slot + 1)
      | some (left, right) =>
          let makeSpec (arm : Nat) (bounds : Nat × Nat) :=
            let localRange := canonicalLocalEventRange atoms bounds.1 bounds.2
            let childSlot := match canonicalPassiveChildScope?
                source resolver.scope arm bounds.1 bounds.2 with
              | none => 65535
              | some childScope =>
                  match canonicalRouteSlot? childScope residentResolvers 0 with
                  | some childSlot => childSlot
                  | none => 65535
            {
              eventStart := localRange.1
              eventLength := localRange.2
              childSlot
            }
          makeSpec 0 left :: makeSpec 1 right ::
            canonicalRouteArmSpecsFrom source atoms residentResolvers rest (slot + 1)

private def updateRouteArmLaneStep
    (lane step : Nat) : List DecodedRouteArmLaneStep -> List DecodedRouteArmLaneStep
  | [] => [{ lane, firstStep := step, lastStep := step }]
  | current :: rest =>
      if current.lane = lane then { current with lastStep := step } :: rest
      else current :: updateRouteArmLaneStep lane step rest

private def canonicalRouteArmLaneSteps
    (atoms : List DecodedProgramAtom)
    (spec : CanonicalRouteArmSpec) : List DecodedRouteArmLaneStep :=
  (List.range spec.eventLength).foldl (fun rows offset =>
    let step := spec.eventStart + offset
    match atoms[step]? with
    | none => rows
    | some atom => updateRouteArmLaneStep atom.lane step rows
  ) []

private structure CanonicalRouteArmColumns where
  rows : List DecodedRouteArmRow
  laneSteps : List DecodedRouteArmLaneStep

private def compileCanonicalRouteArmColumns
    (atoms : List DecodedProgramAtom) :
    List CanonicalRouteArmSpec -> Nat -> CanonicalRouteArmColumns
  | [], _ => { rows := [], laneSteps := [] }
  | spec :: rest, laneStepStart =>
      let laneSteps := canonicalRouteArmLaneSteps atoms spec
      let tail := compileCanonicalRouteArmColumns
        atoms rest (laneStepStart + laneSteps.length)
      {
        rows := {
          eventStart := spec.eventStart
          eventLength := spec.eventLength
          childSlot := spec.childSlot
          laneStepStart
          laneStepLength := laneSteps.length
        } :: tail.rows
        laneSteps := laneSteps ++ tail.laneSteps
      }

private def Choreo.canonicalRoleRouteArmColumns
    (choreo : Choreo) (role : Nat) : CanonicalRouteArmColumns :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let specs := canonicalRouteArmSpecsFrom source atoms source.resolvers source.resolvers 0
  compileCanonicalRouteArmColumns atoms specs 0

def Choreo.canonicalRoleRouteArms
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmRow :=
  (choreo.canonicalRoleRouteArmColumns role).rows

def Choreo.canonicalRoleRouteArmLaneSteps
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmLaneStep :=
  (choreo.canonicalRoleRouteArmColumns role).laneSteps

private def Choreo.canonicalRetainedRoleRouteArmColumns
    (choreo : Choreo) (role : Nat) : CanonicalRouteArmColumns :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let retained := choreo.canonicalRoleRetainedResolvers role
  let specs := canonicalRouteArmSpecsFrom source atoms retained retained 0
  compileCanonicalRouteArmColumns atoms specs 0

def Choreo.canonicalRetainedRoleRouteArms
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmRow :=
  (choreo.canonicalRetainedRoleRouteArmColumns role).rows

def Choreo.canonicalRetainedRoleRouteArmLaneSteps
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmLaneStep :=
  (choreo.canonicalRetainedRoleRouteArmColumns role).laneSteps

private structure ResidentRangeState where
  currentEff : Nat
  ranges : List (Nat × Nat)

private def appendNonemptyRange
    (ranges : List (Nat × Nat)) (range : Nat × Nat) : List (Nat × Nat) :=
  if range.2 = 0 then ranges else ranges ++ [range]

private def canonicalResidentRanges
    (source : CanonicalProgramSource)
    (atoms : List DecodedProgramAtom) : List (Nat × Nat) :=
  let state := (List.range source.markers.length).foldl (fun state markerIndex =>
    match source.markers[markerIndex]? with
    | none => state
    | some marker =>
        if marker.tag % 4 = 0 && marker.scope / 8192 = 2 then
          let exitEff := scopeSegmentEnd
            source.markers markerIndex source.atoms.length marker
          let before := canonicalLocalEventRange atoms state.currentEff marker.offset
          let parallelStart := max marker.offset state.currentEff
          let parallel := canonicalLocalEventRange atoms parallelStart exitEff
          {
            currentEff := max state.currentEff exitEff
            ranges := appendNonemptyRange
              (appendNonemptyRange state.ranges before) parallel
          }
        else
          state
  ) ({ currentEff := 0, ranges := [] } : ResidentRangeState)
  let withTail := appendNonemptyRange state.ranges
    (canonicalLocalEventRange atoms state.currentEff source.atoms.length)
  if withTail.isEmpty then
    appendNonemptyRange [] (canonicalLocalEventRange atoms 0 source.atoms.length)
  else
    withTail

private def canonicalResidentBoundariesFromRanges :
    List (Nat × Nat) -> List Nat
  | [] => []
  | first :: rest =>
      first.1 :: (first :: rest).map fun range => range.1 + range.2

private def lanesForLocalRange
    (atoms : List DecodedProgramAtom) (range : Nat × Nat) : List Nat :=
  (List.range range.2).filterMap fun offset =>
    (atoms[range.1 + offset]?).map DecodedProgramAtom.lane

private def laneBytesForLanes (lanes : List Nat) : List Nat :=
  let unique := lanes.eraseDups
  let maxLanePlusOne := unique.foldl (fun current lane => max current (lane + 1)) 0
  (List.range ((maxLanePlusOne + 7) / 8)).map fun byteIndex =>
    (unique.filter fun lane => lane / 8 = byteIndex).foldl
      (fun byte lane => byte + 2 ^ (lane % 8)) 0

private def laneBytesForLocalRange
    (atoms : List DecodedProgramAtom) (range : Nat × Nat) : List Nat :=
  laneBytesForLanes (lanesForLocalRange atoms range)

private def laneBytesForLocalRanges
    (atoms : List DecodedProgramAtom) (ranges : List (Nat × Nat)) : List Nat :=
  laneBytesForLanes (ranges.flatMap (lanesForLocalRange atoms))

private structure RouteDepthState where
  current : Nat
  maximum : Nat

private def canonicalMaxRouteCommitCount (source : CanonicalProgramSource) : Nat :=
  let depth := source.markers.foldl (fun depth marker =>
    if marker.scope / 8192 = 0 then
      if marker.tag % 4 = 0 then
        let current := depth.current + 1
        { current, maximum := max depth.maximum current }
      else if marker.tag % 4 = 2 then
        { depth with current := depth.current - 1 }
      else
        depth
    else
      depth
  ) ({ current := 0, maximum := 0 } : RouteDepthState)
  depth.maximum

private structure CanonicalRoleMetadata where
  roleCount : Nat
  activeLaneCount : Nat
  endpointLaneSlotCount : Nat
  logicalLaneCount : Nat
  maxRouteCommitCount : Nat
  firstActiveLane : Nat
  activeLaneStart : Nat
  activeLaneLength : Nat

private def Choreo.canonicalRoleMetadata
    (choreo : Choreo) (role : Nat) : CanonicalRoleMetadata :=
  let source := canonicalProgramSource choreo
  let roleCount := (enumerateProgramAtoms 0 source.atoms).foldl (fun count atom =>
    max count (max atom.sender atom.receiver + 1)) 0
  let atoms := canonicalRoleAtoms source role
  let activeLanes := (atoms.map DecodedProgramAtom.lane).eraseDups
  let activeLaneCount := activeLanes.length
  let endpointLaneSlotCount := activeLanes.foldl
    (fun count lane => max count (lane + 1)) 1
  let logicalLaneCount := endpointLaneSlotCount
  let firstActiveLane := match activeLanes with
    | [] => packedU16Absent
    | first :: rest => rest.foldl min first
  {
    roleCount
    activeLaneCount
    endpointLaneSlotCount
    logicalLaneCount
    maxRouteCommitCount := canonicalMaxRouteCommitCount source
    firstActiveLane
    activeLaneStart := 0
    activeLaneLength := (laneBytesForLanes activeLanes).length
  }

def Choreo.canonicalRoleCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRoleMetadata role).roleCount

def Choreo.canonicalActiveLaneCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRoleMetadata role).activeLaneCount

def Choreo.canonicalEndpointLaneSlotCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRoleMetadata role).endpointLaneSlotCount

def Choreo.canonicalLogicalLaneCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRoleMetadata role).logicalLaneCount

theorem Choreo.canonical_logical_lane_count_is_exact_endpoint_span
    (choreo : Choreo) (role : Nat) :
    choreo.canonicalLogicalLaneCount role =
      choreo.canonicalEndpointLaneSlotCount role := by
  rfl

def Choreo.canonicalRoleMaxRouteCommitCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRoleMetadata role).maxRouteCommitCount

def Choreo.canonicalFirstActiveLane (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRoleMetadata role).firstActiveLane

def Choreo.canonicalActiveLaneRange (choreo : Choreo) (role : Nat) : Nat × Nat :=
  let metadata := choreo.canonicalRoleMetadata role
  (metadata.activeLaneStart, metadata.activeLaneLength)

private def appendLaneBytes
    (current additions : List Nat) : List Nat × (Nat × Nat) :=
  if additions.isEmpty then
    (current, (0, 0))
  else
    (current ++ additions, (current.length, additions.length))

private structure CanonicalRouteLaneColumns where
  laneBits : List Nat
  armRows : List (Nat × Nat)
  offerRows : List (Nat × Nat)

private def compileCanonicalRouteLaneColumns
    (source : CanonicalProgramSource)
    (atoms : List DecodedProgramAtom) :
    List DecodedRouteResolver -> List Nat -> CanonicalRouteLaneColumns
  | [], laneBits => { laneBits, armRows := [], offerRows := [] }
  | resolver :: rest, laneBits =>
      match routeArmRanges? source.markers resolver.scope with
      | none => compileCanonicalRouteLaneColumns source atoms rest laneBits
      | some (leftBounds, rightBounds) =>
          let leftRange := canonicalLocalEventRange atoms leftBounds.1 leftBounds.2
          let rightRange := canonicalLocalEventRange atoms rightBounds.1 rightBounds.2
          let (withLeft, leftRow) := appendLaneBytes
            laneBits (laneBytesForLocalRange atoms leftRange)
          let (withRight, rightRow) := appendLaneBytes
            withLeft (laneBytesForLocalRange atoms rightRange)
          let offerBytes := laneBytesForLocalRanges atoms [leftRange, rightRange]
          let (withOffer, offerRow) := appendLaneBytes withRight offerBytes
          let tail := compileCanonicalRouteLaneColumns source atoms rest withOffer
          {
            laneBits := tail.laneBits
            armRows := leftRow :: rightRow :: tail.armRows
            offerRows := offerRow :: tail.offerRows
          }

/-- Immutable lane facts for one logical view and one global parallel arm. -/
structure ParallelBorrowMask where
  view : Nat
  start : Nat
  stop : Nat
  lanes : List Nat
  deriving Repr, DecidableEq

def ParallelBorrowMask.bytes (row : ParallelBorrowMask) : List Nat :=
  let len := match row.lanes.getLast? with
    | none => 0
    | some lane => (lane + 8) / 8
  [row.view, row.start % 256, row.start / 256, row.stop % 256, row.stop / 256, len] ++
    (List.range len).map fun byte =>
      ((List.range 8).map fun bit => if row.lanes.contains (byte * 8 + bit) then 2 ^ bit else 0).sum

private def parallelBorrowRanges?
    (markers : List DecodedScopeMarker) (atomCount : Nat) :
    Option (List (Nat × Nat)) := do
  let ranges ← markers.mapM fun marker => do
    if marker.scope / productionScopeCapacity = 2 ∧ marker.tag % 4 = 0 then
      let splits := markers.filterMap fun next =>
        if next.scope = marker.scope && next.tag % 4 = 1 then some next.offset else none
      let exits := markers.filterMap fun next =>
        if next.scope = marker.scope && next.tag % 4 = 2 then some next.offset else none
      match splits, exits with
      | [split], [stop] =>
          if marker.offset < split ∧ split < stop ∧ stop ≤ atomCount then
            pure [(marker.offset, split), (split, stop)]
          else none
      | _, _ => none
    else pure []
  pure ranges.flatten

def parallelBorrowMasksFor
    (ranges : List (Nat × Nat)) (events : List (Nat × Nat × Nat)) :
    List ParallelBorrowMask :=
  ranges.flatMap fun (start, stop) =>
    let visible := events.filter fun event => decide (start ≤ event.2.1 ∧ event.2.1 < stop)
    (canonicalParticipants (visible.map (·.1))).map fun view => {
      view, start, stop,
      lanes := canonicalParticipants
        ((visible.filter fun event => event.1 == view).map (·.2.2)) }

private structure CanonicalRoleLaneColumns where
  residentBoundaries : List Nat
  laneBits : List Nat
  routeArmLaneRows : List (Nat × Nat)
  routeOfferLaneRows : List (Nat × Nat)

private def Choreo.canonicalRoleLaneColumns
    (choreo : Choreo) (role : Nat) : CanonicalRoleLaneColumns :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let residentRanges := canonicalResidentRanges source atoms
  let activeBits := laneBytesForLocalRange atoms (0, atoms.length)
  let routes := compileCanonicalRouteLaneColumns
    source atoms source.resolvers activeBits
  {
    residentBoundaries := canonicalResidentBoundariesFromRanges residentRanges
    laneBits := routes.laneBits
    routeArmLaneRows := routes.armRows
    routeOfferLaneRows := routes.offerRows
  }

def Choreo.canonicalRoleResidentBoundaries
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.canonicalRoleLaneColumns role).residentBoundaries

def Choreo.canonicalRoleLaneBits
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.canonicalRoleLaneColumns role).laneBits

def Choreo.canonicalRoleRouteArmLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.canonicalRoleLaneColumns role).routeArmLaneRows

def Choreo.canonicalRoleRouteOfferLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.canonicalRoleLaneColumns role).routeOfferLaneRows

private def Choreo.canonicalRetainedRoleLaneColumns
    (choreo : Choreo) (role : Nat) : CanonicalRoleLaneColumns :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let residentRanges := canonicalResidentRanges source atoms
  let activeBits := laneBytesForLocalRange atoms (0, atoms.length)
  let routes := compileCanonicalRouteLaneColumns
    source atoms (choreo.canonicalRoleRetainedResolvers role) activeBits
  {
    residentBoundaries := canonicalResidentBoundariesFromRanges residentRanges
    laneBits := routes.laneBits
    routeArmLaneRows := routes.armRows
    routeOfferLaneRows := routes.offerRows
  }

/-- The lane column contains the active/route prefix followed by the immutable
parallel-borrow masks. Derive both from source, rather than comparing the whole
production column with only its prefix. -/
def Choreo.canonicalRetainedRoleLaneBits
    (choreo : Choreo) (role : Nat) : List Nat :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let ranges := (parallelBorrowRanges? source.markers source.atoms.length).getD []
  let events := atoms.map fun atom => (role, atom.effIndex, atom.lane)
  (choreo.canonicalRetainedRoleLaneColumns role).laneBits ++
    (parallelBorrowMasksFor ranges events).flatMap ParallelBorrowMask.bytes

def Choreo.canonicalRetainedRoleRouteArmLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.canonicalRetainedRoleLaneColumns role).routeArmLaneRows

def Choreo.canonicalRetainedRoleRouteOfferLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.canonicalRetainedRoleLaneColumns role).routeOfferLaneRows

private def packedRouteConflictScope? (raw : Nat) : Option Nat :=
  if raw = packedU16Absent || raw = packedConflictReentryWithoutParent || 16384 ≤ raw then
    none
  else
    some ((raw % 8192) / 2)

private def canonicalNextRouteCommitConflict?
    (source : CanonicalProgramSource) (current : Nat) : Option Nat := do
  let scope ← packedRouteConflictScope? current
  let next := canonicalRouteScopeConflict source scope
  let _ ← packedRouteConflictScope? next
  pure next

private def canonicalRouteCommitChainFrom
    (source : CanonicalProgramSource) : Nat -> Nat -> List Nat
  | 0, _ => []
  | fuel + 1, current =>
      current :: match canonicalNextRouteCommitConflict? source current with
        | none => []
        | some next => canonicalRouteCommitChainFrom source fuel next

private def canonicalRouteCommitChain
    (source : CanonicalProgramSource) (scope arm : Nat) : List Nat :=
  (canonicalRouteCommitChainFrom
    source (source.resolvers.length + 1) (scope * 2 + arm)).reverse

/-- Checking a hypothetical visit from its enclosing route inward yields the
    same exclusion on every fixed assignment, including partial assignments. -/
theorem route_visit_exclusion_preserves_assignments
    (source : CanonicalProgramSource) (scope arm : Nat)
    (selected : Nat → Option Nat) :
    let excluded := fun row : Nat =>
      (selected (row / 2)).any fun choice => choice != row % 2
    (canonicalRouteCommitChain source scope arm).any excluded =
      (canonicalRouteCommitChainFrom source (source.resolvers.length + 1)
        (scope * 2 + arm)).any excluded := by
  simp [canonicalRouteCommitChain]

/-- A table entry records the exact source fact. Missing keys remain absent;
    absence is never interpreted as an unconditional parent. -/
private def immutableScopeMemo {α β : Type} [DecidableEq α]
    (fact : α -> β) : List α -> α -> Option β
  | [], _ => none
  | key :: rest, query =>
      if query = key then some (fact key) else immutableScopeMemo fact rest query

/-- Precomputing immutable scope facts preserves the complete source result,
including unconditional, shared and arm-specific conflicts. -/
theorem immutable_scope_memo_exact {α β : Type} [DecidableEq α]
    (fact : α -> β) (keys : List α) (query : α) :
    immutableScopeMemo fact keys query =
      if query ∈ keys then some (fact query) else none := by
  induction keys with
  | nil => simp [immutableScopeMemo]
  | cons key rest ih =>
      by_cases equal : query = key
      · simp [immutableScopeMemo, equal]
      · simp [immutableScopeMemo, equal, ih]

/-- Kind and ordinal identify the entire encoded scope domain, including sparse
    ordinals. No bound on the number of events is involved. -/
theorem scope_kind_ordinal_key_injective (left right : Nat)
    (key : (left / productionScopeCapacity, left % productionScopeCapacity) =
      (right / productionScopeCapacity, right % productionScopeCapacity)) :
    left = right := by
  have kinds := congrArg Prod.fst key
  have ordinals := congrArg Prod.snd key
  simp only [productionScopeCapacity] at kinds ordinals
  omega

private def canonicalScopeFactKeys (source : CanonicalProgramSource) : List Nat :=
  (source.markers.filter fun marker => marker.tag % 4 = 0).map (·.scope)

private def canonicalScopeFacts (source : CanonicalProgramSource) : Nat -> Option Nat :=
  immutableScopeMemo (canonicalPackedDependencyConflict source)
    (canonicalScopeFactKeys source)

/-- The cached parent fact agrees with the canonical source definition for
    every primary scope. This does not assume that a missing identity is root. -/
theorem canonical_scope_facts_bind_source_parent
    (source : CanonicalProgramSource) (scope : Nat)
    (present : scope ∈ canonicalScopeFactKeys source) :
    canonicalScopeFacts source scope =
      some (canonicalPackedDependencyConflict source scope) := by
  simp [canonicalScopeFacts, immutable_scope_memo_exact, present]

/-- The optimized emitter visits inner-to-outer and prepends each row. Its
    accumulator corresponds to writing into the allocated range backwards. -/
private def streamCanonicalRouteCommitRows
    (source : CanonicalProgramSource) : Nat -> Nat -> List Nat -> List Nat
  | 0, _, suffix => suffix
  | fuel + 1, current, suffix =>
      match canonicalNextRouteCommitConflict? source current with
      | none => current :: suffix
      | some next => streamCanonicalRouteCommitRows source fuel next (current :: suffix)

/-- A one-pass backward emitter has exactly the same rows and order as the
    canonical ancestor chain; suffix rows outside the range remain unchanged. -/
theorem canonical_route_commit_stream_preserves_suffix
    (source : CanonicalProgramSource) (fuel current : Nat) (suffix : List Nat) :
    streamCanonicalRouteCommitRows source fuel current suffix =
      (canonicalRouteCommitChainFrom source fuel current).reverse ++ suffix := by
  induction fuel generalizing current suffix with
  | zero => rfl
  | succ fuel ih =>
      cases next : canonicalNextRouteCommitConflict? source current with
      | none => simp [streamCanonicalRouteCommitRows, canonicalRouteCommitChainFrom, next]
      | some parent =>
          simp [streamCanonicalRouteCommitRows, canonicalRouteCommitChainFrom, next,
            ih, List.reverse_cons, List.append_assoc]

/-- The whole optimized route range equals the preexisting descriptor model. -/
theorem canonical_route_commit_stream_preserves_descriptor
    (source : CanonicalProgramSource) (scope arm : Nat) :
    streamCanonicalRouteCommitRows source (source.resolvers.length + 1)
      (scope * 2 + arm) [] = canonicalRouteCommitChain source scope arm := by
  simp [canonical_route_commit_stream_preserves_suffix, canonicalRouteCommitChain]

private structure CanonicalRouteCommitColumns where
  ranges : List (Nat × Nat)
  rows : List Nat

private def compileCanonicalRouteCommitColumns
    (source : CanonicalProgramSource) :
    List DecodedRouteResolver -> Nat -> CanonicalRouteCommitColumns
  | [], _ => { ranges := [], rows := [] }
  | resolver :: rest, rowStart =>
      let left := canonicalRouteCommitChain source resolver.scope 0
      let right := canonicalRouteCommitChain source resolver.scope 1
      let rightStart := rowStart + left.length
      let tail := compileCanonicalRouteCommitColumns
        source rest (rightStart + right.length)
      {
        ranges := (rowStart, left.length) ::
          (rightStart, right.length) :: tail.ranges
        rows := left ++ right ++ tail.rows
      }

private def Choreo.canonicalRoleRouteCommitColumns
    (choreo : Choreo) : CanonicalRouteCommitColumns :=
  let source := canonicalProgramSource choreo
  compileCanonicalRouteCommitColumns source source.resolvers 0

def Choreo.canonicalRoleRouteCommitRanges
    (choreo : Choreo) : List (Nat × Nat) :=
  choreo.canonicalRoleRouteCommitColumns.ranges

def Choreo.canonicalRoleRouteCommitRows
    (choreo : Choreo) : List Nat :=
  choreo.canonicalRoleRouteCommitColumns.rows

private def Choreo.canonicalRetainedRoleRouteCommitColumns
    (choreo : Choreo) (role : Nat) : CanonicalRouteCommitColumns :=
  let source := canonicalProgramSource choreo
  compileCanonicalRouteCommitColumns source (choreo.canonicalRoleRetainedResolvers role) 0

def Choreo.canonicalRetainedRoleRouteCommitRanges
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.canonicalRetainedRoleRouteCommitColumns role).ranges

def Choreo.canonicalRetainedRoleRouteCommitRows
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.canonicalRetainedRoleRouteCommitColumns role).rows

/-- Exactly the longest retained canonical ancestor chain; a role with no
retained route rows reserves no route-commit builder capacity. -/
def Choreo.canonicalRetainedRoleMaxRouteCommitCount
    (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.canonicalRetainedRoleRouteCommitRanges role).foldl
    (fun largest range => max largest range.2) 0

private def firstCanonicalEnterForScope
    (markers : List DecodedScopeMarker) (index : Nat) (marker : DecodedScopeMarker) : Bool :=
  marker.tag % 4 = 0 && !(markers.take index).any fun prior =>
    prior.scope = marker.scope && prior.tag % 4 = 0

def Choreo.canonicalRoleRollRows
    (choreo : Choreo) (role : Nat) : List DecodedRollRow :=
  let source := canonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  (List.range source.markers.length).filterMap fun index => do
    let marker ← source.markers[index]?
    if marker.scope / 8192 = 1 && firstCanonicalEnterForScope source.markers index marker then
      let stop := scopeSegmentEnd source.markers index source.atoms.length marker
      let range := canonicalLocalEventRange atoms marker.offset stop
      if 0 < range.2 then
        some {
          scope := marker.scope % 8192
          eventStart := range.1
          eventLength := range.2
        }
      else
        none
    else
      none

private def rollRowsStructurallyCoherent
    (rows : List DecodedRollRow) : Bool :=
  decide (rows.Pairwise fun left right =>
    left.scope ≠ right.scope ∧
      (left.eventStart + left.eventLength ≤ right.eventStart ∨
       right.eventStart + right.eventLength ≤ left.eventStart ∨
       (left.eventStart ≤ right.eventStart ∧
        right.eventStart + right.eventLength ≤ left.eventStart + left.eventLength) ∨
       (right.eventStart ≤ left.eventStart ∧
        left.eventStart + left.eventLength ≤ right.eventStart + right.eventLength)))

/-- Resident iteration rows have unique scope identities and the laminar range
shape required by runtime nesting. Equal projected ranges are permitted and use
the source-preorder scope ordinal as their erased nesting order. -/
def RustDescriptorImage.rollColumnsCoherent
    (image : RustDescriptorImage) : Bool :=
  match image.decodeRollRows? with
  | some rows => rollRowsStructurallyCoherent rows
  | none => false

private def validPackedScope (raw : Nat) : Bool :=
  raw = packedU16Absent ||
    (raw < 3 * productionScopeCapacity &&
      raw % productionScopeCapacity < productionScopeCapacity)

private def validPackedConflict (raw : Nat) : Bool :=
  raw = packedU16Absent ||
    raw = packedConflictReentryWithoutParent ||
    (raw < 32768 && (raw % 16384) / 2 < productionScopeCapacity)

private def validRouteArmConflict (raw : Nat) : Bool :=
  raw ≠ packedU16Absent &&
    raw ≠ packedConflictReentryWithoutParent &&
    validPackedConflict raw

private def validPackedDependencyConflict (raw : Nat) : Bool :=
  let tag := raw % 4
  let route := raw / 4
  raw < 32768 &&
    if tag < 2 then route = 0 else route < productionScopeCapacity

private def RustDescriptorImage.decodeRoleEventRow?
    (image : RustDescriptorImage) (row : Nat) : Option DecodedRoleEventRow := do
  if row < image.eventCount then pure () else none
  let offset := row * productionRoleEventStride
  let effIndex ← image.eventEffIndex? row
  let dependencyRow ← readU16LE? image.roleBytes (offset + 2)
  let conflictRow ← image.eventConflictRow? row
  let scope ← image.eventScope? row
  let flags ← image.eventFlags? row
  if effIndex < productionEventIdentityCapacity ∧
      (dependencyRow = packedU16Absent ∨ dependencyRow < image.dependencyRowCount) ∧
      (conflictRow = packedU16Absent ∨ conflictRow < image.conflictRowCount) ∧
      validPackedScope scope = true ∧
      flags < 6 then
    pure { effIndex, dependencyRow, conflictRow, scope, flags }
  else
    none

private def RustDescriptorImage.decodeRoleEventRows?
    (image : RustDescriptorImage) : Option (List DecodedRoleEventRow) :=
  (List.range image.eventCount).mapM image.decodeRoleEventRow?

/-- The resident lane byte for every local event must fit the exact logical
lane span used by the Rust decoder. Agreement with a program atom alone is not
enough when descriptor metadata is malformed. -/
def RustDescriptorImage.eventLaneColumnCoherent
    (image : RustDescriptorImage) : Bool :=
  match (List.range image.eventCount).mapM image.eventLane? with
  | some lanes => lanes.all (· < image.logicalLaneCount)
  | none => false

def RustDescriptorImage.decodeEventDependencyRows?
    (image : RustDescriptorImage) : Option (List Nat) :=
  image.decodeRoleEventRows?.map fun rows =>
    rows.map DecodedRoleEventRow.dependencyRow

private def RustDescriptorImage.decodeDependencyRow?
    (image : RustDescriptorImage) (row : Nat) : Option DecodedDependencyRow := do
  if row < image.dependencyRowCount then pure () else none
  let offset := image.roleDependencyOffset + row * productionRoleDependencyStride
  let start ← readU16LE? image.roleBytes offset
  let stop ← readU16LE? image.roleBytes (offset + 2)
  let scope ← readU16LE? image.roleBytes (offset + 4)
  let conflict ← readU16LE? image.roleBytes (offset + 6)
  if start < stop ∧
      stop < productionLocalStepCapacity ∧
      stop ≤ image.eventCount ∧
      (scope / productionScopeCapacity = 0 ∨ scope / productionScopeCapacity = 2 ∨
        (scope = packedU16Absent ∧ conflict = 0)) ∧
      validPackedDependencyConflict conflict = true then
    pure { start, stop, scope, conflict }
  else
    none

def RustDescriptorImage.decodeDependencyRows?
    (image : RustDescriptorImage) : Option (List DecodedDependencyRow) :=
  (List.range image.dependencyRowCount).mapM image.decodeDependencyRow?

private def RustDescriptorImage.conflictRow?
    (image : RustDescriptorImage) (row : Nat) : Option Nat := do
  if row < image.conflictRowCount then pure () else none
  let raw ← readU16LE? image.roleBytes
    (image.roleConflictOffset + row * productionRoleConflictStride)
  if validRouteArmConflict raw then some raw else none

private def RustDescriptorImage.routeScopeConflictRow?
    (image : RustDescriptorImage) (row : Nat) : Option Nat := do
  if row < image.routeScopeCount then pure () else none
  let raw ← readU16LE? image.roleBytes
    (image.roleRouteScopeConflictOffset + row * productionRoleConflictStride)
  if validPackedConflict raw then some raw else none

private def RustDescriptorImage.routeCommitRow?
    (image : RustDescriptorImage) (row : Nat) : Option Nat := do
  if row < image.routeCommitRowCount then pure () else none
  let raw ← readU16LE? image.roleBytes
    (image.roleRouteCommitRowOffset + row * productionRoleConflictStride)
  if validRouteArmConflict raw then some raw else none

def RustDescriptorImage.decodeRouteCommitRows?
    (image : RustDescriptorImage) : Option (List Nat) :=
  (List.range image.routeCommitRowCount).mapM image.routeCommitRow?

private def RustDescriptorImage.decodeRouteArmRow?
    (image : RustDescriptorImage) (row laneStepStart : Nat) :
    Option DecodedRouteArmRow := do
  if row < image.routeScopeCount * 2 then pure () else none
  let offset := image.roleRouteArmOffset + row * productionRoleRouteArmStride
  let eventRangeRaw ← readU32LE? image.roleBytes offset
  let laneStepEndAndChild ← readU32LE? image.roleBytes (offset + 4)
  let decoded ← decodePackedRouteArm?
    eventRangeRaw laneStepEndAndChild image.eventCount laneStepStart
  if laneStepStart + decoded.laneStepLength ≤ image.routeArmLaneStepCount ∧
      (decoded.childSlot = 65535 ∨
        (row / 2 < decoded.childSlot ∧ decoded.childSlot < image.routeScopeCount)) then
    pure {
      eventStart := decoded.eventStart
      eventLength := decoded.eventLength
      childSlot := decoded.childSlot
      laneStepStart
      laneStepLength := decoded.laneStepLength
    }
  else
    none

private def RustDescriptorImage.decodeRouteArmRowsFrom?
    (image : RustDescriptorImage) : Nat → Nat → Nat → Option (List DecodedRouteArmRow)
  | 0, _, _ => some []
  | remaining + 1, row, laneStepStart => do
      let decoded ← image.decodeRouteArmRow? row laneStepStart
      let rest ← image.decodeRouteArmRowsFrom?
        remaining (row + 1) (laneStepStart + decoded.laneStepLength)
      pure (decoded :: rest)

def RustDescriptorImage.decodeRouteArmRows?
    (image : RustDescriptorImage) : Option (List DecodedRouteArmRow) :=
  image.decodeRouteArmRowsFrom? (image.routeScopeCount * 2) 0 0

private def RustDescriptorImage.decodedRouteMembershipsAt?
    (image : RustDescriptorImage)
    (eventId : Nat) : Option (List (Nat × Nat)) := do
  let scopes ← image.decodeRouteScopeRows?
  let arms ← image.decodeRouteArmRows?
  pure ((List.range arms.length).filterMap fun rowIndex =>
    match arms[rowIndex]?, scopes[rowIndex / 2]? with
    | some row, some scope =>
        if row.eventStart ≤ eventId && eventId < row.eventStart + row.eventLength then
          some (scope, rowIndex % 2)
        else
          none
    | _, _ => none)

def RustDescriptorImage.eventConflictMembership?
    (image : RustDescriptorImage)
    (eventId : Nat) : Option (Option (Nat × Nat)) := do
  let event ← image.decodeRoleEventRow? eventId
  if event.conflictRow = packedU16Absent then
    some none
  else
    let raw ← image.conflictRow? event.conflictRow
    some (some ((raw % 16384) / 2, raw % 2))

private def packedConflictMembership? (raw : Nat) : Option (Option (Nat × Nat)) :=
  if raw = packedU16Absent || raw = packedConflictReentryWithoutParent then
    some none
  else if validRouteArmConflict raw then
    some (some ((raw % 16384) / 2, raw % 2))
  else
    none

def RustDescriptorImage.routeParentMembership?
    (image : RustDescriptorImage) (scope : Nat) : Option (Option (Nat × Nat)) := do
  let scopes ← image.decodeRouteScopeRows?
  let slot ← (List.range scopes.length).find? fun index =>
    scopes[index]? = some scope
  let raw ← image.routeScopeConflictRow? slot
  packedConflictMembership? raw

/-- Every passive route child must name a distinct later scope whose recorded
parent authority is exactly the route row and arm that owns the child pointer.
This is the byte-level counterpart of
`RoleLaneImage::passive_arm_child_ordinal_by_slot`; accepting less here would
make the Lean checker accept descriptor images rejected by the Rust runtime. -/
def RustDescriptorImage.passiveChildColumnsCoherent
    (image : RustDescriptorImage) : Bool :=
  match image.decodeRouteScopeRows?, image.decodeRouteArmRows? with
  | some scopes, some arms =>
      (List.range arms.length).all fun rowIndex =>
        match arms[rowIndex]?, scopes[rowIndex / 2]? with
        | some row, some parentScope =>
            if row.childSlot = packedU16Absent then
              true
            else
              match scopes[row.childSlot]?,
                  image.routeScopeConflictRow? row.childSlot with
              | some childScope, some childConflict =>
                  childScope != parentScope &&
                    packedConflictMembership? childConflict =
                      some (some (parentScope, rowIndex % 2))
              | _, _ => false
        | _, _ => false
  | _, _ => false

private def RustDescriptorImage.routeCommitChainMatches
    (image : RustDescriptorImage) : List Nat -> (Nat × Nat) -> Bool
  | [], _ => false
  | current :: rest, expected =>
      match packedConflictMembership? current with
      | some (some membership) =>
          membership = expected &&
            match image.routeParentMembership? membership.1, rest with
            | some none, [] => true
            | some (some parent), _ :: _ =>
                image.routeCommitChainMatches rest parent
            | _, _ => false
      | _ => false

private def RustDescriptorImage.routeScopeIsAncestorOrSelf
    (image : RustDescriptorImage) (ancestor descendant : Nat) : Nat → Bool
  | 0 => ancestor = descendant
  | fuel + 1 =>
      if ancestor = descendant then
        true
      else
        match image.routeParentMembership? descendant with
        | some (some (parent, _)) =>
            image.routeScopeIsAncestorOrSelf ancestor parent fuel
        | some none | none => false

/-- The event conflict column and route-arm range column must identify the same
innermost route membership for every resident event. The exact conflict key is
the operation authority; every containing route range must be that scope or an
ancestor recovered from the route-parent column. No range-length heuristic may
silently override the exact key. -/
def RustDescriptorImage.routeArmColumnsCoherent
    (image : RustDescriptorImage) : Bool :=
  (List.range image.eventCount).all fun eventId =>
    match image.eventConflictMembership? eventId,
        image.decodedRouteMembershipsAt? eventId with
    | some none, some memberships => memberships.isEmpty
    | some (some membership), some memberships =>
        memberships.contains membership &&
        memberships.all fun candidate =>
          image.routeScopeIsAncestorOrSelf
            candidate.1 membership.1 (image.routeScopeCount + 1)
    | _, _ => false

def RustDescriptorImage.decodeResidentBoundaries?
    (image : RustDescriptorImage) : Option (List Nat) :=
  (List.range image.residentBoundaryCount).mapM fun row =>
    readU16LE? image.roleBytes
      (image.roleResidentBoundaryOffset + row * productionRoleU16Stride)

def RustDescriptorImage.decodeLaneBits?
    (image : RustDescriptorImage) : Option (List Nat) :=
  (List.range image.laneBitCount).mapM fun row =>
    readByte? image.roleBytes (image.roleLaneBitOffset + row)

private def laneBitPresent (bytes : List Nat) (lane : Nat) : Bool :=
  match bytes[lane / 8]? with
  | none => false
  | some byte => (byte / (2 ^ (lane % 8))) % 2 == 1

private def activeLanesFromBytes (bytes : List Nat) : List Nat :=
  (List.range (bytes.length * 8)).filter (laneBitPresent bytes)

/-- The active bitmap is the sole authority for active-lane count, first lane,
and the exact logical span. Empty and trailing-zero aliases are rejected, so
metadata cannot independently resize endpoint storage. -/
def RustDescriptorImage.activeLaneMetadataCoherent
    (image : RustDescriptorImage) : Bool :=
  match image.decodeLaneBits? with
  | none => false
  | some laneBits =>
      let activeBytes :=
        (laneBits.drop image.activeLaneStart).take image.activeLaneLength
      let activeLanes := activeLanesFromBytes activeBytes
      let expectedLogical := match activeLanes.getLast? with
        | none => 1
        | some lane => lane + 1
      let expectedFirst := match activeLanes.head? with
        | none => packedU16Absent
        | some lane => lane
      let expectedByteLength :=
        if activeLanes.isEmpty then 0 else (expectedLogical + 7) / 8
      decide (
        image.activeLaneStart = 0 ∧
        image.activeLaneStart + image.activeLaneLength ≤ laneBits.length ∧
        image.activeLaneLength = expectedByteLength ∧
        image.activeLaneCount = activeLanes.length ∧
        image.firstActiveLane = expectedFirst ∧
        image.logicalLaneCount = expectedLogical ∧
        image.endpointLaneSlotCount = expectedLogical)

private def residentBoundariesValid
    (eventCount : Nat) (boundaries : List Nat) : Bool :=
  if boundaries.isEmpty then true
  else decide (
    2 ≤ boundaries.length ∧
    boundaries.head? = some 0 ∧
    boundaries.getLast? = some eventCount ∧
    boundaries.Pairwise (· < ·))

private def RustDescriptorImage.decodeLaneRangeAt?
    (image : RustDescriptorImage)
    (offset row count capacity : Nat)
    (nonempty : Bool) : Option (Nat × Nat) := do
  if row < count then pure () else none
  let raw ← readU32LE? image.roleBytes
    (offset + row * productionRoleLaneRangeStride)
  let (start, length) ← decodePackedLaneRange? raw capacity
  if (length = 0 → start = 0) ∧ (!nonempty || 0 < length) then
    some (start, length)
  else
    none

def RustDescriptorImage.decodeRouteArmLaneRows?
    (image : RustDescriptorImage) : Option (List (Nat × Nat)) :=
  (List.range (image.routeScopeCount * 2)).mapM fun row =>
    image.decodeLaneRangeAt? image.roleRouteArmLaneRowOffset row
      (image.routeScopeCount * 2) image.laneBitCount false

def RustDescriptorImage.decodeRouteOfferLaneRows?
    (image : RustDescriptorImage) : Option (List (Nat × Nat)) :=
  (List.range image.routeScopeCount).mapM fun row =>
    image.decodeLaneRangeAt? image.roleRouteOfferLaneRowOffset row
      image.routeScopeCount image.laneBitCount false

def RustDescriptorImage.decodeRouteCommitRanges?
    (image : RustDescriptorImage) : Option (List (Nat × Nat)) :=
  (List.range (image.routeScopeCount * 2)).mapM fun row =>
    image.decodeLaneRangeAt? image.roleRouteCommitRangeOffset row
      (image.routeScopeCount * 2) image.routeCommitRowCount true

/-- Every route-commit range is the exact ancestor-first chain consumed by the
Rust runtime: reversing the bytes starts at the selected route arm, follows the
single parent column, and ends exactly at a root. Truncation, duplication,
foreign arms, and rows before the root are rejected. -/
def RustDescriptorImage.routeCommitColumnsCoherent
    (image : RustDescriptorImage) : Bool :=
  match image.decodeRouteScopeRows?, image.decodeRouteCommitRanges?,
      image.decodeRouteCommitRows? with
  | some scopes, some ranges, some rows =>
      (List.range ranges.length).all fun rowIndex =>
        match scopes[rowIndex / 2]?, ranges[rowIndex]? with
        | some scope, some (start, length) =>
            image.routeCommitChainMatches
              ((rows.drop start).take length).reverse
              (scope, rowIndex % 2)
        | _, _ => false
  | _, _, _ => false

-- A peer binding after a join can retain a route with empty local arms.
-- Its guard chain still terminates at an absent parent.
private def emptyRouteCommitContextColumns (parent : Nat) : RustDescriptorImage := {
  roleCount := 4
  role := 3
  logicalLaneCount := 1
  activeLaneCount := 0
  endpointLaneSlotCount := 1
  maxRouteCommitCount := 1
  firstActiveLane := 65535
  activeLaneStart := 0
  activeLaneLength := 0
  atomCount := 0
  routeResolverCount := 0
  routeParticipantCount := 0
  scopeMarkerCount := 0
  eventCount := 0
  dependencyRowCount := 0
  conflictRowCount := 0
  routeScopeCount := 1
  residentBoundaryCount := 0
  laneBitCount := 0
  routeArmLaneStepCount := 0
  routeCommitRowCount := 2
  rollScopeCount := 0
  rollEntryViewCount := 0
  ownedReceiptCount := 0
  programColumnBytes := []
  programBytes := []
  roleBytes :=
    [0, 0] ++ [parent % 256, parent / 256] ++ -- route identity and parent
    [0, 0, 0, 0, 255, 255, 0, 0] ++        -- empty left arm
    [0, 0, 0, 0, 255, 255, 0, 0] ++        -- empty right arm
    List.replicate 12 0 ++                  -- arm-lane and offer-lane rows
    [1, 0, 0, 0, 1, 0, 1, 0] ++           -- commit ranges (0,1), (1,1)
    [0, 0, 1, 0]                           -- singleton left/right chains
}

private theorem empty_route_context_keeps_rooted_commit_chains :
    (emptyRouteCommitContextColumns 65535).decodeRouteArmRows?.isSome = true ∧
    (emptyRouteCommitContextColumns 65535).routeCommitColumnsCoherent = true := by
  decide

private theorem empty_route_context_rejects_self_parent_commit_chains :
    (emptyRouteCommitContextColumns 0).routeCommitColumnsCoherent = false ∧
    (emptyRouteCommitContextColumns 1).routeCommitColumnsCoherent = false := by
  decide

def RustDescriptorImage.routeCommitCapacityExact
    (image : RustDescriptorImage) : Bool :=
  match image.decodeRouteCommitRanges? with
  | none => false
  | some [] =>
      image.routeCommitRowCount = 0 && image.maxRouteCommitCount = 0
  | some ranges@(_ :: _) =>
      decide (image.maxRouteCommitCount =
        ranges.foldl (fun largest range => max largest range.2) 0)

/-- Empty route authority has one representation: no rows and no retained
builder capacity. This matches the production constructor and prevents metadata
from reserving runtime state for a route that does not exist. -/
theorem route_commit_capacity_empty_is_exact
    {image : RustDescriptorImage}
    (decoded : image.decodeRouteCommitRanges? = some [])
    (accepted : image.routeCommitCapacityExact = true) :
    image.routeCommitRowCount = 0 ∧ image.maxRouteCommitCount = 0 := by
  simp [RustDescriptorImage.routeCommitCapacityExact, decoded] at accepted
  exact accepted

private def rangePartitionFrom
    (expected capacity : Nat) : List (Nat × Nat) -> Bool
  | [] => expected = capacity
  | (start, length) :: rest =>
      start = expected && rangePartitionFrom (start + length) capacity rest

private def RustDescriptorImage.decodeRouteArmLaneStep?
    (image : RustDescriptorImage) (row : Nat) : Option DecodedRouteArmLaneStep := do
  if row < image.routeArmLaneStepCount then pure () else none
  let offset := image.roleRouteArmLaneStepOffset +
    row * productionRoleRouteArmLaneStepStride
  let lane ← readByte? image.roleBytes offset
  let firstStep ← readU16LE? image.roleBytes (offset + 1)
  let lastStep ← readU16LE? image.roleBytes (offset + 3)
  if lane < image.logicalLaneCount ∧
      firstStep ≤ lastStep ∧
      lastStep < image.eventCount then
    pure { lane, firstStep, lastStep }
  else
    none

def RustDescriptorImage.decodeRouteArmLaneSteps?
    (image : RustDescriptorImage) : Option (List DecodedRouteArmLaneStep) :=
  (List.range image.routeArmLaneStepCount).mapM image.decodeRouteArmLaneStep?

private def laneBitmapBytes
    (laneBits : List Nat) (row : Nat × Nat) : List Nat :=
  (laneBits.drop row.1).take row.2

private def laneBitmapRowCanonical
    (laneBits activeBytes activeLanes : List Nat)
    (row : Nat × Nat) : Bool :=
  let rowBytes := laneBitmapBytes laneBits row
  if row.2 = 0 then
    decide (row.1 = 0)
  else
    decide (
      row.1 + row.2 ≤ laneBits.length ∧
      row.2 ≤ activeBytes.length ∧
      rowBytes.getLast? ≠ some 0) &&
    (activeLanesFromBytes rowBytes).all activeLanes.contains

private def laneBitmapMatchesStepLanes
    (logicalLaneCount : Nat)
    (laneBits : List Nat)
    (row : Nat × Nat)
    (steps : List DecodedRouteArmLaneStep) : Bool :=
  let rowBytes := laneBitmapBytes laneBits row
  let stepLanes := steps.map DecodedRouteArmLaneStep.lane
  (List.range logicalLaneCount).all fun lane =>
    laneBitPresent rowBytes lane == stepLanes.contains lane

private def routeArmEventIndices (arm : DecodedRouteArmRow) : List Nat :=
  (List.range arm.eventLength).map (arm.eventStart + ·)

private def routeArmLaneEventIndices
    (eventLanes : List Nat)
    (arm : DecodedRouteArmRow)
    (lane : Nat) : List Nat :=
  (routeArmEventIndices arm).filter fun eventId => eventLanes[eventId]? = some lane

private def routeArmLaneStepExact
    (eventLanes : List Nat)
    (arm : DecodedRouteArmRow)
    (step : DecodedRouteArmLaneStep) : Bool :=
  let indices := routeArmLaneEventIndices eventLanes arm step.lane
  indices.head? = some step.firstStep && indices.getLast? = some step.lastStep

private def routeArmLaneRelationsExactFor
    (eventLanes : List Nat)
    (steps : List DecodedRouteArmLaneStep)
    (arm : DecodedRouteArmRow) : Bool :=
  let armSteps := (steps.drop arm.laneStepStart).take arm.laneStepLength
  let stepLanes := armSteps.map DecodedRouteArmLaneStep.lane
  decide stepLanes.Nodup &&
    armSteps.all (routeArmLaneStepExact eventLanes arm) &&
      (routeArmEventIndices arm).all fun eventId =>
        match eventLanes[eventId]? with
        | some lane => stepLanes.contains lane
        | none => false

/-- Every lane relation names the exact first and last event of that lane in
its own arm, and every arm event is covered by one unique relation. -/
def RustDescriptorImage.routeArmLaneRelationsExact
    (image : RustDescriptorImage) : Bool :=
  match (List.range image.eventCount).mapM image.eventLane?,
      image.decodeRouteArmRows?, image.decodeRouteArmLaneSteps? with
  | some eventLanes, some arms, some steps =>
      rangePartitionFrom 0 image.routeArmLaneStepCount
          (arms.map fun arm => (arm.laneStepStart, arm.laneStepLength)) &&
        arms.all (routeArmLaneRelationsExactFor eventLanes steps)
  | _, _, _ => false

private def armLaneColumnsCoherent
    (logicalLaneCount : Nat)
    (laneBits activeBytes activeLanes : List Nat)
    (steps : List DecodedRouteArmLaneStep) :
    List (Nat × Nat) → List DecodedRouteArmRow → Bool
  | [], [] => true
  | row :: rows, arm :: arms =>
      laneBitmapRowCanonical laneBits activeBytes activeLanes row &&
      laneBitmapMatchesStepLanes logicalLaneCount laneBits row
        ((steps.drop arm.laneStepStart).take arm.laneStepLength) &&
      armLaneColumnsCoherent logicalLaneCount laneBits activeBytes activeLanes
        steps rows arms
  | _, _ => false

private def laneBitmapUnionExact
    (logicalLaneCount : Nat)
    (laneBits : List Nat)
    (left right offer : Nat × Nat) : Bool :=
  let leftBytes := laneBitmapBytes laneBits left
  let rightBytes := laneBitmapBytes laneBits right
  let offerBytes := laneBitmapBytes laneBits offer
  (List.range logicalLaneCount).all fun lane =>
    laneBitPresent offerBytes lane ==
      (laneBitPresent leftBytes lane || laneBitPresent rightBytes lane)

private def offerLaneColumnsCoherent
    (logicalLaneCount : Nat)
    (laneBits activeBytes activeLanes : List Nat) :
    List (Nat × Nat) → List (Nat × Nat) → Bool
  | left :: right :: armRows, offer :: offers =>
      laneBitmapRowCanonical laneBits activeBytes activeLanes offer &&
      laneBitmapUnionExact logicalLaneCount laneBits left right offer &&
      offerLaneColumnsCoherent logicalLaneCount laneBits activeBytes activeLanes
        armRows offers
  | [], [] => true
  | _, _ => false

private def optionalRangePartitionFrom
    (expected capacity : Nat) : List (Nat × Nat) → Bool
  | [] => expected = capacity
  | (start, length) :: rest =>
      if length = 0 then
        start = 0 && optionalRangePartitionFrom expected capacity rest
      else
        start = expected &&
          optionalRangePartitionFrom (start + length) capacity rest

private def routeLaneRowsInEmissionOrder :
    List (Nat × Nat) → List (Nat × Nat) → Option (List (Nat × Nat))
  | left :: right :: armRows, offer :: offers => do
      let rest ← routeLaneRowsInEmissionOrder armRows offers
      pure (left :: right :: offer :: rest)
  | [], [] => some []
  | _, _ => none

def RustDescriptorImage.parallelBorrowMasks?
    (image : RustDescriptorImage) : Option (List ParallelBorrowMask) := do
  let markers ← image.decodeScopeMarkers?
  let ranges ← parallelBorrowRanges? markers image.atomCount
  let events ← (List.range image.eventCount).mapM fun row => do
    let view ← image.eventView? row
    let eff ← image.eventEffIndex? row
    let lane ← image.eventLane? row
    pure (view, eff, lane)
  pure (parallelBorrowMasksFor ranges events)

def RustDescriptorImage.parallelMaskStart?
    (image : RustDescriptorImage) : Option Nat := do
  let arms ← image.decodeRouteArmLaneRows?
  let offers ← image.decodeRouteOfferLaneRows?
  let rows ← routeLaneRowsInEmissionOrder arms offers
  let start := image.activeLaneStart + image.activeLaneLength
  let stop := rows.foldl (fun cursor row => if row.2 = 0 then cursor else row.1 + row.2) start
  if optionalRangePartitionFrom start stop rows then pure stop else none

/-- Reconstruct the complete suffix from source markers and actual local rows.
No observed bitmap is used to establish its own membership or completeness. -/
def RustDescriptorImage.parallelBorrowMasksExact (image : RustDescriptorImage) : Bool :=
  match image.decodeLaneBits?, image.parallelMaskStart?, image.parallelBorrowMasks? with
  | some bits, some start, some rows =>
      start ≤ bits.length && bits.drop start == rows.flatMap ParallelBorrowMask.bytes
  | _, _, _ => false

def RustDescriptorImage.checkedParallelBorrowMaskAt?
    (image : RustDescriptorImage) (offset : Nat) : Option ParallelBorrowMask := do
  if image.parallelBorrowMasksExact then pure () else none
  let start ← image.parallelMaskStart?
  let rows ← image.parallelBorrowMasks?
  let positioned := rows.foldl (fun (acc, cursor) row =>
    (acc ++ [(cursor, row)], cursor + row.bytes.length)) ([], start)
  (positioned.1.find? fun row => row.1 == offset).map (·.2)

private def RustDescriptorImage.residentEventLanesMatchActive
    (image : RustDescriptorImage) : Bool :=
  image.eventLaneColumnCoherent &&
  match image.decodeLaneBits?,
      (List.range image.eventCount).mapM image.eventLane? with
  | some laneBits, some eventLanes =>
      let activeBytes :=
        (laneBits.drop image.activeLaneStart).take image.activeLaneLength
      (List.range image.logicalLaneCount).all fun lane =>
        laneBitPresent activeBytes lane == eventLanes.contains lane
  | _, _ => false

/-- Every lane column carries one exact fact. Active lanes own the prefix;
route rows follow in `(left, right, union)` order; arm bitmaps equal their
lane-step lanes; parallel masks own the exact reconstructed suffix; and no
bitmap or lane-step bytes remain unowned. -/
def RustDescriptorImage.laneColumnsCoherent
    (image : RustDescriptorImage) : Bool :=
  image.activeLaneMetadataCoherent &&
  image.residentEventLanesMatchActive &&
  image.routeArmLaneRelationsExact &&
  match image.decodeLaneBits?, image.decodeRouteArmLaneRows?,
      image.decodeRouteOfferLaneRows?, image.decodeRouteArmRows?,
      image.decodeRouteArmLaneSteps? with
  | some laneBits, some armRows, some offerRows, some arms, some steps =>
      let activeBytes :=
        (laneBits.drop image.activeLaneStart).take image.activeLaneLength
      let activeLanes := activeLanesFromBytes activeBytes
      match routeLaneRowsInEmissionOrder armRows offerRows with
      | some emittedRows =>
          optionalRangePartitionFrom
            (image.activeLaneStart + image.activeLaneLength)
            (emittedRows.foldl (fun cursor row => if row.2 = 0 then cursor else row.1 + row.2)
              (image.activeLaneStart + image.activeLaneLength)) emittedRows &&
          armLaneColumnsCoherent image.logicalLaneCount laneBits activeBytes
            activeLanes steps armRows arms &&
          offerLaneColumnsCoherent image.logicalLaneCount laneBits activeBytes
            activeLanes armRows offerRows && image.parallelBorrowMasksExact
      | none => false
  | _, _, _, _, _ => false

theorem lane_columns_coherent_binds_active_lane_metadata
    {image : RustDescriptorImage}
    (accepted : image.laneColumnsCoherent = true) :
    image.activeLaneMetadataCoherent = true := by
  unfold RustDescriptorImage.laneColumnsCoherent at accepted
  simp only [Bool.and_eq_true] at accepted
  exact accepted.1.1.1

theorem lane_columns_coherent_binds_event_lane_column
    {image : RustDescriptorImage}
    (accepted : image.laneColumnsCoherent = true) :
    image.eventLaneColumnCoherent = true := by
  unfold RustDescriptorImage.laneColumnsCoherent at accepted
  simp only [Bool.and_eq_true] at accepted
  have eventLanes := accepted.1.1.2
  unfold RustDescriptorImage.residentEventLanesMatchActive at eventLanes
  simp only [Bool.and_eq_true] at eventLanes
  exact eventLanes.1

theorem lane_columns_coherent_binds_exact_route_arm_lane_relations
    {image : RustDescriptorImage}
    (accepted : image.laneColumnsCoherent = true) :
    image.routeArmLaneRelationsExact = true := by
  unfold RustDescriptorImage.laneColumnsCoherent at accepted
  simp only [Bool.and_eq_true] at accepted
  exact accepted.1.2

def RustDescriptorImage.routeIndexCoherent (image : RustDescriptorImage) : Bool :=
  match image.decodeRouteScopeRows? with
  | none => false
  | some routes =>
      routes.all (· < 8192) &&
      (List.range routes.length).all (fun slot =>
        match routes[slot]? with
        | none => false
        | some raw =>
            readU16LE? image.roleBytes
              (image.roleRouteIndexOffset + raw * productionRoleU16Stride) == some slot) &&
      (List.range image.roleRouteIndexLen).all (fun raw =>
        match readU16LE? image.roleBytes
            (image.roleRouteIndexOffset + raw * productionRoleU16Stride) with
        | some 65535 => true
        | some slot => routes[slot]? == some raw
        | none => false)

/-- Recover binary source intervals directly from decoded markers. Alternative
route arms and independent parallel arms both remove strict source order;
repetition scopes do not separate positions within one unfolding. -/
private def offerSourceBinaryRegions?
    (markers : List DecodedScopeMarker) (atomCount : Nat) :
    Option (List ParallelRegion) := do
  let rows : List (List ParallelRegion) ← (List.range markers.length).mapM fun index => do
    let marker ← markers[index]?
    if !(firstCanonicalEnterForScope markers index marker) then
      pure []
    else if marker.scope / productionScopeCapacity = 0 then
      let (left, right) ← routeArmRanges? markers marker.scope
      if left.1 < left.2 ∧ left.2 = right.1 ∧ right.1 < right.2 ∧
          right.2 ≤ atomCount then
        pure [{ start := left.1, split := right.1, stop := right.2 }]
      else none
    else if marker.scope / productionScopeCapacity = 2 then
      let enters := markers.filterMap fun candidate =>
        if candidate.scope = marker.scope && candidate.tag % 4 = 0 then
          some candidate.offset else none
      let splits := markers.filterMap fun candidate =>
        if candidate.scope = marker.scope && candidate.tag % 4 = 1 then
          some candidate.offset else none
      let exits := markers.filterMap fun candidate =>
        if candidate.scope = marker.scope && candidate.tag % 4 = 2 then
          some candidate.offset else none
      match enters, splits, exits with
      | [start], [split], [stop] =>
          if start < split ∧ split < stop ∧ stop ≤ atomCount then
            pure [{ start, split, stop }]
          else none
      | _, _, _ => none
    else pure []
  pure rows.flatten

private def offerSourcePrecedes
    (regions : List ParallelRegion) (before after : Nat) : Bool :=
  decide (before < after) && !(regions.any fun region =>
    decide (region.start ≤ before ∧ before < region.split ∧
      region.split ≤ after ∧ after < region.stop))

/-- Co-resident send and receive facets of one global effect retain separate
local rows, but equal effect identities are never strict source predecessors. -/
theorem offer_source_predecessor_is_strict_at_equal_effects
    (regions : List ParallelRegion) (effect : Nat) :
    offerSourcePrecedes regions effect effect = false := by
  simp [offerSourcePrecedes]

private structure OfferTopologyEvent where
  effect : Nat
  view : Nat
  lane : Nat
  receive : Bool

private def RustDescriptorImage.decodeOfferTopologyEvents?
    (image : RustDescriptorImage) : Option (List OfferTopologyEvent) :=
  (List.range image.eventCount).mapM fun step => do
    let event ← image.decodeRoleEventRow? step
    let atom ← image.eventAtom? step
    let view ← image.eventView? step
    let lane ← image.eventLane? step
    if lane = atom.lane ∧ lane < image.logicalLaneCount then
      pure {
        effect := event.effIndex
        view
        lane
        receive := event.flags / 2 == 2
      }
    else none

private def firstOfferArmOperation
    (events : List OfferTopologyEvent) (arm : DecodedRouteArmRow)
    (receive : Bool) : Nat :=
  let positions := (List.range arm.eventLength).map (arm.eventStart + ·)
  ((positions.find? fun step =>
    match events[step]? with
    | some event => event.receive == receive
    | none => false).getD packedU16Absent)

/-- Brute-force all earlier local rows. This deliberately does not follow the
Rust compiler's predecessor links or assume their structured-source chain law. -/
private def greatestOfferViewPredecessor
    (events : List OfferTopologyEvent) (regions : List ParallelRegion)
    (step : Nat) (event : OfferTopologyEvent) : Nat :=
  let predecessors := (List.range step).filter fun prior =>
    match events[prior]? with
    | some previous => previous.view == event.view &&
        offerSourcePrecedes regions previous.effect event.effect
    | none => false
  predecessors.getLast?.getD packedU16Absent

private def offerViewLaneStepKey (event : OfferTopologyEvent) (step : Nat) : Nat :=
  event.view * 16777216 + event.lane * 65536 + step

private def RustDescriptorImage.roleOfferTopologyCheck?
    (image : RustDescriptorImage) : Option Bool := do
  let markers ← image.decodeScopeMarkers?
  let regions ← offerSourceBinaryRegions? markers image.atomCount
  let events ← image.decodeOfferTopologyEvents?
  let arms ← image.decodeRouteArmRows?
  let firstOperations ← (List.range (image.routeScopeCount * 2)).mapM fun arm => do
    let offset := image.roleRouteEntryStepOffset + arm * 4
    let receive ← readU16LE? image.roleBytes offset
    let outbound ← readU16LE? image.roleBytes (offset + productionRoleU16Stride)
    pure (receive, outbound)
  let index ← (List.range image.eventCount).mapM fun slot =>
    readU16LE? image.roleBytes
      (image.roleViewLaneIndexOffset + slot * productionRoleU16Stride)
  let keys ← index.mapM fun step => do
    let event ← events[step]?
    pure (offerViewLaneStepKey event step)
  let predecessors ← (List.range image.eventCount).mapM fun step =>
    readU16LE? image.roleBytes
      (image.roleViewPredecessorOffset + step * productionRoleU16Stride)
  pure (
    (List.range arms.length).all (fun slot =>
      match arms[slot]?, firstOperations[slot]? with
      | some arm, some (receive, outbound) =>
          receive == firstOfferArmOperation events arm true &&
          outbound == firstOfferArmOperation events arm false
      | _, _ => false) &&
    decide index.Nodup &&
    (List.range image.eventCount).all index.contains &&
    decide (keys.Pairwise (· < ·)) &&
    (List.range image.eventCount).all fun step =>
      match events[step]?, predecessors[step]? with
      | some event, some predecessor =>
          predecessor == greatestOfferViewPredecessor events regions step event
      | _, _ => false)

private structure OfferAlternativeRoute where
  scope : Nat
  start : Nat
  split : Nat
  stop : Nat

private structure OfferAlternativeFork where
  route : OfferAlternativeRoute
  previous : Nat

private def offerAlternativeRoutes?
    (markers : List DecodedScopeMarker) (atomCount : Nat) :
    Option (List OfferAlternativeRoute) := do
  let rows : List (List OfferAlternativeRoute) ←
    (List.range markers.length).mapM fun index => do
      let marker ← markers[index]?
      if firstCanonicalEnterForScope markers index marker &&
          marker.scope / productionScopeCapacity == 0 then
        let (left, right) ← routeArmRanges? markers marker.scope
        if left.1 < left.2 ∧ left.2 = right.1 ∧ right.1 < right.2 ∧
            right.2 ≤ atomCount then
          pure [{ scope := marker.scope, start := left.1, split := right.1, stop := right.2 }]
        else none
      else pure []
  pure rows.flatten

private def sameOfferViewLane (left right : OfferTopologyEvent) : Bool :=
  left.view == right.view && left.lane == right.lane

/-- A link locates the first row on a nested path. Causal admission is
checked for each visited row, including descendants of an unavailable row. -/
private def expectedOfferAlternativeFork
    (events : List OfferTopologyEvent)
    (routes : List OfferAlternativeRoute) (step : Nat)
    (event : OfferTopologyEvent) : Option OfferAlternativeFork := do
  let previous ← ((events.take step).zipIdx.reverse).find? fun entry =>
    sameOfferViewLane entry.1 event
  let route ← resolveUnique? (routes.filter fun route =>
    decide (route.start ≤ previous.1.effect ∧ previous.1.effect < route.split ∧
      route.split ≤ event.effect ∧ event.effect < route.stop))
  pure { route, previous := previous.2 }

/-- Search source-derived records in increasing row order. Outer links use
the target's previous left witness, not the target in the route's right arm. -/
private def expectedOfferAlternativeTarget
    (events : List OfferTopologyEvent) (forks : List (Option OfferAlternativeFork))
    (after witness : Nat) : Nat :=
  match events[witness]? with
  | none => packedU16Absent
  | some left =>
      ((List.range events.length).find? fun target =>
        decide (after < target) &&
        match events[target]?, forks[target]? with
        | some right, some (some fork) =>
            sameOfferViewLane left right &&
            decide (fork.route.start ≤ left.effect ∧ left.effect < fork.route.split)
        | _, _ => false).getD packedU16Absent

private def offerAlternativeColumnsExact
    (events : List OfferTopologyEvent)
    (routes : List OfferAlternativeRoute) (scopes heads forkSlots outer : List Nat) : Bool :=
  let forks := events.zipIdx.map fun (event, step) =>
    expectedOfferAlternativeFork events routes step event
  decide scopes.Nodup &&
  heads.length == events.length && forkSlots.length == events.length &&
  outer.length == events.length &&
  (List.range events.length).all fun step =>
    heads[step]? == some (expectedOfferAlternativeTarget events forks step step) &&
    match forks[step]?, forkSlots[step]?, outer[step]? with
    | some none, some slot, some next => slot == packedU16Absent && next == packedU16Absent
    | some (some fork), some slot, some next =>
        scopes[slot]? == some fork.route.scope &&
        next == expectedOfferAlternativeTarget events forks step fork.previous
    | _, _, _ => false

private def RustDescriptorImage.roleOfferAlternativesCheck?
    (image : RustDescriptorImage) : Option Bool := do
  let markers ← image.decodeScopeMarkers?
  let routes ← offerAlternativeRoutes? markers image.atomCount
  let events ← image.decodeOfferTopologyEvents?
  let scopes ← image.decodeRouteScopeRows?
  let readColumn := fun (offset : Nat) =>
    (List.range image.eventCount).mapM fun step =>
      readU16LE? image.roleBytes (offset + step * productionRoleU16Stride)
  let heads ← readColumn image.roleOfferAlternativeHeadOffset
  let forkSlots ← readColumn image.roleOfferAlternativeScopeOffset
  let outer ← readColumn image.roleOfferAlternativeOuterOffset
  pure (offerAlternativeColumnsExact events routes scopes heads forkSlots outer)

private def nestedRightOfferAlternativeColumns (heads forkSlots outer : List Nat) : Bool :=
  let events : List OfferTopologyEvent :=
    [{ effect := 0, view := 0, lane := 0, receive := true },
     { effect := 1, view := 0, lane := 0, receive := true },
     { effect := 2, view := 0, lane := 0, receive := true }]
  let routes : List OfferAlternativeRoute :=
    [{ scope := 0, start := 0, split := 1, stop := 3 },
     { scope := 1, start := 1, split := 2, stop := 3 }]
  offerAlternativeColumnsExact events routes [0, 1] heads forkSlots outer

/-- Omitting a head, changing a fork identity, or linking into a right-arm
descendant must fail even if the remaining targets stay in source order. -/
private theorem nested_right_offer_alternative_source_controls :
    nestedRightOfferAlternativeColumns [1, 2, 65535] [65535, 0, 1]
      [65535, 65535, 65535] = true ∧
    nestedRightOfferAlternativeColumns [65535, 2, 65535] [65535, 0, 1]
      [65535, 65535, 65535] = false ∧
    nestedRightOfferAlternativeColumns [1, 2, 65535] [65535, 1, 1]
      [65535, 65535, 65535] = false ∧
    nestedRightOfferAlternativeColumns [1, 2, 65535] [65535, 0, 1]
      [65535, 2, 65535] = false := by
  decide

/-- In A | ((B; reply) | C), the reply shares A and C's lane. B is on
another lane. The reply needs B, while C is an independent branch entry.
The lane's links must reach C through the reply. -/
private theorem nested_offer_link_crosses_a_blocked_reply :
    let reply : OfferTopologyEvent := { effect := 2, view := 0, lane := 0, receive := false }
    let c : OfferTopologyEvent := { effect := 3, view := 0, lane := 0, receive := true }
    let events : List OfferTopologyEvent :=
      [{ effect := 0, view := 0, lane := 0, receive := true },
       { effect := 1, view := 0, lane := 1, receive := true }, reply, c]
    let routes : List OfferAlternativeRoute :=
      [{ scope := 0, start := 0, split := 1, stop := 4 },
       { scope := 1, start := 1, split := 3, stop := 4 }]
    let regions : List ParallelRegion :=
      [{ start := 0, split := 1, stop := 4 }, { start := 1, split := 3, stop := 4 }]
    greatestOfferViewPredecessor events regions 2 reply = 1 ∧
      greatestOfferViewPredecessor events regions 3 c = packedU16Absent ∧
      offerAlternativeColumnsExact events routes [0, 1] [2, 65535, 3, 65535]
        [65535, 65535, 0, 1] [65535, 65535, 65535, 65535] = true := by decide

private def RustDescriptorImage.roleRollOfferHeadsCheck?
    (image : RustDescriptorImage) : Option Bool := do
  let markers ← image.decodeScopeMarkers?
  let events ← image.decodeOfferTopologyEvents?
  let index ← (List.range image.eventCount).mapM fun slot =>
    readU16LE? image.roleBytes
      (image.roleViewLaneIndexOffset + slot * productionRoleU16Stride)
  let indexed ← index.mapM fun step => events[step]?
  -- Search all source repetition scopes, independently of Rust's cached
  -- innermost scope and reverse-pass head links.
  let heads := (List.range indexed.length).map fun slot =>
    match indexed[slot]? with
    | none => false
    | some current =>
      let previous := if slot = 0 then none else indexed[slot - 1]?
      (List.range markers.length).any fun markerIndex =>
        match markers[markerIndex]? with
        | none => false
        | some marker =>
          let stop := scopeSegmentEnd markers markerIndex image.atomCount marker
          marker.scope / productionScopeCapacity == 1 &&
          firstCanonicalEnterForScope markers markerIndex marker &&
          decide (marker.offset ≤ current.effect ∧ current.effect < stop) &&
          !(previous.any fun prior => sameOfferViewLane prior current &&
            decide (marker.offset ≤ prior.effect ∧ prior.effect < stop))
  let actual ← (List.range image.eventCount).mapM fun slot =>
    readU16LE? image.roleBytes
      (image.roleRollOfferHeadOffset + slot * productionRoleU16Stride)
  pure ((List.range indexed.length).all fun slot =>
    match indexed[slot]?, actual[slot]? with
    | some current, some link =>
      let expected := ((List.range indexed.length).find? fun candidate =>
        slot ≤ candidate && heads[candidate]?.getD false &&
        (indexed[candidate]?.any fun event => sameOfferViewLane current event)).getD
          packedU16Absent
      link == expected
    | _, _ => false)

/-- Every link names the first later-or-equal repetition entry of the same
view and lane. The source markers determine entries; emitted links and the
compiler's scope cache do not determine the expected result. -/
def RustDescriptorImage.roleRollOfferHeadsCoherent (image : RustDescriptorImage) : Bool :=
  if image.routeScopeCount = 0 ∨ image.rollScopeCount = 0 then true
  else image.roleRollOfferHeadsCheck?.getD false

/-- Immutable offer topology is checked independently of Rust's emitted links:
every first receive/outbound row is exact; the view/lane index is a strictly
sorted complete permutation; every predecessor is the greatest same-view row
under marker-derived strict source order; and every alternative head, fork
identity, enclosing link and repetition entry equals a source-row search. Images without retained
routes omit these tables; lane successors are checked separately. None of these
facts grants live event authority. -/
def RustDescriptorImage.roleOfferTopologyCoherent (image : RustDescriptorImage) : Bool :=
  if image.routeScopeCount = 0 then true
  else image.roleOfferTopologyCheck?.getD false &&
    image.roleOfferAlternativesCheck?.getD false && image.roleRollOfferHeadsCoherent

theorem offer_topology_binds_roll_offer_heads
    {image : RustDescriptorImage}
    (accepted : image.roleOfferTopologyCoherent = true) :
    image.roleRollOfferHeadsCoherent = true := by
  unfold RustDescriptorImage.roleOfferTopologyCoherent at accepted
  split at accepted
  · simp_all [RustDescriptorImage.roleRollOfferHeadsCoherent]
  · simp only [Bool.and_eq_true] at accepted
    exact accepted.2

/-- Scan all row ordinals in increasing order instead of reproducing Rust's
reverse pass or following its emitted links. The first matching later row is
the exact same-lane successor; absence is encoded by the terminal event count. -/
private def immediateSameLaneSuccessor
    (lanes : List Nat) (step lane : Nat) : Nat :=
  ((List.range lanes.length).find? fun candidate =>
    step < candidate && lanes[candidate]? == some lane).getD lanes.length

/-- Every local row owns one immutable lane-successor entry, including images
without routes. This is descriptor order only: branch/actor/visit admission
still determines which later row is currently live. -/
def RustDescriptorImage.roleLaneSuccessorCoherent (image : RustDescriptorImage) : Bool :=
  let actual := (List.range image.eventCount).mapM fun step =>
    readU16LE? image.roleBytes
      (image.roleLaneSuccessorOffset + step * productionRoleU16Stride)
  match (List.range image.eventCount).mapM image.eventLane?, actual with
  | some lanes, some successors =>
      lanes.all (· < image.logicalLaneCount) &&
      (List.range image.eventCount).all fun step =>
        match lanes[step]?, successors[step]? with
        | some lane, some successor =>
            successor == immediateSameLaneSuccessor lanes step lane
        | _, _ => false
  | _, _ => false

private def RustDescriptorImage.roleRuntimeColumnsCheck
    (image : RustDescriptorImage) : Bool :=
  match image.decodeRoleEventRows?,
      image.decodeDependencyRows?,
      (List.range image.conflictRowCount).mapM image.conflictRow?,
      (List.range image.routeScopeCount).mapM image.routeScopeConflictRow?,
      image.decodeRouteArmRows?,
      image.decodeResidentBoundaries?,
      (List.range (image.routeScopeCount * 2)).mapM fun row =>
        image.decodeLaneRangeAt? image.roleRouteArmLaneRowOffset row
          (image.routeScopeCount * 2) image.laneBitCount false,
      (List.range image.routeScopeCount).mapM fun row =>
        image.decodeLaneRangeAt? image.roleRouteOfferLaneRowOffset row
          image.routeScopeCount image.laneBitCount false,
      (List.range image.routeArmLaneStepCount).mapM image.decodeRouteArmLaneStep?,
      (List.range (image.routeScopeCount * 2)).mapM fun row =>
        image.decodeLaneRangeAt? image.roleRouteCommitRangeOffset row
          (image.routeScopeCount * 2) image.routeCommitRowCount true,
      (List.range image.routeCommitRowCount).mapM image.routeCommitRow? with
  | some events, some _, some _, some _, some _, some boundaries,
      some _, some _, some _, some commitRanges, some _ =>
      events.all (fun event =>
        (event.dependencyRow = packedU16Absent ||
          (image.decodeDependencyRow? event.dependencyRow).isSome) &&
        (event.conflictRow = packedU16Absent ||
          (image.conflictRow? event.conflictRow).isSome)) &&
      residentBoundariesValid image.eventCount boundaries &&
      image.laneColumnsCoherent &&
      rangePartitionFrom 0 image.routeCommitRowCount commitRanges &&
      image.routeArmColumnsCoherent &&
      image.passiveChildColumnsCoherent &&
      image.routeCommitColumnsCoherent &&
      image.routeCommitCapacityExact &&
      image.rollColumnsCoherent && (image.operationIndexCoherent && image.routeIndexCoherent) &&
      image.roleOfferTopologyCoherent && image.roleLaneSuccessorCoherent
  | _, _, _, _, _, _, _, _, _, _, _ => false

theorem role_runtime_columns_check_binds_route_arm_columns
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.routeArmColumnsCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_lane_columns
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.laneColumnsCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_event_lane_column
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.eventLaneColumnCoherent = true := by
  exact lane_columns_coherent_binds_event_lane_column
    (role_runtime_columns_check_binds_lane_columns accepted)

theorem role_runtime_columns_check_binds_active_lane_metadata
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.activeLaneMetadataCoherent = true := by
  exact lane_columns_coherent_binds_active_lane_metadata
    (role_runtime_columns_check_binds_lane_columns accepted)

theorem role_runtime_columns_check_binds_exact_route_arm_lane_relations
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.routeArmLaneRelationsExact = true := by
  exact lane_columns_coherent_binds_exact_route_arm_lane_relations
    (role_runtime_columns_check_binds_lane_columns accepted)

theorem role_runtime_columns_check_binds_passive_child_columns
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.passiveChildColumnsCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_route_commit_columns
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.routeCommitColumnsCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_exact_route_commit_capacity
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.routeCommitCapacityExact = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_roll_columns
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.rollColumnsCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_offer_topology
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.roleOfferTopologyCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

theorem role_runtime_columns_check_binds_lane_successors
    {image : RustDescriptorImage}
    (accepted : image.roleRuntimeColumnsCheck = true) :
    image.roleLaneSuccessorCoherent = true := by
  unfold RustDescriptorImage.roleRuntimeColumnsCheck at accepted
  split at accepted <;> simp_all

def RustDescriptorImage.decodeProjectionShape?
    (image : RustDescriptorImage) : Option ProjectionShape := do
  let actions ← image.decodeActions?
  let routes ← image.decodeRoutes?
  let rolls ← image.decodeRolls?
  pure {
    events := actions.map fun action => { action }
    rolls
    routes
  }

private theorem projection_event_action_round_trip (actions : List LocalAction) :
    (actions.map fun action => ({ action } : ProjectionEvent)).map
      ProjectionEvent.action = actions := by
  induction actions with
  | nil => rfl
  | cons head tail inductionHypothesis =>
      simp only [List.map_cons]
      rw [inductionHypothesis]

theorem decoded_projection_shape_binds_action_column
    {image : RustDescriptorImage} {shape : ProjectionShape}
    (decoded : image.decodeProjectionShape? = some shape) :
    image.decodeActions? = some (shape.events.map ProjectionEvent.action) := by
  unfold RustDescriptorImage.decodeProjectionShape? at decoded
  cases actionsCase : image.decodeActions? with
  | none => simp [actionsCase] at decoded
  | some actions =>
      cases routesCase : image.decodeRoutes? with
      | none => simp [actionsCase, routesCase] at decoded
      | some routes =>
          cases rollsCase : image.decodeRolls? with
          | none => simp [actionsCase, routesCase, rollsCase] at decoded
          | some rolls =>
              have shapeEq :
                  ({
                    events := actions.map fun action => { action }
                    rolls
                    routes
                  } : ProjectionShape) = shape := by
                exact Option.some.inj (by
                  simpa [actionsCase, routesCase, rollsCase] using decoded)
              subst shape
              exact congrArg some (projection_event_action_round_trip actions).symm

def RustDescriptorImage.atomEffIndicesStrict
    (image : RustDescriptorImage) : Bool :=
  match image.decodeAtoms? with
  | none => false
  | some atoms =>
      decide ((atoms.map DecodedProgramAtom.effIndex).Pairwise
        (fun left right => left < right))

private def decodedResolverScopesUnique (image : RustDescriptorImage) : Bool :=
  match image.decodeRouteResolvers? with
  | none => false
  | some resolvers => decide (resolvers.map DecodedRouteResolver.scope).Nodup

private def decodedRouteScopesUnique (image : RustDescriptorImage) : Bool :=
  match (List.range image.routeScopeCount).mapM image.decodeRouteScope? with
  | none => false
  | some scopes => decide scopes.Nodup

def RustDescriptorImage.check (image : RustDescriptorImage) : Bool :=
  decide (
    0 < image.roleCount ∧
    image.roleCount ≤ 256 ∧
    image.role < image.roleCount ∧
    0 < image.logicalLaneCount ∧
    image.logicalLaneCount ≤ 256 ∧
    image.routeParticipantCount ≤ packedU16Absent ∧
    (image.routeResolverCount = 0 ↔ image.routeParticipantCount = 0) ∧
    image.programColumnsCoherent = true ∧
    image.roleBytes.length = image.roleBlobLen ∧
    image.programBytes.all (· < 256) ∧
    image.roleBytes.all (· < 256)) &&
  image.atomEffIndicesStrict &&
  decodedResolverScopesUnique image &&
  decodedRouteScopesUnique image &&
  image.decodeScopeMarkers?.isSome &&
  image.roleRuntimeColumnsCheck &&
  image.decodeProjectionShape?.isSome

theorem checked_descriptor_binds_program_columns
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.programColumnsCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true, decide_eq_true_eq] at accepted
  exact accepted.1.1.1.1.1.1.2.2.2.2.2.2.2.1

theorem checked_descriptor_binds_route_arm_columns
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.routeArmColumnsCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_route_arm_columns accepted.1.2

theorem checked_descriptor_binds_offer_topology
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.roleOfferTopologyCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_offer_topology accepted.1.2

theorem checked_descriptor_binds_lane_successors
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.roleLaneSuccessorCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_lane_successors accepted.1.2

theorem checked_descriptor_binds_event_lane_column
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.eventLaneColumnCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_event_lane_column accepted.1.2

theorem checked_descriptor_binds_lane_columns
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.laneColumnsCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_lane_columns accepted.1.2

theorem checked_descriptor_binds_active_lane_metadata
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.activeLaneMetadataCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_active_lane_metadata accepted.1.2

theorem checked_descriptor_binds_exact_route_arm_lane_relations
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.routeArmLaneRelationsExact = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_exact_route_arm_lane_relations accepted.1.2

theorem checked_descriptor_binds_strict_atom_order
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.atomEffIndicesStrict = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact accepted.1.1.1.1.1.2

theorem checked_descriptor_binds_passive_child_columns
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.passiveChildColumnsCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_passive_child_columns accepted.1.2

theorem checked_descriptor_binds_route_commit_columns
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.routeCommitColumnsCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_route_commit_columns accepted.1.2

theorem checked_descriptor_binds_exact_route_commit_capacity
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.routeCommitCapacityExact = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_exact_route_commit_capacity accepted.1.2

theorem checked_descriptor_binds_roll_columns
    {image : RustDescriptorImage}
    (accepted : image.check = true) :
    image.rollColumnsCoherent = true := by
  unfold RustDescriptorImage.check at accepted
  simp only [Bool.and_eq_true] at accepted
  exact role_runtime_columns_check_binds_roll_columns accepted.1.2

/-- If scopes containing the current point have an innermost member, that
    member detects entry into any of them. -/
theorem innermost_scope_detects_roll_entry
    {Scope : Type} (rolls : List Scope) (contains : Scope → Nat → Prop)
    (inner : Scope) (previous current : Nat)
    (member : inner ∈ rolls) (atCurrent : contains inner current)
    (smallest : ∀ scope ∈ rolls, contains scope current →
      ∀ point, contains inner point → contains scope point) :
    (∃ scope ∈ rolls, contains scope current ∧ ¬ contains scope previous) ↔
      ¬ contains inner previous := by
  constructor
  · rintro ⟨scope, present, here, absent⟩ inside
    exact absent (smallest scope present here previous inside)
  · intro absent
    exact ⟨inner, member, atCurrent, absent⟩

/-- For source-ordered rows of one view/lane, the last preceding row suffices
    to decide whether the current interval has any earlier row. -/
theorem previous_row_decides_new_interval_entry
    (points : List Nat) (previous start stop : Nat)
    (member : previous ∈ points)
    (greatest : ∀ point ∈ points, point ≤ previous)
    (beforeEnd : previous < stop) :
    (∀ point ∈ points, ¬ (start ≤ point ∧ point < stop)) ↔ previous < start := by
  constructor
  · intro absent
    have outside : ¬ start ≤ previous := fun inside =>
      absent previous member ⟨inside, beforeEnd⟩
    omega
  · intro before point present inside
    have bounded := greatest point present
    omega

/-- A constructor-checked forward link permits neither a cycle nor an
    out-of-domain successor when the iterator resumes after its target. -/
theorem checked_roll_head_link_advances
    (position target limit : Nat) (forward : position ≤ target) (inside : target < limit) :
    target + 1 ≤ limit ∧ limit - (target + 1) < limit - position := by
  exact ⟨Nat.succ_le_of_lt inside,
    Nat.sub_lt_sub_left (Nat.lt_of_le_of_lt forward inside) (Nat.lt_succ_of_le forward)⟩

namespace FlatPrefix


/-- A physical lane switch inside a sequential arm requires its preceding
role-local prefix. Local FIFO covers an unchanged lane. Each sibling starts a
new prefix, even if its first event is on a different physical lane. -/
def armRows (scope floor step : Nat) (previous : Option Nat) :
    List Nat → List (Option DecodedDependencyRow)
  | [] => []
  | lane :: rest =>
      (if floor < step && (previous.any (· != lane)) then
        some { start := floor, stop := step, scope, conflict := 0 }
       else none) :: armRows scope floor (step + 1) (some lane) rest

private def branchLayout? (source : CanonicalProgramSource)
    (enterLeft exitLeft enterRight exitRight : DecodedScopeMarker) : Option (Nat × Nat) := do
  let scope := enterLeft.scope
  let split := exitLeft.offset
  guard (source.resolvers.map (·.scope) == [scope] && scope < 8192)
  guard (enterLeft.offset == 0 && 0 < split && split < source.atoms.length &&
    enterRight.offset == split && exitRight.offset == source.atoms.length)
  guard ((enterLeft.tag == 0 || enterLeft.tag == 4) && enterRight.tag == enterLeft.tag &&
    exitLeft.tag == 2 && exitRight.tag == 2 && exitLeft.scope == scope &&
    enterRight.scope == scope && exitRight.scope == scope)
  return (scope, split)

/-- One full-source, two-arm route, optionally inside a single roll. There are
no parallel or nested composition boundaries, owned actions, or self sends.
The caller supplies the source-derived physical lanes. No image row is read. -/
def rows? (source : CanonicalProgramSource) (role : Nat) :
    Option (List (Option DecodedDependencyRow)) := do
  guard (source.atoms.length ≤ 65535 && source.atoms.all (fun a =>
    a.sender != a.receiver && a.sender < 256 && a.receiver < 256 &&
    a.schema < 4294967296 && a.origin == 0 && a.lane < 256))
  let (scope, split) ← match source.markers with
    | [a,b,c,d] => branchLayout? source a b c d
    | [outer,a,b,c,d,stop] => do
      guard (outer.scope / 8192 == 1 && stop.scope == outer.scope &&
        outer.offset == 0 && outer.tag == 0 && stop.offset == source.atoms.length && stop.tag == 2)
      branchLayout? source a b c d
    | _ => none
  let lanes := fun (arm : List ProgramAtomBody) =>
    (arm.filter (fun a => a.sender == role || a.receiver == role)).map (·.lane)
  let left := lanes (source.atoms.take split)
  let right := lanes (source.atoms.drop split)
  return armRows scope 0 0 none left ++ armRows scope left.length left.length none right

end FlatPrefix

private def Choreo.physicalCanonicalRoleDependenciesByEvent
    (choreo : Choreo) (role : Nat) : List (Option DecodedDependencyRow) :=
  let source := physicalCanonicalProgramSource choreo
  (FlatPrefix.rows? source role).getD (choreo.canonicalRoleDependenciesByEvent role)

def Choreo.physicalCanonicalRoleEventDependencyRows
    (choreo : Choreo) (role : Nat) : List Nat :=
  compactConflictReferences 0 (choreo.physicalCanonicalRoleDependenciesByEvent role)

def Choreo.physicalCanonicalRoleDependencies
    (choreo : Choreo) (role : Nat) : List DecodedDependencyRow :=
  (choreo.physicalCanonicalRoleDependenciesByEvent role).filterMap id

private def Choreo.physicalCanonicalRoleRouteSeeds
    (choreo : Choreo) (role : Nat) : List Nat :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let dependencies := choreo.physicalCanonicalRoleDependencies role
  (source.resolvers.filter fun resolver =>
    let nonempty := match routeArmRanges? source.markers resolver.scope with
      | none => false
      | some (left, right) =>
          (canonicalLocalEventRange atoms left.1 left.2).2 != 0 ||
            (canonicalLocalEventRange atoms right.1 right.2).2 != 0
    let authority := resolver.controller == some role ||
      resolver.leftParticipants.contains role || resolver.rightParticipants.contains role
    let dependency := dependencies.any fun row =>
      2 ≤ row.conflict % 4 && row.conflict / 4 == resolver.scope
    nonempty || authority || dependency).map DecodedRouteResolver.scope

private def Choreo.physicalCanonicalRoleRetainedResolvers
    (choreo : Choreo) (role : Nat) : List DecodedRouteResolver :=
  let source := physicalCanonicalProgramSource choreo
  let retained := (List.range (source.resolvers.length + 1)).foldl
    (fun retained _ => closeRetainedRouteStep source retained)
    (choreo.physicalCanonicalRoleRouteSeeds role)
  source.resolvers.filter fun resolver => retained.contains resolver.scope

def Choreo.physicalCanonicalRetainedRoleRouteScopes
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.physicalCanonicalRoleRetainedResolvers role).map DecodedRouteResolver.scope

def Choreo.physicalCanonicalRetainedRoleRouteScopeConflicts
    (choreo : Choreo) (role : Nat) : List Nat :=
  let source := physicalCanonicalProgramSource choreo
  (choreo.physicalCanonicalRoleRetainedResolvers role).map fun resolver =>
    canonicalRouteScopeConflict source resolver.scope

private def Choreo.physicalCanonicalRoleRouteArmColumns
    (choreo : Choreo) (role : Nat) : CanonicalRouteArmColumns :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let specs := canonicalRouteArmSpecsFrom source atoms source.resolvers source.resolvers 0
  compileCanonicalRouteArmColumns atoms specs 0

def Choreo.physicalCanonicalRoleRouteArms
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmRow :=
  (choreo.physicalCanonicalRoleRouteArmColumns role).rows

def Choreo.physicalCanonicalRoleRouteArmLaneSteps
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmLaneStep :=
  (choreo.physicalCanonicalRoleRouteArmColumns role).laneSteps

private def Choreo.physicalCanonicalRetainedRoleRouteArmColumns
    (choreo : Choreo) (role : Nat) : CanonicalRouteArmColumns :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let retained := choreo.physicalCanonicalRoleRetainedResolvers role
  let specs := canonicalRouteArmSpecsFrom source atoms retained retained 0
  compileCanonicalRouteArmColumns atoms specs 0

def Choreo.physicalCanonicalRetainedRoleRouteArms
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmRow :=
  (choreo.physicalCanonicalRetainedRoleRouteArmColumns role).rows

def Choreo.physicalCanonicalRetainedRoleRouteArmLaneSteps
    (choreo : Choreo) (role : Nat) : List DecodedRouteArmLaneStep :=
  (choreo.physicalCanonicalRetainedRoleRouteArmColumns role).laneSteps

private def Choreo.physicalCanonicalRoleMetadata
    (choreo : Choreo) (role : Nat) : CanonicalRoleMetadata :=
  let source := physicalCanonicalProgramSource choreo
  let roleCount := (enumerateProgramAtoms 0 source.atoms).foldl (fun count atom =>
    max count (max atom.sender atom.receiver + 1)) 0
  let atoms := canonicalRoleAtoms source role
  let activeLanes := (atoms.map DecodedProgramAtom.lane).eraseDups
  let activeLaneCount := activeLanes.length
  let endpointLaneSlotCount := activeLanes.foldl
    (fun count lane => max count (lane + 1)) 1
  let logicalLaneCount := endpointLaneSlotCount
  let firstActiveLane := match activeLanes with
    | [] => packedU16Absent
    | first :: rest => rest.foldl min first
  {
    roleCount
    activeLaneCount
    endpointLaneSlotCount
    logicalLaneCount
    maxRouteCommitCount := canonicalMaxRouteCommitCount source
    firstActiveLane
    activeLaneStart := 0
    activeLaneLength := (laneBytesForLanes activeLanes).length
  }

def Choreo.physicalCanonicalRoleCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRoleMetadata role).roleCount

def Choreo.physicalCanonicalActiveLaneCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRoleMetadata role).activeLaneCount

def Choreo.physicalCanonicalEndpointLaneSlotCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRoleMetadata role).endpointLaneSlotCount

def Choreo.physicalCanonicalLogicalLaneCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRoleMetadata role).logicalLaneCount

def Choreo.physicalCanonicalRoleMaxRouteCommitCount (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRoleMetadata role).maxRouteCommitCount

def Choreo.physicalCanonicalFirstActiveLane (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRoleMetadata role).firstActiveLane

def Choreo.physicalCanonicalActiveLaneRange (choreo : Choreo) (role : Nat) : Nat × Nat :=
  let metadata := choreo.physicalCanonicalRoleMetadata role
  (metadata.activeLaneStart, metadata.activeLaneLength)

private def Choreo.physicalCanonicalRoleLaneColumns
    (choreo : Choreo) (role : Nat) : CanonicalRoleLaneColumns :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let residentRanges := canonicalResidentRanges source atoms
  let activeBits := laneBytesForLocalRange atoms (0, atoms.length)
  let routes := compileCanonicalRouteLaneColumns
    source atoms source.resolvers activeBits
  {
    residentBoundaries := canonicalResidentBoundariesFromRanges residentRanges
    laneBits := routes.laneBits
    routeArmLaneRows := routes.armRows
    routeOfferLaneRows := routes.offerRows
  }

def Choreo.physicalCanonicalRoleResidentBoundaries
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.physicalCanonicalRoleLaneColumns role).residentBoundaries

def Choreo.physicalCanonicalRoleLaneBits
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.physicalCanonicalRoleLaneColumns role).laneBits

def Choreo.physicalCanonicalRoleRouteArmLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.physicalCanonicalRoleLaneColumns role).routeArmLaneRows

def Choreo.physicalCanonicalRoleRouteOfferLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.physicalCanonicalRoleLaneColumns role).routeOfferLaneRows

private def Choreo.physicalCanonicalRetainedRoleLaneColumns
    (choreo : Choreo) (role : Nat) : CanonicalRoleLaneColumns :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let residentRanges := canonicalResidentRanges source atoms
  let activeBits := laneBytesForLocalRange atoms (0, atoms.length)
  let routes := compileCanonicalRouteLaneColumns
    source atoms (choreo.physicalCanonicalRoleRetainedResolvers role) activeBits
  {
    residentBoundaries := canonicalResidentBoundariesFromRanges residentRanges
    laneBits := routes.laneBits
    routeArmLaneRows := routes.armRows
    routeOfferLaneRows := routes.offerRows
  }

def Choreo.physicalCanonicalRetainedRoleLaneBits
    (choreo : Choreo) (role : Nat) : List Nat :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  let ranges := (parallelBorrowRanges? source.markers source.atoms.length).getD []
  let events := atoms.map fun atom => (role, atom.effIndex, atom.lane)
  (choreo.physicalCanonicalRetainedRoleLaneColumns role).laneBits ++
    (parallelBorrowMasksFor ranges events).flatMap ParallelBorrowMask.bytes

def Choreo.physicalCanonicalRetainedRoleRouteArmLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.physicalCanonicalRetainedRoleLaneColumns role).routeArmLaneRows

def Choreo.physicalCanonicalRetainedRoleRouteOfferLaneRows
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.physicalCanonicalRetainedRoleLaneColumns role).routeOfferLaneRows

private def Choreo.physicalCanonicalRoleRouteCommitColumns
    (choreo : Choreo) : CanonicalRouteCommitColumns :=
  let source := physicalCanonicalProgramSource choreo
  compileCanonicalRouteCommitColumns source source.resolvers 0

def Choreo.physicalCanonicalRoleRouteCommitRanges
    (choreo : Choreo) : List (Nat × Nat) :=
  choreo.physicalCanonicalRoleRouteCommitColumns.ranges

def Choreo.physicalCanonicalRoleRouteCommitRows
    (choreo : Choreo) : List Nat :=
  choreo.physicalCanonicalRoleRouteCommitColumns.rows

private def Choreo.physicalCanonicalRetainedRoleRouteCommitColumns
    (choreo : Choreo) (role : Nat) : CanonicalRouteCommitColumns :=
  let source := physicalCanonicalProgramSource choreo
  compileCanonicalRouteCommitColumns source (choreo.physicalCanonicalRoleRetainedResolvers role) 0

def Choreo.physicalCanonicalRetainedRoleRouteCommitRanges
    (choreo : Choreo) (role : Nat) : List (Nat × Nat) :=
  (choreo.physicalCanonicalRetainedRoleRouteCommitColumns role).ranges

def Choreo.physicalCanonicalRetainedRoleRouteCommitRows
    (choreo : Choreo) (role : Nat) : List Nat :=
  (choreo.physicalCanonicalRetainedRoleRouteCommitColumns role).rows

def Choreo.physicalCanonicalRetainedRoleMaxRouteCommitCount
    (choreo : Choreo) (role : Nat) : Nat :=
  (choreo.physicalCanonicalRetainedRoleRouteCommitRanges role).foldl
    (fun largest range => max largest range.2) 0

def Choreo.physicalCanonicalRoleRollRows
    (choreo : Choreo) (role : Nat) : List DecodedRollRow :=
  let source := physicalCanonicalProgramSource choreo
  let atoms := canonicalRoleAtoms source role
  (List.range source.markers.length).filterMap fun index => do
    let marker ← source.markers[index]?
    if marker.scope / 8192 = 1 && firstCanonicalEnterForScope source.markers index marker then
      let stop := scopeSegmentEnd source.markers index source.atoms.length marker
      let range := canonicalLocalEventRange atoms marker.offset stop
      if 0 < range.2 then
        some {
          scope := marker.scope % 8192
          eventStart := range.1
          eventLength := range.2
        }
      else
        none
    else
      none

/-- In either flat sequential arm, every receive at a mixed destination is an
active continuation if the same non-delegated actor acted earlier in that arm.
Without a repeated choice the passive-stage scan exits immediately. -/
def FlatPrefix.passiveStable (source : CanonicalProgramSource) : Bool :=
  if !source.markers.any (fun m => m.scope / 8192 == 1) then true else
  match source.markers.find? (fun m => m.scope < 8192 && m.tag == 2) with
  | none => false
  | some split =>
    let armOK := fun (arm : List ProgramAtomBody) =>
      arm.zipIdx.all fun (row,i) =>
        !(source.atoms.any fun other => other.receiver == row.receiver &&
           other.sender != row.sender && other.sender != other.receiver) ||
        (arm.take i).any fun prior => prior.sender == row.receiver || prior.receiver == row.receiver
    armOK (source.atoms.take split.offset) && armOK (source.atoms.drop split.offset)

end Hibana
