import Diffo.Message
import Diffo.Reply

/-!
# Diffo

The Lean side of Diffo: decoding and encoding the message format, the reply
helpers, and the helper that turns a theorem's condition into a `rejected`
answer. See `docs/system-design.md`.

`Diffo.Message` holds the tagged values and their strict decoder;
`Diffo.Reply` the `Observation`, the reply shapes, and `rejectedIf`. Tests
run as part of `lake build` (`Tests` is a default target).

Targets built on Lean 4.35.0 can import `Diffo` directly; targets pinned to
other toolchains (or standalone adapters such as
`targets/pyform-range/lean/DiffoAdapter.lean`) may embed a local copy of
these definitions. Templates for the four canonical `Finding.lean` forms live
in `Diffo/Templates`, explained in that directory's README.
-/
