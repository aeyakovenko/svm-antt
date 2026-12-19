# svm.sBPF.Opt: verified optimizations of the Prog → sBPF compiler

Each pass below has a proof that is done once, for every program. The proofs compose with `compile-ok`, so the
theorem about an optimized binary is as strong as the theorem about the unoptimized one. Modules live in
`src/sBPF/Opt/`; measurements came from `tools/sbpf-opt/measure` (removed 12-19 as not needed to check the proofs; in git history).

## The theorem

`svm.sBPF.Opt.Pipeline.compileOpt-ok` has the conclusion of `Prologue.compile-ok`, stated about the SOURCE program `p`:

```
compileOpt-ok : (X : Ctx) (C : Cfg) (p : Prog) → WfX X → ((k : ℕ) → (X.db0 k).lamports < U64)
  → CfgOk X C → HostOk X C → wfP p ≡ true → wfO [] 38 [] (optP noSel p) ≡ true → C.code ≡ compileOpt p
  → (t : St) × Reach C (start (image X.ix X.db0)) t × (t.stat ≡ halted)
    × (((db' : Db) × (runP (envOf X) p X.db0 ≡ ok db') × (t.regs 0 ≡ 0) × (t.mem.input ≡ image X.ix db'))
       ⊎ (runP (envOf X) p X.db0 ≡ err (t.regs 0)))
```

The binary built by `compileOpt p = compileO [] (unrollP p)` halts.
- On success, r0 = 0 and the input region is the serialized image of `runP p`'s post-state, so the commit is the same.
- On failure, r0 is `runP p`'s error code.

With sharing, `compileOptT-ok` has the same conclusion for `compileOptT T sel p`. Its extra hypotheses are
`mentP KR (unrollP p) ≡ false`, `wfO T 38 [] (optP sel p) ≡ true` and `layOk … T ≡ true`; see "Outlining" below.
The `wfO` hypothesis holds by `refl` on a concrete program. It plays the same role as `wfP`:
it bounds jump offsets and table indices. There are no axioms, and the trusted base is the one listed in
docs/sBPF.md: Isa, Load.inOk, HostOk, Serial.image and Prog's semantics.

The pilot instance is `perc.Prog.Pilot.insOpt-ok` (InsuranceModule ops 3/4/5); its binary is `insOptElf`.

## The passes

| pass | module | what it does | proof | LOC |
|---|---|---|---|---|
| O1a | `Opt/Unroll.antt` | Prog → Prog. A `loop n k b` with n ≤ 32 becomes straight-line rounds; round j has the counter replaced by the literal j and literal operations folded, so `8*k` offsets become literals | `exec-unrollP`: from every state, `exec` of the unrolled program equals `exec` of the program | 173 |
| O1b | `Opt/Facts.antt`, `Opt/Fast.antt` | fact-directed statement generation `cpO F p` (below) | `cpO-ok`: the statement of `cp-ok` for `cpO`'s blocks | 186 + 534 |
| O2 | `Opt/Expr.antt`, `Opt/Keq.antt` (+ `Fast`) | expression, comparison and branch emitters: `cvO F v d` | `cvO-ok`: the statement of `cv-ok` for `cvO`'s blocks | 306 + 337 |
| O3 | `Opt/MulDivF.antt`, `Opt/Pure.antt` | `mulDivF`: a 64-bit product is one multiply and one divide; a 128-bit one takes a candidate quotient and checks it exactly | `mulDivF-ok`: `MulDiv.mulDivP`'s contract (`MDRes`) | 384 + 73 |
| — | `Opt/Pipeline.antt`, `Opt/Pilot.antt` | `compileOpt`, its theorem, the pilot instance | | 32 + 41 |

All of `src/sBPF/Opt` (at the insurance milestone): 2,066 lines of code and proof. Outlining adds Frame (189),
EqI (143), Outline (334), Share (158, untrusted) and about 60 lines in Fast.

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

The uses:

| construct | facts known | code | proof |
|---|---|---|---|
| `wfld i w (lit n) v` | present, writable, owned, not executable, n + w ≤ len | `cv v; r2 := table[i]; stx` | `fastw-ok` |
| `wfld i w (lit n) v` | as above, but executable not yet known | the same, plus the executable test, which fails with IMMUTABLE as the full check would | `midw-ok` |
| `dlen/lam/signer/writable i` | present | two loads | `hdrF-ok` |
| `dat i w (lit n)` | present, n + w ≤ len | two loads | `datF-ok` |
| `kKey/kOwner i`, `kFld i o` | present (and in bounds) | `r2 := table[i] + offset` | `kaddrO-ok` |

Everything else is compiled as `cp` does and proved by `cp-ok` (`fallback-ok`).

### O2: emitters against the same block spec

`Correct.cv-ok`'s spec (Pre / PostV / FailV) leaves r2..r5 and the temporaries at or above the depth free. That
makes it the liveness contract that local rewrites need, so no post-hoc pass over the flat `List Insn` is required.
A flat pass would need jump relocation and a liveness analysis of the stack. `cvO` and its uses are proved
against the same spec:
- **no spill for a leaf right operand**: `a op b` with b a literal or a local loads b straight into r2
  (`ldB-ok`, `opS-ok`).
- **compare-and-branch**: `ite (a cmp b) p q` with cmp one of `= ≠ < ≤` evaluates the operands and jumps on the
  negated comparison (`cond-fused`, `cmp-cnd`). This covers every `req (vnot …)` and `req (vle …)`.
- **early-exit 32-byte compare**: `keq` compares word by word and jumps to the end at the first difference, through
  nested `spec-skip` (`cmpEE-ok`, built on `Words.eq32-words`).
- `cv`'s general shape over the optimized operands (`opG-ok`, a block-generic copy of `cv-bin`).
- `set n v` over `cvO` (`setO-ok`).

### O3: mulDiv by candidate and check

`mulDivF ia ib id dst ec` (`sBPF.Ins` uses it since 228b3e7) is:

```
req (z ≠ 0) ec;
if y = 0            then dst := 0
elif x ≤ (2^64−1)/y then dst := x*y/z
else  hi:lo := x*y (limbs); req (hi < z) ec;
      q := candidate (Hacker's Delight divlu, two 32-bit digits, Knuth corrections)
      ph:pl := q*z (limbs);
      if  ph = hi ∧ pl ≤ lo ∧ lo − pl < z   ∨   0 < hi ∧ ph = hi − 1 ∧ lo < pl ∧ lo + 2^64 − pl < z
      then dst := q  else mulDivP …
```

Only the check is proved: `chk-ok`, then `div-of`, which says floor division is unique. The candidate is pure
local code (`Opt.Pure.exec-pure`: it never fails and keeps every local it does not assign), so its quality decides
only the speed. `tools/sbpf-opt/candsim` (removed 12-19, in git history) modeled the candidate and the check in Python and checks that the candidate
is never rejected. Over 267,233 edge and random inputs with hi < z, including z < 2^32, z ≥ 2^63, hi = z − 1 and
every normalisation shift, there were no rejections. If one ever happened, the cost would be the wide path plus
`mulDivP`, about 6,700 CU. The result would still be correct. `mulDivF-ok` has exactly `MulDiv.MDRes`'s shape:
- the same success condition `0 < z && x*y/z < 2^64`
- the same error code
- dst = floor(x*y/z), and the other locals below 20 kept

## Results

`tools/sbpf-opt/measure` (removed 12-19) ran `tools/sbpf/cases/ins-subset.json` (104 cases, LiteSVM 0.18.4, SIMD-0460). It compares
status, error, post-accounts and `Program log:` lines on the unoptimized `insElf`, the optimized `insOptElf` and
lean-svm's `insurance_module.so` (frozen-85709e4). Both pilot binaries include antt-sbf's event logs (one
`sol_log_64_`, 100 CU, per op) and use `mulDivF`.

| | `compile` | `compileOpt` | lean-svm |
|---|---|---|---|
| identical to `compile` | — | **104/104** | `compileOpt` vs lean: 102/104 (`req-ok-dead-mkt-closed`, #234; `dbl-op4-0acc`, the zero-account RequestWithdraw; both Lean-side) |
| CloseReceipt | 1,162 | **393** | 408 |
| CancelWithdraw | 659 | **425** | 431 |
| RequestWithdraw, 64-bit product | 1,198–1,330 | **721–825** | 731–766 |
| RequestWithdraw, 128-bit product | 2,037–2,124 | **1,256–1,318** | 910–939 |
| total CU, 104 cases | 59,159 | 35,196 | — |
| ELF bytes | 32,416 | 18,232 | 28,056 |

The same history, on the original 63 cases (no logs, before `mulDivF`):

| step | Close | Cancel | Request | Request 128-bit |
|---|---|---|---|---|
| unoptimized | 1,051 | 553 | 1,368 | 5,882–6,308 |
| + O1a unroll | 897 | 553 | 1,368 | |
| + O1b fact-directed writes | 421 | 441 | 1,284 | |
| + O2 leaf operands, compare-and-branch, set | 382 | 397 | 1,091 | |
| + fact-directed reads | 348 | 383 | 1,023 | 5,539 |
| + O2 key compares | 310 | 345 | 845 | 5,361 |

The rest, on the 104 cases with event logs (each op pays one 100-CU `sol_log_64_`):

| step | Close | Cancel | Request | Request 128-bit |
|---|---|---|---|---|
| all of the above | 419 | 451 | 867–955 | 5,471–5,897 |
| + executable-only write check | 393 | 425 | 841–929 | 5,445–5,871 |
| + O3 mulDivF (`Ins` adopted it), 128-bit by candidate and check | 393 | 425 | 721–825 | 1,256–1,318 |

## Since then: the oracle adapter, more tiers, CPI

- **Oracle adapter (InitAdapter).** `Opt.OraclePilot.oracleOpt-ok` states compile-ok's conclusion about
  `Oracle.oracleProg`. The unroll limit is now 48, so the 41-word zeroing is unrolled; mulDivP's 64-step division
  stays a loop.
- **More write tiers in Fast.** The new tiers keep only the checks that may still fail, in the source's order:
  - bounds test only (`bndw-ok`)
  - executable and bounds tests (`ckw-ok`)
  - `wkey`: copy only (`wkeyF-ok`), or with the bounds test (`wkeyB-ok`)
- **Instruction-data length facts.** `fI n` is learned from `req (vle (lit n) ixlen)`. A literal-offset `ixd` read
  is then two loads (`ixdF-ok`).
- **Branches.**
  - `ite v p skip` is one jump over p (`spec-skip`).
  - A comparison against a literal below 2^31 branches on the immediate, on either side (`cond-immR`, `cond-immL`).
- **CPI.** `postA F (invoke …) = []`: a CPI kills every fact. `invoke` is not yet `wfP`, so `compileOpt-ok` covers
  CPI programs exactly when `compile-ok` does.

Oracle, 33 cases: 33/33 identical to `oracleElf` and to lean's `oracle_adapter.so`.

| | `compile` | `compileOpt` | lean-svm |
|---|---|---|---|
| InitAdapter success | 3,607–4,060 | **1,029–1,271** | 722–843 |
| total CU, 33 cases | 56,572 | 20,021 | 14,713 |
| ELF | 24,960 B | **16,632 B** | 25,152 B |

Insurance, 104 cases: 104/104 identical to `compile`, and 102/104 vs lean (the same two Lean-side edges).

| | `compileOpt` | lean-svm |
|---|---|---|
| CloseReceipt | **370** | 408 |
| CancelWithdraw | **401** | 431 |
| RequestWithdraw, 64-bit | 639–708 | 731–766 |
| RequestWithdraw, 128-bit | 1,133–1,192 | 910–939 |
| ELF | 14,840 B | 28,056 B |

## The full InsuranceModule, and outlining

`Opt.FullPilot.insFullOptElf` is `compileOpt` on `sBPF.InsFull` (ops 0–5, with CPIs). On the 73 CLI-built CPI
cases (`ins-cpi-r16`) and the 104 insurance cases it is identical to `insFullElf`; on the CPI cases it is also identical
to lean r16. Since 8484f16, mulDivF's fallback runs only `MulDiv.divP` on the product it already has (`tail-ok`).

**Outlining** (`Opt/Outline.antt`, `Opt/Frame.antt`, `Opt/EqI.antt`, plus the site clause in `Fast`) compiles a
statement once, as a shared block, and replaces each copy with a call site.
- **Marking.** At the Prog level, a site is `KR := i; stmt; KR := 0`, where KR is local 191 and i is the block. It is
  inserted by `outP`, and is invisible from KR = 0 when the source never mentions KR (`outP-ok`, `runP-outP`).
  This uses the frame lemma `exec-frame`: a program that never mentions local K runs the same whatever K holds.
- **Machine code.** A site at o is three instructions: `KR := o + 2; ja block; KR := 0`. Every block ends with a
  dispatch: `r1 := KR`, then one `jne`/`ja` pair per site, and an untested `ja` for the last site (`ent-ok`).
  The value KR holds while the block runs is irrelevant (`wrapv`), so the return pc serves as the site's id.
- **Proof.** `site-ok` composes the store, the jump, the block's Spec, the dispatch and the clear. In `cpO-ok` the
  block's Spec is the induction hypothesis at the block's address, under the facts the block assumes.
- **Checks.** Everything the layout needs is a Bool decided on the concrete program, inside `wfO` and `layOk`:
  - the block's code is `cpO` of the statement (`eqL`)
  - every site knows the block's facts (`allK`)
  - the return entry exists, and offsets and immediates are in range
- **Theorem.** `compileOptT-ok` has compile-ok's conclusion for the source, for any block table and any selector
  that pass those checks.
- **Building.** `Opt/Share.antt` is the selector and table builder. It is not trusted.
- **Instance.** `Pilot.insShare-ok` is the end-to-end theorem for `insProg` with alias checks shared.

| full InsuranceModule | ELF | Deposit | Withdraw | InitPool | identical |
|---|---|---|---|---|---|
| `insFullElf` (plain compile) | 173,712 B | | | | — |
| `insFullOptElf` (no sharing) | 91,872 B | 4,290 | 4,355 | 4,415 | 73/73 CPI, 104/104 |
| `insFullShareElf`: alias checks 1–9, mulDivF's body and the repeated CPIs shared | **51,704 B** | **4,356** | **4,437** | **4,471** | 73/73 CPI (= lean r16), 104/104 |
| lean r16 | 28,056 B | 4,561 | 4,662 | 4,503 | |

- **mulDivF.** It copies its arguments to locals 56–58 and runs one argument-free body, `mdCore` (`mulDivF0` on 56–59).
  - So every call contains the same statement, and the Share selector picks it up without changing InsFull.
  - `mulDivF-ok`'s statement is unchanged. It comes from `mulDivF0-ok` at 16–19 by renaming:
    - `Opt/Rename.exec-rn` with the swap 16–19 ↔ 56–59
    - the body's frame: `Frame.belP-ok`, since it mentions no local ≥ 56
- **Key-compare checks.** These are fused in `Keq.keqL`:
  - the first address goes to r3 instead of a stack temporary;
  - the word tests jump past the failure, with no 0/1 value.
  - Used by every single-key check, via `leafK` and `sc-ok`.
- **CPIs.** `Opt/Hoist` moves a literal PDA seed value into local 190 around its invoke (`hoistP-ok`): the seed is
  only evaluated, and the invoke keeps the locals. The pool-tag variants of wInvoke and sysSigned then contain the
  same invoke, and `Share.invTpl` shares every CPI that occurs twice. The 73 CPI cases, PDA signing included, are
  unchanged.
- **Alias chains.** `req (vnot (keq a b1 ∨ … ∨ keq a bn))` keeps a's four words in r6–r9 (`Opt/KChain`, `kch-ok`).
  a is loaded once; each operand is then a table load plus four load-compare pairs.
- **Proof status for InsFull.** The sharing checks hold by `refl` on the InsFull table (`insFullShare-sites`, `insFullShare-lay`). The end-to-end theorem waits for `invoke` to be `wfP`.

**Size.** What remains, in instructions:
- Withdraw's four wInvoke variants: 1,308.
- InitPool's two sysSigned groups (four invokes each): 377 + 401.
- The alias blocks: about 700 after `KChain`.
- mdCore: 822.

After hoisting, each distinct CPI is compiled once. The floor with the current invoke code is about 50 KB. Each
invoke goes through `cp` (about 95 instructions plus its metas, data and seeds). Getting much closer to lean's 28 KB
needs a smaller invoke emitter, and that needs antt-sbf's invoke proof first.

## Remaining gap and next steps

- **InitAdapter.** Most of what is left is the zeroing: 41 conditional rounds of about 10 CU. Each round keeps its
  executable and bounds tests, because facts learned inside a conditional write cannot leave its `ite`. A bulk-zero
  Prog construct lowered to `sol_memset_` with one bounds check would close most of this. It needs antt-sbf's
  agreement on the Prog construct.
- **`req (vand …)` short-circuit.** This needs a no-fail analysis of the operands: about −70 CU on InitAdapter.
- **The 128-bit mulDiv.** Two limbsP products; about 290 CU above lean.

## Reproduce

```
antt check --no-cache src                      # 0 not admitted
```
