import Lean.Data.Json
import Uvarint.Spec

open Lean

private def tagged (key : String) (v : Json) : Json := Json.mkObj [(key, v)]

private def nibble (c : Char) : Except String Nat := do
  if '0' ≤ c ∧ c ≤ '9' then return c.toNat - '0'.toNat
  if 'a' ≤ c ∧ c ≤ 'f' then return c.toNat - 'a'.toNat + 10
  throw "expected lowercase hexadecimal bytes"

private def parseHex : List Char → Except String (List UInt8)
  | [] => pure []
  | [_] => throw "expected an even number of hex digits"
  | hi :: lo :: rest => do
    let h ← nibble hi
    let l ← nibble lo
    return UInt8.ofNat (16 * h + l) :: (← parseHex rest)

private def hexDigit (n : Nat) : Char :=
  Char.ofNat (if n < 10 then '0'.toNat + n else 'a'.toNat + n - 10)

private def echoBytes (bs : List UInt8) : Json :=
  let chars := bs.flatMap fun b => [hexDigit (b.toNat / 16), hexDigit (b.toNat % 16)]
  tagged "ok" (tagged "bytes" (.str (String.ofList chars)))

private def outcome (r : Uvarint.Result) : Json :=
  let (x, count) : Nat × Int := match r with
    | .value x n => (x.toNat, (n : Int))
    | .incomplete => (0, 0)
    | .overflow n => (0, -(n : Int))
  tagged "ok" (tagged "tuple" (.arr #[tagged "int" (.str (toString x)),
                                      tagged "int" (.str (toString count))]))

private def unchecked (why : String) : Json := Json.mkObj [("q", "unchecked"), ("why", .str why)]

private def dispatch (request : Json) : Except String Json := do
  let op ← (← request.getObjVal? "op").getStr?
  unless op == "echo" || op == "run" || op == "check_q" do throw s!"unknown operation: {op}"
  if op != "echo" then
    let unit ← (← request.getObjVal? "theorem").getStr?
    unless unit == "Uvarint.Amd64.Decode.result" do throw s!"unknown theorem: {unit}"
  if op == "check_q" then
    let _ ← request.getObjVal? "output"
  let val ← request.getObjVal? "value"
  let [(key, payload)] := (← val.getObj?).toList | throw "expected a single-key tagged value"
  unless key == "bytes" do
    if op == "check_q" then return unchecked "outside domain: type"
    if op == "echo" then throw "expected tagged bytes"
    return tagged "rejected" "type"
  let hex ← payload.getStr?
  if hex.length > 64 then
    if op == "check_q" then return unchecked "outside domain: precondition"
    if op == "echo" then throw "expected at most 32 bytes"
    return tagged "rejected" "precondition"
  let bs ← parseHex hex.toList
  if op == "echo" then return echoBytes bs
  if op == "check_q" then return unchecked "comparing numerical API results only; no machine-code theorem is checked"
  return outcome (Uvarint.decode bs)

@[extern "diffo_coverage_attach"]
private opaque attachCoverage (shmid size : UInt32) : BaseIO Bool

@[extern "diffo_lean_coverage_guard_count"]
private opaque guardCount (_ : @& Unit) : USize

@[extern "diffo_lean_coverage_window"]
private opaque coverageWindow (enabled : Bool) : BaseIO Unit

private def attach : IO (Option Json) := do
  match ← IO.getEnv "DIFFO_LEAN_COVERAGE_SHMID", ← IO.getEnv "DIFFO_LEAN_COVERAGE_MAP_SIZE" with
  | none, none => return none
  | some rawId, some rawSize =>
    let some id := rawId.toNat? | throw (IO.userError "invalid coverage id")
    let some size := rawSize.toNat? | throw (IO.userError "invalid coverage size")
    unless id < 2^31 && size < 2^32 do throw (IO.userError "invalid coverage map")
    unless ← attachCoverage id.toUInt32 size.toUInt32 do throw (IO.userError "cannot attach coverage map")
    return some (Json.mkObj [("guard_count", toJson (guardCount ()).toNat), ("map_size", toJson size)])
  | _, _ => throw (IO.userError "incomplete coverage environment")

def main : IO Unit := do
  let info ← attach
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  repeat
    let line ← stdin.getLine
    if line.isEmpty then break
    let req := Json.parse line
    let op := req.bind fun j => (j.getObjVal? "op").bind Json.getStr?
    let reply ← if let (some handshake, .ok "coverage_info") := (info, op) then pure handshake else do
      let record := match op with
        | .ok "run" => info.isSome
        | _ => false
      if record then coverageWindow true
      let result := match req.bind dispatch with
        | .ok value => value
        | .error why => tagged "protocol_error" (.str why)
      if record then coverageWindow false
      pure result
    stdout.putStrLn reply.compress
    stdout.flush
