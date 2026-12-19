# svm.sBPF: a verified compiler from Prog to sBPF v3

The stack is AnTT (the proof assistant of anthropics/rattle). `Prog` is an embedded AnTT data type (a
first-order handler language as an AnTT value, not a separate language), `compile : Prog → List Insn` is
an AnTT function, and its correctness is an AnTT theorem. The app models live in percolator-antt.

Status: M1–M4 done (the compiler is proved correct once, for every well-formed program). Pilot: the
CPI-free InsuranceModule ops (3/4/5) of percolator-antt have CERTIFIED BYTES: `sBPF.InsCert.ins-certified`
proves that the sBPF code of the pilot does exactly what percolator-antt's model does (below). The CPI
ops (0-2) are next.

## The programs live in percolator-antt (2026-12-19)

svm-antt holds the compiler, its proofs, the optimizer, the runtime and the generic tools. The programs compiled with it (the insurance module `InsFull`, its pilot `Ins`, the oracle adapter, Core in Prog) and their specs, bridges and per-program theorems moved to percolator-antt `src/Prog/` as `perc.Prog.*` (with `tools/sbpf/{ins-*,snap,core,perc,meter-check}` and the program cases). Program names below (`InsFull`, `InsS`, `WdStrict`, `Meter.*-bytesM` → `perc.Prog.InsMeter`, `CorrectS.insFull-*` / the close fixture → `perc.Prog.InsStrict`) refer to those files. Emit from percolator-antt: `../svm-antt/tools/sbpf/emit src/Prog/InsFull.antt insFullElf out.so`.

## Layout

| module | role |
|---|---|
| `src/sBPF/Isa.antt` | M1: the sBPF v3 machine (solana-sbpf 0.23 interpreter): ALU64/ALU32, lddw, loads/stores with region checks, jumps, jmp32, internal call/exit with frames, static syscalls through an abstract host |
| `src/sBPF/Load.antt` | the loader's input-region table over `svm.Serial.image` (SIMD-0460: account data mapped to data_len, realloc room unmapped) |
| `src/sBPF/IsaTest.antt` | M1 fixtures: hand-assembled programs run by `refl` |
| `src/sBPF/Prog.antt` | M2: the source language `Prog` (values `Val`, 32-byte refs `KRef`, statements) and its semantics `exec` / `runP` over `svm.Account.{Ix, Db}` |
| `src/sBPF/Host.antt` | the syscalls the compiler emits, as an `Isa` host (static-syscall hashes, `sol_get_clock_sysvar`) |
| `src/sBPF/Compile.antt` | M3: `compile : Prog → List Insn` (prologue that walks the serialized accounts into a table, then one block per construct) |
| `src/sBPF/Elf.antt` | M3: instruction encoding and the SIMD-0189 ELF file |
| `src/sBPF/Examples.antt` | example programs (`sinkProg` exercises every construct) |
| `src/sBPF/Diff.antt` | summaries for differential tests: `runP`, and the machine on the compiled code (`runM`) |
| `src/sBPF/Hoare.antt` | M4: block-spec calculus over `Isa.run` (sequence, guard, skip, if-then-else, ghost/pure rules, per-instruction steps, region loads/stores) |
| `src/sBPF/StepB.antt` | step bounds: forward segments within their length (truncation), bounded specs `SpecB` (seq / ite / one) |
| `src/sBPF/MeterSim.antt` | the instruction meter by simulation: `simN`, the host law of the runtime's host (`rt-law`), the callee premise `CallLaw` |
| `src/sBPF/Meter.antt` | **the budget statement** `runCodeM-S`; the shipped module's ops at `KIns X`; `meter-check`'s evaluations |
| `src/sBPF/Words.antt` | M4: little-endian word splitting (32-byte values as four u64 words, xor/or zero test, Clock buffer) |
| `src/sBPF/Layout.antt` | M4: the serialized image and the loader's permission table at every address the code touches |
| `src/sBPF/Sim.antt` | M4: the simulation relation `Rep` (machine state ↔ Prog state) and its laws |
| `src/sBPF/Correct.antt` | M4: expressions (`cv-ok`) |
| `src/sBPF/CorrectP.antt` | M4: statements (`cp-ok`), incl. loops and writes |
| `src/sBPF/Prologue.antt` | M4: the account walk (`prologue-ok`) and **the theorem** `compile-ok` |
| `src/sBPF/MulDiv.antt` | 128-bit mulDiv as a Prog fragment, and `mulDivP-ok` (it is lean-svm's `mulDiv64`) |
| `src/sBPF/Ins.antt` | the pilot: InsuranceModule ops 3/4/5 as Prog values; `insProg-wf` by `refl`; `insElf` |
| `src/sBPF/InsSpec.antt` | percolator-antt's handlers, copied verbatim (`tools/sbpf/ins-spec`); each is `refl`-equal to perc.Ins.Module's |
| `src/sBPF/InsBridge.antt` | the bridge: `cancel-bridge`, `close-bridge`, `request-bridge`, `ins-bridge` (Prog semantics = the model) |
| `src/sBPF/InsCert.antt` | **`ins-certified`**: the compiled bytes do what the model does |
| `tools/sbpf/harness` | LiteSVM 0.18.4 runner: loads an ELF, runs one instruction from a JSON fixture, prints status / error / CU / post accounts |
| `tools/sbpf/emit` | `antt nf` a byte-list definition (e.g. `elf (compile p)`) into a `.so` |
| `tools/sbpf/difftest` | runs each case of `tools/sbpf/cases/*.json` on LiteSVM, on `runP`, and on `Isa.run` of the compiled code, and compares |

## Machine model (M1)

* sBPF v3 (`e_flags = 3`): SIMD-0178 static syscalls (`CALL_IMM src=0`, murmur3 hash), PC-relative
  internal calls (`CALL_IMM src=1`), SIMD-0189 strict ELF (rodata at 0, text at 2^32),
  SIMD-0377 jmp32; no PQR (V2 only), `lddw`, `neg`, `le` kept.
* Registers are native numbers below 2^64; arithmetic wraps; division and remainder by zero fault
  (DivideByZero); shifts take the amount mod 64 (mod 32 for ALU32); ALU32 add/sub/mul results are
  sign-extended, other ALU32 results zero-extended (v3 has no `explicit_sign_extension_of_results`).
* Memory: rodata at 0, stack at 2^33 (64 frames of 4096 bytes, no gaps; r10 = 2^33 + 4096 at entry,
  +4096 per call), heap at 3·2^32 (32 KiB), input at 2^34. An access must lie inside a region;
  input permissions come from `sBPF.Load.inOk`.
* One `run` step = one instruction = one compute unit (syscall CU charges are not modelled; the
  harness reports LiteSVM's CU).
* Measured cost of running the model by `refl`: about 23 kernel steps per machine step (9000 steps:
  211K kernel steps; the 50M per-declaration limit allows ~2M machine steps); an 8-byte load at
  offset 11000 of a 12000-byte input: ~650K kernel steps (list walk).

## The language (M2)

`Prog` is first-order: values are expression trees (`Val`) over literals, numbered locals, the
instruction (account count, data length, data reads), account fields (data at a computed offset,
data length, lamports, signer / writable flags) and 32-byte comparisons (`keq` over keys, owners, the
program id, 32 data or instruction-data bytes); statements are `skip`, `seq`, `set` (local), `ite`,
`fail c`, `wfld` (data write), `wkey` (32-byte write), `wlam` (lamports), `loop n k body` (bounded, with
counter local k) and `clock`. Values are u64; arithmetic wraps; `x / 0 = 0`, `x % 0 = x`.

Every failure is an explicit error code, so the semantics fails exactly where the binary returns:
NOT_ENOUGH_ACCOUNT_KEYS (account index ≥ count), ACCOUNT_DATA_TOO_SMALL (data access past data_len),
INVALID_INSTRUCTION_DATA (instruction-data read past its length), IMMUTABLE (data write to an account
that is not writable, not owned by the program, or executable). The compiled code never relies on a
VM fault.

## The compiler (M3)

Stack-machine code generation, correct-first: locals and expression temporaries in fixed r10-relative
slots, no register allocation, relative jumps computed from block lengths, failures as inline
`lddw r0, code; exit` stubs. The prologue walks the serialized input once (full slots and 8-byte
duplicate stubs), storing each account's slot address (a duplicate gets its first occurrence's) in a
table, and records the instruction-data address and the program-id address. Accounts are then reached
through the table, so duplicates need no special case.

## Differential testing

`tools/sbpf/difftest tools/sbpf/cases/sink.json` (23 cases: success paths, every error code, duplicate
accounts, readonly / foreign writes, computed offsets in and out of bounds, wrapping arithmetic,
division by zero, lamports, the clock): LiteSVM, `runP` and `Isa.run` agree on every case; the model's
step count equals LiteSVM's compute units except for syscall charges (the clock costs 140 more).

Feature modes: `mainnet` (LiteSVM's bundled set), `vasa` (+ `virtual_address_space_adjustments`, SIMD-0460)
and `simd0460` (+ `account_data_direct_mapping`). The feature set must be chosen before `with_builtins`,
which builds the program-runtime environment (VM config) from the feature set current at that point; an
earlier version of the harness swapped it afterwards and LiteSVM then failed to create any VM ("Invalid
memory region"), which was misread as a LiteSVM limitation. All cases agree in all three modes. Compiled
code never loads past data_len (it checks the length first), so the fault rule is not exercised by the
compiled programs themselves.

## M4: the correctness theorem

`svm.sBPF.Prologue.compile-ok` (proved once, by induction on `Prog`, no axioms):

```
compile-ok : (X : Ctx) (C : Cfg) (p : Prog) → WfX X → ((k : ℕ) → (X.db0 k).lamports < U64)
  → CfgOk X C → HostOk X C → wfP p ≡ true → C.code ≡ compile p
  → (t : St) × Reach C (start (image X.ix X.db0)) t × (t.stat ≡ halted)
    × (((db' : Db) × (runP (envOf X) p X.db0 ≡ ok db') × (t.regs 0 ≡ 0) × (t.mem.input ≡ image X.ix db'))
       ⊎ (runP (envOf X) p X.db0 ≡ err (t.regs 0)))
```

For every well-formed program (`wfP`, decidable: `wfP p ≡ true` by `refl` on a concrete program) and every
input within Agave's limits (`WfX`: fewer than 256 accounts, serialized input below 2^32 bytes, keys, owners and
program id below 2^256, Clock timestamp below 2^64; lamports below 2^64), the machine running the compiled code
from the serialized input halts, and

* if the program succeeds with post-state db', r0 = 0 and the input region is exactly `Serial.image` of db', so
  the runtime reads db' back from it (`Serial.readAcc`, the `rd-*` field lemmas);
* if the program fails with code c, r0 = c (the transaction is reverted).

The step count is the existential in `Reach`; it equals LiteSVM's compute units on every differential case except
syscall charges.

Proof structure: a block-spec calculus (`Hoare`) where a block placed anywhere in the code either reaches its end
in a post-state or halts in a failure state, composed by sequencing, guard, skip and if-then-else rules; a
simulation relation `Rep` (frame-0 locals, account table, instruction facts, input = image of the current
database); `cv-ok` (every expression yields its value or halts with its error code), `cp-ok` (every statement),
loops by induction on the fuel over the backward jump, the prologue by induction over the accounts (full slots
and duplicate stubs).

### Trusted base

| part | what is trusted | how it is checked |
|---|---|---|
| AnTT kernel | the proof checker | — |
| `sBPF.Isa` | sBPF v3 semantics (solana-sbpf 0.23 interpreter) | `refl` fixtures; differential tests: the model's run of the compiled code equals LiteSVM on every case (status, error code, post-accounts, and step count = CU) |
| `sBPF.Load.inOk` | the loader's input-region permissions (SIMD-0460 rule) | modelled from Agave 4.x `serialization.rs`; conservative where Agave merges regions. the harness runs with SIMD-0460 on; compiled code never relies on a fault (it checks bounds and permissions first). Stricter than Agave 4.3.2 in two places, both harmless for compiled code: a store past data_len faults here, where Agave grows a changeable account by up to 10240 bytes; `changeable` also requires `not executable` (Agave checks writable and owner only). Error code split InvalidRealloc / AccountDataTooSmall on such faults is not modelled (antt-rt docs/RUNTIME.md D12-D14) |
| `HostOk` | `sol_get_clock_sysvar` writes the Clock (slot, …, unix_timestamp) at r1; `sol_log_64_` returns 0 and changes nothing | stated as a hypothesis; discharged for the model host (`stdHost-ok`, which checks the pointer as Agave: 8-aligned, below MM_INPUT); differential tests use it |
| runtime post-checks | not in the theorem: Agave's checks after the program exits (lamport balance, debits only from writable owned accounts, credits only to writable ones) | `wlam` does not check them, so `runP = ok` implies the program exits with 0, not that the transaction commits, for a program that moves lamports wrongly. The pilot's only lamport move (CloseReceipt) is balanced and checked by the program |
| `Serial.image` | Agave's serialized parameter layout (shared with the app proofs) | svm-antt; differential tests |
| `Elf` | instruction encoding and the ELF file (not inside the theorem: the theorem is over `List Insn`) | LiteSVM loads and runs every emitted ELF; differential tests |
| `Prog` semantics | the meaning of programs | it is the specification |
| compute budget | the metered machine (`Machine.rtCfgM`: 1 CU before each instruction, on the meter the syscalls charge; spent: PFC) and the callee's CU (`Ctx.cuse`, charged by `liftC` on the same meter) are the model; the callee's CU is a premise (`CUB X B`: at most B per call, within the CPI budget CPI_COST = 10,000), not derived from Core's bytes | `tools/sbpf/meter-check` (LiteSVM: 1192 ok / 1191 PFC / 1092 CBE on close-ok) |
| callees of CPIs | Core and SPL Token run as their percolator-antt / svm-antt models (`perc.Global.coreCallee`, `svm.Spl.tokenProgram`), not as their deployed bytes | Core in Prog (later) replaces Core's model by certified bytes; SPL Token stays a model. Differential tests and the devnet runs swap only the InsuranceModule ELF |

### Size (lines of AnTT)

| module | LOC | | module | LOC |
|---|---|---|---|---|
| Isa | 348 | | Hoare | 389 |
| Load | 57 | | Words | 137 |
| Prog | 168 | | Layout | 237 |
| Host | 40 | | Sim | 167 |
| Compile | 164 | | Correct | 1175 |
| Elf | 109 | | CorrectP | 1227 |
| IsaTest, Examples, Diff | 192 | | Prologue | 706 |
| Ins (pilot Prog) | 228 | | MulDiv (128-bit mulDiv + proof) | 544 |
| InsSpec (generated copy) | 261 | | InsBridge | 763 |
| InsCert | 38 | | Oracle (parked) | 154 |

Whole repository `antt check --no-cache src`: about 2.5 s (54 modules, ~1630 declarations, including
antt-rt's Runtime and the Opt modules).

## Status

* M1 sBPF machine: done.
* M2 Prog + semantics: done (no CPI yet).
* M3 compiler, ELF, emit tool, LiteSVM harness, differential tests: done.
* M4 correctness: done (`compile-ok`), full one-time proof.
* Host interface: stateful (`CfgH H`, `StH H`, `SysRes H`); proofs at `H = One`. antt-rt supplies the runtime host.
* Pilot (InsuranceModule ops 3/4/5): certified bytes (`ins-certified`), events included, 102/104 LiteSVM
  cases identical to the r16 Lean binary (the 2 differences are Lean-side). Link 1 of the chain for
  percolator-antt to host: `tools/sbpf/perc/InsBin.antt`.
* SIMD-0460 fault rule: tested against LiteSVM (`tools/sbpf/simd0460-test`, `sBPF.FaultTest`).
* Next: CPI (ops 1/2 Deposit / Withdraw via Core 8/9/24/25 + SPL), then op 0 (InitPool; no percolator-antt
  model yet, so tested but not certified). Plan:
  (a) the harness loads callees (`programs`; done);
  (b) Deposit/Withdraw fixtures from a setup run through the Lean binaries (svm-runner's boring_tests);
  (c) `cpi` in Prog with semantics `svm.Cpi.invoke e.callee …`, compiled to sol_invoke_signed_c;
  (d) its proof. The callee is assumed to keep lengths, owners and executable flags, a CpiOk host clause is
      stated via Runtime.CpiDecode, and a callee failure becomes a faulted outcome of compile-ok.
* The oracle adapter (InitAdapter only, `src/sBPF/Oracle.antt`) is parked: 33/33 cases agree with
  frozen-85709e4 `oracle_adapter.so`; 24,960 B vs 25,152 B.

## Pilot: InsuranceModule ops 3/4/5

`src/sBPF/Ins.antt`: `insProg` dispatches Op 3 CloseReceipt, Op 4 RequestWithdraw, Op 5 CancelWithdraw
(ops 0-2 need CPI and fail with invalidInstruction here); `insProg-wf : wfP insProg ≡ true` by `refl`, so
`compile-ok` covers it. ABI as percolator-lean InsuranceModule @ dae6a4c: account order, instruction data,
byte offsets, error codes and the order of checks. RequestWithdraw's exit cap is `floor(req * nav / S)`
in 128 bits, written in Prog (`mulDivP`: 32-bit limbs; when the high word is 0 one 64-bit division, else a
64-step restoring division).

Cases: `tools/sbpf/ins-cases` builds 63 fixtures. Instructions come from percolator-cli's own builders
(`tools/sbpf/ins-cli.mts`, run with the CLI's `tsx`; the pool key is the CLI's PDA). Malformed
instructions that the CLI refuses to build are hand-built and marked `[hand]`. `tools/sbpf/abtest` runs
them on both binaries with SIMD-0460 on:

* 62 of 63 behave identically to lean-svm's `insurance_module.so` from frozen-85709e4 (the r16 build):
  same status, error code and post-accounts.
* The one difference: a market account with the right owner and no data. 85709e4 faults (AccountDataTooSmall),
  while percolator-lean dae6a4c (#234, after 85709e4) reads it as a dead market, as percolator-antt's
  model and this program do. Baseline note: frozen-cee92d2 is empty, so 85709e4 is the baseline.
* ELF: see "Builds" below (sizes change with the compiler and antt-opt's mulDivF); 102/104 (r16) and 103/104 (upstream ea503af) cases identical.
* CU (AnTT vs lean): CloseReceipt 1,051 vs 408; CancelWithdraw 553 vs 431; RequestWithdraw 1,368 vs 766
  (64-bit product), about 5,900-6,300 vs 910-940 with a full 128-bit product. The gap is the compiler's
  generality: every data write re-checks writable / owner (a 32-byte compare) / bounds, and CloseReceipt
  zeroes the receipt in a 17-round loop of such writes. Hoisting the checks out of a handler is the
  obvious optimization and would need its own correctness step.

## The certified chain (pilot)

```
perc.Ins.Module.{closeReceipt, requestWithdraw, cancel}      (percolator-antt; its promises are about these)
  = sBPF.InsSpec.*                                           refl (verbatim copy; checked against percolator-antt)
  = runP (envOf X) insProg                                   sBPF.InsBridge.ins-bridge (per-op bridges)
  = the machine running compile insProg                      sBPF.Prologue.compile-ok (once, for every Prog)
```

`sBPF.InsCert.ins-certified`: for every input within Agave's limits, the machine running `compile insProg`
from the serialized input halts, and either `insModel X.ix X.db0 ≡ ok db'` with r0 = 0 and the input region
= `Serial.image` of db' (what the runtime commits), or `insModel X.ix X.db0 ≡ err c` with r0 = c.
`insModel` dispatches op 3/4/5 to the three percolator-antt handlers. Its hypotheses beyond the trusted base
of `compile-ok`: lamport balances below 2^64 (already in `compile-ok`), and that accounts owned by the
program are not executable. Prog's write permission is Agave's `can_data_be_changed` plus `not executable`;
on Agave only loaders own executable accounts, so this always holds.

The bridge found a bug that testing had missed. CloseReceipt wrote the tombstone `MAGIC_CLOSED` as
0x44414544, where percolator-lean and percolator-antt use 0x44454144. LiteSVM can't see it: the closed
receipt ends the transaction with 0 lamports, so its data is dropped. It is visible only to later
instructions of the same transaction. Fixed.

What is not in the chain:
* The ELF wrapper (`Elf.elf`: instruction encoding, headers). The theorem is over `List Insn`. The ELF is
  trusted and tested two ways. LiteSVM loads it and every case behaves as the model says. Its ELF header,
  program header, section headers and `.shstrtab` are byte-identical to lean-svm's `insurance_module.so`
  (strict sBPF v3 profile: e_flags 3, one PT_LOAD R+X at 2^32, entry 2^32, `.text` + `.shstrtab`), except
  the size-dependent fields.
* What the program logs. Prog has `log5 a b c d e` (`sol_log_64_`; arguments are locals or literals below
  2^31). It is proved like every other statement (`cp-log`; HostOk's log clause: the syscall returns 0 and
  changes nothing). Its semantics is a no-op on the state, so the theorem says nothing about the log line
  itself. The pilot emits the Lean binary's events (54 CloseReceipt (receipt lamports), 55 RequestWithdraw
  (shares, unlock slot, exit cap, slot), 56 CancelWithdraw (slot); percolator-cli `events.ts` decodes
  them), and `abtest` compares the `Program log:` lines with the Lean binary's.

Tests against the Lean binary (`tools/sbpf/ins-cases`, 100 cases, SIMD-0460 on, LiteSVM 0.18.4):
* single faults: one per check;
* 37 double faults, where two checks fail at once and the first in Lean's order must win, so check order is
  pinned against the binary and not only the model;
* zero-account cases.

98 behave identically (status, error code, post-accounts and log lines). The two differences are both in the Lean binary:
* the #234 edge (above), fixed upstream after 85709e4;
* RequestWithdraw with zero accounts aborts (ProgramFailedToComplete, all 200,000 CU), where percolator-antt's
  model and this program return NotEnoughAccountKeys. Lean's `peekPoolKind` evaluates `(← dataLen pool)`
  before its `n >= 1` guard. Both outcomes fail with no state change.
`ins-certified`'s ops 0-2 return invalidInstruction here; they need CPI.

## Mainnet's whole input (D2/D3)

`Serial.image` now has D2 (each slot's rent epoch is u64::MAX). `Serial.imageFull` = `image` ++ `ptrTail`
is the SIMD-0449 pointer array after the program id: zero padding to 8, then each instruction account's slot
address (both by antt-rt, confirmed on LiteSVM). `sBPF.Tail.compile-ok-full` is `compile-ok` from
`start (imageFull …)`, mainnet's actual input. The run is `compile-ok`'s, with the pointer array carried
along untouched, and the final input is `image db' ++ ptrTail`. It is proved generically at machine level:

* `inOk-bound`: the region table grants nothing past `image`;
* `run-ext`: a machine whose input carries an extra tail steps in lockstep, given that the host leaves the
  tail alone (`HT`, proved for the model host by `stdHost-ht`).

The region table is stricter than Agave here: Agave maps the pointer array into the input region, and the
model does not grant it. Compiled code never reads it.

## CPI design (in progress)

Prog statement (planned):

```
invoke (pid : ℕ) (metas : List (ℕ × ℕ × ℕ)) (data : List (ℕ × Val)) (seeds : List Seed)
```

* `pid` is the callee program's account index.
* `metas` are (account index, writable, signer), in order. Each is also passed as an AccountInfo,
  as lean-svm does.
* `data` is the instruction data as (width, value) fields; Deposit/Withdraw use `[(1, op), (8, amount)]`.
* `seeds` is the PDA signer's seeds (none, or one signer), each a literal u64, an account key, an
  8-byte data field or a 1-byte data field. The pool's seeds are `["ins_pool", mkt key, cooldown,
  (delay), bump]`.

Semantics: `exec e (invoke …) (db, L) = bind (svm.Cpi.invoke e.callee e.ix.prog cix db) (λ db'. ok (db', L))`.
Here `cix` is the instruction those fields describe (`e.callee` is a new `Env` field), so the bridge to
percolator-antt's `deposit` / `withdraw` (`invoke core ix.prog (depositCpi k ix) db1`) is the same
`ex-reqc` chain.

Compilation follows lean-svm's `cpiDepositInsurance` / `cpiWithdrawInsurance`: SolInstruction (40 B),
metas (16 B each), infos (56 B each), data, and the seeds at a frame scratch area, then
`sol_invoke_signed_c`.

Its `cp-ok` case rests on a host clause `CpiOk`, stated with antt-rt's `Runtime.CpiGlue`. The clause:
when r1–r5 point at well-formed structures describing `cix` and the seeds derive the signer keys, the
host returns 0 with the input = `image ix db'` where `svm.Cpi.invoke … ≡ ok db'`, or aborts (`sysErr c`)
where it is `err c`.

A callee failure is a third outcome of `compile-ok`: faulted, ecode = c. Callees must keep lengths,
owners and executable flags; the bridge discharges that for Core 8/9/24/25 and SPL.

## The full InsuranceModule (ops 0-5): compiled and tested; ops 3-5 certified

`src/sBPF/InsFull.antt` has the whole module as Prog:
* InitPool: System CPIs (rent transfer, then allocate and assign signed by the pool PDA), then the pool's fields;
* Deposit: Core 8/24 CPI forwarding the owner's signature;
* Withdraw: Core 9/25 CPI signed by the pool PDA (4 or 5 seeds, ins/buf tag);
* the certified ops 3/4/5.

It keeps lean-svm's check order, error codes and events.

Program-id checks use `Val.kw`, a 64-bit word of an account's key, which is proved. The CPIs use `invoke`,
whose `cp-ok` case is the remaining proof, so `compile-ok` does not cover ops 0-2 yet (`wfP invoke =
false`).

Tests: `tools/sbpf/snap` holds account states made by the LEAN binaries (svm-runner's BoringEnv flow):
* a market with a pool, before and after a first deposit;
* markets before InitPool (delay 0 and 100);
* a buffer pool, and pools with a withdraw delay and a matured RequestWithdraw.

`tools/sbpf/ins-cpi-cases` builds 73 cases from them, run with the Lean Core loaded as the callee. All 73 are
identical to lean-svm's `insurance_module.so` (status, error, accounts, every log line including the
Core's), against both r16 (frozen-85709e4) and upstream ea503af. The ops-3/4/5 cases stay 102/104 and
103/104 (the two Lean-side differences).

ELF: about 182 KB (lean: 28 KB). The unrolled alias checks and CPI variants account for most of it.
CU: InitPool 6.3K vs 4.5K, Deposit 6.9K vs 4.6K, Withdraw 6.2K vs 4.7K.

`invoke`'s proof plan: an encoding lemma (mine) shows that after the compiled stores, antt-rt's
`CpiDecode.decodeC` reads the intended request. With `Runtime.CpiGlue.rtCpi-cpiDb` and a link from
`CpiStep.cpiDb` to `svm.Cpi.invoke` (antt-rt), the host's `sol_invoke_signed_c` is the Prog semantics.

## Builds (reproducible: `tools/sbpf/emit <src> <name> out.so` on a clone of origin/main; the commit is given)

| build | target | commit | size | sha256 |
|---|---|---|---|---|
| ops 3-5, plain compile (devnet-tested 42/42) | `src/sBPF/Ins.antt insElf` | f9b6e11 | 23,320 B | 09a84d474e063f2ea8a08bd23162cfaae0403e951649ebb681e061d315b9771b |
| ops 3-5, plain compile | `src/sBPF/Ins.antt insElf` | c2eb333 | 32,416 B | 20d0d7b1d32f265911eca292d9bbe92a905291a345f19e4c73c44fc5210c7238 |
| ops 3-5, compileOpt (insOpt-ok) | `src/sBPF/Opt/Pilot.antt insOptElf` | c2eb333 | 17,080 B | 2bdcf484ea0b0bb4af483d8672de0bdec08946b8ee349b1a58c2eb5722896d1b |
| ops 0-5 (tested, 0-2 not certified) | `src/sBPF/InsFull.antt insFullElf` | 1b7af25 | 180,592 B | 74d8793fdfab5d5eeecbb8d2e8d90fe0698700cb87cdd9ed117150cede1ccf45 |
| ops 0-5 (tested, 0-2 not certified) | `src/sBPF/InsFull.antt insFullElf` | c2eb333 | 181,912 B | cc8ab93d55c72cff04a7f205e92d55551c73f38c54b0bc50cf1d031d9bf28983 |
| ops 3-5, plain compile | `src/sBPF/Ins.antt insElf` | a810c94 | 30,776 B | ee2760f9802523b1fef35b2af94f0c9affd9872357c2fad3509dd2780a38ef06 |
| ops 3-5, compileOpt (insOpt-ok) | `src/sBPF/Opt/Pilot.antt insOptElf` | a810c94 | 15,240 B | 029ec07d8e0614cd42060c7f596e14f31b733945e4ed2859d0559f18a223929f |
| ops 0-5 (tested, 0-2 not certified) | `src/sBPF/InsFull.antt insFullElf` | a810c94 | 173,712 B | dd98e98c1d9a0c6e92f962997b11b44769b1ec49a635f5fbb797408075b6d375 |
| ops 3-5, plain compile | `src/sBPF/Ins.antt insElf` | 5326285 | 30,840 B | a3729b861dfbc36d3f1d4a2e6b8e42cd40635c623b8eb90a03bf6de27043d5f5 |
| ops 3-5, compileOpt (insOpt-ok) | `src/sBPF/Opt/Pilot.antt insOptElf` | 5326285 | 14,840 B | 306653db995a5d05c75865407d561e6a9cd5bfcf55fa40ef24c1e3e0f51b7669 |
| ops 0-5 (CorrectI.insFull-runCode; conditional on CallOkI) | `src/sBPF/InsFull.antt insFullElf` | 5326285 | 174,032 B | 66da09d2d5e6215ff87d0c80172961983753c329139ef22ea40151ab72dc1cf9 |

Upstream 677ca71 (insurance_module.so 28,808 B, 4064730e…, frozen-677ca71) moved Withdraw's `ix.len >= 9` check after the duplicate-account checks (Query.CpiUpdate2). InsFull follows. The ops 0-5 build at that commit is 174,040 B, sha 79ac8f561ed6892a111ea7006fee77686249ef2e407b83141979cc485e8432bb. On the 74 CPI cases (with the new `wd-e-short-alias`) it is identical to 677ca71 74/74; against r16 it is 73/74, the one difference being that case (109 vs InvalidInstructionData). On the 104 ops-3-5 cases against 677ca71 it is 103/104: the same lean-side `dbl-op4-0acc` difference as before.

Upstream 032604b (#238; insurance_module.so 29,352 B, d7bb33e1…, frozen-032604b) saturates I + F at u64::MAX in Deposit's and RequestWithdraw's NAV (lean satAdd64) and, from 2^64 on, prices the Deposit mint on half the amount over ceil((I + F) / 2). InsFull follows (`Ins.satP`, `InsFull.mintP`), and so does percolator-antt's model (`satAdd`, true NAV `tNav` for pricing, carried NAV `dNav`), with the bridges re-proved (`InsBridge.sat-ok`, `InsBridgeD.mint-ok`). The ops 0-5 build is 184,992 B, sha 92e2b3f84aa5c09c21179f168c186fe6e0d2b66c02cdb0d81c36c78571c44a7d. `tools/sbpf/cases/ins-cpi-032604b.json` (83 cases, the 032604b Core as callee) adds 9 saturation cases (`dep-sat*`, `var-req-sat*`; 7 of them fail on 677ca71): identical to 032604b 83/83. The 104 ops-3-5 cases: 103/104 (the lean-side `dbl-op4-0acc`).

All the ops 3-5 builds give the same results on the 104 cases (102/104 vs r16, 103/104 vs upstream ea503af, the same two lean-side differences). The ops 0-5 builds give the same results on the 73 CPI cases, against both Core builds. Re-run at 5326285.

## On the runtime's host (svm.sBPF.Lift, RtLift, InsRt)

compile-ok is stated on a reference machine (host state `One`). `Lift.spec-u`/`run-u` show that a run of that machine that does not fault is, step for step, a run on a machine with any host state. This holds while the input permissions agree, and while the other host answers each syscall the same way or refuses it. `RtLift` instantiates this for antt-rt's `rtCfg`:
- the compute meter (Clock and log are refused when out of CU: the transaction aborts);
- the Clock sysvar (`rtHost-clock`);
- the region table kept in the host state (`regions-inOk`, under nx).

`runCode-cert` states the result on `svm.Runtime.Machine.runCode`. For all fuel past some N, the run ends with compile-ok's outcome (Prog's result and image, or its error code), or faulted. The fault comes from a syscall the runtime host refused where the reference answered; for log and Clock that happens only when compute units run out (`log-low`, `clk-low`). The statement does not yet record the cause, and `RtOut` does not yet carry the final host invariant. `InsRt.ins-runCode` covers insElf and `InsRt.insOpt-runCode` covers the shipped insOptElf. CPI (`invoke`) is the next step: the reference host refuses `sol_invoke`, so a lifted run never contains one.

## CPIs (invoke): the full InsuranceModule on the runtime's host (fd48a6e)

`CorrectI.runCode-I` holds for any Prog meeting `okI` (ops 0-2 make CPIs to Core, SPL Token, System): on `svm.Runtime.Machine.runCode`, for all fuel past some N, the compiled bytes end with the program's result (its accounts imaged, r0 = 0), with its error code, or faulted (the transaction aborts). `insFull-runCode` instantiates it for the whole module (the shipped `insFullElf`). Its `CallOkI` premise follows the program's own path: after `seq a b`, only for `a`'s result; at an `ite`, only the branch taken. So an instruction for ops 1-5 needs the premises of its own CPIs only. An InitPool instruction (op 0) needs `Keeps` for its System Allocate, and that is false whenever the allocation succeeds (the length changes). That case waits for the two-db `Rep` (see Open below). The chain:
- `CpiEnc.cpPre-ok`: the code before `sol_invoke_signed_c`. It makes Prog's invoke checks in order (metas, data, program account, seeds) and writes lean-svm's SolInstruction / SolAccountMeta / SolAccountInfo / data / seed slices into the frame below SLB, with r1..r5 the syscall's arguments.
- `CpiDec.dec-ok`: when antt-rt's `decodeC` succeeds on that memory, the request's program, metas, data and infos are the invoke's, with InfOk, PtrOk and one info per meta. The seeds are abstract.
- `CpiRun.cpi-step`: the syscall on `rtCfg` uses `RtLift.rtCpi-acc` (the host's stale account table), antt-rt's `rtCpi-cpiDb` / `rtCpi-image` / `cpiDb-invoke-ref`, and `cix-eq`. The host refuses, or the image of `svm.Cpi.invoke`'s result is left in memory.
- `CorrectI.cpI-ok`: induction over Prog. Invoke-free pieces are lifted from `cp-ok` (`leaf-ok`, via `Lift.spec-u`); `seq` / `ite` are composed (`seqI`, `iteI`); each invoke goes through `inv-ok`. `compile-ok-I` adds the prologue and epilogue; `runCode-I` puts the result on the machine.

Well-formedness, `okI`, checked by refl for insFull:
- no lamport write (`wlam`) between the last CPI (or the start) and a CPI, since the host's account table must agree with the program's;
- at most 8 metas, 64 data bytes and 8 seeds;
- data fields and value seeds are locals or literals.

Premises, at the accounts the program actually reaches (path-sensitive `CallOkI`):
- `CallRef`: the registry runner refines `X.callee` on its accounts;
- `CallOkI`, at each invoke: the callee's `okAll` / `restrict`, i.e. `svm.Cpi.invoke`'s boundary;
- `CallOkI`, at each invoke: `Keeps`, stated on `svm.Cpi.invoke`'s result. The callee keeps the lengths and executable flags of what it got writable and leaves the instruction's other accounts alone.

Discharged for Deposit and Withdraw (op bytes 1 and 2). `InsCpi.insFull-callOk-dep` / `insFull-callOk-wd` reduce the whole module's `CallOkI` to the one Core CPI (`DepCall` / `WdCall`). percolator-antt `src/Bin/InsCall.antt` proves those from the callee models:
- `credit-shape` / `debit-shape`: Core 8/24 (TransferChecked, then the adds) and 9/25 (the subtractions, then the vault-PDA-signed TransferChecked) change only data bytes, of accounts passed writable that the caller does not own (`svm.Shape.BL` / `FPW`);
- `pool-call`: `CallAt`, given that account 9 is Core (client-checkable) and the callee is the world's (`perc.Global.world` runs the module with exactly `coreCallee I P I.ins ix.signers`);
- `pool-runCode`: the shipped bytes on a Deposit / Withdraw instruction, with no premise left on the callees.

Non-vacuity: `deposit-reach` takes a funded Deposit of 2000 (pool, receipt, Core market / Dex, SPL accounts). `dep-reach` computes the Prog result by refl, and in it the CPI moved the tokens (vault 100 → 2100, source 5000 → 3000: `dep-moved`). The bytes either fault or halt with r0 = 0 and exactly that state imaged. `credit-witness` puts `credit-shape` on the NonVacuity fixture's successful credit. `withdraw-reach` does the same for a funded Withdraw: 1000 of 2100 shares; the pool is the market's insurance authority and a PDA of the module. The pool-signed Core payout moves 1000 tokens (`wd-moved`). It holds for any hash `S` of the runtime's PDA derivation. In the Prog model, PDA-ness is the world's classification (`P.isPda` / `pdaOf`), so no concrete SHA is needed.

Open:
- the fault branch. It covers the CU budget and every host refusal (PDA derivation under `S`, privilege checks, `syncOut`), so removing it needs a CU bound plus a host-accepts lemma;
- InitPool. Its System Allocate / Assign grow the pool and change its owner, then the program writes into it. The host keeps db0's layout (`ImgOk ix db0`, `regions ix db0 live`), so this needs a two-db `Rep` (layout from `X.db0`, contents and headers from the current db) and a stateful region table in the reference machine. It does not work as a re-base on the post-CPI db, because `image ix db'` shifts every later slot;
- the bridge from `insFull` to percolator-antt's InitPool model (Deposit: `deposit-bytes-world`, Withdraw: `withdraw-bytes-world`, below).

## No abort (strict mode): ops 3-5 halt (CorrectS)

`CorrectS.compile-ok-S`: on antt-rt's machine (unmetered), a program meeting `okS` with at least `costP p` compute units HALTS within `stepsS X p` steps, with the program's result (accounts imaged, r0 = 0) or its error code, aborting only where the program errs (strict: the fault side is `FR`). `Meter.runCodeM-S` carries it to the metered machine (below).

`Meter.ins345-bytesM` instantiates it (metered, below) for the shipped module: any instruction whose op byte is past 2 (CloseReceipt, RequestWithdraw, CancelWithdraw, or a rejected op) with `KIns X` CU halts (`insFull-cost` = 30,100: InitPool's three CPIs and its event, the largest path).

Non-vacuity: `Meter.close-witnessM` is a concrete CloseReceipt whose Prog run succeeds by refl (receipt tombstoned, lamports to the owner). With 49,636 CU the bytes halt with r0 = 0 and exactly that state imaged.

How:
- `CorrectI` is indexed by a strict flag `sm`: the fault disjunct is `RR sm` (One, or ⊥), and the budget `K` (Pre K ≤ cu, Post K − costP p ≤ cu) is tracked;
- syscall-free pieces are lifted from `RtLift.refCfgZ`, a reference machine whose host refuses every syscall, so `HQ` is vacuous with R = ⊥ and the runtime's run is the reference's exactly (`leafS`);
- clock and log5 use the runtime host's own answer given 140 / 100 CU (`clkS`, `logS`, over `CorrectP.clk-pre` / `clk-post` / `log-pre`);
- these chains run on the unmetered machine (rtCfg); the metered statements follow by simulation (`MeterSim`, below).

Deposit (op 1), strict: `Meter.deposit-bytesM`, instantiated for the world in percolator-antt as `Bin.InsCall.deposit-runCode-S`. With `KIns X` CU, the bytes halt with the handlers' result or their error, and abort only where the handlers err (a callee error: the strict fault side is `FR`, "faulted ⇒ Prog errs").

Pieces:
- `CpiDec.decode-fwd`: decodeC accepts the frame cpPre writes;
- `CpiRun.cpi-stepS`: with the host's stages passing, the CPI is never refused;
- `CorrectS.sys-okS` / `invS` (`AccS`);
- `acc-of` / `acc-db0`: the stages from start facts.

The extra premises are client / runtime facts: the transaction holds the CPI's accounts, the instruction grants its privileges, Core is not re-entered, depth < 5, and the accounts are short enough for the CPI's charges plus the callee's CU bound B (`CUB X B`; stage charges + B ≤ CPI_COST = 10,000). `deposit-reachS` discharges them all for the funded Deposit at top level, and the bytes halt with r0 = 0 and exactly the CPI-moved state.

Withdraw (op 2), strict: `Meter.withdraw-bytesM` (seeds, frame and PDA tie: see the bridges section below).

Status, ops 1-5 (Deposit, Withdraw, Close, Request, Cancel: every LP-fund op, the exit included): on the metered machine with `KIns X` = 49,582 + 27 per account CU the shipped bytes HALT with exactly what `perc.Global.world` runs for the module, or its error, aborting only where the world errs (`deposit-bytes-world`, `withdraw-bytes-world`, `ins345-bytes-world`).

Open: InitPool (two-db Rep).

## The instruction meter (RUNTIME.md D15)

`Machine.rtCfgM` is rtCfg with Agave's instruction meter: `Isa.step` charges `CfgH.tick` before each instruction, 1 CU on `HS.cu` (the meter the syscalls and the CPI charge); a spent meter faults, which `endM` reports as ProgramFailedToComplete. `runCodeM` runs it. `tools/sbpf/meter-check` evaluates it (`Meter.meterClose`) against LiteSVM on close-ok: 1192 CU in both (1092 instructions + the event's 100); at 1191 / 1092 both fail ProgramFailedToComplete / ComputationalBudgetExceeded.

THE BUDGET STATEMENT, `Meter.runCodeM-S`: with costP p + stepsS X p CU on the metered machine, the bytes halt with the program's result or its error code, aborting only where the program errs. For the shipped module (`insFull-M`, ops: `ins345-bytesM`, `deposit-bytesM`, `withdraw-bytesM`): `KIns X = 49,582 + 27 · nAccs` (30,100 + insnP insFull 19,468 + the prologue 12 + 27 · nAccs + the epilogue 2; `insnP-insFull`, `stepsS-ins`).

The static count (`stepsS X p = prologueB (nAccs) + insnP p + 2`):
- `StepB.SpecB`: a Spec with at most b steps; `spec-bound`: a forward segment's Spec proved on the code truncated after it holds within its length (the truncation makes the witness the first exit); `specB-seq` / `specB-ite` (2 + max of the branches) / `specB-one`;
- `CorrectP.cp-okB`: every well-formed statement within `insnP p` (leaves and expressions forward: `fwd-cv`, `fwd-leaf`; a loop n·(body + 6) + 3); `cp-okH` is its corollary;
- the strict chain (`CorrectS.cpS-ok`) carries it: leaves through `Lift.spec-uB` (the runtime's run is as long as the reference's), clock / log5 by truncation, invoke as the forward pre-part (`fwd-pre`) + the syscall; `Prologue.prologue-okB` (one round of 27 per account); `epi-ok` (+2).

The meter, by simulation (`MeterSim.simN`): the metered run is the unmetered one (`rtCfg`, where the chain is proved) with the meter d lower, or it faults where the unmetered run ends with less than its instruction count left (or faults itself). Premises: `HostLaw` (a syscall on a lower meter answers alike, the meter lowered alike, or refuses), proved for the runtime's host on Clock, sol_log_64_ and sol_invoke_signed_c (`rt-law`: only `charge` and the callee read the meter: `chg-law`, `cpiStep-law`, `cpi-law`), for code whose syscalls are those (`sysAll`, `insFull-sys` by refl); the callee premise `CallLaw` (`liftC-law`: the charging lift meets it). `compile-ok-S` exports the success path's meter (≥ cu − costP p), which rules out an early fault there.

The callee's CU: `CpiStep.liftC u callee` charges `u cix d` before running the callee (`Ctx.cuse`); `CorrectS.CUB X B` bounds it, and the CPI budget premise is stage charges + B ≤ CPI_COST, so costP is unchanged. The ops 1-2 witnesses (percolator-antt) charge 2000 CU for Core (cuse = 2000, B = 2000); the close witness takes no CPI.

## Shipped bytes = the world's run (bridges)

`perc.Bin.Ins.ins345-bytes-world`: on Close / Request / Cancel (op byte ≥ 3), with `KIns X` CU on the metered machine, the shipped bytes halt with exactly what `perc.Global.world` runs for the module. The chain:
- `InsS.insFull-is-ins`: the shipped module's Prog is the pilot `insProg` on op > 2;
- `InsBridge.ins-bridge`: `insProg` = `insModel` (InsSpec);
- `Bin.Ins.world-ins345`: the world's run of the module = `insModel` on op ≥ 3;
- `Meter.ins345-bytesM`.

`perc.Bin.InsCall.deposit-bytes-world`: on Deposit (op byte 1), under `deposit-runCode-S`'s premises, the shipped bytes halt with exactly what the world runs for the module (its Deposit, with the CPI to the world's Core) or its error, and abort only where the world errs. The chain:
- `InsBridgeD.deposit-bridge`: `depositL` from any locals with 1 / 13 zero = `InsSpec.deposit e.callee` (`InsBridgeD.insFull-deposit`: through the dispatcher). It is composed from parts `dep-p1` .. `dep-p6` and `dep-inv`, each a statement range proved equal to the model's requires (`gK cs r`, r behind the requires cs) in CPS form; every require is checked in the model's order, the effects are the model's (`checks-split`, `E5` / `E6`, `e5-rd`), and the CPI instruction is the model's `coreIx` (`cpi-dep`). Premises: program-owned accounts are not executable, keys < 2^256 (both in `WfX` / `NX`);
- `Meter.deposit-bytesM`: the metered strict run transported to `InsSpec.deposit X.callee` (`OutG`, `out-to`);
- `Bin.Ins.world-ins1` + `deposit-same`: the world's run of the module on op 1 is that Deposit with `X.callee` = the world's Core callee.

Witness: `Bin.InsCall.deposit-world-witness`, where the world's run succeeds with `gDp` and the bytes meet every premise.

`perc.Bin.InsCall.withdraw-bytes-world`: on Withdraw (op byte 2), when the bytes halt it is with exactly what the world runs for the module (its Withdraw: the burn, the queue consume, the pool-signed payout CPI to the world's Core) or its error. Chain: `InsBridgeW.withdraw-bridge` / `insFull-withdraw` (parts `wd-p1` .. `wd-p5`, `wd-inv`: the 677ca71 check order, the effects, all four seed variants of the CPI give the model's `withdrawCpi`), `InsS.out-toI`, `Bin.Ins.world-ins2` + `withdraw-same`. It is strict: the bytes halt without abort (`Meter.withdraw-bytesM`). The pieces:
- the strict invoke chain takes signer seeds (`CpiSeeds.decode-fwd`: the runtime decodes the code's signer group and seed slices as `sgB`, the seeds' model bytes: a value's 8 bytes, an account's key, a data field; `cpi-stepS` / `sys-okS` / `invS` / `AccS` / `OkAt` take any seed list);
- `CorrectS.acc-sd`: with one seed list, the stages pass when its PDA under S is the signer the privileges allow;
- `WdStrict`: the statements before the payout never touch the pool's seed fields (bump 4, cooldown 8..16, delay 152..160: `keep-exec`, `wdPre-wOk`), and at the payout local 1 is the pool's kind and local 9 its delay (`wd-L1`, `wd-L9`), so the seed list the code signs with is the pool's own (`wdSdX`, `seedB-wd`); `withdrawP-okAt` / `insFull-okAt-wd` meet the premises at every invoke reached; `wd-acc` discharges the stages from start facts.

Premise (the PDA tie): `create S (wdSeedM ix db0 tag delay?) ix.prog ≡ some (key ix 0)`, i.e. the pool is the PDA of its own seeds under the runtime's hash S. The rest are client facts as for Deposit (transaction accounts, privileges with the pool as the PDA signer, no re-entry, sizes). Witness: `withdraw-world-witness`, for every S under which the fixture's pool is that PDA: the world's run succeeds with `gWp` and the bytes halt; `withdraw-pda-sat` gives such an S.

Open: InitPool.
