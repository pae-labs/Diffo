import PyLean.RangeSlice.Slice

open PyLean PyLean.RangeSlice

-- The executable model does return CPython's error; only this theorem excludes it.
example : computeSlice (makeRangeObject 0 0 1) ⟨none, none, some 0⟩ =
    .error (.valueError "slice step cannot be zero") := by decide
