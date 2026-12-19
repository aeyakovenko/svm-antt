# svm.Runtime: the Agave runtime as mainnet runs it

Goal: keep the trusted statement "the svm-antt model behaves as Agave on mainnet" as small and as
well evidenced as possible. Each rule here is transcribed from the Agave source that LiteSVM
0.18.2 / 0.18.4 run (Agave crates 4.3.2), with the branch that the LIVE mainnet feature set selects. Where
it says "tested", the rule agrees with LiteSVM configured with that live feature set on the vectors
of `tools/difftest/`. That is evidence, not proof.

Snapshot (public RPC, `tools/difftest/fetch_features.py`, slot 483218323, node solana-core 4.5.1):
321 active features. Rent sysvar `lamports_per_byte = 2575`, exemption threshold 1.0
(rent-exempt minimum `(128 + len) * 2575`; `getMinimumBalanceForRentExemption(0) = 329600`). The
SPL Token program that mainnet runs is p-token (feature `replace_spl_token_with_p_token`,
`ptokFjwy…`, active; programdata `3gvYRK…`, deployed at slot 419472000). Its ELF differs from
LiteSVM's bundled copy, so the harness loads the deployed bytes.

## Gates that select the rules (all checked against the live list)

| gate (agave-feature-set 4.3.2) | id | live | effect modeled |
|---|---|---|---|
| `virtual_address_space_adjustments` (SIMD-0460) | `7VgiehxN…` | active | account data mapped to `data_len`; loads past it fault; stores grow changeable accounts (`Runtime.Mem`) |
| `account_data_direct_mapping` | `CR3dVN2Y…` | active | data writes are live in the account; deserialization only sets the length (`Runtime.Ixn`) |
| `syscall_parameter_address_restrictions` (SIMD-0459) | `EDGMC5kx…` | active | CPI: pre-sync after `prepare`, realloc bound checked at translation (model in `tools/difftest/model`) |
| `direct_account_pointers_in_program_input` (SIMD-0449) | `ptr9umik…` | active | input gets a trailing array of account pointers (divergence D3) |
| `raise_cpi_nesting_limit_to_8` (SIMD-0268) | `6TkHkRmP…` | **inactive** | stack depth 5: top level + 4 nested CPIs (`Runtime.Invoke.MAX_DEPTH`) |
| `relax_post_exec_min_balance_check` (SIMD-0392) | `BY4JhHLa…` | active | rent-state grandfathering (`Runtime.Tx.rentOk`) |
| `remaining_compute_units_syscall_enabled` | `5TuppMut…` | **inactive** | `sol_remaining_compute_units` does not exist on mainnet |
| `enable_sbpf_v{1,2,3}_deployment_and_execution` | `JE86…`, `F6UV…`, `5cC3…` | active | the difftest puppet is sBPF v3 |
| `replace_spl_token_with_p_token` | `ptokFjwy…` | active | token vectors run the deployed p-token |

63 live ids are unknown to agave-feature-set 4.3.2, so LiteSVM cannot reflect them:
* 59 were activated before slot 153M. We infer, without checking each one against an older
  feature-set crate, that Agave later removed their gates and made the behavior unconditional,
  so 4.3.2 already behaves as if they are on.
* 4 are newer and named in agave-feature-set 4.4.1. None touches the rules modeled here, so they
  are **untested**:
  * `loaderv3_programdata_size_floor` (`8whkDenE…`, slot 466128000)
  * `enforce_correct_proof_size` (`turbzzBJ…`, 476928000)
  * `remove_inactive_stakes` (`RMsTKfD6…`, 477360000)
  * `loader_v3_set_program_data_to_elf_length` (`EhisBfVt…`, 480384000)

When mainnet activates a gate that 4.3.2 does not know, this table and the harness have to move
to a newer LiteSVM.

## Modules and what is proved once

| module | rules (source) | proved |
|---|---|---|
| `Runtime.Err` | `InstructionError` codes. A builtin `ProgramError` variant is `k << 32`; a runtime-only variant `d` is `(64 + d) << 32`. | — |
| `Runtime.Ixn` | End-of-instruction deserialization (serialization.rs:612-698): per non-duplicate account, in order, `set_lamports`, then the 10 KiB growth limit against the length at serialization, then `set_data_length`, then `set_owner`. Then the `UnbalancedInstruction` check at pop (transaction.rs:461-493). Also the unguarded `BorrowedAccount` API that builtins call (instruction_accounts.rs:89-348). | For any sBPF instruction: read-only and unlisted accounts are unchanged (`post-readonly`). An account the program does not own keeps its data and owner and loses no lamports (`post-foreign`). The owner changes only if the program owned the account, got it writable and left its data zeroed (`post-assign`). Lamports are conserved over the instruction's accounts (`post-balance`). As a result `svm.Trace.Frame` (`post-frame`) and `svm.Trace.ForeignOk` (`post-foreignOk`) are derived for any non-registry program's instruction without CPIs. |
| `Runtime.Mem` | SIMD-0460 account-data accesses (serialization.rs:146-208, transaction.rs:518-610, vm.rs:386-447). An access straddling the end of the reserved space faults; one wholly past it is not account data (`OUTSIDE_DATA`: it lands in the writable serialized metadata, padding / rent epoch / next header, and does not fault on mainnet). | A store succeeds only into an account the program can change (`store-ok`). Stores keep the live view lawful (`storeAt-live`), which discharges `Ixn.LiveOf`. |
| `Runtime.System` | CreateAccount, Assign, Transfer, Allocate (system_processor.rs). | — (tested) |
| `Runtime.Tx` | A transaction's instructions run on uncommitted state. Then the rent-state rule over the message's writable accounts (LiteSVM lib.rs `check_accounts_rent`, utils/rent.rs, which follow Agave's svm rent_state.rs), then commit with deletion at 0 lamports. **One step removed:** transcribed from LiteSVM's copy, not from the Agave `svm` crate. | — (tested) |
| `Runtime.Budget` (tested: 7 CU pairs) | One CU meter per transaction (invoke_context.rs `ComputeMeter`); the limit is the requested value or 200000 per non-builtin and 3000 per builtin instruction, capped at 1.4M (compute_budget_instruction_details.rs); syscall costs (execution_budget.rs). | A sequence of charges succeeds exactly when their total fits the meter, and leaves the meter minus the total (`charges-ok`, `charges-fit`). This is the CU-bound interface for liveness. |
| `Runtime.Exec` | What ANY program can do in one instruction, as an inductive relation `Run`: store into data, invoke a callee after `syncIn` (cpi.rs `update_callee_account`: lamports, then length, then owner, with the CALLER's privileges), end with `postIx`. Header values, offsets and callees are all the program's choice. A builtin is any sequence of BorrowedAccount calls under its own id (`BRun`). `Chain n` covers nested CPIs among non-registry programs up to depth `n`; each callee is an sBPF `Run`, the modeled System program, or a `BRun`. The difftest puppet model uses this `syncIn`. | `svm.Trace.ForeignOk` is reflexive and transitive. Every step of a non-registry program keeps it: stores, the CPI sync, deserialization, the System program, and any builtin (`brun-fo`). **Every foreign segment keeps `ForeignOk`** (`run-foreignOk`, `chain-foreignOk`, `top-foreignOk`, `topB-foreignOk`). A foreign segment is a run of a non-registry program, CPIs into non-registry sBPF programs and builtins included. Trace's foreign-step hypothesis is thereby derived from the runtime rules for such segments; a CPI from a foreign program INTO a registry program is a registry step in `svm.Trace`. Scope limits: `Run.call` does not constrain the callee's instruction (the `Runtime.Invoke` checks are not used), so `Trace.Frame` is not derived by `Exec`; `Runtime.Frame` derives it over CPI chains. `SplSpec` is still assumed. The operational model itself is tested, not proved. |
| `Runtime.Sys` | R1: syscall semantics over an abstract memory `MemI M` (the sBPF machine's memory and the puppet's scratch are both instances) and a host state (CU meter, program id, return data, Clock, log). Covers clock (SIMD-0459 input-region and alignment checks), log_64, memcpy/memmove/memset/memcmp, set/get return data, sha256 (with the SAME `Pda.Sha.h` as PDAs), create/try_find program address. `sol_invoke_signed_c` is `Runtime.Invoke` plus `Runtime.Exec`; its decoding from memory is left to the machine. | — (tested: 27 vectors) |
| `Runtime.sBPFHost` | `Runtime.Sys` as the STATEFUL host of the machine (`CfgH RtH`, antt-sbf 2687e40): the machine's memory as a `MemI` (rodata, stack, heap, input through the CURRENT region table), dispatch by static syscall hash (murmur3-32: clock 3580583913, memcpy 1904002211, sha256 301243782, …). `RtH` = `Sys.HS` (tx CU meter, program id, return data, Clock, log) + the live input-region table (the machine's `inOk`, replaceable by a CPI that reallocs) + the CPI step (account semantics `CpiStep.cpiStep`; C-ABI decoding from `Mem` is the integration step). `rtCfg` builds the machine configuration. | `rtHost-clock`: with Clock `[slot,0,0,0,ts]`, ≥ 140 CU, r1 = the frame's scratch area and a full stack, the host's `sol_get_clock_sysvar` writes antt-sbf's `VCLK` at `SCRB`, returns 0 and charges 140. This is the content of `sBPF.CorrectP.HostOk`, for the stateful host. |
| `Runtime.Frame` | `FRun`: `Exec.Run` where each CPI carries the callee's instruction, with writable keys among the caller's. `Invoke.cpi-writable` gives that for every CPI that passes Agave's checks, and `CpiStep` builds the callee instruction with exactly those keys. `FChain n` covers nested CPIs; each callee is an sBPF `FRun` or any builtin (`BRun`). | **`svm.Trace.Frame` over CPI chains**: stores, the CPI pre-sync and every builtin step change only writable accounts (`store-frame`, `syncIn-frame`, `brun-frame`), and so does every run and chain (`frun-frame`, `fchain-frame`, `top-frame`). |
| `Runtime.CpiDecode` | `sol_invoke_signed_c`'s C structures read from memory over `MemI`: SolInstruction (40 B), metas (16 B; flag bytes above 1 → InvalidArgument), data, signer seeds (VmSlices; at most 16 signers), account infos (56 B; at most 255; the array must end below MM_INPUT), and the SIMD-0459 pointer test `ptrOk` (key/lamports/owner/data pointers = the serialized addresses; the data_len field below MM_INPUT). It feeds `CpiStep.cpiStep`. | — (untested until the machine integration) |
| `Runtime.CpiGlue` | `sol_invoke_signed_c` at machine level: the `RtH.cpi` hook decodes the C structures from `Mem` (`CpiDecode`) and builds the account view. The borrowed lamports and owner come from `RtH.acc`; data is live in the image at the serialization-time slot positions, and header values are read from the image. It runs `CpiStep.cpiStep` with the SIMD-0459 info pointer test, writes the callee-writable accounts' headers and data back into the image and changed info data_len fields into memory, and recomputes the region table (`regions`: slot positions from `db0`, data mapped to the current length). `rtFault` / `rtFaultCode` are Agave's access-violation handler and its error codes for the machine's fault hook. | — (tested: the rustc-built puppet ELF on `sBPF.Isa.run`, below) |
| `Runtime.CpiImage` | The CPI's write-back on the serialized input, and the two-sided host clause for compiled `invoke` (antt-sbf's `CpiOk`). Contents: block-list splicing (`putL-head`, `putL-shift`, `putL4`), the image around one slot (`image-form`), `image-cong`, `syncOut` with kept lengths (`syncOut-kept`, `syncOut-ok`), and `Stages`, which says the host-side stages before the call pass (CU charges, `cpiChecks`, info translation, stack push). | `back-image`: over `Serial.image ix db`, writing one account `a` back (owner, lamports, data_len, data at its slot) gives `image ix (upd db k a)`, provided `a` keeps its length and executable flag. `backAll-image` extends this to every written-back account. `rtCpi-image`: given input `image ix db`, a decoded request (one info per meta, pointers right, current lengths), and `cpiDb ≡ ok v` with lengths and executable flags kept on the writable metas, the host returns 0 with input `image ix v.live`, borrowed accounts `v.live`, and region table `regions ix db0 v.live`. `cpiDb-err` / `rtCpi-err`: given `Stages`, a callee that fails with `c` makes the host abort with `c`. `cpiDb-ok`: given `Stages`, a callee that succeeds with `post` and grows nothing past the allowance makes cpiDb succeed with `v.live ≡ post`. Together with `CpiStep.cpiDb-invoke`, the host's CPI matches `svm.Cpi.invoke` in both directions. `cpiDb-invoke-ref` is the same bridge for any callee runner (machine code, models) whose results refine a Db-level callee. |
| `Runtime.Splice` | Writing a byte list by splicing. | `putL-wr`: splicing the little-endian bytes of v is `Bytes.wr`, so the host writes long buffers linearly while the Clock write stays literally `wr` (`rtHost-clock`; `rtHost-log64` for antt-sbf's log clause). |
| `Runtime.Pda` | `create_program_address` and `try_find_program_address` (bumps 255 down to 1; 0 is never tried). | Unless SHA-256 collides on the two preimages, a PDA determines its program (`pda-prog`). |
| `Runtime.Invoke` | CPI checks (cpi.rs:773-891, invoke_context.rs:275-304 and 349-496). Signer seeds are derived with the caller's id. Pass 1: every meta must be a transaction account. Pass 2: in meta order, with duplicate flags OR-ed, the key must be a caller account and no writable or signer escalation is allowed. Then the program id must be a caller account. `push` checks reentrancy, then balance, then depth 5. | No privilege escalation (`cpi-writable`, `cpi-signer`). Reentrancy only as direct self-recursion; depth below 5 (`push-ok`). A CPI never signs for another program's PDA unless SHA-256 collides with one of this CPI's seed lists (`signPdas-foreign`). Every checked CPI satisfies `svm.Trace.sigOk` for a `World` that classifies this CPI's PDAs as the caller's (`cpi-sigOk`). |

`Runtime.CpiStep.cpiStep` is the whole account-level CPI. It runs the checks, translates the
account infos (first match by key; the INFO's data_len, SIMD-0459), syncs, pushes, runs the
callee and copies back. The copy-back rewrites the header length only when the callee's length
differs from the info's; the harness found that rule, and it was a model bug. The difftest
puppet calls `cpiStep`. Decoding the C-ABI structures from memory is the remaining piece. The
CPI pre-sync `syncIn` is in `src/Runtime/Exec.antt`, where it is proved over, and the
difftest puppet model calls it. The copy-back (`syncOut`, which only touches the caller's
header) and the translation check live in `tools/difftest/model/src/Puppet.antt`; both are tested
against LiteSVM. A CPI from a non-registry program into a REGISTRY program is not a `Chain` step:
`svm.Trace` treats it as a registry step between two foreign segments.

### Trust assumptions introduced (named, no `axiom`)

* `Pda.Sha`: SHA-256 is a parameter. Its one stated property is that its values are 256-bit
  numbers (`sha-inhabited` shows the record is inhabited).
* `Pda.NoCollision S a b`: a per-use hypothesis that the two concrete preimages do not collide.
  There is no global injectivity: an injective map into 256-bit numbers does not exist, and a
  field claiming one made earlier theorems vacuous (fixed in a30c954).
* `Invoke.Classified w me pdas`: per CPI, the `Trace.World` classifies the (finitely many) PDAs
  this CPI signs for as PDAs of the caller. An earlier global version (every derived key is
  classified, for every program id) was contradictory: `le 32` truncates program ids, so `p` and
  `p + 2^256` derive the same key. It made `cpi-sigOk` vacuous and was replaced.
* `signPdas-foreign` assumes `NoCollision` only between the other program's PDA preimage and the
  preimages of THIS CPI's signer seed lists (finitely many). Assuming it for all seed lists would
  be false of real SHA-256 by counting.

## Divergences between the svm-antt model and mainnet

A model that admits more behaviors than mainnet ("over-approximation") remains sound for safety
proofs. It is only too weak for liveness ("X can always…"). A model that admits fewer behaviors
is **unsound** for safety. An error-code-only divergence moves no success/failure verdict.

| # | where | model | mainnet (source / gate) | kind | proposal |
|---|---|---|---|---|---|
| D1 | `Account.rentExempt` | `(128+len)*6960` | `(128+len)*2575` (live Rent sysvar, threshold 1.0) | wrong constant (currently unused) | **fixed** in 055cf48 (live 2575) |
| D2 | `Serial.slotTail` | rent_epoch = 0 | `u64::MAX` (serialization.rs:571) | byte-level input differs; confirmed on LiteSVM (`difftest --probe-tail` reads 0xffff…ff) | write `le 8 (2^64-1)`; with antt-port + antt-sbf |
| D3 | `Serial.image` | ends with the program id | plus zero padding to 8-byte alignment and one u64 VM address per instruction account (SIMD-0449, `ptr9umik…`, serialization.rs:538-600) | input length and layout differ after the program id; confirmed (`--probe-tail`): entry i = MM_INPUT + offset of the SLOT of account i (its marker byte), a duplicate gets its first occurrence's slot, zero padding to 8 after the program id | extend `image`; with antt-port + antt-sbf |
| D4 | `Account.loads` | every load past data_len is `AccountDataTooSmall` | `InvalidRealloc` when the program can change the account (vm.rs:428-441; tested: `pup-load-past-writable`) | error code only | use `Runtime.Mem.load`; sent to antt-port |
| D5 | `Account.commit`, `Trace.Step` | no end-of-transaction rent check | `InsufficientFundsForRent` unless every writable account ends at 0 lamports, rent-exempt or grandfathered (SIMD-0392) | over-approximation: the model commits transactions mainnet rejects | liveness statements must use `Runtime.Tx.run`; for safety, nothing to do |
| D6 | `Account.Ix`, `Trace.Tx` | signer/writable sets per instruction | MESSAGE-level: an account writable or signing anywhere in the message is so in every instruction | sound, because the trace quantifies over all `Ix` (a mainnet instruction is representable) | a handler model must not rely on another instruction of the same transaction having fewer privileges |
| D7 | `Cpi.okChange` | a callee may change any writable account it does not own on the caller's side | the callee's own rules (`Runtime.Ixn` with the callee's id): no data/owner change to accounts it does not own | over-approximation | none needed; `Runtime.Ixn` gives the exact rule when wanted |
| D8 | `Cpi.invoke` | the caller's effects are applied before the CPI, with no check | pending header changes are synced with the CALLER's privileges (`ExternalAccountLamportSpend`, `ReadonlyLamportChange`, `ModifiedProgramId`…), then the lamport delta must be 0 (`UnbalancedInstruction` at push); tested: `cpi-pending-*` | over-approximation (fails on mainnet) | liveness only: handler models must balance lamports before a CPI |
| D9 | `Cpi.invoke` | no depth limit; one error code `CPI_VIOLATION` | 4 nested CPIs (`CallDepth`), distinct errors; tested: `cpi-depth-4/5`, `cpi-reentrancy` | over-approximation and error codes | none for safety |
| D10 | `Spl` | 5 error codes (frozen 9 vs 17; uninitialized dest Custom(9) vs `UninitializedAccount`; read-only source `InvalidAccountData` vs runtime `ReadonlyDataModified`; short data `InvalidInstructionData` vs Custom(12); two accounts vs `NotEnoughAccountKeys`) | p-token as deployed | error code only | **fixed** in 055cf48; all 16 token vectors agree |
| D11 | `Spl` | classic SPL Token | p-token (`ptokFjwy…` active) | tested equal on Transfer and TransferChecked | — |
| D12 | `sBPF.Load.changeable` | requires `not executable` | `can_data_be_changed` in 4.3.2 checks writable and owner only (instruction_accounts.rs:332-341) | harmless (executable accounts are never writable at message level) | cite or drop; sent to antt-sbf |
| D13 | `sBPF.Load`, `Runtime.sBPFHost` (syscall writes) | a store or syscall write past data_len faults (InvalidRealloc through the fault-code hook) | grows a changeable account to data_len + 10240 (transaction.rs:518-610); afterwards loads past data_len succeed | under-approximation, intentional: compiled code never stores past data_len | the 7 known `--machine` differences (`pup-grow-*`, `pup-store-past-reserved`, `pup-store-straddle-reserved`, `sca-memcpy-past-len-owned*`) |
| D14 | `sBPF.Isa` host (and `sBPF.Host.stdHost`, which also skips the 8-byte alignment check that Agave applies to the Clock pointer; tested: sc-clock-unaligned) | stateless `host : ℕ → (ℕ→ℕ) → Mem → SysRes`; `inOk` fixed per run | CPI, return data and CU need host state; a callee's realloc remaps the caller's region (cpi.rs:867-888) | blocks R1 | parameterize `Cfg`/`St`/`SysRes` by a host-state type (proposal to antt-sbf; arbitration requested) |
| D15 | the account-level model (`Runtime.Exec`, `svm.Cpi`) | no compute budget there | 1.4M CU per transaction; 200k default per non-builtin instruction; 1 CU per sBPF instruction; syscall costs (invoke 946, PDA 1500 per attempt, sha256 85 + …); `ComputationalBudgetExceeded`, or `ProgramFailedToComplete` for the instruction meter | over-approximation at the account level | FIXED on the machine: `Machine.rtCfgM` charges 1 CU per instruction on the syscalls' meter (`runCodeM`, `runOn`; LiteSVM agrees: `tools/sbpf/meter-check`); the budget theorem is `sBPF.Meter.runCodeM-S` (docs/sBPF.md) |
| D16 | `Account.Ix` | Clock slot only | Clock also has `unix_timestamp`, `epoch` and others (40 bytes; Percolator reads slot and ts) | missing input | `sBPF.Host.clockMem` takes ts; `Ix` should carry it |
| D17 | `Account`/`Trace` | no return data | one transaction-wide slot (program id, ≤1024 bytes), reset at the start of every instruction, CPI included | missing in the account model | `Runtime.Sys.HS` carries it; wiring with D14 |

## Not modeled in Runtime (the remaining gap)

* The 20 MiB per-transaction data-growth budget (`MaxAccountsDataAllocationsExceeded`); the
  64-instruction trace limit.
* CPI meta/data/info count limits (255 / 10240 / 255); `check_authorized_program` (loaders and
  precompiles cannot be invoked); account-info pointer checks (SIMD-0459 `InvalidPointer`).
* `Exec.BRun` (any builtin) has no CPI step (e.g. the upgradeable loader invoking System) and
  never changes `executable`; loaders are outside the modeled programs.
* `CpiStep` charges the CPI's CU (invoke 946, data/250 + 34·metas/250, 80·infos/250, each callee
  account's info data_len/250) on the transaction's one meter, which it threads through the
  callee. The model does not count sBPF instructions (that is the machine's step count), so it
  cannot predict ComputationalBudgetExceeded on its own, and no vector reaches it.
* The Rust CPI ABI (`sol_invoke_signed_rust`: StableInstruction, AccountInfo with RefCells) is
  not modeled; the checks of `Runtime.Invoke` are ABI-independent, and the difftest uses the C ABI.
* Fees and the fee payer; nonce accounts; address lookup tables; precompiles; sysvar accounts
  other than Clock and Rent; System instructions other than CreateAccount, Assign, Transfer and
  Allocate (`System.UNMODELED`).
* Grow-on-store: Agave grows a writable, program-owned account when a store (or a syscall's
  write) lands past data_len inside the 10 KiB reserve. The machine refuses that access and
  reports InvalidRealloc through the fault-code hook. This is stricter than Agave; compiled code
  never relies on it. Proved code goes through `sol_invoke_signed_c` as C ABI
  (`CpiDecode`, `CpiGlue`, `CpiImage`); return data across a CPI is reset at every instruction
  start, and the caller sees what the callee subtree set last (tested).

## Differential testing (tools/difftest) — tested, not proved

LiteSVM **0.18.4** (2026-12-10; still Agave crates 4.3.2). Its bundled mainnet list
(`LiteSVM::mainnet_feature_set`, 257 ids) equals the live list restricted to ids 4.3.2 knows,
except SIMD-0500 (`B8JJXCy5…`, disables DEPLOYING sBPF v0-v2; execution is unaffected), which is
live and not bundled. It includes the SIMD-0460 gates, direct mapping, SIMD-0449 and
`set_lamports_per_byte_to_2575` (`cargo run --release -- --compare-bundled` prints the
difference). The suite agrees in full under both the fetched live list (the default) and the
bundled list (`--bundled`). It runs with the live feature set installed before the builtins, the live Rent
sysvar, the deployed p-token ELF, and a scripted sBPF v3 "puppet" program. The model runs the same
transactions through `Runtime.Tx.run` (System, the puppet model, `svm.Spl`) and is evaluated
with `antt nf` at about 0.1-0.2 s per vector. The comparison covers outcome, failing instruction,
error code, the rent account, and each reported account's lamports, owner, length and data
checksum.

Latest run: **181 vectors. All 181 agree** (the 5 `svm.Spl` error codes of D10 were fixed by antt-port in 055cf48);
10 CU pairs agree.** A CU pair is two vectors that run the same sBPF instructions and differ
only in a size. LiteSVM's `compute_units_consumed` difference equals the model's syscall-charge
difference for memcpy (n/250), memset, memcmp, sha256 (len/2 per slice), set_return_data,
get_return_data ((n+32)/250), try_find_program_address (1500 per failed bump), and the CPI's own charges (`CpiStep`: instruction data/250, a passed account's info data_len/250). One more pair shows that a callee's syscall cost lands on the caller's total: the transaction has ONE meter, threaded through `CpiStep` and the callee. Absolute CU is
not compared, because the per-sBPF-instruction cost belongs to the machine.

| group | vectors | covers |
|---|---|---|
| System | 26 | signatures, rent, insufficient funds, data on `from`, foreign-owned `from`, read-only, self-transfer, short data, too few accounts, create (in use, unsigned, too big, below rent), assign, allocate, multi-instruction atomicity |
| deserialization and SIMD-0460 | 42 | balanced and unbalanced moves; spending from a foreign account vs crediting it; read-only lamports and data; stores (owned, read-only, foreign, past data_len, at the end of the reserved space, wholly past it into the serialized metadata, which does not fault); loads (in, past for read-only, foreign, writable, empty, past the reserved space); grow-on-store with and without setting data_len; 10 KiB limit (+10240 ok, +10241 not); shrink; owner change (zeroed, non-zero, zeroed in the same instruction, after shrink, read-only, foreign); custom error; duplicate accounts; rent (below minimum, grandfathered, lowered while rent-paying, closed, grown without rent) |
| CPI | 30 | System transfer from a signer and from a PDA; signer and writable escalation; duplicate metas with mixed flags; another program's PDA; on-curve seeds; pending foreign spend; pending unbalanced change, passed and unpassed; balanced pending moves; self-recursion; depth 4 vs 5; A→B→A; callee grow seen by the caller; callee growth past the caller's limit; callee store into a read-only account; callee writes the caller sees; pending owner change before a CPI; return data across a CPI (callee sets → caller gets; reset by an sBPF callee and by System; nested); account infos (missing info for a writable / read-only callee account → MissingAccount; info data_len grown, too big, shrunk, with a read-only callee) |
| syscalls (`Runtime.Sys` via the puppet's scratch buffer) | 27 | `sol_get_clock_sysvar` (bytes, misaligned pointer); memcpy (copy, overlap → fault, adjacent ok); memmove overlapping; memset (byte of c); memcmp (<, >, =, misaligned result); return data (set+get, short buffer, zero length, unset, > 1024, overwrite, overlapping outputs → CopyOverlapping); sha256 (two slices, no slices, too many, misaligned vals); create_program_address (ok, curve point → 1, 17 seeds, 33-byte seed); try_find_program_address (bump search, overlapping address/bump outputs → CopyOverlapping); log_64. CU consumption is not compared |
| syscalls on account data | 18 (+14 in CU pairs) | memcpy into owned / read-only / foreign data, past data_len (grow; with and without setting the length), from data, from past data_len (read-only → AccountDataTooSmall, writable → InvalidRealloc), overlapping inside one account; memmove inside an account; memset (owned, read-only); memcmp against data; return data from and into data; sha256 of a data slice and past data_len; a Clock pointer into the input region (SIMD-0459). This confirms that vm.rs maps a syscall's AccessViolation like a direct access |
| SPL Token | 16 | Transfer and TransferChecked: ok, all, insufficient, wrong owner, unsigned, self, mint mismatch, frozen, uninitialized, read-only source, short data, too few accounts, decimals, wrong mint |

Performance note: `antt nf` evaluates each vector in 0.1-1 s, including 10 KiB accounts. A
first version of `Runtime.Mem.store` encoded the stored bytes as one little-endian number and
wrote them back by repeated division, which is quadratic. A 10000-byte memmove then hit AnTT's
50M-step limit after 44 s. `store` now splices a byte list, and the theorems are unchanged.

Bugs found by the harness and fixed: the CPI copy-back rewrote the caller's header length
unconditionally, where Agave does so only when the callee's length differs from the account
info's data_len (cpi.rs 1235-1327); System's "too few accounts" is `MissingAccount`
(instruction.rs:109-118), not `NotEnoughAccountKeys`; `Runtime.Mem` reported an access wholly
past the reserved space as a fault, but on mainnet it reaches the serialized metadata that
follows and succeeds.

## Machine-level run (`--machine`)

With `--machine` the model runs the puppet's OWN ELF: the harness decodes the rustc-built sBPF v3
binary into `sBPF.Isa` instructions. It runs on antt-sbf's machine (`Isa.run`) with the stateful
host (`sBPFHost.rtCfg`) and the machine-level CPI (`CpiGlue.rtCpi`), from `Serial.image`, and ends
with the runtime's deserialization of the image. This tests the syscall host, the C-ABI decoder,
the CPI glue and the fault-code hook on real sBPF memory, and it also tests the machine on
compiler output (rustc's `callx` included). A vector takes about 5-15 s; nested runs (CPI depth 4-5)
take about 50 s and need `antt nf --memory-limit 48GiB`.

Result: 174 of 181 vectors and all 10 CU pairs agree. The other 7 are the known D13 class (no
grow-on-store). The runs found three glue bugs, all fixed:
* a callee's result was read back over the caller's non-instruction accounts (4942d02);
* a fault inside account data reported ProgramFailedToComplete instead of Agave's code (now the
  `faultCode` hook, rt-callx, merged 68f2052);
* a syscall's refused write (memcpy into a read-only or foreign account) did not use that code
  (`sBPFHost.rdV`/`wrV` now take the host's fault code).

## End-to-end InsuranceModule (`--fixtures`)

`--fixtures FILE [--program ELF]` runs antt-sbf's harness fixtures (`tools/sbpf/cases/*.json`).
Every program of a fixture (the InsuranceModule, and the Core it calls) is loaded into LiteSVM.
For the model, each program's ELF is decoded onto `sBPF.Isa` and registered in
`Runtime.Machine.runOn`. System and SPL Token run as models (`System.run`, `Spl.transfer` /
`transferChecked`). Deposit and Withdraw therefore run Ins -> Core -> SPL Token on the machine,
including PDA-signed CPIs. The model needs PDA hashes as a table, so `seed_hints` supplies
candidate signer seeds and keeps those whose address is a fixture account. The candidates are a
tag (`ins_pool`, `buf_pool`, `dvlt`, `pvlt`), an account key, up to two u64 words, and the
canonical bump. What is compared: status, error code, and every account's lamports, owner, length
and data checksum. Logs, events and CU are not compared; antt-sbf's harness compares those between
binaries.

Results (LiteSVM 0.18.4, live mainnet features). Each case runs the Ins ELF named below with the
Core ELF that its fixture names:

| fixtures | InsuranceModule ELF | Core ELF | agree | success paths |
|---|---|---|---|---|
| `ins-cpi-r16.json` (73) | lean r16 `frozen-85709e4/insurance_module.so` (6602dad3…) | `frozen-85709e4/percolator.so` (a79323f1…) | 73/73 | 24 |
| `ins-cpi-r16.json` (73) | AnTT `insFullElf` at c2eb333 (cc8ab93d…, docs/sBPF.md) | same | 73/73 | 24 |
| `ins-cpi-up.json` (73) | lean `frozen-5803a0d/insurance_module.so` (3a192ca5…) | `frozen-5803a0d/percolator.so` (642e7ef2…) | 73/73 | 24 |
| `ins-subset.json` (104, ops 3-5) | lean r16 | — | 104/104 | — |

The success paths are Deposit (Ins → Core → SPL Token, with the owner's signature forwarded),
Withdraw (Ins → Core signed by the pool PDA, then Core → SPL Token signed by the vault PDA),
InitPool (three System CPIs signed by the pool PDA), RequestWithdraw and CancelWithdraw. Each
Deposit or Withdraw vector takes about 50 s.


## Reproduce

```
cd tools/difftest
python3 -I fetch_features.py          # live features, Rent, deployed token ELF (public RPC, read-only)
(cd puppet && cargo build-sbf)
cargo run --release                   # exit 0 iff no unexpected difference
```
