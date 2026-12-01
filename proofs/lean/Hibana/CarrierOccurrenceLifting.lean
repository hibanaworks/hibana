import Hibana.ElasticErasure

namespace Hibana.CarrierOccurrenceLifting

/-- Carrier observations use actual frame labels and frames. No occurrence
or iteration is present in the input word. -/
inductive Event where
  | accept (label : Fin 65536)
  | deliver (frame : TransportFrame)

inductive CarrierRun (start : TransportState) : List Event → TransportState → Prop where
  | nil : CarrierRun start [] start
  | accept : CarrierRun start xs s → s.send label = some next →
      CarrierRun start (xs ++ [.accept label]) next
  | deliver : CarrierRun start xs s → s.pollReceive = .delivered frame next →
      CarrierRun start (xs ++ [.deliver frame]) next

/-- Erased occurrence histories must agree with every physical observation,
including the actual label of the key taken at a FIFO receipt. -/
inductive Occurrences (encode : Nat → Fin 65536) (initial : ElasticAdmissionHistory) :
    List Event → ElasticAdmissionHistory → Prop where
  | nil : Occurrences encode initial [] initial
  | accept : Occurrences encode initial xs h → encode site = label →
      Occurrences encode initial (xs ++ [.accept label]) (h.appendOccurrence site)
  | deliver : Occurrences encode initial xs h →
      h.receive? = some (key, next) → encode key.globalId = frame.frameLabel →
      Occurrences encode initial (xs ++ [.deliver frame]) next

private theorem lift_delivery {enc : Nat → Fin 65536}
    {h : ElasticAdmissionHistory} {s t : TransportState} {f : TransportFrame}
    (related : h.ErasesToTransport enc s) (delivery : s.pollReceive = .delivered f t) :
    ∃ key next, h.receive? = some (key,next) ∧ enc key.globalId = f.frameLabel ∧
      next.ErasesToTransport enc t := by
  have actual := (transport_receive_is_fifo delivery).1
  have aligned := related.2.2.2.2
  have count := congrArg List.length aligned
  have size : h.accepted.length = s.frames.length := by
    simpa [ElasticAdmissionHistory.erasedTrace] using count
  have deliveryIndex := related.2.2.2.1
  have bound := (List.getElem?_eq_some_iff.mp actual).1
  have pos : h.delivered < h.accepted.length := by omega
  let key := h.accepted[h.delivered]'pos
  have atKey : h.accepted[h.delivered]? = some key := by simp [key, pos]
  have actualAt : s.frames[h.delivered]? = some f := by simpa only [deliveryIndex] using actual
  have atLabel := congrArg (fun row : List (Fin 65536) => row[h.delivered]?) aligned
  have exactLabel : enc key.globalId = f.frameLabel := by
    change ((h.erasedTrace.map enc)[h.delivered]?) =
      ((s.frames.map TransportFrame.frameLabel)[h.delivered]?) at atLabel
    simp only [ElasticAdmissionHistory.erasedTrace, List.getElem?_map, atKey,
      Option.map_some, ElasticOccurrenceKey.erase, actualAt, Option.some.injEq] at atLabel
    exact atLabel
  have gets : h.receive? = some (key, {h with delivered := h.delivered+1}) := by
    simp [ElasticAdmissionHistory.receive?, atKey]
  exact ⟨_,_,gets,exactLabel,elastic_transport_erasure_preserved_by_receive related gets delivery⟩

/-- Every finite FIFO execution can be lifted, at any queue depth. The only
descriptor premise concerns statically identifying accepted wire labels in
this word. No ghost occurrence, selected iteration, or enabled abstract
receive is an input. The theorem includes arbitrary nonempty initial histories. -/
theorem lift_every_carrier_run {enc : Nat → Fin 65536} {initial : ElasticAdmissionHistory}
    {start finish : TransportState} {word : List Event}
    (startRelated : initial.ErasesToTransport enc start)
    (run : CarrierRun start word finish)
    (labels : ∀ label, Event.accept label ∈ word → ∃ site, enc site = label) :
    ∃ last, Occurrences enc initial word last ∧ last.ErasesToTransport enc finish := by
  induction run with
  | nil => exact ⟨_,.nil,startRelated⟩
  | @accept xs state label next _ sent ih =>
    obtain ⟨h,prior,align⟩ := ih (fun l occurs => labels l (List.mem_append_left _ occurs))
    obtain ⟨site,exactLabel⟩ := labels label (by simp)
    exact ⟨_,.accept prior exactLabel,elastic_transport_erasure_preserved_by_send align exactLabel sent⟩
  | @deliver xs state frame next _ received ih =>
    obtain ⟨h,prior,align⟩ := ih (fun l occurs => labels l (List.mem_append_left _ occurs))
    obtain ⟨key,last,gets,exactLabel,after⟩ := lift_delivery align received
    exact ⟨last,.deliver prior gets exactLabel,after⟩

end Hibana.CarrierOccurrenceLifting
