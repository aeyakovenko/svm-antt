# svm.sBPF.Opt: verified optimizations of the Prog → sBPF compiler

Each pass below has a proof that is done once, for every program. The proofs compose with `compile-ok`, so the
theorem about an optimized binary is as strong as the theorem about the unoptimized one. Modules live in
`src/sBPF/Opt/`; measurements come from `tools/sbpf-opt/measure`.

## The theorem

`svm.sBPF.Opt.Pipeline.compileOpt-ok` has the conclusion of `Prologue.compile-ok`, stated about the SOURCE program `p`:

```
compileOpt-ok : (X : Ctx) (C : Cfg) (p : Prog) → WfX X → ((k : ℕ) → (X.db0 k).lamports < U64)
  → CfgOk X C → HostOk X C → wfP p ≡ true → wfO [] (optP p) ≡ true → C.code ≡ compileOpt p
  → (t : St) × Reach C (start (image X.ix X.db0)) t × (t.stat ≡ halted)
    × (((db' : Db) × (runP (envOf X) p X.db0 ≡ ok db') × (t.regs 0 ≡ 0) × (t.mem.input ≡ image X.ix db'))
       ⊎ (runP (envOf X) p X.db0 ≡ err (t.regs 0)))
```

The binary built by `compileOpt p = compileO (unrollP p)` halts.
- On success, r0 = 0 and the input region is the serialized image of `runP p`'s post-state, so the commit is the same.
- On failure, r0 is `runP p`'s error code.

The new hypothesis `wfO [] (optP p) ≡ true` holds by `refl` on a concrete program. It plays the same role as `wfP`:
it bounds jump offsets and table indices. There are no axioms, and the trusted base is the one listed in
docs/sBPF.md: Isa, Load.inOk, HostOk, Serial.image and Prog's semantics.

The pilot instance is `svm.sBPF.Opt.Pilot.insOpt-ok` (InsuranceModule ops 3/4/5); its binary is `insOptElf`.

## The passes

| pass | module | what it does | proof | LOC |
|---|---|---|---|---|
| O1a | `Opt/Unroll.antt` | Prog → Prog. A `loop n k b` with n ≤ 32 becomes straight-line rounds; round j has the counter replaced by the literal j and literal operations folded, so `8*k` offsets become literals | `exec-unrollP`: from every state, `exec` of the unrolled program equals `exec` of the program | 173 |
| O1b | `Opt/Facts.antt`, `Opt/Fast.antt` | fact-directed code generation `cpO F p` (below) | `cpO-ok`: the statement of `cp-ok` for `cpO`'s blocks | 186 + 431 |
| O2 | `Opt/Expr.antt` (+ `Fast`) | expression and branch emitters: `cvO F v d` | `cvO-ok`: the statement of `cv-ok` for `cvO`'s blocks | 303 |
| O3 | `Opt/MulDivF.antt` | `mulDivF`: mulDiv with one multiply and one divide when the product fits 64 bits, else `MulDiv.mulDivP` | `mulDivF-ok`: mulDivP's contract (`MDRes`) | 92 |
| — | `Opt/Pipeline.antt`, `Opt/Pilot.antt` | `compileOpt`, its theorem, the pilot instance | | 32 + 41 |

### O1b: checks proved once

A fact is a statement about the instruction or the pre-state that no Prog statement can change:
- the account count, `fN n`
- a writable flag, `fW i`
- the pre-state's owner, `fO i`
- the pre-state's executable flag, `fX i`
- the pre-state's data length, `fL i n`

`Sim.Same`, which is part of the simulation relation `Rep`, pins the last three to `X.db0` for the whole run.
So a fact, once established, holds to the end, through writes, lamport moves, branches and loops (`FOk X F`).

Facts are learned in two ways:
- from a test that passed (`learn`): `req (writable i)`, `req (keq (kOwner i) kProg)`, `req (vle (lit n) nacc)`,
  `req (veq (dlen i) (lit n))` and `req (vle (lit n) (dlen i))`;
- from a write that succeeded (`postA`), which passed its own account, permission and bounds checks.

The facts flow forward through `seq`, into the then-branch of an `ite`, and past `req = ite v skip (fail c)`, because
the else-branch fails (`post`).

When the facts already establish what a check tests, the check is dropped. Nothing is moved:
- A check is dropped only when the same check has passed on every path to it, so it cannot fail there.
- A check that could fail stays exactly where `cp` puts it.

So the first failing check, and its error code, are the source's. ABI compatibility includes the order of checks,
and this preserves it by construction.

The uses are:
- `wfld i w (lit n) v` with account i known present, changeable and at least n + w bytes long compiles to
  `cv v; r2 := table[i]; stx`, with no count guard, no writable/owner/executable test and no bounds test
  (`fastw-ok`). This takes about 35 steps down to 3 + |v|.
- `dlen/lam/signer/writable i` of a known-present account, and `dat i w (lit n)` known in bounds, compile to two
  loads (`hdrF-ok`, `datF-ok`).

Everything else is compiled as `cp` does and proved by `cp-ok` (`fallback-ok`).

### O2: emitters against the same block spec

`Correct.cv-ok`'s spec (Pre / PostV / FailV) leaves r2..r5 and the temporaries at or above the depth free. That
makes it the liveness contract that local rewrites need, so no post-hoc pass over the flat `List Insn` is required.
A flat pass would need jump relocation and a liveness analysis of the stack. `cvO` and its uses are proved
against the same spec:
- **no spill for a leaf right operand**: `a op b` with b a literal or a local loads b straight into r2
  (`ldB-ok`, `opS-ok`), instead of spilling a to a temporary and reloading it.
- **compare-and-branch**: `ite (a cmp b) p q` with cmp one of `= ≠ < ≤` evaluates the operands and jumps on the
  negated comparison (`cond-fused`, `cmp-cnd`), with no 0/1 materialisation and no compare against 0. This covers
  every `req (vnot …)`, `req (vle …)` and similar test.
- `cv`'s general shape over the optimized operands (`opG-ok`, a block-generic copy of `cv-bin`).
- `set n v` over `cvO` (`setO-ok`).

### O3: mulDiv

`mulDivF ia ib id dst ec` is:

```
req (z ≠ 0) ec;
if y = 0            then dst := 0
elif x ≤ (2^64−1)/y then dst := x*y/z
else                     mulDivP (loc ia) (loc ib) (loc id) dst ec
```

`mulDivF-ok` gives exactly `MulDiv.MDRes`'s shape: the same success condition `0 < z && x*y/z < 2^64`, the same
error code, dst = floor(x*y/z), and the other locals below 20 kept. Any proof that uses `mulDivP-ok` can use it
unchanged. `sBPF.Ins` (antt-sbf's) still calls `mulDivP`; swapping it is a one-line change on their side.
Measured as a variant: RequestWithdraw 1023 → 919 CU, with all 100 cases identical.

The 128-bit path is still the 64-step restoring division. Unrolling it (`UNR = 64`) halves it, from 5,539 to
2,932 CU, but costs 28 KB of code; that setting is not the default.

## Results

`tools/sbpf-opt/measure` runs `tools/sbpf/cases/ins-subset.json` (100 cases, LiteSVM 0.18.4, SIMD-0460) on the
unoptimized `insElf`, the optimized `insOptElf` and lean-svm's `insurance_module.so` (frozen-85709e4):

| | unoptimized | optimized | lean-svm |
|---|---|---|---|
| identical to unoptimized (status, error, post-accounts) | — | **100/100** | 98/100 (two known edges, unchanged) |
| CloseReceipt | 1,051 | **348** | 408 |
| CancelWithdraw | 553 | **383** | 431 |
| RequestWithdraw, 64-bit product | 1,265–1,368 | **946–1,023** (919 with mulDivF) | 731–766 |
| RequestWithdraw, 128-bit product | 5,882–6,308 | 5,539–5,965 | 910–939 |
| total CU, 100 cases | 66,362 | 54,965 | — |
| ELF bytes | 23,056 | 15,880 | 28,056 |

CU on the original 63 cases, after each step:

| step | Close | Cancel | Request | total (63 cases) |
|---|---|---|---|---|
| unoptimized | 1,051 | 553 | 1,368 | 52,347 |
| + O1a unroll | 897 | 553 | 1,368 | 52,193 |
| + O1b fact-directed writes | 421 | 441 | 1,284 | 50,317 |
| + O2 leaf operands, compare-and-branch, set | 382 | 397 | 1,091 | 45,226 |
| + O1b/O2 fact-directed reads | 348 | 383 | 1,023 | 43,462 |
| + O3 mulDivF (variant, not yet in insProg) | 348 | 383 | 919 | — |

## Remaining gap and next steps

- **128-bit mulDiv.** Use a divide-and-check division: estimate a quotient digit with one 64-bit divide, compute the
  remainder exactly in 128-bit arithmetic, correct, and fall back to `mulDivP` if the check fails. The proof needs
  only the invariant N = q·z + r and the fact that floor division is unique, not Knuth's error bound.
- **Key compares.** `keq` is computed into 0/1 and then compared. A fused 32-byte compare-and-branch with an early
  exit, and `kaddr` without the count guard for known accounts, would save about 25 CU per `req (keq …)`.
  RequestWithdraw has about 10 of them.
- **Immediate operands.** `alu64 op r1 imm` for literals below 2^31, and `div`/`mod` by a nonzero literal without the
  zero test.

## Reproduce

```
antt check --no-cache src                      # 0 not admitted
HARNESS=…/sbpf-harness ANTT=…/antt tools/sbpf-opt/measure
```
