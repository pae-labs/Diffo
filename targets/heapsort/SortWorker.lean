import HeapSort

def main : IO Unit := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  repeat
    let line ← stdin.getLine
    if line.isEmpty then break
    let words := (line.trim.splitOn " ").filter (· != "")
    let some xs := words.mapM String.toInt? | throw (IO.userError "expected decimal integers")
    stdout.putStrLn (toString (heapSort xs))
    stdout.flush
