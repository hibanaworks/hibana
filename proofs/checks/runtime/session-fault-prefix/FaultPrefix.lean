import Std

namespace AssociationFaultPrefix

private structure Entry where
  session : Nat
  fault : Option Nat

private def packed (entries : List Entry) (spare : Nat) : List (Option Entry) :=
  entries.map some ++ List.replicate spare none

private def consistent (entries : List Entry) (faultOf : Nat → Option Nat) : Prop :=
  ∀ entry ∈ entries, entry.fault = faultOf entry.session

private def scan (session : Nat) : List (Option Entry) → Option Nat
  | [] => none
  | none :: tail => scan session tail
  | some entry :: tail =>
    if entry.session = session && entry.fault.isSome then entry.fault else scan session tail

private def first (session : Nat) : List (Option Entry) → Option Nat
  | [] | none :: _ => none
  | some entry :: tail =>
    if entry.session = session then entry.fault else first session tail

private theorem scan_empty_tail (session spare : Nat) :
    scan session (packed [] spare) = none := by
  induction spare with
  | zero => rfl
  | succ n ih => simpa [packed, List.replicate_succ, scan] using ih

private theorem agreeing_scans (entries : List Entry) (faultOf : Nat → Option Nat)
    (valid : consistent entries faultOf) (session spare : Nat) :
    scan session (packed entries spare) = first session (packed entries spare) ∧
    (scan session (packed entries spare) = none ∨
      scan session (packed entries spare) = faultOf session) := by
  induction entries with
  | nil =>
    have empty := scan_empty_tail session spare
    have firstEmpty : first session (packed [] spare) = none := by
      cases spare <;> rfl
    exact ⟨empty.trans firstEmpty.symm, Or.inl empty⟩
  | cons entry tail ih =>
    have head := valid entry (by simp)
    have rest : consistent tail faultOf := fun row member => valid row (by simp [member])
    obtain ⟨agree, value⟩ := ih rest
    change scan session (some entry :: packed tail spare) =
      first session (some entry :: packed tail spare) ∧
      (scan session (some entry :: packed tail spare) = none ∨
        scan session (some entry :: packed tail spare) = faultOf session)
    by_cases same : entry.session = session
    · have observed := same ▸ head
      cases fault : faultOf session with
      | none =>
        have absent : scan session (packed tail spare) = none := by
          rcases value with absent | equal
          · exact absent
          · exact equal.trans fault
        simp [scan, first, same, observed, fault, absent]
      | some cause => simp [scan, first, same, observed, fault]
    · simpa [scan, first, same] using And.intro agree value

/-- Layout operations preserve the packed list. All rows of one active
session carry the same fault, so one matching row determines the answer. -/
theorem first_matching_row_preserves_result (entries : List Entry)
    (faultOf : Nat → Option Nat) (valid : consistent entries faultOf)
    (session spare : Nat) :
    first session (packed entries spare) = scan session (packed entries spare) :=
  (agreeing_scans entries faultOf valid session spare).1.symm

theorem register_healthy_entry (entries : List Entry) (faultOf : Nat → Option Nat)
    (valid : consistent entries faultOf) (before after : List Entry)
    (split : entries = before ++ after) (session : Nat) (healthy : faultOf session = none) :
    consistent (before ++ {session := session, fault := none} :: after) faultOf := by
  intro entry member
  simp only [List.mem_append, List.mem_cons] at member
  rcases member with left | rfl | right
  · exact valid entry (by simp [split, left])
  · exact healthy.symm
  · exact valid entry (by simp [split, right])

theorem registration_fills_first_empty (entries : List Entry) (fresh : Entry) (spare : Nat) :
    packed (entries ++ [fresh]) spare =
      entries.map some ++ (some fresh :: List.replicate spare none) := by
  simp [packed]

theorem release_keeps_live_rows_packed (before after : List Entry)
    (removed last : Entry) (spare : Nat) :
    (packed (before ++ removed :: after ++ [last]) spare).length =
      (packed (before ++ last :: after) (spare + 1)).length ∧
      (∀ entry ∈ before ++ last :: after, entry ∈ before ++ removed :: after ++ [last]) := by
  constructor
  · simp [packed]
  · intro entry member
    simp only [List.mem_append, List.mem_cons] at member ⊢
    grind

theorem move_or_remove_preserves_common_fault (entries remaining : List Entry)
    (faultOf : Nat → Option Nat) (valid : consistent entries faultOf)
    (kept : ∀ entry ∈ remaining, entry ∈ entries) :
    consistent remaining faultOf :=
  fun entry member => valid entry (kept entry member)

private def poisonRow (session cause : Nat) (e : Entry) : Entry :=
  if e.session = session then {e with fault := some cause} else e

theorem poison_publishes_the_same_fault_to_all_matching_rows (entries : List Entry)
    (faultOf : Nat → Option Nat) (valid : consistent entries faultOf) (session cause : Nat) :
    consistent (entries.map (poisonRow session cause))
      (fun sid => if sid = session then some cause else faultOf sid) := by
  intro entry written
  obtain ⟨old, member, rfl⟩ := List.mem_map.mp written
  by_cases matchSession : old.session = session
  · simp [poisonRow, matchSession]
  · simp [poisonRow, matchSession, valid old member]

/-- Count occupied and empty state-row loads. Healthy matching rows in the
old scan continue into the suffix, while a first-row hit uses one load. -/
private def firstReads (session : Nat) : List (Option Entry) → Nat
  | [] => 0
  | none :: _ => 1
  | some entry :: tail => if entry.session = session then 1 else 1 + firstReads session tail

private def scanReads (session : Nat) : List (Option Entry) → Nat
  | [] => 0
  | none :: tail => 1 + scanReads session tail
  | some entry :: tail =>
    if entry.session = session && entry.fault.isSome then 1 else 1 + scanReads session tail

theorem healthy_first_row_loads_only_one (left : List Entry) (session spare : Nat) :
    firstReads session (packed ({session, fault := none} :: left) spare) = 1 := by
  simp [firstReads, packed]

private theorem healthy_reads_all (session : Nat) (rows : List (Option Entry))
    (healthy : ∀ entry, some entry ∈ rows → entry.session = session → entry.fault = none) :
    scanReads session rows = rows.length := by
  induction rows with
  | nil => rfl
  | cons row tail ih =>
    have rest := ih (fun _ member same => healthy _ (by simp [member]) same)
    cases row with
    | none => simp [scanReads, rest, Nat.add_comm]
    | some entry =>
      by_cases same : entry.session = session
      · have absent := healthy entry (by simp) same
        simp [scanReads, same, absent, rest, Nat.add_comm]
      · simp [scanReads, same, rest, Nat.add_comm]

theorem healthy_legacy_loads_the_full_capacity (entries : List Entry) (faultOf : Nat → Option Nat)
    (valid : consistent entries faultOf) (session spare : Nat) (healthy : faultOf session = none) :
    scanReads session (packed entries spare) = entries.length + spare := by
  have loads := healthy_reads_all session (packed entries spare)
  rw [loads]
  · simp [packed]
  · intro entry member same
    have live : entry ∈ entries := by simpa [packed] using member
    simpa [same, healthy] using valid entry live

#print axioms first_matching_row_preserves_result
#print axioms register_healthy_entry
#print axioms registration_fills_first_empty
#print axioms release_keeps_live_rows_packed
#print axioms move_or_remove_preserves_common_fault
#print axioms poison_publishes_the_same_fault_to_all_matching_rows
#print axioms healthy_first_row_loads_only_one
#print axioms healthy_legacy_loads_the_full_capacity

end AssociationFaultPrefix
