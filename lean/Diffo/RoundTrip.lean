import Diffo.Reply

namespace Diffo

/-- The law binds the two port entry points and their actual admission condition.
    It proves a fact about the port, not about either observation from the original. -/
structure RoundTrip (Input Middle Error : Type) where
  first : Input → Middle
  second : Middle → Except Error Input
  domain : Input → Prop
  leftInverse : ∀ x, domain x → second (first x) = .ok x

/-- `none` means the call was not observed; `some (_, .error _)` records a
    completed call and contradicts the law when the trace is linked and admitted. -/
def checkRoundTrip [DecidableEq α] [DecidableEq β] (law : RoundTrip α β ε)
    (x : α) [Decidable (law.domain x)] (first : Option (α × β))
    (second : Option (β × Except ε α)) : Lean.Json := Id.run do
  unless law.domain x do return unchecked "outside theorem domain"
  let some (input, middle) := first | return unchecked "missing first result"
  unless input = x do return unchecked "first call used a different input"
  let some (consumed, output) := second | return unchecked "missing second result"
  unless consumed = middle do return unchecked "second call did not consume the first result"
  match output with
  | .ok value => return verdict (decide (value = x))
  | .error _ => return verdict false

end Diffo
