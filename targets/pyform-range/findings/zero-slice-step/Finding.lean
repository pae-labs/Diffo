import PyLean.RangeSlice.Slice

open PyLean.RangeSlice

-- The three premises of RangeSliceSeq at the concrete receiver, length and slice.
private def r : Range := makeRangeObject 0 0 1
private def s : Slice := ⟨none, none, some 0⟩

theorem spec_excludes_input : ¬ (r.WF ∧ r.Len 0 ∧ s.step ≠ some 0) := by
  intro h
  exact h.2.2 rfl

-- The receiver and length are valid. The excluded premise is the slice step.
example : r.WF ∧ r.Len 0 := by
  have hw : r.WF := makeRangeObject_wf 0 0 1 (by decide)
  exact ⟨hw, hw.len⟩
