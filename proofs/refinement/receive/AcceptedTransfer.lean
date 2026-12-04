import StoredSendUnlink

namespace Hibana.AcceptedTransfer
open StoredSendUnlink

/- The local transport send cut from PendingSend through DetachedSend,
   poll_send_pending, commit_prepared_view, and the payload owner's Drop.
   Acceptance and the post-callback session-fault query are separate inputs.
   The storage and live view must describe the same retained allocation. -/
inductive IoPhase where
  | unpolled | beforeTransport | transportPending | pollingTransport | accepted
  deriving DecidableEq, Repr
structure Pending where
  phase : IoPhase
  commitPlan : Bool
  parked : Option Offset
  deriving DecidableEq, Repr

/-- `resident` models Sending versus Done only, not Preparing. -/
structure Cut where
  resident : Option Pending
  detached : Option Pending
  cancelArmed : Bool
  deriving DecidableEq, Repr

/-- Clear resident before any callback; clear the commit plan and consume
    TransportPending only. Successful lane/port lookup is the scoped cut. -/
def start (p : Pending) : Cut :=
  ⟨none, some {p with commitPlan := false,
                      phase := if p.phase = .transportPending then .unpolled else p.phase},
    p.phase == .transportPending⟩

theorem detach_before_callback (p : Pending) :
    (start p).resident = none ∧
    ((start p).detached.map Pending.commitPlan) = some false ∧
    ((start p).detached.bind Pending.parked) = p.parked := by exact ⟨rfl,rfl,rfl⟩

theorem cancel_only_pending (p : Pending) :
    (start p).cancelArmed = true ↔ p.phase = .transportPending := by
  cases p with
  | mk phase plan parked => cases phase <;> simp [start]

theorem accepted_not_cancelled (p : Pending) (h : p.phase = .accepted) :
    (start p).cancelArmed = false ∧ ((start p).detached.map Pending.phase) = some .accepted := by
  simp [start,h]

theorem polling_not_cancelled (p : Pending) (h : p.phase = .pollingTransport) :
    (start p).cancelArmed = false ∧ ((start p).detached.map Pending.phase) = some .pollingTransport := by
  simp [start,h]

inductive Exit | normal | unwind | abort deriving DecidableEq, Repr

structure Finished where
  storage : Storage
  exit : Exit
  -- The detached token is gone only on successful unlink or no parked frame.

/-- Execute the destructor's unlink on *current* post-callback storage.
    Abort is not normal completion; a failed scan has no success result. -/
def finish (cut : Cut) (current : Storage) (fuel : Nat) (exit : Exit) : Option Finished :=
  if exit = .abort then none else
  match cut.detached with
  | none => none
  | some pending =>
    match pending.parked with
    | none => some ⟨current,exit⟩
    | some x => (unlink current x fuel).map (fun s => ⟨s,exit⟩)

theorem finish_live (p : Pending) (current : Storage) (xs : List Offset) (x : Offset)
    (rep : Represents current xs) (live : x ∈ xs) (parked : p.parked = some x)
    (exit : Exit) (notAbort : exit ≠ .abort) :
    ∃ pre post r, xs = pre ++ x::post ∧
      finish (start p) current xs.length exit = some r ∧
      Represents r.storage (pre ++ post) ∧ r.exit = exit := by
  obtain ⟨pre,post,s,split,done,after⟩ := unlink_live current xs x rep live
  exact ⟨pre,post,⟨s,exit⟩,split,by simp [finish,start,notAbort,parked,done],after,rfl⟩

theorem finish_empty (p : Pending) (current : Storage) (fuel : Nat) (exit : Exit)
    (empty : p.parked = none) (notAbort : exit ≠ .abort) :
    finish (start p) current fuel exit = some ⟨current,exit⟩ := by
  simp [finish,start,notAbort,empty]

inductive ResidentSend where
  | preparing (inputPresent : Bool)
  | sending (pending : Pending)
  | done
  deriving DecidableEq, Repr

structure Recovery where
  resident : ResidentSend
  requestTransportClosed : Bool
  deriving DecidableEq, Repr

/-- DetachedSend::drop, after the resident slot has been replaced with Done.
    This models normal completion of the recovery destructor only. The fault
    bit is a *request*, not the result of record_session_fault (first fault wins). -/
def recover : ResidentSend → Recovery
  | .preparing true => ⟨.preparing true, false⟩
  | .preparing false => ⟨.done, false⟩
  | .done => ⟨.done, false⟩
  | .sending p =>
    match p.phase with
    | .beforeTransport => ⟨.sending {p with phase := .unpolled}, false⟩
    | .transportPending => ⟨.sending p, false⟩
    | .pollingTransport | .accepted => ⟨.done, true⟩
    | .unpolled => ⟨.done, false⟩

theorem restore_before (p : Pending) (h : p.phase = .beforeTransport) :
    recover (.sending p) = ⟨.sending {p with phase := .unpolled}, false⟩ := by
  simp [recover,h]

theorem restore_pending (p : Pending) (h : p.phase = .transportPending) :
    recover (.sending p) = ⟨.sending p,false⟩ := by
  simp [recover,h]

theorem ambiguous_never_restored (p : Pending)
    (h : p.phase = .pollingTransport ∨ p.phase = .accepted) :
    recover (.sending p) = ⟨.done,true⟩ := by
  rcases h with h|h <;> simp [recover,h]

theorem recovery_fault_exact (p : Pending) :
    (recover (.sending p)).requestTransportClosed = true ↔
      p.phase = .pollingTransport ∨ p.phase = .accepted := by
  cases p with
  | mk phase plan parked => cases phase <;> simp [recover]

/-- The plan is detached from PendingSendIo only on the successful result of
    poll_send_transport. Its post-acceptance session query can instead fail.
    This is the Transport branch, not the callback-free Local carrier branch. -/
inductive AcceptedResult where
  | rejected (remaining : Pending) (cancelArmed : Bool)
  | commit (remaining : Pending)
  | missingPlan
  deriving DecidableEq, Repr

def afterAccepted (p : Pending) (fault : Bool) : AcceptedResult :=
  let accepted := {p with phase := .accepted}
  if fault then
    .rejected {accepted with commitPlan := false} (start accepted).cancelArmed
  else if accepted.commitPlan then
    .commit {accepted with commitPlan := false}
  else .missingPlan

theorem accepted_fault_no_cancel (p : Pending) :
    afterAccepted p true = .rejected {p with phase := .accepted, commitPlan := false} false := by
  rfl

theorem accepted_plan_consumed (p : Pending) (h : p.commitPlan = true) :
    afterAccepted p false = .commit {p with phase := .accepted, commitPlan := false} := by
  simp [afterAccepted,h]

theorem accepted_without_plan (p : Pending) (h : p.commitPlan = false) :
    afterAccepted p false = .missingPlan := by
  simp [afterAccepted,h]

/-- Projection of the header of the *same* retained actor and payload view.
    The tag belongs to the future, and its physical ownership is not modeled by
    this Copy data. Nonzero odd nonces are reserved by the real issuance check. -/
structure View where
  publicGeneration : Nat
  nonce : Nat
  liveViews : Nat
  deriving DecidableEq, Repr

structure Tag where
  publicGeneration : Nat
  nonce : Nat
  deriving DecidableEq, Repr

def visibleGeneration (v : View) : Nat :=
  if v.nonce % 2 = 1 then v.publicGeneration else 0

def tagMatches (t : Tag) (v : View) : Bool :=
  decide (visibleGeneration v = t.publicGeneration ∧ v.nonce = t.nonce)

/-- Initial cut immediately after successful issuance and payload reservation.
    The live counter is the actor's, not the number of transport lanes. -/
def tagOf (v : View) : Tag := ⟨v.publicGeneration,v.nonce⟩

def retire (v : View) : Option View :=
  if v.nonce % 2 = 1 ∧ v.nonce + 1 < 2^32 ∧ 0 < v.liveViews then
    some {v with nonce := v.nonce + 1, liveViews := v.liveViews - 1}
  else none

inductive DropRoute where
  | stale
  | retireAndQueue
  deriving DecidableEq, Repr

def ownerDropRoute (t : Tag) (v : View) : DropRoute :=
  if tagMatches t v then .retireAndQueue else .stale

theorem issued_tag_matches (v : View) (odd : v.nonce % 2 = 1) :
    tagMatches (tagOf v) v = true := by
  simp [tagMatches,tagOf,visibleGeneration,odd]

theorem retire_total (v : View) (odd : v.nonce % 2 = 1)
    (bound : v.nonce + 1 < 2^32) (live : 0 < v.liveViews) :
    retire v = some {v with nonce := v.nonce+1, liveViews := v.liveViews-1} := by
  simp [retire,odd,bound,live]

theorem retired_tag_stale (v : View) :
    ownerDropRoute (tagOf v) {v with nonce := v.nonce+1, liveViews := v.liveViews-1} = .stale := by
  simp [ownerDropRoute, tagMatches, tagOf]

theorem retirement_once (v : View) (odd : v.nonce % 2 = 1)
    (bound : v.nonce + 1 < 2^32) (live : 0 < v.liveViews) :
    (retire v).map (ownerDropRoute (tagOf v)) = some .stale := by
  rw [retire_total v odd bound live]
  simp [retired_tag_stale]

/-- commit_prepared_view precedes progress publication. The two boundaries
    cannot be collapsed into an atomic all-or-nothing result. -/
inductive CommitPosition where
  | beforeView | viewRetired | progressWritten
  deriving DecidableEq, Repr

structure TransferCut where
  view : View
  tag : Tag
  pos : CommitPosition
  deriving DecidableEq, Repr

def reserved (v : View) : TransferCut := ⟨v,tagOf v,.beforeView⟩

def commitView (s : TransferCut) : Option TransferCut := do
  if s.pos != .beforeView || !tagMatches s.tag s.view then none else
    let v ← retire s.view
    some {s with view := v, pos := .viewRetired}

def writeProgress (s : TransferCut) : Option TransferCut :=
  if s.pos = .viewRetired then some {s with pos := .progressWritten} else none

theorem commit_cut_from_reservation (v : View) (odd : v.nonce % 2 = 1)
    (bound : v.nonce + 1 < 2^32) (live : 0 < v.liveViews) :
    commitView (reserved v) = some ⟨{v with nonce := v.nonce+1, liveViews := v.liveViews-1},tagOf v,.viewRetired⟩ := by
  simp [commitView,reserved,issued_tag_matches v odd,retire_total v odd bound live]

theorem commit_cut_not_progress (v : View) (odd : v.nonce % 2 = 1)
    (bound : v.nonce + 1 < 2^32) (live : 0 < v.liveViews) :
    (commitView (reserved v)).map (fun s => (s.pos, ownerDropRoute s.tag s.view)) =
      some (.viewRetired,.stale) := by
  rw [commit_cut_from_reservation v odd bound live]
  simp [retired_tag_stale]

/-- Progress publication preserves the already retired owner. -/
theorem progress_keeps_retired_owner (s t : TransferCut) (retired : s.pos = .viewRetired)
    (stale : ownerDropRoute s.tag s.view = .stale) (published : writeProgress s = some t) :
    t.pos = .progressWritten ∧ ownerDropRoute t.tag t.view = .stale := by
  simp [writeProgress, retired] at published
  subst t
  exact ⟨rfl, stale⟩

/-- Accepted + post-callback fault rejects the plan; this does not undo the
    wire reply or retire the view. The future's eventual Drop takes its live
    tag through the ordinary retirement entry, not the committed stale entry. -/
def acceptedFaultCut (v : View) (p : Pending) : AcceptedResult × TransferCut :=
  (afterAccepted p true, reserved v)

theorem accepted_fault_keeps_live_owner (v : View) (p : Pending)
    (odd : v.nonce % 2 = 1) :
    (acceptedFaultCut v p).1 = .rejected {p with phase := .accepted, commitPlan := false} false ∧
    (acceptedFaultCut v p).2.pos = .beforeView ∧
    ownerDropRoute (acceptedFaultCut v p).2.tag (acceptedFaultCut v p).2.view = .retireAndQueue := by
  simp [acceptedFaultCut,accepted_fault_no_cancel,reserved,ownerDropRoute,issued_tag_matches v odd]

/-- An unwind after retirement (e.g. scope observer before progress writes)
    still requests fail-closed from the detached Accepted state even after the
    plan has been taken. Retirement is NOT repeated by the future owner. -/
theorem after_view_unwind (v : View) (p : Pending) (odd : v.nonce % 2 = 1)
    (bound : v.nonce + 1 < 2^32) (live : 0 < v.liveViews) :
    recover (.sending {p with phase := .accepted, commitPlan := false}) = ⟨.done,true⟩ ∧
    (commitView (reserved v)).map (fun s => (s.pos,ownerDropRoute s.tag s.view)) = some (.viewRetired,.stale) := by
  exact ⟨rfl,commit_cut_not_progress v odd bound live⟩

/-- Same modeled cut: only the accepted-success branch reaches the view
    preflight/write. There is no edge from a rejected plan to retirement. -/
def advanceAccepted (p : Pending) (s : TransferCut) (fault : Bool) : Option (AcceptedResult × TransferCut) :=
  match afterAccepted p fault with
  | .rejected q c => some (.rejected q c,s)
  | .commit q => (commitView s).map (fun t => (.commit q,t))
  | .missingPlan => none

theorem advance_fault (p : Pending) (s : TransferCut) :
    advanceAccepted p s true = some (.rejected {p with phase := .accepted, commitPlan := false} false,s) := by
  rfl

theorem advance_success (p : Pending) (v : View) (plan : p.commitPlan = true)
    (odd : v.nonce % 2 = 1) (bound : v.nonce + 1 < 2^32) (live : 0 < v.liveViews) :
    advanceAccepted p (reserved v) false = some
      (.commit {p with phase := .accepted, commitPlan := false},
       ⟨{v with nonce := v.nonce+1, liveViews := v.liveViews-1},tagOf v,.viewRetired⟩) := by
  simp [advanceAccepted,accepted_plan_consumed p plan,commit_cut_from_reservation v odd bound live]

/-- A rejected accepted transport drops its parked storage without arming
    another transport cancellation. The current store still has to be
    obtained from the physical allocation; this is the prior unlink theorem
    specialized to the newly computed plan/phase projection. -/
theorem rejected_accepted_unlinks (p : Pending) (current : StoredSendUnlink.Storage)
    (xs : List StoredSendUnlink.Offset) (x : StoredSendUnlink.Offset)
    (rep : StoredSendUnlink.Represents current xs) (live : x ∈ xs)
    (parked : p.parked = some x) :
    let q := {p with phase := IoPhase.accepted, commitPlan := false}
    afterAccepted p true = .rejected q false ∧
    (start q).cancelArmed = false ∧
    ∃ pre post r, xs = pre ++ x::post ∧
      finish (start q) current xs.length .normal = some r ∧
      StoredSendUnlink.Represents r.storage (pre ++ post) ∧ r.exit = .normal := by
  dsimp
  exact ⟨rfl,rfl,finish_live {p with phase := .accepted, commitPlan := false} current xs x rep live parked .normal (by decide)⟩

/-- Ready(Err) from the transport itself is a distinct cut from Ready(Ok)
    followed by a fault query. Neither of these local results tells us whether
    the physical peer already received the frame. -/
def transportError (p : Pending) : Pending :=
  {p with phase := .unpolled, commitPlan := false}

theorem transport_error_no_cancel (p : Pending) :
    (start (transportError p)).cancelArmed = false ∧
    (transportError p).parked = p.parked := by exact ⟨rfl,rfl⟩

theorem error_and_accepted_fault_distinct (p : Pending) :
    transportError p ≠ {p with phase := .accepted, commitPlan := false} := by
  intro h
  have eq := congrArg Pending.phase h
  simp [transportError] at eq

end Hibana.AcceptedTransfer
