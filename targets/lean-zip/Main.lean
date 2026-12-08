import Zip.Spec.ZlibCorrect
import Diffo.RoundTrip

open Lean Diffo Zip.Native

private def law : RoundTrip ByteArray ByteArray String where
  first := fun data => ZlibEncode.compress data (6 : UInt8)
  second := fun stream => ZlibDecode.decompressSingle stream 64
  domain := fun data => data.size ≤ 64
  leftInverse := fun data hsize =>
    Zip.Native.zlib_decompressSingle_compress data (6 : UInt8) 64 hsize

private instance (data : ByteArray) : Decidable (law.domain data) :=
  inferInstanceAs (Decidable (data.size ≤ 64))

private def readBytes (request : Json) (field : String) (limit : Nat) : Except String ByteArray := do
  let items ← (← request.getObjVal? field).getArr?
  if items.size > limit then throw s!"{field} exceeds the {limit}-byte fixture limit"
  let mut bytes := ByteArray.emptyWithCapacity items.size
  for item in items do
    let n ← item.getNat?
    if n > 255 then throw s!"{field} contains a value outside 0..255"
    bytes := bytes.push n.toUInt8
  return bytes

private def jsonBytes (bytes : ByteArray) : Json := Id.run do
  let mut items := Array.emptyWithCapacity bytes.size
  for b in bytes do
    items := items.push (b.toNat : Json)
  return .arr items

private def replay (request : Json) : Except String Json := do
  let input ← readBytes request "input" 64
  let zlibEncoded ← readBytes request "zlibEncoded" 128
  let zlibConsumed ← readBytes request "zlibConsumed" 128
  let zlibDecoded ← readBytes request "zlibDecoded" 64
  let leanEncoded := law.first input
  let leanResult := law.second leanEncoded
  let leanVerdict := checkRoundTrip law input (some (input, leanEncoded))
    (some (leanEncoded, leanResult))
  let leanDecoded ← leanResult.mapError fun err => s!"Lean self-decode ({leanVerdict.compress}): {err}"
  let fromZlib ← (law.second zlibEncoded).mapError ("Lean cross-decode: " ++ ·)
  return Json.mkObj [
    ("leanEncoded", jsonBytes leanEncoded), ("leanDecoded", jsonBytes leanDecoded),
    ("fromZlib", jsonBytes fromZlib),
    ("leanVerdict", leanVerdict),
    ("zlibVerdict", checkRoundTrip law input (some (input, zlibEncoded))
      (some (zlibConsumed, .ok zlibDecoded)))]

def main : IO Unit := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  repeat
    let line ← stdin.getLine
    if line.isEmpty then break
    if line.utf8ByteSize > 4096 then throw (IO.userError "fixture request exceeds 4096 bytes")
    match (Json.parse line).bind replay with
    | .error msg => throw (IO.userError msg)
    | .ok reply =>
      stdout.putStrLn reply.compress
      stdout.flush
