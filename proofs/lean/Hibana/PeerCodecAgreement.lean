import Hibana.CodecEvidence

namespace Hibana

/-- A cross-peer value contract can be checked on the bytes the two encoders
produce. The translation permits different local Rust payload types. -/
def PeerEncodingsAgree (sender receiver : VerifiedCodec)
    (translate : sender.Payload → receiver.Payload) : Prop :=
  ∀ value, receiver.implementation.encode (translate value) =
    sender.implementation.encode value

/-- Exact additional condition for interpreting a reliably delivered payload
as the application-level translated value. The reverse implication needs
canonical bytes, not just the local round-trip law. -/
theorem peer_decoding_exact_iff_encodings_agree (sender receiver : VerifiedCodec)
    (translate : sender.Payload → receiver.Payload) :
    (∀ value, receiver.implementation.decode (sender.implementation.encode value) =
      some (translate value)) ↔ PeerEncodingsAgree sender receiver translate := by
  constructor
  · intro received value
    exact verified_codec_implementation_accepts_only_canonical_bytes receiver
      (sender.implementation.encode value) (translate value) (received value)
  · intro enc value
    rw [← enc value]
    exact verified_codec_implementation_round_trip receiver (translate value)

end Hibana
