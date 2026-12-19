# svm-antt: results (wind-down note)

AnTT is wound down. The architecture moves to Lean; this note records what was proved here and what we learned.

## What is proved (all checked by `antt check --no-cache src`, 0 not)
- **Prog**: a small structured language for Solana programs (locals, typed account reads and writes, checks, bounded
  loops, Clock, sol_log, CPI with PDA seeds) with an executable semantics over the account database.
- **The compile chain**: Prog → sBPF instructions (`compileT-ok`, procedures included, the B2 layout), the sBPF machine
  (Isa / Host / runtime), and the ELF writer (`elf`, `encOk`): the bytes we ship are the program we reasoned about.
  The insurance module's ELF is difftested against the Lean binaries in LiteSVM on the ABI fixtures.
- **ProgSpec / ProgSpecN**: every Prog run is a logged extraction (tests in order, then the state; CPI as an effect),
  normalised (guards eliminated under learned facts, write-free forks joined, kernels summarised).
- **Decl** (Anchor-like layer): typed fields, named constraints, statements and blocks, elaborating definitionally into
  Prog; `dB-ok` proved once (a declared run is its declared meaning); `effB` (writes as data), `rdB` / `tests-of`
  (fields and tests read off the declaration), `runP-split` / `runP-cpi`, `get-rd`.
- **DeclVC**: a ledger invariant (`LInvS`, ShareSum's shape) and per-op step theorems (one item + parent, kill, frame),
  OwnedDep / CPI-tail / byte frames, all proved once.
- **Trace**: invariants over every reachable state (any programs, signers, slots, foreign CPIs, reaping):
  `rel-trace`, `pinv-trace`, `od-keeps`.
- Final size: ~25.0K lines of AnTT (src), 47 sBPF modules.

## What worked
- **Effects as data**: a handler's writes as an effect list (`effB`, `exE`) made frames and footprints computations
  (`missOffs`, `foot`), one line per op.
- **Frames by footprint / ownership**: `DepOn`, `eff-free`, `OwnedDep` + `od-keeps` derive the foreign, reaping and
  pointwise cases of every trace invariant once.
- **Reach lifting**: one theorem turns per-instruction keeping into "holds on every trace".
- **Reading off the declaration by computation** (`rdB`, `tests-of`, `get-rd`): < 1 s where grinding the run's joined
  test list hit the 12.8M step cap.
- **Packaged steps** (`linv-declG`): a per-op VC became one `grind_qf` line.
- **Difftests**: behavioural equality to the shipped binaries came easily and caught translation bugs.

## What did not
- **Proof lines per promise**: ShareSum over the declared module measured 65–103 lines (deposit's full step 37) against
  a ≤ 50 bar. The arithmetic VC shrank to one line; the remaining cost is **stitching**: run entry, prefix / tail
  splits around CPIs, bindings, key bounds, invariant conversions.
- **Normal forms leak**: whole-term tactics (grind, the printer) expand everything they may unfold. Kernel internals had
  to be sealed, fork joins refined, and every change to a definition downstream proofs unfold broke them.
- `omega` neither splits fork conds nor reads Bool tests; only `grind_qf` closes VCs in one line.

## Lessons for the Lean port
1. Keep the layering: one executable semantics, a definitional elaboration from the declaration layer, and theorems
   proved once over the layer, never per program.
2. Make the declared meaning **reader-friendly**: name opaque parts, join forks only where an arm assigns, and expose
   fields / tests read off the declaration as first-class functions.
3. Design the per-op interface for stitching first: run entry, CPI splits and invariant conversions should be single
   lemma applications; that, not arithmetic, is where the lines go.
4. Freeze normal forms that downstream proofs unfold; add, never change, and check downstream before every push.
5. Measure on the same version, with pre-registered bars and counting units.
