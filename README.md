# svm-antt

An **experimental, unaudited** model of the Solana runtime pieces that on-chain programs are
verified against, written in [AnTT](https://github.com/anthropics/rattle) — the proof checker of
Anthropic's Rattle (research preview). It ports the essentials of
[lean-svm](https://github.com/aeyakovenko/lean-svm) (`LeanSVM/Verify/World.lean` and friends, rev
`ce3aca1`) and is where the generic lemmas live, so that program proofs
([percolator-antt](https://github.com/aeyakovenko/percolator-antt)) stay short.

## The proof chain: program model → `Prog` → sBPF instructions

This is the guarantee svm-antt provides, and the only one it aims to provide. A program's model says what each
instruction computes (for example `payout = min(⌊burn·cash/S⌋, cap)`). The chain proves that the sBPF instructions
the compiler emits compute exactly that: the same result accounts, the same error code. Each link is a checked
theorem with no axioms.

| # | Link | Theorem (file) | Proved for |
|---|---|---|---|
| 1 | **Model = `Prog` program** (the bridge) | per program; e.g. `withdraw-bridge` (percolator-antt `src/Prog/InsBridgeW.antt`), with `withdraw-same` (`src/Bin/Ins.antt`, by `refl`) | each program, once |
| 2 | **Arithmetic library** | `mulDivP-ok` (`src/sBPF/MulDiv.antt`), `mulDivF-ok` (`src/sBPF/Opt/MulDivF.antt`): the 128-bit multiply-divide written in `Prog` is exactly ⌊x·y/z⌋, or fails exactly on z = 0 / overflow | every use |
| 3 | **`Prog` → sBPF instructions** (the compiler) | `compile-ok` (`src/sBPF/Prologue.antt`), `compile-ok-full` (`src/sBPF/Tail.antt`, on mainnet's serialized input incl. the SIMD-0449 tail): for every well-formed `Prog` program, the compiled instructions halt with the program's committed accounts imaged in the input region (r0 = 0), or with exactly its error code | **every program, proved once** |
| 3b | **ELF writer** | `elf-ok` (`src/sBPF/ElfRt.antt`): for every instruction list c whose fields fit their slots (`encOk c`: registers < 16, offsets < 2^16, immediates < 2^32, widths 1/2/4/8, every lddw followed by its lddw2), the PT_LOAD segment of `elf c` decoded by the loader rule (`decText`, `src/sBPF/Elf.antt`) is exactly c, entered at pc 0; `loaded`: so every theorem about c is about the program loaded from `elf c`. `encOk (compile p)` is checked per program by `refl` (insurance: well under a second) | every program, proved once |
| 4 | **Optimizer** | `compileOpt-ok` (`src/sBPF/Opt/Pipeline.antt`): same conclusion as `compile-ok`, about the source program | every program |
| 5 | **Cross-program calls** | `cpi-step` (`src/sBPF/CpiRun.antt`) with `CpiEnc` / `CpiDec` and the runtime's `rtCpi-cpiDb` / `rtCpi-image`: the emitted call sequence performs exactly the `Prog` call's account effects on the Agave runtime model | every program |
| 6 | **Runtime + compute** | `Lift` / `RtLift`, `Meter.runCodeM-S` (`src/sBPF/Meter.antt`): the run on the Agave runtime model (stateful host, SIMD-0460 region table, syscalls, a 1-CU-per-instruction meter) is the proved run, and it halts within a static budget | every program |
| 7 | **Composed, per program** | e.g. `withdraw-bytes-world` (percolator-antt `src/Bin/InsCall.antt`): the compiled insurance program, run on the metered machine, halts with exactly what the model world's withdraw produces | each program |

**Trusted base:** the AnTT checker; the sBPF v3 instruction semantics (`src/sBPF/Isa.antt`), the memory-region table
and serialized-input layout (`Load`, `Serial`), and the syscall answers (`HostOk`) — validated by `tools/difftest`
against LiteSVM with the live mainnet feature set; the loader rule: Agave runs the 8-byte slots of a valid strict-v3
ELF's PT_LOAD segment, decoded as `decText` (`src/sBPF/Elf.antt`, the `ebpf.rs` opcode table), from the entry.
The ELF file itself can be compared byte for byte with the compiler's output (`solana program dump <id> out.so`).

**Status:** links 2–6 are generic. Links 1 and 7 exist for the Percolator InsuranceModule (ops 1–5) in
[percolator-antt](https://github.com/aeyakovenko/percolator-antt); Core and the other Percolator programs are in
progress, using the same pattern.

## What is modeled (slice 1)

| module | contents | proved once, for every program |
|---|---|---|
| `Bytes` | little-endian `rd n d o` / `wr n d o v` over `List ℕ` (u8/u16/u32/u64/pubkey are `n = 1,2,4,8,32`; a Pubkey is the LE number of its 32 bytes) | round trip `rd-wr_same`, frame `byte-wr_out` / `rd-wr_other`, bound `rd-lt`, and ONE unconditional rewrite `rd-wr` for any read after any write |
| `Account` | `Account {lamports, owner, executable, bytes}`, total account db (absent = empty System account), instruction `Ix` (program, ordered keys, signer/writable sets, data, Clock slot), duplicate marker, `Res` (ok / ProgramError code), `guard` (requires in source order, first failure's code), Agave commit `runTx`: writable accounts written back, a writable account left with 0 lamports **deleted**, atomic revert on error; rent-exempt minimum | `fld-put` (field read after field write, any accounts/offsets), commit lemmas (`commit-readonly`, `commit-reaped`, `commit-live`, `commit-lamports`), `nonDup-ne` |
| `Contract` | handlers as *requires + effect list* (`step`), effects `wfield`/`wlam`/`wzero`, the `OpContract` record (Enabled / Spec / footprint / sound / frame) | `step-ok` (success ⇒ every require held), `stepContract` (every guarded handler meets its contract), frames `apply-frame` (keys), `apply-byte` (bytes), `fld-apply-miss`, `apply-owner` (effects never reassign owners), `runTx-frame`, the signer pattern `signed-by`, `close-lamports` (rent goes back in full), the `fx` simp set |
| `Cpi` | `invoke`: Agave's CPI boundary (only passed accounts change, only if passed writable; no reentrancy, so accounts the caller owns keep data/owner and lose no lamports; nested CPIs of the callee may change other accounts) | `invoke-caller-owned`, `invoke-unpassed`, `invoke-passed`, `invoke-keeps-fld`, `tail-fld` — **a CPI into another program cannot touch the caller's accounts, whatever that program does** |
| `Spl` | classic SPL Token 165-byte account layout, program ids (Token, Token-2022), `Transfer` (owner authority) as a guarded handler | `transfer-conserves`: source loses exactly `a`, destination gains exactly `a`, every other account untouched, the source's owner signed |
| `Serial` | **the byte-level input**: the Agave sBPF v1 serialized parameter buffer (lean-svm `serializeMem`/`slotByte`, `ABI` offsets): u64 account count; per account a full slot `[0xFF, signer, writable, executable, 0×4, key, owner, lamports, data_len, data, 10240 realloc bytes + alignment, rent_epoch]` or an 8-byte duplicate stub; u64 data length, data, program id. Effects lowered to byte writes at their serialized addresses (`lower`, `execB`); the runtime's commit read back from the serialized post state (`readAcc`, `commitB`) | **R1** `rd-data`, `rd-lamports`, `rd-owner`, `rd-datalen`, `rd-signer`, `rd-exec`: every field read at its serialized address is the model's field; **R2** `execB-apply`: executing a handler's effects as byte writes on the serialized input = serializing the model's post state; **R3** `readAcc-image`, `commitB-image`: committing from the serialized post state = the model's commit; and **`runB-refines`: for every handler built from the contract combinators, the byte-level run equals the model's committed transaction, account by account** — proved once (Serial 550 lines + 69 lines of Bytes lemmas) |
| `Queue` | a delayed-exit queue `Q {pending, unlock, reqSlot, cap}`: request / cancel (idle) / settle (`consume`) | `capLimit-le`, `consume-cap`, `paid-le-cap` (**everything ever paid from one request ≤ its request-time cap**), `matured-timer`, `request-delay`, `idle-not-matured` / `drain-idle` (**no double claim**), `consume-le`, `consume-drained` |

## Trusted base and what is not modeled

* Trusted: the AnTT checker and its native-ℕ extension (`"native-extensions": ["nat"]`); the
  standard library mounted from the Rattle tree. **No axioms** (none listed in `antt-project.json`).
* Byte level: `Serial` closes the gap from the account model to the serialized input bytes the
  program reads and writes (slice 2). What remains is the gap from those byte reads/writes to SBF
  machine code: the SBF instruction semantics and the compiler with its certificates (lean-svm has
  both for Lean; Rattle/AnTT has no SBF backend). The refinement also takes the handler's requires as
  model Booleans: R1 proves each primitive read they use equals the byte read at its address, but the
  requires are not re-expressed as a byte-level program, and the addresses are computed by `dataAddr`
  (the theorem says which bytes change, not that machine code computes those addresses).
* Modeling simplifications: one instruction per transaction; PDA derivation (SHA-256) is not
  modeled — a program "signs" for a PDA by listing it among the CPI's signers; the runtime's
  post-transaction rent-state check, lamport-sum check, compute budget and executable/program-id
  checks are not modeled (lean-svm's `commitTx` omits the rent check too); SPL delegates are not
  modeled; a CPI violation is reported as one runtime error code.
* Loads past `data_len` fault on mainnet (SIMD-0460 plus account-data direct mapping), but `Bytes.rd` /
  `Account.fld` are total and read 0 past the end. A handler model therefore lists every load it makes
  before a size require on that account as an `Account.loads` guard (`ACCOUNT_DATA_TOO_SMALL`), so the
  model fails where the program faults. Which loads need a guard is a per-handler modelling obligation.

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
