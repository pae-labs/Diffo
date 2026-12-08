-- build.py appends this entry point to the pinned Example5.processInput declaration.
def main : IO Unit := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  repeat
    let line ← stdin.getLine
    if line.isEmpty then break
    unless line.endsWith "\n" do throw (IO.userError "unterminated input frame")
    let text := (line.dropRight 1).drop 1
    if line.startsWith "e" then
      stdout.putStrLn ("+" ++ text)
    else if line.startsWith "r" then
      match Example5.processInput text with
      | some result => stdout.putStrLn ("+" ++ result)
      | none => stdout.putStrLn "-"
    else
      throw (IO.userError "unknown input frame")
    stdout.flush
