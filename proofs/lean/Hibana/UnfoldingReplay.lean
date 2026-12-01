import Hibana.OccurrenceReplay
namespace Hibana.OccurrenceReplay
open EndpointDelegation

/-- Decide an observation word for a supplied finite unfolding. Normalize the
original source and its expansion, and try every accepted route path. The
caller need not present any route choice, occurrence number or accepted cut. -/
def checkUnfolding {L : Type} [DecidableEq L] {s e : Source}
    (u : SourceUnfolding s e) (view : NormalizedPath → SourcePoint → L) (word : List L) : Bool :=
  match ho : normalize s with
  | none => false
  | some orig =>
    match hn : normalizeExpansion orig.issuance e with
    | none => false
    | some norm =>
      if hi : norm.issuance = orig.issuance then
        norm.paths.attach.any fun ⟨path,selected⟩ =>
          if hs : u.parallelCompatible path.bindings = true then
            if hg : u.guardsCompatible norm.issuance path.bindings = true then
              recognises {
                original := orig
                originalAccepted := ho
                expanded := e
                unfolding := u
                normalized := norm
                accepted := hn
                sameIssuance := hi
                path := path
                selected := selected
                separated := hs
                guarded := hg
                observed := fun _ => false } (view path) [] word
            else false
          else false
      else false

/-- Quantify independently over original source cuts/executions; compare their
actual typed unfolding witnesses. The observation can include the source
binding for each candidate and need not expose its iteration number. -/
def IsSourceWord {L : Type} {s e : Source}
    (u : SourceUnfolding s e) (view : NormalizedPath → SourcePoint → L) (word : List L) : Prop :=
  ∃ (p : SourceOccurrenceCut s), p.expanded = e ∧ HEq p.unfolding u ∧
  ∃ points final, points.map (view p.path) = word ∧
    SourceOccurrenceExecution (occurrenceCut p []) final points

theorem checkUnfolding_exact {L : Type} [DecidableEq L] {s e : Source}
    (u : SourceUnfolding s e) (view : NormalizedPath → SourcePoint → L) (word : List L) :
    checkUnfolding u view word = true ↔ IsSourceWord u view word := by
  constructor
  · intro yes
    unfold checkUnfolding at yes
    split at yes
    · contradiction
    rename_i orig ho
    split at yes
    · contradiction
    rename_i norm hn
    split at yes
    · rename_i hi
      obtain ⟨⟨path, selected⟩, _, found⟩ := List.any_eq_true.mp yes
      dsimp only at found
      split at found
      · rename_i hs
        split at found
        · rename_i hg
          exact ⟨_,rfl,HEq.rfl,(recognises_iff_original_execution _ _ [] word).mp found⟩
        · contradiction
      · contradiction
    · contradiction
  · rintro ⟨⟨orig,ho,expanded,u',norm,hn,hi,path,sel,hs,hg,observed⟩,eq,ueq,points,final,labels,run⟩
    dsimp only at eq ueq
    subst expanded
    have uw : u' = u := eq_of_heq ueq
    subst u'
    unfold checkUnfolding
    split
    · rename_i bad
      simp [ho] at bad
    rename_i actualOrig hOrig
    have sameOrig := Option.some.inj (ho.symm.trans hOrig)
    subst actualOrig
    split
    · rename_i bad
      simp [hn] at bad
    rename_i actualNorm hNorm
    have sameNorm := Option.some.inj (hn.symm.trans hNorm)
    subst actualNorm
    rw [dif_pos hi]
    apply List.any_eq_true.mpr
    refine ⟨⟨path,sel⟩,List.mem_attach _ _,?_⟩
    dsimp only
    rw [dif_pos hs, dif_pos hg]
    exact (recognises_iff_original_execution _ _ [] word).mpr ⟨points,final,labels,run⟩

/-- Over all finite unfoldings, this is an exact characterization for every
choreography. It does not assume the existence of a Rust-to-source extractor. -/
theorem some_unfolding_iff_original {L : Type} [DecidableEq L] (s : Source)
    (view : NormalizedPath → SourcePoint → L) (word : List L) :
    (∃ (e : Source) (u : SourceUnfolding s e), checkUnfolding u view word = true) ↔
    ∃ (p : SourceOccurrenceCut s) (points : List SourcePoint) (final : SourceOccurrenceCut s), points.map (view p.path) = word ∧
      SourceOccurrenceExecution (occurrenceCut p []) final points := by
  constructor
  · rintro ⟨e,u,yes⟩
    obtain ⟨p,_,_,points,final,ls,run⟩ := (checkUnfolding_exact _ _ _).mp yes
    exact ⟨p,points,final,ls,run⟩
  · rintro ⟨p,points,final,ls,run⟩
    exact ⟨_,p.unfolding,(checkUnfolding_exact _ _ _).mpr
      ⟨p,rfl,HEq.rfl,points,final,ls,run⟩⟩

end Hibana.OccurrenceReplay
