import Lean

namespace Diffo.TheoremMap

open Lean Meta Elab Command

structure Binder where
  name : String
  type : String
  premise : Bool
  deriving ToJson

structure Statement where
  decl : Name
  unfolded : Array Name
  binders : Array Binder
  conclusion : String
  observation : Option String
  reason : Option String
  deriving ToJson

private def render (e : Expr) : MetaM String := do
  return (← ppExpr e).pretty

/-- Open outer binders and proposition aliases without losing the elaborated terms or
    escaping their local context. Both the report and the adapter use this telescope. -/
partial def withStatement {α : Type} (ty : Expr)
    (k : Array Name → Array Expr → Expr → MetaM α)
    (aliases : Array Name := #[]) (binders : Array Expr := #[]) : MetaM α := do
  let ty := ty.consumeMData
  if let .forallE name dom body info := ty then
    let premise ← isProp dom
    let suggested := if name.isAnonymous || name.hasMacroScopes then (if premise then `h else `x) else name
    let name := (← getLCtx).getUnusedName suggested
    return ← withLocalDecl name info dom fun var => do
      withStatement (body.instantiate1 var) k aliases (binders.push var)
  let head := ty.getAppFn.constName?
  -- Stop at logical connectives, even when Lean implements them as definitions.
  if let some name := head then
    if ![``And, ``Or, ``Not, ``Exists, ``Iff, ``Eq, ``Ne, ``True, ``False].contains name then
      if let .defnInfo _ ← getConstInfo name then
        if !aliases.contains name then
          if let some body ← unfoldDefinition? ty then
            return ← withStatement body k (aliases.push name) binders
  k aliases binders ty

def observation (ty : Expr) : Except String Expr := do
  -- Oriented syntactic convention, not an assertion that the call is executable.
  let lhs? := ty.eq?.map (·.2.1) <|> (ty.iff?.bind fun (p, _) => p.eq?.map (·.2.1))
  if let some lhs := lhs? then
    if lhs.isApp && lhs.getAppFn.isConst then
      return lhs
    throw "left side is not a named application"
  throw s!"no supported observation in conclusion headed by {ty.getAppFn.constName?.map toString |>.getD "a local expression"}"

/-- Read the elaborated declaration type from the environment; never inspect its proof. -/
def inspectTheorem (decl : Name) : MetaM Statement := do
  let .thmInfo info ← getConstInfo decl | throwError "expected a theorem: {decl}"
  withStatement info.type fun aliases xs ty => do
    let binders ← xs.mapM fun x => do
      let dom ← inferType x
      return { name := ← render x, type := ← render dom, premise := ← isProp dom : Binder }
    let (obs, reason) ← match observation ty with
      | .ok lhs => pure (some (← render lhs), none)
      | .error why => pure (none, some why)
    return ⟨decl, aliases, binders, ← render ty, obs, reason⟩

elab "#diffo_map " id:ident : command => do
  let name ← resolveGlobalConstNoOverload id
  liftTermElabM do
    logInfo (toJson (← inspectTheorem name)).compress

end Diffo.TheoremMap
