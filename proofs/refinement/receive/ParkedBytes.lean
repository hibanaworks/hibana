import Std

namespace Hibana.ParkedBytes

/-- Layout on successful checked subtraction: prefix slack, 8 bytes of header,
and exactly the original number of bytes through the end of this scratch span. -/
theorem packet_bounds (span used : Nat) (room : used + 8 ≤ span) :
    span - (used + 8) + 8 = span - used ∧
    span - (used + 8) + 8 + used = span ∧
    used ≤ span := by omega

/-- memmove semantics of copy_within for a packet moved to the tail. Rust's
source bytes are the bytes before the call even when source and destination overlap. -/
def tailCopy (scratch : List UInt8) (used : Nat) : List UInt8 :=
  scratch.take (scratch.length - used) ++ scratch.take used

def park (scratch header : List UInt8) (used : Nat) : List UInt8 :=
  (tailCopy scratch used).take (scratch.length - (used + 8)) ++
    header ++ (tailCopy scratch used).drop (scratch.length - used)

theorem snapshot_is_original (scratch header : List UInt8) (used : Nat)
    (room : used + 8 ≤ scratch.length) (headerSize : header.length = 8) :
    (park scratch header used).length = scratch.length ∧
    (park scratch header used).drop (scratch.length - used) = scratch.take used := by
  have cap : used ≤ scratch.length := by omega
  have d : scratch.length - used ≤ scratch.length := by omega
  have hpre : (scratch.take (scratch.length - used)).length = scratch.length - used := by
    simp [List.length_take, Nat.min_eq_left d]
  have hdata : (tailCopy scratch used).drop (scratch.length-used) = scratch.take used := by
    simp [tailCopy, hpre]
  have total : (tailCopy scratch used).length = scratch.length := by
    simp [tailCopy, List.length_take, Nat.min_eq_left d, Nat.min_eq_left cap]; omega
  have front : ((tailCopy scratch used).take (scratch.length - (used + 8))).length =
      scratch.length - (used + 8) := by
    simp [List.length_take,total,Nat.min_eq_left (Nat.sub_le ..)]
  unfold park
  rw [hdata]
  constructor
  · simp [front,headerSize,List.length_take,Nat.min_eq_left cap]; omega
  · have hprefix : (((tailCopy scratch used).take (scratch.length - (used + 8))) ++ header).length =
        scratch.length - used := by simp [front,headerSize]; omega
    rw [← hprefix, List.drop_left]

/-- A transport may consume any successive chunk lengths, including zero,
while retaining arbitrary previous progress for the same frame. -/
def transmit (snapshot : List UInt8) : List Nat → List UInt8
  | [] => []
  | size :: rest => snapshot.take size ++ transmit (snapshot.drop size) rest

theorem arbitrary_chunk_prefix (snapshot : List UInt8) (chunks : List Nat) :
    transmit snapshot chunks = snapshot.take chunks.sum := by
  induction chunks generalizing snapshot with
  | nil => simp [transmit]
  | cons n rest ih =>
    rw [transmit,ih]
    simp only [List.sum_cons]
    exact List.take_add.symm

theorem completed_output_exact (snapshot : List UInt8) (chunks : List Nat)
    (complete : snapshot.length ≤ chunks.sum) : transmit snapshot chunks = snapshot := by
  rw [arbitrary_chunk_prefix,List.take_of_length_le complete]

theorem parked_completed_output (scratch header : List UInt8) (used : Nat)
    (room : used + 8 ≤ scratch.length) (headerSize : header.length = 8)
    (chunks : List Nat) (complete : used ≤ chunks.sum) :
    transmit ((park scratch header used).drop (scratch.length - used)) chunks =
      scratch.take used := by
  rw [(snapshot_is_original scratch header used room headerSize).2]
  apply completed_output_exact
  exact Nat.le_trans (by rw [List.length_take]; exact Nat.min_le_left .. : (scratch.take used).length ≤ used) complete

theorem mixed_observation_possible :
    ([17,34] : List UInt8).take 1 ++ ([51,68] : List UInt8).drop 1 = [17,68] ∧
    ([17,68] : List UInt8) ≠ [17,34] ∧ ([17,68] : List UInt8) ≠ [51,68] := by decide

end Hibana.ParkedBytes
