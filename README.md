# svm-antt

An **experimental, unaudited** model of the Solana runtime pieces that on-chain programs are
verified against, written in [AnTT](https://github.com/anthropics/rattle) — the proof checker of
Anthropic's Rattle (research preview). It ports the essentials of
[lean-svm](https://github.com/aeyakovenko/lean-svm) (`LeanSVM/Verify/World.lean` and friends, rev
`ce3aca1`) and is where the generic lemmas live, so that program proofs
([percolator-rattle](https://github.com/aeyakovenko/percolator-rattle)) stay short.

## What is modeled (slice 1)

| module | contents | proved once, for every program |
|---|---|---|
| `Bytes` | little-endian `rd n d o` / `wr n d o v` over `List ℕ` (u8/u16/u32/u64/pubkey are `n = 1,2,4,8,32`; a Pubkey is the LE number of its 32 bytes) | round trip `rd-wr_same`, frame `byte-wr_out` / `rd-wr_other`, bound `rd-lt`, and ONE unconditional rewrite `rd-wr` for any read after any write |
| `Account` | `Account {lamports, owner, executable, bytes}`, total account db (absent = empty System account), instruction `Ix` (program, ordered keys, signer/writable sets, data, Clock slot), duplicate marker, `Res` (ok / ProgramError code), `guard` (requires in source order, first failure's code), Agave commit `runTx`: writable accounts written back, a writable account left with 0 lamports **deleted**, atomic revert on error; rent-exempt minimum | `fld-put` (field read after field write, any accounts/offsets), commit lemmas (`commit-readonly`, `commit-reaped`, `commit-live`, `commit-lamports`), `nonDup-ne` |
| `Contract` | handlers as *requires + effect list* (`step`), effects `wfield`/`wlam`/`wzero`, the `OpContract` record (Enabled / Spec / footprint / sound / frame) | `step-ok` (success ⇒ every require held), `stepContract` (every guarded handler meets its contract), frames `apply-frame` (keys), `apply-byte` (bytes), `fld-apply-miss`, `apply-owner` (effects never reassign owners), `runTx-frame`, the signer pattern `signed-by`, `close-lamports` (rent goes back in full), the `fx` simp set |
| `Cpi` | `invoke`: Agave's CPI boundary (only passed accounts change, only if passed writable; no reentrancy, so accounts the caller owns keep data/owner and lose no lamports; nested CPIs of the callee may change other accounts) | `invoke-caller-owned`, `invoke-unpassed`, `invoke-passed`, `invoke-keeps-fld`, `tail-fld` — **a CPI into another program cannot touch the caller's accounts, whatever that program does** |
| `Spl` | classic SPL Token 165-byte account layout, program ids (Token, Token-2022), `Transfer` (owner authority) as a guarded handler | `transfer-conserves`: source loses exactly `a`, destination gains exactly `a`, every other account untouched, the source's owner signed |
| `Queue` | a delayed-exit queue `Q {pending, unlock, reqSlot, cap}`: request / cancel (idle) / settle (`consume`) | `capLimit-le`, `consume-cap`, `paid-le-cap` (**everything ever paid from one request ≤ its request-time cap**), `matured-timer`, `request-delay`, `idle-not-matured` / `drain-idle` (**no double claim**), `consume-le`, `consume-drained` |

## Trusted base and what is not modeled

* Trusted: the AnTT checker and its native-ℕ extension (`"native-extensions": ["nat"]`); the
  standard library mounted from the Rattle tree. **No axioms** (none listed in `antt-project.json`).
* Not modeled: SBF bytecode semantics and the Lean→SBF compiler with its certificates. Porting
  those would need either a verified SBF backend for Rattle or an SBF ISA model in AnTT plus a
  refinement proof from these functional models to it; slice 1 is model-level only.
* Modeling simplifications: one instruction per transaction; PDA derivation (SHA-256) is not
  modeled — a program "signs" for a PDA by listing it among the CPI's signers; the runtime's
  post-transaction rent-state check, lamport-sum check, compute budget and executable/program-id
  checks are not modeled (lean-svm's `commitTx` omits the rent check too); SPL delegates are not
  modeled; a CPI violation is reported as one runtime error code.

## Versions

Checked with the AnTT checker of rattle `3237c14` (research preview); ported from lean-svm `ce3aca1`.
No i64 codec yet (unsigned little-endian only).

## Check

The project mounts the AnTT standard library by relative path; lay the trees out as siblings:

```
build-tree/
  rattle-src/rattle/antt/   # AnTT checker (antt/target/release/antt) and lib
  svm-antt/                 # this repo
```

```
antt check --no-cache src   # exit 0: every declaration admitted, no holes, no axioms
```
