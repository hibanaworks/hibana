import Std
namespace Hibana.SerialGraph
inductive Path (g : List (List Nat)) (root : Nat) : Nat → Prop
  | start : Path g root root
  | next (prior : Path g root atPC) (edge : dest ∈ g[atPC]?.getD []) : Path g root dest

def closed (g : List (List Nat)) (roots cert : List Nat) (bad : Nat) : Bool :=
  roots.all (cert.contains ·) && cert.all (fun i =>
    i < g.length && (g[i]?.getD []).all (cert.contains ·)) && !cert.contains bad

theorem excludes {g roots cert bad} (check : closed g roots cert bad = true)
    {root n} (start : root ∈ roots) (walk : Path g root n) : n ≠ bad := by
  simp only [closed, Bool.and_eq_true_iff, Bool.not_eq_true'] at check
  have mem : n ∈ cert := by
    induction walk with
    | start => simpa using List.all_eq_true.mp check.1.1 root start
    | next prev edge ih =>
      have h := Bool.and_eq_true_iff.mp (List.all_eq_true.mp check.1.2 _ ih)
      simpa using List.all_eq_true.mp h.2 _ edge
  intro e
  have present : cert.contains bad = true := by simpa [e] using mem
  rw [check.2] at present
  contradiction
end Hibana.SerialGraph
