# Scenarios for record.py: each a list of steps on one file, as edom-agda runs them.
# A step: file, text (the file's text from now), edit (the buffer changed before the
# command), save (write the buffer before it; default True), cmd(path, text), level,
# after (what the front end does to the buffer with the replies).


def qmarks(t):
    """A load's goals: each `?` standing alone becomes `{!!}` (as the front end does)."""
    return re.sub(r"(?<=[ (])\?(?=[ )\n])", "{!!}", t)


def give(k, new):
    """The `k`th hole replaced by `new` (its braces gone)."""
    def f(t):
        s, e = holes(t)[k]
        return t[:s] + new + t[e:]
    return f


def fill(k, new):
    """The `k`th hole's inside made `new`."""
    def f(t):
        s, e = holes(t)[k]
        return t[:s + 2] + new + t[e - 2:]
    return f


def line_of_hole(k, clauses):
    """The line of the `k`th hole replaced by `clauses` at its indentation."""
    def f(t):
        s, _ = holes(t)[k]
        a = t.rfind("\n", 0, s) + 1
        b = t.find("\n", s)
        line = t[a:b]
        indent = line[:len(line) - len(line.lstrip(" "))]
        return t[:a] + indent + ("\n" + indent).join(clauses) + t[b:]
    return f


def g(name, n, k=None, want="goal"):
    """`name N RANGE TEXT` for goal number `n`, the `k`th hole (default `n`); with `want`
    other than "goal", noRange and that text."""
    k = n if k is None else k
    def f(path, text):
        if want == "goal":
            return f"{name} {n} {rng(path, text, k)} {q(goal_text(text, k))}"
        return f"{name} {n} noRange {q(want)}"
    return f


def top(name, arg=None):
    return lambda p, t: name if arg is None else f"{name} {q(arg)}"


def load(path, text):
    return f"Cmd_load {q(path)} []"


TINY = """module Tiny where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ

_+_ : ℕ → ℕ → ℕ
m + n = {! !}

postulate P : Set

id : {A : Set} → A → A
id x = ?

three : ℕ
three = ?
"""

SCENARIOS["tiny"] = [
    dict(file="Tiny.agda", text=TINY, cmd=load, after=qmarks),
    dict(file="Tiny.agda", save=False, level="None",
         cmd=g("Cmd_goal_type_context Simplified", 0, want="")),
    dict(file="Tiny.agda", edit=fill(0, " m"), cmd=g("Cmd_make_case", 0),
         after=line_of_hole(0, ["zero + n = ?", "suc m + n = ?"])),
    dict(file="Tiny.agda", cmd=load, after=qmarks),
    dict(file="Tiny.agda", edit=fill(2, "x"), cmd=g("Cmd_give WithoutForce", 2),
         after=give(2, "x")),
    dict(file="Tiny.agda", edit=fill(2, "suc"), cmd=g("Cmd_refine_or_intro False", 3, 2),
         after=give(2, "suc {!!}")),
    dict(file="Tiny.agda", save=False, cmd=top("Cmd_infer_toplevel Simplified", "suc zero")),
    dict(file="Tiny.agda", save=False,
         cmd=top("Cmd_compute_toplevel DefaultCompute", "id (suc zero)")),
]

ERR = """module Err where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ

postulate

x : ℕ
x = suc
"""

SCENARIOS["error"] = [
    dict(file="Err.agda", text=ERR, cmd=load),
]

CUB = """{-# OPTIONS --cubical #-}
module Cub where

open import Agda.Primitive.Cubical
open import Agda.Builtin.Cubical.Path

sym' : {A : Set} {x y : A} → x ≡ y → y ≡ x
sym' p = λ i → {!p (primINeg i)!}

const : {A : Set} {x y : A} → x ≡ y → x ≡ x
const {x = x} p = λ i → {!x!}
"""

SCENARIOS["cubical"] = [
    dict(file="Cub.agda", text=CUB, cmd=load),
    dict(file="Cub.agda", save=False, level="None",
         cmd=g("Cmd_goal_type_context Simplified", 0, want="")),
    dict(file="Cub.agda", save=False, cmd=g("Cmd_goal_type_context_infer Simplified", 0)),
    dict(file="Cub.agda", save=False, cmd=g("Cmd_goal_type_context_check Simplified", 0)),
    dict(file="Cub.agda", save=False, cmd=g("Cmd_goal_type_context_infer Simplified", 1)),
]

CMDS = """module Cmds where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ

data Vec (A : Set) : ℕ → Set where
  []  : Vec A zero
  _∷_ : {n : ℕ} → A → Vec A n → Vec A (suc n)

_+_ : ℕ → ℕ → ℕ
zero  + n = n
suc m + n = suc (m + n)

module M where
  double : ℕ → ℕ
  double n = n + n

postulate

v : Vec ℕ ?
v = []

one : ℕ
one = ?

two : ℕ
two = ?

el : ℕ → ℕ
el = λ { x → ? }

pred : ℕ → ℕ
pred n = ?
"""

SCENARIOS["commands"] = [
    # holes: 0 v's type, 1 one, 2 two, 3 el, 4 pred
    dict(file="Cmds.agda", text=CMDS, cmd=load, after=qmarks),
    dict(file="Cmds.agda", save=False, cmd=top("Cmd_metas AsIs")),
    dict(file="Cmds.agda", save=False, cmd=top("Cmd_constraints Simplified")),
    dict(file="Cmds.agda", save=False, cmd=top("Cmd_solveAll AsIs"), after=fill(0, "zero")),
    dict(file="Cmds.agda", cmd=g("Cmd_give WithoutForce", 0), after=give(0, "zero")),
    # holes: 0 one (1), 1 two (2), 2 el (3), 3 pred (4)
    dict(file="Cmds.agda", save=False, level="None",
         cmd=g("Cmd_goal_type_context Simplified", 1, 0, want="")),
    dict(file="Cmds.agda", edit=fill(1, "suc ?"), cmd=g("Cmd_give WithoutForce", 2, 1),
         after=lambda t: qmarks(give(1, "suc ?")(t))),
    # holes: 0 one (1), 1 two's (5), 2 el (3), 3 pred (4)
    dict(file="Cmds.agda", cmd=g("Cmd_refine_or_intro False", 1, 0)),
    dict(file="Cmds.agda", save=False, cmd=g("Cmd_autoOne AsIs", 1, 0), after=give(0, "zero")),
    # holes: 0 two's (5), 1 el (3), 2 pred (4)
    dict(file="Cmds.agda", edit=fill(1, "x"), cmd=g("Cmd_make_case", 3, 1)),
]


def extendlam(k, clauses):
    """The package's extended-lambda case split of the `k`th hole."""
    def f(t):
        s, e = holes(t)[k]
        a = t.rfind("\n", 0, s) + 1
        p1 = a + len(t[a:]) - len(t[a:].lstrip(" "))
        p, brackets = s, 0
        while p > p1 and brackets >= 0 and t[p - 1] != ";":
            p -= 1
            if t[p - 1] == "}":
                brackets += 1
            if t[p - 1] == "{":
                brackets -= 1
        if p == p1:
            indent = " " * (p1 - a)
            new = ("\n" + indent).join(clauses)
        else:
            new = " " + " ; ".join(clauses)
        return t[:p] + new + t[e:]
    return f


SCENARIOS["commands"][-1]["after"] = extendlam(1, ["zero → ?", "(suc x) → ?"])
SCENARIOS["commands"] += [
    dict(file="Cmds.agda", cmd=load, after=qmarks),
    # holes: 0 two's, 1 el zero, 2 el suc, 3 pred
    dict(file="Cmds.agda", edit=fill(3, "n"), cmd=g("Cmd_make_case", 3, 3),
         after=line_of_hole(3, ["pred zero = ?", "pred (suc n) = ?"])),
    dict(file="Cmds.agda", cmd=load, after=qmarks),
    # holes: 0 two's, 1 el zero, 2 el suc, 3 pred zero, 4 pred suc
]
SCENARIOS["commands"] += [
    dict(file="Cmds.agda", edit=fill(4, "n"), save=False, cmd=g("Cmd_infer Simplified", 4)),
    dict(file="Cmds.agda", edit=fill(4, "n + zero"), save=False,
         cmd=g("Cmd_compute DefaultCompute", 4)),
    dict(file="Cmds.agda", edit=fill(4, ""), save=False, level="None",
         cmd=g("Cmd_goal_type Simplified", 4, want="")),
    dict(file="Cmds.agda", save=False, level="None", cmd=g("Cmd_context Simplified", 4, want="")),
    dict(file="Cmds.agda", edit=fill(4, "aux n"), save=False,
         cmd=g("Cmd_helper_function AsIs", 4)),
    dict(file="Cmds.agda", edit=fill(4, "n"), save=False, cmd=g("Cmd_why_in_scope", 4)),
    dict(file="Cmds.agda", edit=fill(4, ""), save=False,
         cmd=top("Cmd_infer_toplevel Simplified", "M.double")),
    dict(file="Cmds.agda", save=False,
         cmd=top("Cmd_compute_toplevel HeadCompute", "M.double (suc zero)")),
    dict(file="Cmds.agda", save=False, cmd=top("Cmd_why_in_scope_toplevel", "suc")),
    dict(file="Cmds.agda", save=False,
         cmd=top("Cmd_show_module_contents_toplevel Simplified", "M")),
    dict(file="Cmds.agda", save=False, cmd=top("Cmd_search_about_toplevel Simplified", "ℕ")),
    dict(file="Cmds.agda", save=False, level="None", cmd=top("Cmd_show_version")),
    dict(file="Cmds.agda", save=False, level="None", cmd=top("ToggleImplicitArgs")),
    dict(file="Cmds.agda", edit=fill(0, "suc zero"), cmd=g("Cmd_give WithoutForce", 0),
         after=lambda t: t),
]

# Three modules, one importing the next: a load checks each (one `Checking M (path).` of
# running information each), here at the `Interactive` level, so Agda highlights while it
# checks. Then the goals as C-c C-? asks for them, the implicit arguments shown (Agda's
# status), and the compile and backend commands with the HTML backend.
FEAT_C = """module FeatC where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ
"""

FEAT_B = """module FeatB where

open import FeatC public

double : ℕ → ℕ
double zero = zero
double (suc n) = suc (suc (double n))
"""

FEAT = """module Feat where

open import FeatB

four : ℕ
four = double (suc (suc zero))

half : ℕ → ℕ
half n = ?

id : {A : Set} → A → A
id x = {! !}
"""

SCENARIOS["features"] = [
    dict(file="Feat.agda", text=FEAT, files={"FeatB.agda": FEAT_B, "FeatC.agda": FEAT_C},
         cmd=load, level="Interactive", after=qmarks),
    dict(file="Feat.agda", save=False, cmd=top("Cmd_metas AsIs")),
    dict(file="Feat.agda", save=False, level="None", cmd=top("ToggleImplicitArgs")),
    dict(file="Feat.agda", save=False, cmd=top("Cmd_metas AsIs")),
    dict(file="Feat.agda", cmd=lambda p, t: f"Cmd_compile HTML {q(p)} []"),
    dict(file="Feat.agda", cmd=lambda p, t: f"Cmd_backend_top HTML {q('payload')}"),
    dict(file="Feat.agda", save=False,
         cmd=lambda p, t: f"Cmd_backend_hole 0 {rng(p, t, 0)} {q(goal_text(t, 0))} HTML {q('payload')}"),
]

# ragda's `--rich-messages` (recorded with `record.py ragda rich OUTDIR --rich-messages`):
# a type mismatch inside a term, then goals, a goal with its context, and *All Goals*.
RICH_HEAD = """module Rich where

data Nat : Set where
  zero : Nat
  suc  : Nat → Nat

record Pair (A B : Set) : Set where
  constructor _,_
  field
    fst : A
    snd : B
open Pair

postulate
  A B : Set
  P : Nat → Set

data Vec (X : Set) : Nat → Set where
  []  : Vec X zero
  _∷_ : {n : Nat} → X → Vec X n → Vec X (suc n)
"""

RICH_BAD = RICH_HEAD + """
bad : Vec A (suc zero) → Vec B (suc zero)
bad x = x
"""

RICH = RICH_HEAD + """
f : (n : Nat) → Vec Nat (suc n) → Pair Nat (P (suc n)) → P (suc n)
f n v p = {! snd p !}

g : Nat
g = ?
"""

SCENARIOS["rich"] = [
    dict(file="Rich.agda", text=RICH_BAD, cmd=load),
    dict(file="Rich.agda", text=RICH, cmd=load, after=qmarks),
    dict(file="Rich.agda", save=False, cmd=g("Cmd_goal_type_context_infer Simplified", 0)),
    dict(file="Rich.agda", save=False, cmd=top("Cmd_metas AsIs")),
]
