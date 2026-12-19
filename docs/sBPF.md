# svm.sBPF: a verified compiler from a first-order handler language to sBPF v3

Status: M1–M4 done (the compiler is proved correct once, for every well-formed program); M5 (oracle-adapter
pilot) in progress.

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
| `src/sBPF/Words.antt` | M4: little-endian word splitting (32-byte values as four u64 words, xor/or zero test, Clock buffer) |
| `src/sBPF/Layout.antt` | M4: the serialized image and the loader's permission table at every address the code touches |
| `src/sBPF/Sim.antt` | M4: the simulation relation `Rep` (machine state ↔ Prog state) and its laws |
| `src/sBPF/Correct.antt` | M4: expressions (`cv-ok`) |
| `src/sBPF/CorrectP.antt` | M4: statements (`cp-ok`), incl. loops and writes |
| `src/sBPF/Prologue.antt` | M4: the account walk (`prologue-ok`) and **the theorem** `compile-ok` |
| `tools/sbpf/harness` | LiteSVM 0.18.2 runner: loads an ELF, runs one instruction from a JSON fixture, prints status / error / CU / post accounts |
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

LiteSVM 0.18.2 (Agave 4.3.2) fails to create a VM when `virtual_address_space_adjustments` is active
("Invalid memory region at index 4") — for every program, lean-svm's mainnet `oracle_adapter.so`
included — so the tests run on LiteSVM's mainnet feature set, where loads past data_len read the
realloc room's zeros. The SIMD-0460 fault rule of `sBPF.Load` is therefore modelled but not exercised by
this harness; compiled code never loads past data_len (it checks first), so the two modes agree on it.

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
  the runtime's commit from it is the model's commit (`Serial.commitB-image`);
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
| `sBPF.Load.inOk` | the loader's input-region permissions (SIMD-0460 rule) | modelled from Agave 4.x `serialization.rs`; conservative where Agave merges regions. LiteSVM 0.18.2 cannot run with `virtual_address_space_adjustments` (VM creation fails for every program), so this table is not exercised by the harness; compiled code never relies on a fault (it checks bounds and permissions first) |
| `HostOk` | `sol_get_clock_sysvar` writes the Clock (slot, …, unix_timestamp) at r1 | stated as a hypothesis; discharged for the model host (`stdHost-ok`); differential tests use it |
| `Serial.image` | Agave's serialized parameter layout (shared with the app proofs) | svm-antt; differential tests |
| `Elf` | instruction encoding and the ELF file (not inside the theorem: the theorem is over `List Insn`) | LiteSVM loads and runs every emitted ELF; differential tests |
| `Prog` semantics | the meaning of programs | it is the specification |

### Size (lines of AnTT)

| module | LOC | | module | LOC |
|---|---|---|---|---|
| Isa | 319 | | Hoare | 389 |
| Load | 57 | | Words | 137 |
| Prog | 168 | | Layout | 237 |
| Host | 37 | | Sim | 167 |
| Compile | 164 | | Correct | 1175 |
| Elf | 109 | | CorrectP | 1227 |
| IsaTest, Examples, Diff | 192 | | Prologue | 706 |

Whole repository `antt check --no-cache src`: about 4 s.

## Status

* M1 sBPF machine: done.
* M2 Prog + semantics: done (no CPI yet).
* M3 compiler, ELF, emit tool, LiteSVM harness, differential tests: done.
* M4 correctness: done (`compile-ok`), full one-time proof.
* M5 oracle-adapter pilot: in progress (needs CPI in Prog).
