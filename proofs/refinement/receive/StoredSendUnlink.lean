import Std

/- Source-specific linked record cleanup. `none` denotes END. The physical
   pointer/extent/access invariant is not established by this module. The
   scan reads the current link memory (not a pre-callback snapshot). -/
namespace Hibana.StoredSendUnlink
abbrev Offset := Nat
abbrev Link := Option Offset
abbrev Words := Offset → Link

def put (f : Words) (x : Offset) (v : Link) : Words :=
  fun y => if y = x then v else f y

structure Storage where
  head : Link
  word : Words

structure Patch where
  previous : Link
  successor : Link
  deriving DecidableEq, Repr

/-- Fuel is a proof-side bound on the finite scan, not a Rust counter. -/
def scan (word : Words) (target : Offset) : Nat → Link → Link → Option Patch
  | 0, _, _ => none
  | n+1, current, previous =>
    match current with
    | none => none
    | some x =>
      if x = target then some ⟨previous,word x⟩
      else scan word target n (word x) (some x)

def applyPatch (s : Storage) (p : Patch) : Storage :=
  match p.previous with
  | none => {s with head := p.successor}
  | some x => {s with word := put s.word x p.successor}

def unlink (s : Storage) (target : Offset) (fuel : Nat) : Option Storage :=
  (scan s.word target fuel s.head none).map (applyPatch s)

/-- A finite linked suffix represented by the actual header words. -/
def Links (word : Words) : List Offset → Prop
  | [] => True
  | x::xs => word x = xs.head? ∧ Links word xs

def Represents (s : Storage) (xs : List Offset) : Prop :=
  s.head = xs.head? ∧ Links s.word xs ∧ xs.Nodup

def lastPrev : List Offset → Link → Link
  | [], prev => prev
  | x::xs, _ => lastPrev xs (some x)

/-- Derive the patch from current words, not from a caller-supplied predecessor. -/
theorem scan_split (word : Words) (target : Offset) (pre post : List Offset)
    (previous : Link) (extra : Nat)
    (h : Links word (pre ++ target :: post))
    (absent : target ∉ pre) :
    scan word target (extra + pre.length + 1) (pre ++ target :: post).head? previous =
      some ⟨lastPrev pre previous, post.head?⟩ := by
  induction pre generalizing previous with
  | nil =>
    have h' : word target = post.head? ∧ Links word post := h
    simp [scan,lastPrev,h'.1]
  | cons x xs ih =>
    have h' : word x = (xs ++ target :: post).head? ∧ Links word (xs ++ target :: post) := h
    have hx : x ≠ target := by intro e; apply absent; simp [e]
    have ha : target ∉ xs := by intro e; apply absent; simp [e]
    have ihResult := ih (some x) h'.2 ha
    have fuel : extra + (x::xs).length + 1 = (extra + xs.length + 1) + 1 := by simp [Nat.add_assoc]
    rw [fuel]
    simpa only [List.cons_append, List.head?_cons, scan, if_neg hx, h'.1, lastPrev] using ihResult

/-- The head splice performs no header write. -/
theorem head_patch (s : Storage) (n : Link) :
    (applyPatch s ⟨none,n⟩).head = n ∧
    (applyPatch s ⟨none,n⟩).word = s.word := by exact ⟨rfl,rfl⟩

/-- Interior splice updates precisely the predecessor's header word. -/
theorem inner_patch (s : Storage) (p : Offset) (n : Link) :
    (applyPatch s ⟨some p,n⟩).head = s.head ∧
    (applyPatch s ⟨some p,n⟩).word p = n ∧
    (∀ q, q ≠ p → (applyPatch s ⟨some p,n⟩).word q = s.word q) := by
  exact ⟨rfl, by simp [applyPatch,put], by intro q h; simp [applyPatch,put,h]⟩

/-- No-target scan of a represented suffix ends at END without a patch. -/
theorem scan_absent (word : Words) (target : Offset) (xs : List Offset)
    (previous : Link) (extra : Nat) (h : Links word xs) (absent : target ∉ xs) :
    scan word target (xs.length + extra + 1) xs.head? previous = none := by
  induction xs generalizing previous with
  | nil => simp [scan]
  | cons x xs ih =>
    have h' : word x = xs.head? ∧ Links word xs := h
    have hx : x ≠ target := by intro e; apply absent; simp [e]
    have ha : target ∉ xs := by intro e; apply absent; simp [e]
    have ihResult := ih (some x) h'.2 ha
    have fuel : (x::xs).length + extra + 1 = (xs.length + extra + 1) + 1 := by simp [List.length_cons]; omega
    rw [fuel]
    simpa only [List.head?_cons,scan,if_neg hx,h'.1] using ihResult

theorem links_congr {word next : Words} {xs : List Offset}
    (h : Links word xs) (eq : ∀ x ∈ xs, next x = word x) : Links next xs := by
  induction xs with
  | nil => trivial
  | cons x xs ih =>
    have h' : word x = xs.head? ∧ Links word xs := h
    exact ⟨(eq x (by simp)).trans h'.1, ih h'.2 (fun y hy => eq y (by simp [hy]))⟩

theorem splice_inner (word : Words) (x : Offset) (xs : List Offset)
    (target : Offset) (post : List Offset)
    (h : Links word ((x::xs) ++ target::post))
    (nd : ((x::xs) ++ target::post).Nodup) :
    ∃ p, p ∈ x::xs ∧ lastPrev (x::xs) none = some p ∧
      Links (put word p post.head?) ((x::xs) ++ post) := by
  induction xs generalizing x with
  | nil =>
    have h' : word x = some target ∧ word target = post.head? ∧ Links word post := h
    have no : x ∉ post := by
      intro hx; exact (List.nodup_cons.mp nd).1 (by simp [hx])
    refine ⟨x,by simp,rfl,?_⟩
    exact ⟨by simp [put], links_congr h'.2.2 (by intro y hy; have ne : y ≠ x := fun e => no (e ▸ hy); simp [put,ne])⟩
  | cons y ys ih =>
    have h' : word x = some y ∧ Links word ((y::ys) ++ target::post) := h
    obtain ⟨p,pm,prev,linked⟩ := ih y h'.2 (List.nodup_cons.mp nd).2
    have ne : x ≠ p := by
      intro e; apply (List.nodup_cons.mp nd).1
      exact List.mem_append.mpr (Or.inl (e ▸ pm))
    refine ⟨p,by simp [pm],?_,?_⟩
    · exact prev
    · exact ⟨by simp [put,ne,h'.1],linked⟩

/-- For a represented finite live chain, calculate the new storage and prove
    the precise remaining chain. No expected post-state is an input. -/
theorem unlink_live (s : Storage) (xs : List Offset) (target : Offset)
    (h : Represents s xs) (live : target ∈ xs) :
    ∃ pre post result, xs = pre ++ target::post ∧
      unlink s target xs.length = some result ∧ Represents result (pre ++ post) := by
  obtain ⟨pre,post,split⟩ := List.append_of_mem live
  subst xs
  obtain ⟨head,links,nd⟩ := h
  have absent : target ∉ pre := by
    intro ht
    exact (List.nodup_append.mp nd).2.2 target ht target (by simp) rfl
  have scanEq := scan_split s.word target pre post none post.length links absent
  have fuel : (pre ++ target::post).length = post.length + pre.length + 1 := by simp; omega
  have noDup : (pre ++ post).Nodup :=
    List.Nodup.sublist ((List.Sublist.refl post).cons target |>.append_left pre) nd
  have calcPatch : unlink s target (pre ++ target::post).length =
      some (applyPatch s ⟨lastPrev pre none,post.head?⟩) := by
    unfold unlink
    rw [head,fuel,scanEq]
    rfl
  cases pre with
  | nil =>
    refine ⟨[],post,_,rfl,calcPatch,?_⟩
    exact ⟨rfl,links.2,noDup⟩
  | cons x xs =>
    obtain ⟨p,_,prev,linked⟩ := splice_inner s.word x xs target post links nd
    refine ⟨x::xs,post,_,rfl,calcPatch,?_⟩
    simp only [prev,applyPatch,Represents]
    exact ⟨head,linked,noDup⟩

/-- Source initialization: END head, bytes not read before a live park. -/
def initial (words : Words) : Storage := ⟨none,words⟩

theorem initial_represents (words : Words) : Represents (initial words) [] := by
  exact ⟨rfl,trivial,List.nodup_nil⟩

/-- The last writes of SendStorage::park: header link and head publication.
    Payload and length are not modeled here. `fresh` below is the obligation
    from actual scratch gap selection, not a test inserted into the Rust. -/
def publishPark (s : Storage) (x : Offset) : Storage :=
  ⟨some x, put s.word x s.head⟩

theorem park_represents (s : Storage) (xs : List Offset) (x : Offset)
    (rep : Represents s xs) (fresh : x ∉ xs) : Represents (publishPark s x) (x::xs) := by
  obtain ⟨head,linked,nd⟩ := rep
  refine ⟨rfl,?_,List.nodup_cons.mpr ⟨fresh,nd⟩⟩
  exact ⟨by simp [publishPark,put,head],links_congr linked (by intro y hy; have ne : y ≠ x := fun e => fresh (e ▸ hy); simp [publishPark,put,ne])⟩

/-- Read the live chain from concrete link words. A finite representation
    proves that the bound is enough; it is not a runtime list-length counter. -/
def readChain (word : Words) : Nat → Link → Option (List Offset)
  | 0, none => some []
  | 0, some _ => none
  | _+1, none => some []
  | n+1, some x => (readChain word n (word x)).map (List.cons x)

theorem read_chain_exact (word : Words) (xs : List Offset) (extra : Nat)
    (linked : Links word xs) : readChain word (extra + xs.length) xs.head? = some xs := by
  induction xs with
  | nil => cases extra <;> rfl
  | cons x xs ih =>
    have h : word x = xs.head? ∧ Links word xs := linked
    simp [readChain,h.1,ih h.2]

/-- Initialization + a fresh park yields the target in a computed chain;
    the subsequent unlink succeeds without supplying a separate live list. -/
theorem just_parked_unlinks (words : Words) (x : Offset) :
    ∃ result, unlink (publishPark (initial words) x) x 1 = some result ∧
      Represents result [] := by
  exact ⟨applyPatch (publishPark (initial words) x) ⟨none,none⟩,
    by simp [unlink,scan,publishPark,put,initial],⟨rfl,trivial,List.nodup_nil⟩⟩

end Hibana.StoredSendUnlink
