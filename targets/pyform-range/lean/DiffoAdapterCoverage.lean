import DiffoAdapter

@[extern "diffo_coverage_attach"]
private opaque attachCoverage (shmid size : UInt32) : BaseIO Bool

@[extern "diffo_lean_coverage_guard_count"]
private opaque guardCount (_ : @& Unit) : USize

@[extern "diffo_lean_coverage_window"]
private opaque coverageWindow (enabled : Bool) : BaseIO Unit

def main : IO Unit := do
  match (← IO.getEnv "DIFFO_LEAN_COVERAGE_SHMID"), (← IO.getEnv "DIFFO_LEAN_COVERAGE_MAP_SIZE") with
  | none, none => DiffoAdapter.serve
  | some rawId, some rawSize =>
    let error := IO.userError s!"cannot attach Lean coverage map (shmid={rawId}, size={rawSize})"
    let some id := rawId.toNat? | throw error
    let some size := rawSize.toNat? | throw error
    unless id < 2147483648 && size < 4294967296 do throw error
    unless (← attachCoverage id.toUInt32 size.toUInt32) do throw error
    DiffoAdapter.serve (some ⟨coverageWindow, (guardCount ()).toNat, size⟩)
  | _, _ => throw (IO.userError "Lean coverage requires both DIFFO_LEAN_COVERAGE_SHMID and DIFFO_LEAN_COVERAGE_MAP_SIZE")
