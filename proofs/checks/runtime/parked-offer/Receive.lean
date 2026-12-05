import Std

/-! A parked receive frame retains its port's Rx borrow independently of the
public operation lease. This model specifies lane exclusion and the final
Pending/OutOfOrder decision of recv::poll_recv_frame_source. It does not prove
Rust pointer validity or source-to-image refinement; real Endpoint regressions,
generated admission probes and Miri check that integration. -/
namespace ParkedReceive

def pollable (retained : Option Nat) (lane : Nat) : Bool :=
  decide (retained ≠ some lane)

def available (retained : Option Nat) (lanes : List Nat) : List Nat :=
  lanes.filter (pollable retained)

theorem a_retained_port_is_never_polled (lane : Nat) :
    pollable (some lane) lane = false := by
  simp [pollable]

theorem an_independent_port_remains_pollable (held lane : Nat)
    (distinct : held ≠ lane) : pollable (some held) lane = true := by
  simp [pollable, distinct]

theorem an_unborrowed_port_remains_pollable (lane : Nat) :
    pollable none lane = true := by
  simp [pollable]

theorem scanning_excludes_the_retained_port (held : Nat) (lanes : List Nat) :
    held ∉ available (some held) lanes := by
  simp [available, pollable]

theorem scanning_preserves_every_independent_candidate
    (held lane : Nat) (lanes : List Nat) (distinct : held ≠ lane) :
    lane ∈ available (some held) lanes ↔ lane ∈ lanes := by
  simp [available, pollable, distinct]

theorem scanning_introduces_no_candidate
    (retained : Option Nat) (lane : Nat) (lanes : List Nat)
    (present : lane ∈ available retained lanes) : lane ∈ lanes := by
  exact (List.mem_filter.mp present).1

def outOfOrder (excluded pending : Bool) : Bool := excluded && !pending

theorem only_excluded_candidates_are_rejected :
    outOfOrder true false = true := by decide

theorem pending_independent_input_is_not_rejected (excluded : Bool) :
    outOfOrder excluded true = false := by
  simp [outOfOrder]

theorem waiting_without_a_retained_frame_is_not_rejected (pending : Bool) :
    outOfOrder false pending = false := by
  simp [outOfOrder]

#print axioms a_retained_port_is_never_polled
#print axioms an_independent_port_remains_pollable
#print axioms an_unborrowed_port_remains_pollable
#print axioms scanning_excludes_the_retained_port
#print axioms scanning_preserves_every_independent_candidate
#print axioms scanning_introduces_no_candidate
#print axioms only_excluded_candidates_are_rejected
#print axioms pending_independent_input_is_not_rejected
#print axioms waiting_without_a_retained_frame_is_not_rejected

/-- Inputs observed at one receive poll. The retained frame owns the port,
    while the transport decides whether a permitted poll remains pending. -/
structure ReceivePoll where
  lane : Nat
  retained : Option Nat
  pending : Bool

def rememberPendingPort (previous : Option Nat) (call : ReceivePoll) : Option Nat :=
  let afterSwitch := if previous = some call.lane then previous else none
  if !pollable call.retained call.lane then afterSwitch
  else if call.pending then some call.lane else none

def pollTraceWithKey : Option Nat → List ReceivePoll → List Bool
  | _, [] => []
  | key, call :: rest =>
      pollable call.retained call.lane ::
        pollTraceWithKey (rememberPendingPort key call) rest

/-- Changing or clearing the old remembered port cannot affect which receipt
    guards are checked, including when pending polls alternate between ports. -/
theorem receive_poll_trace_ignores_remembered_port (key : Option Nat)
    (calls : List ReceivePoll) :
    pollTraceWithKey key calls = calls.map (fun call => pollable call.retained call.lane) := by
  induction calls generalizing key with
  | nil => rfl
  | cons call rest ih => simp only [pollTraceWithKey, List.map_cons, ih]

#print axioms receive_poll_trace_ignores_remembered_port

end ParkedReceive

/-! Pending send and offer owners occupy the same slot. A parked branch is
independently retained across detaching, restoring or cancelling either
owner. The actions model slot accesses after operation-lease validation. -/
namespace PendingOperationStorage

inductive Pending (S O : Type) where
  | empty
  | send (owner : S)
  | offer (owner : O)

inductive Access (S O : Type) where
  | storeSend (owner : S)
  | storeOffer (owner : O)
  | takeSend
  | takeOffer
  | takePending

def expand : Pending S O → Option S × Option O
  | .empty => (none, none)
  | .send owner => (some owner, none)
  | .offer owner => (none, some owner)

/-- Take operations expose the prior owner as well as the new resident slot.
    Cleanup can subsequently cancel or restore exactly that owner. -/
def access (p : Pending S O) (action : Access S O) :
    Option (Pending S O × Pending S O) :=
  match action with
  | .storeSend owner =>
      match p with
      | .empty => some (.empty, .send owner)
      | _ => none
  | .storeOffer owner =>
      match p with
      | .empty => some (.empty, .offer owner)
      | _ => none
  | .takeSend =>
      match p with
      | .offer _ => none
      | _ => some (p, .empty)
  | .takeOffer =>
      match p with
      | .send _ => none
      | _ => some (p, .empty)
  | .takePending => some (p, .empty)

def splitAccess (p : Option S × Option O) (action : Access S O) :
    Option ((Option S × Option O) × (Option S × Option O)) :=
  match action, p with
  | .storeSend owner, (none, none) => some ((none, none), (some owner, none))
  | .storeOffer owner, (none, none) => some ((none, none), (none, some owner))
  | .takeSend, (owner, none) => some ((owner, none), (none, none))
  | .takeOffer, (none, owner) => some ((none, owner), (none, none))
  | .takePending, _ => some (p, (none, none))
  | _, _ => none

theorem slot_access_preserves_ownership (p : Pending S O) (action : Access S O)
    (branch : Option B) :
    (access p action).map (fun (taken, next) => (expand taken, (expand next, branch))) =
      (splitAccess (expand p) action).map (fun (taken, next) => (taken, (next, branch))) := by
  cases p <;> cases action <;> rfl

#print axioms slot_access_preserves_ownership

end PendingOperationStorage
