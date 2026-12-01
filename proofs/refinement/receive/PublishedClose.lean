import Std

namespace Hibana.PublishedClose

/-- One installed port owns distinct send and receive handles. -/
structure Port (H : Type) where
  tx : H
  rx : H
  deriving DecidableEq

def owned (cells : List (Option (Port H))) : List H :=
  cells.flatMap (fun x => match x with
    | none => []
    | some p => [p.tx, p.rx])

/-- A pass stops at any cell boundary. Taking a port clears its cell before
    calling its destructors. Rust field drop glue visits both handles even if
    exactly one unwinds. The interrupted port is therefore a completed step. -/
def scan : Nat → List (Option (Port H)) → List H × List (Option (Port H))
  | 0, cells => ([], cells)
  | _+1, [] => ([], [])
  | n+1, x::xs =>
    let rest := scan n xs
    (owned [x] ++ rest.1, none :: rest.2)

theorem scan_conserves (n : Nat) (cells : List (Option (Port H))) :
    (scan n cells).1 ++ owned (scan n cells).2 = owned cells := by
  induction n generalizing cells with
  | zero => rfl
  | succ n ih =>
    cases cells with
    | nil => rfl
    | cons p ps =>
      cases p <;> simp [scan, owned] <;> exact ih ps

theorem scan_length (n : Nat) (cells : List (Option (Port H))) :
    (scan n cells).2.length = cells.length := by
  induction n generalizing cells with
  | zero => rfl
  | succ n ih => cases cells <;> simp [scan, ih]

theorem full_scan_leaves_empty (cells : List (Option (Port H))) :
    owned (scan cells.length cells).2 = [] := by
  induction cells with
  | nil => rfl
  | cons c cs ih => simpa [scan, owned] using ih

/-- Each restart scans the same resident storage from its beginning. -/
def restarts : List Nat → List (Option (Port H)) → List H × List (Option (Port H))
  | [], cells => ([], cells)
  | n::ns, cells =>
    let a := scan n cells
    let b := restarts ns a.2
    (a.1 ++ b.1, b.2)

theorem restarts_conserve (passes : List Nat) (cells : List (Option (Port H))) :
    (restarts passes cells).1 ++ owned (restarts passes cells).2 = owned cells := by
  induction passes generalizing cells with
  | nil => rfl
  | cons n ns ih =>
    simp only [restarts, List.append_assoc, ih, scan_conserves]

def close (passes : List Nat) (cells : List (Option (Port H))) : List H :=
  let a := restarts passes cells
  a.1 ++ (scan a.2.length a.2).1

theorem close_exact (passes : List Nat) (cells : List (Option (Port H))) :
    close passes cells = owned cells := by
  let a := (restarts passes cells).2
  have h := scan_conserves a.length a
  rw [full_scan_leaves_empty, List.append_nil] at h
  exact (congrArg ((restarts passes cells).1 ++ ·) h).trans (restarts_conserve passes cells)

theorem close_exactly_once (passes : List Nat) (cells : List (Option (Port H)))
    (distinct : (owned cells).Nodup) : (close passes cells).Nodup := by
  simpa [close_exact] using distinct

end Hibana.PublishedClose
