import Diffo.TheoremMap

namespace Diffo.TheoremAdapter

open Lean Meta Elab Command

/-- Register a project theorem `∀ xs, spec xs ↔ executable xs` as a decision rule.
    Normal instance synthesis wins. On a miss, try matching registered left sides
    in registration order; the right side must itself have an executable instance.
    Search does not chain rules or guess witnesses for unconstrained binders. -/
register_label_attr diffo_iff

/-- One false conjunct rules out the input, even if another conjunct is unknown. -/
def andAdmission : Option Bool → Option Bool → Option Bool
  | some false, _ | _, some false => some false
  | some true, some true => some true
  | _, _ => none

private def whenAdmitted (admit : Option Bool) (body : Unit → α) : Option α :=
  if admit == some true then some (body ()) else none

private def boolType := mkConst ``Bool

/-- Follow named definition/opaque bodies and implementation aliases, but never theorem
    proofs. Imported constants from earlier modules cannot refer to the observed name. -/
private def calls (head : Name) (expr : Expr) : MetaM Bool := do
  let env ← getEnv
  let mut todo := expr.getUsedConstants
  let mut seen : NameSet := {}
  while !todo.isEmpty do
    let n := todo.back!
    todo := todo.pop
    if n == head then return true
    if seen.contains n then continue
    seen := seen.insert n
    if let some i := env.getModuleIdxFor? n then
      if let some j := env.getModuleIdxFor? head then
        if i.toNat < j.toNat then continue
      else continue
    if let some impl := Compiler.getImplementedBy? env n then todo := todo.push impl
    match env.find? n with
    | some (.defnInfo d) => todo := todo ++ d.value.getUsedConstants
    | some (.opaqueInfo d) => todo := todo ++ d.value.getUsedConstants
    | _ => pure ()
  return false

private def independent (e : Expr) (forbidden : Array Expr) (head : Option Name) : MetaM Bool := do
  if e.hasMVar || forbidden.any (fun x => e.containsFVar x.fvarId!) then return false
  if let some name := head then return !(← calls name e)
  return true

private def usable (e : Expr) (forbidden : Array Expr) (head : Option Name) : MetaM Bool := do
  let env ← getEnv
  -- Reject explicitly noncomputable instances, including Classical.propDecidable,
  -- before considering equivalence rules. Final code generation is checked separately.
  for n in e.getUsedConstants do
    if isNoncomputable env n then return false
    if let some (.axiomInfo ax) := env.find? n then
      unless ← isProp ax.type do return false
  independent e forbidden head

private def direct? (p : Expr) (forbidden : Array Expr) (head : Option Name) : MetaM (Option Expr) := do
  let some d ← synthInstance? (mkApp (mkConst ``Decidable) p) | return none
  let d ← instantiateMVars d
  return if ← usable d forbidden head then some d else none

private def transport (p q : Prop) (h : p ↔ q) [Decidable q] : Decidable p :=
  decidable_of_iff' q h

private def matchRule? (name : Name) (p : Expr) (forbidden : Array Expr) (head : Option Name) : MetaM (Option Expr) := withNewMCtxDepth do
  let .thmInfo _ ← getConstInfo name | return none
  let f ← mkConstWithFreshMVarLevels name
  let (args, _, ty) ← forallMetaTelescope (← inferType f)
  let some (lhs, rhs) := ty.iff? | return none
  unless ← withReducible (isDefEq lhs p) do return none
  let proof ← instantiateMVars (mkAppN f args)
  if proof.hasMVar then return none
  let rhs ← instantiateMVars rhs
  let some d ← direct? rhs forbidden head | return none
  let inst := mkApp4 (mkConst ``transport) p rhs proof d
  -- Only `d` supplies executable code; both propositions and the iff proof are
  -- erased. Still reject residual observations and unbound proof dependencies.
  return if ← independent inst forbidden head then some inst else none

-- If a side of an iff needs a project lemma, synthesizing the whole iff can
-- fail even though both sides are now individually decidable.
private def iffDecision (p q : Prop) [Decidable p] [Decidable q] : Decidable (p ↔ q) := inferInstance

private def atomicDecision? (p : Expr) (forbidden : Array Expr) (head : Option Name) : MetaM (Option Expr) := do
  if let some d ← direct? p forbidden head then return some d
  for rule in ← labelled `diffo_iff do
    if let some d ← matchRule? rule p forbidden head then return some d
  return none

private def decision? (p : Expr) (forbidden : Array Expr) (head : Option Name) : MetaM (Option Expr) := do
  if forbidden.any (fun x => p.containsFVar x.fvarId!) then return none
  if let some name := head then
    if ← calls name p then return none
  if let some d ← atomicDecision? p forbidden head then
    return some (mkApp2 (mkConst ``Decidable.decide) p d)
  let some (a, b) := p.iff? | return none
  let some da ← atomicDecision? a forbidden head | return none
  let some db ← atomicDecision? b forbidden head | return none
  let d := mkApp4 (mkConst ``iffDecision) a b da db
  return some (mkApp2 (mkConst ``Decidable.decide) p d)

private def unaryArg? (call : Expr) : MetaM (Option Expr) := do
  if !call.isApp || !call.getAppFn.isConst then return none
  let args := call.getAppArgs
  let info ← getFunInfoNArgs call.getAppFn args.size
  let mut arg? := none
  for a in args, param in info.paramInfo do
    if param.binderInfo == .default then
      if arg?.isSome then return none
      arg? := some a
  return arg?

private def isRoundTrip (ty obs : Expr) : MetaM Bool := do
  let some (_, _, rhs) := ty.eq? | return false
  if !rhs.isFVar then return false
  let some inner ← unaryArg? obs | return false
  return (← unaryArg? inner) == some rhs

private def emit (name : Name) (levels : List Name) (args : Array Expr) (body : Expr) : MetaM Declaration := do
  let value ← mkLambdaFVars args body
  let type ← inferType value
  let hints := ReducibilityHints.regular (getMaxHeight (← getEnv) value + 1)
  return .defnDecl { name, levelParams := levels, type, value, hints, safety := .safe }

/-- Use Lean's own compiler as the final executability check. Don't turn a kernel
    type error into an unchecked result. A codegen failure rolls back the failed
    declaration and publishes the same type with an absent result instead. -/
private def emitOptional (name : Name) (levels : List Name) (args : Array Expr)
    (body resultType : Expr) : MetaM Bool := do
  let before ← getEnv
  let decl ← emit name levels args body
  addDecl decl
  try
    compileDecl decl
    return true
  catch ex =>
    if ex.isRuntime then throw ex
  setEnv before
  addAndCompile (← emit name levels args (← mkNone resultType))
  return false

private def guardResult (admit body : Expr) : MetaM Expr :=
  mkAppM ``whenAdmitted #[admit, mkLambda `_ .default (mkConst ``Unit) body]

private def derive (base : Name) (info : TheoremVal) : MetaM Unit :=
  TheoremMap.withStatement info.type fun _ xs ty => do
    let mut args := #[]
    let mut forbidden := #[]
    let mut premises := #[]
    let mut reasons : Array String := #[]
    for x in xs do
      let t ← inferType x
      if ← isProp t then
        premises := premises.push t
        forbidden := forbidden.push x
      else if forbidden.any (fun y => t.containsFVar y.fvarId!) then
        -- Such an argument cannot be supplied without also supplying the proof.
        forbidden := forbidden.push x
        reasons := reasons.push "a data argument depends on a proof binder"
      else args := args.push x
    let shape := TheoremMap.observation ty
    let head := shape.toOption.bind (·.getAppFn.constName?)
    let mut p ← mkSome boolType (mkConst ``Bool.true)
    for t in premises do
      if let some b ← decision? t forbidden head then
        p ← mkAppM ``andAdmission #[p, ← mkSome boolType b]
      else
        p ← mkAppM ``andAdmission #[p, ← mkNone boolType]
        reasons := reasons.push s!"unchecked premise: {← ppExpr t}"
    if forbidden.size > premises.size then p ← mkNone boolType
    let levels := info.levelParams
    let admitName := base ++ `admit
    unless ← emitOptional admitName levels args p boolType do
      reasons := reasons.push "premise decision is not executable"
    let admit := mkAppN (mkConst admitName (levels.map Level.param)) args
    match shape with
    | .error reason => reasons := reasons.push reason
    | .ok obs =>
      let obsType ← inferType obs
      if ← isRoundTrip ty obs then
        reasons := reasons.push "round trip requires linked intermediate and final observations"
      else if forbidden.any (fun x => obs.containsFVar x.fvarId! || obsType.containsFVar x.fvarId!) then
        reasons := reasons.push "observation depends on a proof binder"
      else if ← isProp obsType then
        reasons := reasons.push "observation is a proof, not an executable value"
      else if obsType.isProp || (← getDecLevel? obsType).isNone then
        reasons := reasons.push "observation is not in a data universe"
      else
        let runOk ← emitOptional (base ++ `run) levels args (← guardResult admit obs) obsType
        unless runOk do reasons := reasons.push "observation is not executable"
        let qReason ← withLocalDeclD `observed obsType fun observed => do
          let q := ty.replace fun e => if e == obs then some observed else none
          -- `inferType` alone assumes well-typed arguments. Replacing an index can
          -- invalidate a later argument whose type still mentions the original call.
          let wellTyped ← if q.hasMVar then pure false else do
            try
              Meta.check q
              isProp q
            catch ex =>
              if ex.isRuntime then throw ex
              pure false
          unless wellTyped do
            addAndCompile (← emit (base ++ `checkQ) levels (args.push observed) (← mkNone boolType))
            return some "unchecked conclusion: observation substitution leaves an ill-typed or unresolved proposition"
          let d ← decision? q forbidden head
          let body ← match d with
            | some b => guardResult admit b
            | none => mkNone boolType
          let ok ← emitOptional (base ++ `checkQ) levels (args.push observed) body boolType
          if !ok || d.isNone then
            return some "unchecked conclusion: no executable decision independent of the observation and proof binders"
          return none
        if let some why := qReason then reasons := reasons.push why
    let reason ← if reasons.isEmpty then mkNone (mkConst ``String)
      else mkSome (mkConst ``String) (mkStrLit (String.intercalate "; " reasons.toList))
    addAndCompile (← emit (base ++ `reason) [] #[] reason)

/-- Derive typed executable handlers from the elaborated theorem, not its proof or
    printed statement. `admit` is always present; unsupported shapes have a `reason`
    instead of fake handlers. `run` and `checkQ` guard on the same admission. For
    supported shapes a failure to decide Q does not remove the observation runner.
    `reason` lists unavailable components in admission/run/check order. -/
elab "diffo_derive " stem:ident " from " id:ident : command => do
  let name ← resolveGlobalConstNoOverload id
  let base := (← getCurrNamespace) ++ stem.getId
  -- Inspect the compiler result now, not a postponed/asynchronous compilation task.
  liftTermElabM do
    withOptions (fun opts => Compiler.compiler.postponeCompile.set (Elab.async.set opts false) false) do
      let .thmInfo info ← getConstInfo name | throwError "expected a theorem: {name}"
      derive base info

end Diffo.TheoremAdapter
