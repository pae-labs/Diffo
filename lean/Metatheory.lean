/-!
# When do proofs rule out a difference?

The definitions and proofs behind `docs/method/problem-definition.md`.
It is not a default target. Check it by hand, in this directory:

    lake build Metatheory

`f` is the original, `m` the definition we tested, `m'` the definition a
theorem is about, and `eqv` the comparison policy. The answers `Y` include
errors and refusals. The final section relates inputs and answers when the
two sides use different types. We assume the proofs about the model are valid.
-/

namespace Metatheory

variable {X Y : Type}

/-- The content of a theorem `∀ x, pre x (g x) → post x (g x)` about a
function `g`. The precondition may mention the answer, because some theorems
assume something about what the function returned. -/
structure Claim (X Y : Type) where
  pre : X → Y → Prop
  post : X → Y → Prop

/-- The claim is true of the function `g`. -/
def Claim.TrueOf (t : Claim X Y) (g : X → Y) : Prop :=
  ∀ x, t.pre x (g x) → t.post x (g x)

/-- The answer `y` at `x` breaks the claim. -/
def Claim.Broken (t : Claim X Y) (x : X) (y : Y) : Prop :=
  t.pre x y ∧ ¬ t.post x y

/-- No claim in `T` is broken by the answer `y` at `x`. -/
def Allows (T : List (Claim X Y)) (x : X) (y : Y) : Prop :=
  ∀ t ∈ T, ¬ t.Broken x y

/-- The claims leave only one answer at `x`, up to the comparison policy. -/
def Determines (T : List (Claim X Y)) (eqv : Y → Y → Prop) (x : X) : Prop :=
  ∀ y y', Allows T x y → Allows T x y' → eqv y y'

/-! ## Three conditions that rule out a difference -/

theorem agree_of_conditions {T : List (Claim X Y)} {eqv : Y → Y → Prop}
    {f m : X → Y} {x : X} (original : Allows T x (f x)) (tested : Allows T x (m x))
    (determined : Determines T eqv x) : eqv (f x) (m x) :=
  determined _ _ original tested

/-! ## Five reasons why a difference was not ruled out -/

/-- Why the claims `T` did not rule out a difference between `f` and `m` at `x`. -/
inductive Reason
  | noTheorem | falseOfOriginal | otherCopy | leavesOut | tooWeak

def Reason.Holds (T : List (Claim X Y)) (f m : X → Y) (x : X) : Reason → Prop
  | noTheorem => T = []
  | falseOfOriginal => ∃ t ∈ T, t.Broken x (f x)
  | otherCopy => ∃ t ∈ T, t.Broken x (m x)
  | leavesOut => T ≠ [] ∧ ∀ t ∈ T, ¬ t.pre x (m x)
  | tooWeak => (∃ t ∈ T, t.pre x (m x)) ∧ Allows T x (f x) ∧ Allows T x (m x)

/-- At least one reason always holds. -/
theorem exhaustive (T : List (Claim X Y)) (f m : X → Y) (x : X) :
    ∃ r : Reason, r.Holds T f m x := by
  by_cases h0 : T = []
  · exact ⟨.noTheorem, h0⟩
  by_cases hf : ∃ t ∈ T, t.Broken x (f x)
  · exact ⟨.falseOfOriginal, hf⟩
  by_cases hm : ∃ t ∈ T, t.Broken x (m x)
  · exact ⟨.otherCopy, hm⟩
  by_cases hp : ∃ t ∈ T, t.pre x (m x)
  · exact ⟨.tooWeak, hp, fun t ht hb => hf ⟨t, ht, hb⟩, fun t ht hb => hm ⟨t, ht, hb⟩⟩
  · exact ⟨.leavesOut, h0, fun t ht h => hp ⟨t, ht, h⟩⟩

/-- Two reasons hold together only if one of them is `falseOfOriginal`. -/
theorem overlap {T : List (Claim X Y)} {f m : X → Y} {x : X} {r s : Reason}
    (hr : r.Holds T f m x) (hs : s.Holds T f m x) :
    r = s ∨ r = .falseOfOriginal ∨ s = .falseOfOriginal := by
  cases r <;> cases s <;> simp only [Reason.Holds, Allows, Claim.Broken] at hr hs <;> grind

/-- If `f` and `m` differ and no claim is broken, the claims do not determine
the answer. This covers `noTheorem`, `tooWeak` and, with a true claim about
the original, `leavesOut`. -/
theorem not_determined {T : List (Claim X Y)} {eqv : Y → Y → Prop} {f m : X → Y} {x : X}
    (differ : ¬ eqv (f x) (m x)) (original : Allows T x (f x)) (tested : Allows T x (m x)) :
    ¬ Determines T eqv x :=
  fun h => differ (agree_of_conditions original tested h)

/-- None of the five can be dropped: whenever `f` and `m` disagree under a
reflexive policy (so `f x ≠ m x`), for each reason there are claims under which
it is the only reason holding for that same discrepancy. -/
theorem none_redundant {f m : X → Y} {x : X} (hne : f x ≠ m x) (r : Reason) :
    ∃ T : List (Claim X Y),
      r.Holds T f m x ∧ ∀ s : Reason, s.Holds T f m x → s = r := by
  cases r
  case noTheorem => exact ⟨[], by simp [Reason.Holds], fun s => by
    cases s <;> simp [Reason.Holds]⟩
  case falseOfOriginal => exact ⟨[⟨fun _ _ => True, fun _ y => y = m x⟩],
    by simp [Reason.Holds, Claim.Broken, hne], fun s => by
      cases s <;> simp [Reason.Holds, Allows, Claim.Broken, hne]⟩
  case otherCopy => exact ⟨[⟨fun _ _ => True, fun _ y => y = f x⟩],
    by simp [Reason.Holds, Claim.Broken, Ne.symm hne], fun s => by
      cases s <;> simp [Reason.Holds, Allows, Claim.Broken, Ne.symm hne]⟩
  case leavesOut => exact ⟨[⟨fun _ _ => False, fun _ _ => True⟩],
    by simp [Reason.Holds], fun s => by
      cases s <;> simp [Reason.Holds, Allows, Claim.Broken]⟩
  case tooWeak => exact ⟨[⟨fun _ _ => True, fun _ _ => True⟩],
    by simp [Reason.Holds, Allows, Claim.Broken], fun s => by
      cases s <;> simp [Reason.Holds, Allows, Claim.Broken]⟩

theorem none_redundant_of_differ {eqv : Y → Y → Prop} (refl : ∀ y, eqv y y)
    {f m : X → Y} {x : X} (differ : ¬ eqv (f x) (m x)) (r : Reason) :
    ∃ T : List (Claim X Y),
      r.Holds T f m x ∧ ∀ s : Reason, s.Holds T f m x → s = r :=
  none_redundant (fun e => differ (by rw [← e]; exact refl (f x))) r

/-! ## One theorem or all of them -/

/-- A broken claim stays broken when more claims are added. `falseOfOriginal`
and `otherCopy` can therefore be shown with one theorem. The other three
reasons can change when a theorem is added, so they need the whole list. -/
theorem broken_mono {T T' : List (Claim X Y)} {f m : X → Y} {x : X} (sub : ∀ t ∈ T, t ∈ T')
    {r : Reason} (hr : r = .falseOfOriginal ∨ r = .otherCopy) (h : r.Holds T f m x) :
    r.Holds T' f m x := by
  rcases hr with rfl | rfl <;> exact let ⟨t, ht, hb⟩ := h; ⟨t, sub t ht, hb⟩

/-- A list of claims leaves `x` out if each one of them does. -/
theorem leavesOut_iff {T : List (Claim X Y)} {f m : X → Y} {x : X} :
    Reason.leavesOut.Holds T f m x ↔ T ≠ [] ∧ ∀ t ∈ T, Reason.leavesOut.Holds [t] f m x := by
  simp [Reason.Holds]

/-! ## What each reason establishes -/

/-- `falseOfOriginal` refutes the claim about the original. One input is enough. -/
theorem refutes {t : Claim X Y} {f : X → Y} {x : X} (h : t.Broken x (f x)) : ¬ t.TrueOf f :=
  fun ht => h.2 (ht x h.1)

/-- `otherCopy` earns its name: the proof is about a function that returns
something else at `x`. -/
theorem other_copy_differs {t : Claim X Y} {m m' : X → Y} {x : X}
    (proved : t.TrueOf m') (h : t.Broken x (m x)) : m x ≠ m' x :=
  fun e => h.2 (by rw [e]; exact proved x (e ▸ h.1))

/-- If every proof is about the tested definition, `otherCopy` is impossible. -/
theorem no_other_copy {T : List (Claim X Y)} {f m : X → Y} (proved : ∀ t ∈ T, t.TrueOf m)
    (x : X) : ¬ Reason.otherCopy.Holds T f m x :=
  fun ⟨t, ht, hb⟩ => refutes hb (proved t ht)

/-! ## Why we look for differences -/

/-- The policy never equates an answer that breaks the claim with one that does not. -/
def Claim.Respects (t : Claim X Y) (eqv : Y → Y → Prop) : Prop :=
  ∀ x y y', eqv y y' → t.Broken x y → t.Broken x y'

/-- Where the original breaks a claim proved about the tested definition, the
two sides differ. Comparing them can therefore miss no such input, if the
policy respects the claim. -/
theorem violation_is_difference {t : Claim X Y} {eqv : Y → Y → Prop} {f m : X → Y} {x : X}
    (proved : t.TrueOf m) (respects : t.Respects eqv) (h : t.Broken x (f x)) :
    ¬ eqv (f x) (m x) :=
  fun e => refutes (respects x _ _ e h) proved

/-! ## Agreement on a list of inputs -/

/-- Whatever the original is, a model can agree on every listed input and
differ at an unlisted input, if there are two distinct answers. -/
theorem agree_on_list_only {X : Type u} {Y : Type v} {xs : List X} {x₀ : X} (outside : x₀ ∉ xs)
    {y₁ y₂ : Y} (two : y₁ ≠ y₂) (f : X → Y) :
    ∃ m : X → Y, (∀ x ∈ xs, m x = f x) ∧ m x₀ ≠ f x₀ := by
  classical
  refine ⟨fun x => if x = x₀ then (if f x₀ = y₁ then y₂ else y₁) else f x, ?_, ?_⟩
  · intro x hx
    have h : x ≠ x₀ := fun e => outside (e ▸ hx)
    simp [h]
  · by_cases h : f x₀ = y₁
    · simpa [h] using Ne.symm two
    · simpa [h] using Ne.symm h

/-! ## Claims about several calls -/

section Group
variable {C : Type} {A : C → Type}

/-- A call `c` names a function and its arguments, and `A c` is its answer
type. The claim's instance `x` can use answers from the whole group. -/
abbrev GroupClaim (X C : Type) (A : C → Type) := Claim X ((c : C) → A c)

/-- At `x`, the answers to the listed calls fix both the precondition and
the conclusion. The list can depend on answers to earlier calls. -/
def GroupClaim.Observes (t : GroupClaim X C A) (calls : X → ((c : C) → A c) → List C) : Prop :=
  ∀ x g g', (∀ c ∈ calls x g, g c = g' c) →
    (t.pre x g ↔ t.pre x g') ∧ (t.post x g ↔ t.post x g')

/-- Recorded answers suffice to check whether this instance is broken. -/
theorem GroupClaim.broken_iff {t : GroupClaim X C A} {calls : X → ((c : C) → A c) → List C}
    (obs : t.Observes calls) {x : X} {g g' : (c : C) → A c} (same : ∀ c ∈ calls x g, g c = g' c) :
    t.Broken x g ↔ t.Broken x g' := by
  obtain ⟨hp, hq⟩ := obs x g g' same
  simp only [Claim.Broken, hp, hq]

/-- Check the same five reasons, using the group as the answer at `x`. -/
def Reason.GroupHolds (T : List (GroupClaim X C A)) (f m : (c : C) → A c) (x : X) (r : Reason) :
    Prop :=
  r.Holds T (fun _ => f) (fun _ => m) x

theorem group_exhaustive (T : List (GroupClaim X C A)) (f m : (c : C) → A c) (x : X) :
    ∃ r : Reason, r.GroupHolds T f m x :=
  exhaustive T (fun _ => f) (fun _ => m) x

theorem group_overlap {T : List (GroupClaim X C A)} {f m : (c : C) → A c} {x : X} {r s : Reason}
    (hr : r.GroupHolds T f m x) (hs : s.GroupHolds T f m x) :
    r = s ∨ r = .falseOfOriginal ∨ s = .falseOfOriginal :=
  overlap hr hs

end Group

/-- Embed a single-call claim by reading only the answer at its input. -/
def Claim.toGroup (t : Claim X Y) : GroupClaim X X (fun _ => Y) :=
  ⟨fun x g => t.pre x (g x), fun x g => t.post x (g x)⟩

theorem toGroup_trueOf {t : Claim X Y} {g : X → Y} : t.toGroup.TrueOf (fun _ => g) ↔ t.TrueOf g :=
  Iff.rfl

theorem toGroup_observes (t : Claim X Y) : t.toGroup.Observes (fun x _ => [x]) := by
  intro x g g' h
  simp [Claim.toGroup, h x (by simp)]

theorem toGroup_holds {T : List (Claim X Y)} {f m : X → Y} {x : X} {r : Reason} :
    r.GroupHolds (T.map Claim.toGroup) f m x ↔ r.Holds T f m x := by
  have exists_map (P : GroupClaim X X (fun _ => Y) → Prop) :
      (∃ t ∈ T.map Claim.toGroup, P t) ↔ ∃ t ∈ T, P t.toGroup := by
    constructor
    · rintro ⟨_, ht, hp⟩
      obtain ⟨t, hmem, rfl⟩ := List.mem_map.mp ht
      exact ⟨t, hmem, hp⟩
    · rintro ⟨t, ht, hp⟩
      exact ⟨t.toGroup, List.mem_map.mpr ⟨t, ht, rfl⟩, hp⟩
  cases r <;> simp only [Reason.GroupHolds, Reason.Holds, Allows, Claim.Broken, exists_map,
    Ne, List.map_eq_nil_iff, List.forall_mem_map, Claim.toGroup]

theorem group_none_redundant {C : Type} {A : C → Type} {f m : (c : C) → A c} {x : X}
    (hne : f ≠ m) (r : Reason) :
    ∃ T : List (GroupClaim X C A),
      r.GroupHolds T f m x ∧ ∀ s : Reason, s.GroupHolds T f m x → s = r :=
  none_redundant hne r

/-! ### Round trips and monotonicity -/

inductive CodecCall (V B : Type) | encode (v : V) | decode (b : B)

def CodecCall.Answer {V B : Type} : CodecCall V B → Type
  | .encode _ => B
  | .decode _ => V

/-- The second call uses the answer from the first. -/
def roundTrip {V B : Type} : GroupClaim V (CodecCall V B) CodecCall.Answer :=
  ⟨fun _ _ => True, fun v g => g (.decode (g (.encode v))) = v⟩

theorem roundTrip_observes {V B : Type} :
    (roundTrip (V := V) (B := B)).Observes (fun v g => [.encode v, .decode (g (.encode v))]) := by
  intro v g g' h
  have enc := h (.encode v) (by simp)
  have dec := h (.decode (g (.encode v))) (by simp)
  exact ⟨Iff.rfl, by dsimp [roundTrip]; rw [← enc, dec]⟩

def monotoneClaim {V W : Type} [LE V] [LE W] : GroupClaim (V × V) V (fun _ => W) :=
  ⟨fun (a, b) _ => a ≤ b, fun (a, b) g => g a ≤ g b⟩

theorem monotone_observes {V W : Type} [LE V] [LE W] :
    (monotoneClaim (V := V) (W := W)).Observes (fun (a, b) _ => [a, b]) := by
  intro ⟨a, b⟩ g g' h
  simp [monotoneClaim, h a (by simp), h b (by simp)]

/-! ### Reachable states -/

section Reachable
variable {S O : Type}

def run (g : S × O → S) (s : S) (os : List O) : S :=
  os.foldl (fun s o => g (s, o)) s

def trace (g : S × O → S) : S → List O → List (S × O)
  | _, [] => []
  | s, o :: os => (s, o) :: trace g (g (s, o)) os

inductive Reachable (g : S × O → S) (s₀ : S) : S → Prop
  | start : Reachable g s₀ s₀
  | step {s : S} (o : O) : Reachable g s₀ s → Reachable g s₀ (g (s, o))

theorem reachable_iff {g : S × O → S} {s₀ s : S} : Reachable g s₀ s ↔ ∃ os, run g s₀ os = s := by
  constructor
  · intro h
    induction h with
    | start => exact ⟨[], rfl⟩
    | step o _ ih => obtain ⟨os, rfl⟩ := ih; exact ⟨os ++ [o], by simp [run, List.foldl_append]⟩
  · rintro ⟨os, rfl⟩
    suffices ∀ s, Reachable g s₀ s → Reachable g s₀ (run g s os) from this s₀ .start
    induction os with
    | nil => exact fun _ h => h
    | cons o _ ih => exact fun s h => ih _ (.step o h)

/-- Each instance is a sequence of operations from the initial state. -/
def invariantClaim (s₀ : S) (inv : S → Prop) : GroupClaim (List O) (S × O) (fun _ => S) :=
  ⟨fun _ _ => True, fun os g => inv (run g s₀ os)⟩

theorem invariant_trueOf {g : S × O → S} {s₀ : S} {inv : S → Prop} :
    (invariantClaim s₀ inv).TrueOf (fun _ => g) ↔ ∀ s, Reachable g s₀ s → inv s :=
  ⟨fun h _ hs => by obtain ⟨os, rfl⟩ := reachable_iff.1 hs; exact h os trivial,
    fun h os _ => h _ (reachable_iff.2 ⟨os, rfl⟩)⟩

private theorem run_congr {g g' : S × O → S} {s : S} {os : List O}
    (same : ∀ c ∈ trace g s os, g c = g' c) : run g s os = run g' s os := by
  induction os generalizing s with
  | nil => rfl
  | cons o _ ih =>
    have head := same (s, o) (List.mem_cons_self ..)
    simp only [run, List.foldl_cons, ← head]
    exact ih fun c hc => same c (List.mem_cons_of_mem _ hc)

theorem invariant_observes (s₀ : S) (inv : S → Prop) :
    (invariantClaim (O := O) s₀ inv).Observes (fun os g => trace g s₀ os) :=
  fun _ _ _ same => ⟨Iff.rfl, by simp only [invariantClaim, run_congr same]⟩

end Reachable

/-! ## Different representations -/

section Correspondence
variable {X₀ Y₀ : Type}

/-- Which model inputs and answers stand for values of the original. -/
structure Correspondence (X₀ Y₀ X Y : Type) where
  input : X₀ → X → Prop
  answer : Y₀ → Y → Prop

def Correspondence.same : Correspondence X Y X Y := ⟨Eq, Eq⟩

/-- Check the claims at every model input that stands for `x₀`. A claim
breaks on the original if one corresponding answer breaks it. -/
def Reason.HoldsVia (ρ : Correspondence X₀ Y₀ X Y) (T : List (Claim X Y)) (f : X₀ → Y₀) (m : X → Y)
    (x₀ : X₀) : Reason → Prop
  | noTheorem => T = []
  | falseOfOriginal => ∃ t ∈ T, ∃ x y, ρ.input x₀ x ∧ ρ.answer (f x₀) y ∧ t.Broken x y
  | otherCopy => ∃ t ∈ T, ∃ x, ρ.input x₀ x ∧ t.Broken x (m x)
  | leavesOut => T ≠ [] ∧ ∀ t ∈ T, ∀ x, ρ.input x₀ x → ¬ t.pre x (m x)
  | tooWeak => (∃ t ∈ T, ∃ x, ρ.input x₀ x ∧ t.pre x (m x)) ∧
      (∀ x y, ρ.input x₀ x → ρ.answer (f x₀) y → Allows T x y) ∧ ∀ x, ρ.input x₀ x → Allows T x (m x)

theorem exhaustive_via (ρ : Correspondence X₀ Y₀ X Y) (T : List (Claim X Y)) (f : X₀ → Y₀) (m : X → Y)
    (x₀ : X₀) : ∃ r : Reason, r.HoldsVia ρ T f m x₀ := by
  by_cases h0 : T = []
  · exact ⟨.noTheorem, h0⟩
  by_cases hf : Reason.falseOfOriginal.HoldsVia ρ T f m x₀
  · exact ⟨.falseOfOriginal, hf⟩
  by_cases hm : Reason.otherCopy.HoldsVia ρ T f m x₀
  · exact ⟨.otherCopy, hm⟩
  by_cases hp : ∃ t ∈ T, ∃ x, ρ.input x₀ x ∧ t.pre x (m x)
  · exact ⟨.tooWeak, hp, fun x y hx hy t ht hb => hf ⟨t, ht, x, y, hx, hy, hb⟩,
      fun x hx t ht hb => hm ⟨t, ht, x, hx, hb⟩⟩
  · exact ⟨.leavesOut, h0, fun t ht x hx h => hp ⟨t, ht, x, hx, h⟩⟩

theorem overlap_via {ρ : Correspondence X₀ Y₀ X Y} {T : List (Claim X Y)} {f : X₀ → Y₀} {m : X → Y}
    {x₀ : X₀} {r s : Reason} (hr : r.HoldsVia ρ T f m x₀) (hs : s.HoldsVia ρ T f m x₀) :
    r = s ∨ r = .falseOfOriginal ∨ s = .falseOfOriginal := by
  cases r <;> cases s <;> simp only [Reason.HoldsVia, Allows, Claim.Broken] at hr hs <;> grind

theorem via_same {T : List (Claim X Y)} {f m : X → Y} {x : X} {r : Reason} :
    r.HoldsVia Correspondence.same T f m x ↔ r.Holds T f m x := by
  cases r <;> simp [Reason.HoldsVia, Reason.Holds, Correspondence.same, Allows]

/-- If the answer has a counterpart, determining it up to a policy that
preserves the answer relation also determines whether the two sides agree. -/
theorem agree_via {ρ : Correspondence X₀ Y₀ X Y} {T : List (Claim X Y)} {eqv : Y → Y → Prop}
    {y₀ : Y₀} {x : X} {y y' : Y} (related : ρ.answer y₀ y)
    (original : Allows T x y) (tested : Allows T x y') (determined : Determines T eqv x)
    (respects : ∀ a b c, ρ.answer a b → eqv b c → ρ.answer a c) : ρ.answer y₀ y' :=
  respects _ _ _ related (determined _ _ original tested)

end Correspondence

end Metatheory

#print axioms Metatheory.exhaustive
#print axioms Metatheory.overlap
#print axioms Metatheory.none_redundant
#print axioms Metatheory.none_redundant_of_differ
#print axioms Metatheory.violation_is_difference
#print axioms Metatheory.agree_on_list_only
#print axioms Metatheory.GroupClaim.broken_iff
#print axioms Metatheory.group_exhaustive
#print axioms Metatheory.group_overlap
#print axioms Metatheory.toGroup_trueOf
#print axioms Metatheory.toGroup_observes
#print axioms Metatheory.toGroup_holds
#print axioms Metatheory.group_none_redundant
#print axioms Metatheory.roundTrip_observes
#print axioms Metatheory.monotone_observes
#print axioms Metatheory.reachable_iff
#print axioms Metatheory.invariant_trueOf
#print axioms Metatheory.invariant_observes
#print axioms Metatheory.exhaustive_via
#print axioms Metatheory.overlap_via
#print axioms Metatheory.via_same
#print axioms Metatheory.agree_via
