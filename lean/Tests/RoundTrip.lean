import Diffo.RoundTrip

open Diffo

namespace RoundTripTest

private def law : RoundTrip Nat Nat String where
  first := Nat.succ
  second
    | 0 => .error "no predecessor"
    | n + 1 => .ok n
  domain := fun n => n > 0
  leftInverse := fun _ _ => rfl

private instance (x : Nat) : Decidable (law.domain x) := inferInstanceAs (Decidable (x > 0))

private def good := checkRoundTrip law 3 (some (3, 7)) (some (7, .ok 3))

-- The intermediate 7 is the original's result, not the port's 4.
#guard good == verdict true
#guard checkRoundTrip law 3 (some (3, 7)) (some (7, .ok 2)) == verdict false
#guard checkRoundTrip law 3 (some (3, 7)) (some (7, .error "decoder refused")) == verdict false
#guard checkRoundTrip law 3 (some (3, 7)) (some (4, .error "unrelated call")) == unchecked "second call did not consume the first result"
#guard checkRoundTrip law 3 (some (2, 7)) (some (7, .ok 3)) == unchecked "first call used a different input"
#guard checkRoundTrip law 3 (some (3, 7)) none == unchecked "missing second result"
#guard checkRoundTrip law 3 none none == unchecked "missing first result"
#guard checkRoundTrip law 0 (some (0, 7)) (some (7, .error "outside domain")) == unchecked "outside theorem domain"

end RoundTripTest
