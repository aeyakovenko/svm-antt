# svm.Sbf: a verified compiler from a first-order handler language to sBPF v3

Status: work in progress (milestones M1–M5 below).

## Layout

| module | role |
|---|---|
| `src/Sbf/Isa.antt` | M1: the sBPF v3 machine (solana-sbpf 0.23 interpreter): ALU64/ALU32, lddw, loads/stores with region checks, jumps, jmp32, internal call/exit with frames, static syscalls through an abstract host |
| `src/Sbf/Load.antt` | the loader's input-region table over `svm.Serial.image` (SIMD-0460: account data mapped to data_len, realloc room unmapped) |
| `src/Sbf/IsaTest.antt` | M1 fixtures: hand-assembled programs run by `refl` |
| `src/Sbf/Prog.antt` | M2: the source language `Prog` (values `Val`, 32-byte refs `KRef`, statements) and its semantics `exec` / `runP` over `svm.Account.{Ix, Db}` |
| `src/Sbf/Host.antt` | the syscalls the compiler emits, as an `Isa` host (static-syscall hashes, `sol_get_clock_sysvar`) |
| `src/Sbf/Compile.antt` | M3: `compile : Prog → List Insn` (prologue that walks the serialized accounts into a table, then one block per construct) |
| `src/Sbf/Elf.antt` | M3: instruction encoding and the SIMD-0189 ELF file |
| `src/Sbf/Examples.antt` | example programs (`sinkProg` exercises every construct) |
| `src/Sbf/Diff.antt` | summaries for differential tests: `runP`, and the machine on the compiled code (`runM`) |
| `tools/sbf/harness` | LiteSVM 0.18.2 runner: loads an ELF, runs one instruction from a JSON fixture, prints status / error / CU / post accounts |
| `tools/sbf/emit` | `antt nf` a byte-list definition (e.g. `elf (compile p)`) into a `.so` |
| `tools/sbf/difftest` | runs each case of `tools/sbf/cases/*.json` on LiteSVM, on `runP`, and on `Isa.run` of the compiled code, and compares |

## Machine model (M1)

* sBPF v3 (`e_flags = 3`): SIMD-0178 static syscalls (`CALL_IMM src=0`, murmur3 hash), PC-relative
  internal calls (`CALL_IMM src=1`), SIMD-0189 strict ELF (rodata at 0, text at 2^32),
  SIMD-0377 jmp32; no PQR (V2 only), `lddw`, `neg`, `le` kept.
* Registers are native numbers below 2^64; arithmetic wraps; division and remainder by zero fault
  (DivideByZero); shifts take the amount mod 64 (mod 32 for ALU32); ALU32 add/sub/mul results are
  sign-extended, other ALU32 results zero-extended (v3 has no `explicit_sign_extension_of_results`).
* Memory: rodata at 0, stack at 2^33 (64 frames of 4096 bytes, no gaps; r10 = 2^33 + 4096 at entry,
  +4096 per call), heap at 3·2^32 (32 KiB), input at 2^34. An access must lie inside a region;
  input permissions come from `Sbf.Load.inOk`.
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

`tools/sbf/difftest tools/sbf/cases/sink.json` (23 cases: success paths, every error code, duplicate
accounts, readonly / foreign writes, computed offsets in and out of bounds, wrapping arithmetic,
division by zero, lamports, the clock): LiteSVM, `runP` and `Isa.run` agree on every case; the model's
step count equals LiteSVM's compute units except for syscall charges (the clock costs 140 more).

LiteSVM 0.18.2 (Agave 4.3.2) fails to create a VM when `virtual_address_space_adjustments` is active
("Invalid memory region at index 4") — for every program, lean-svm's mainnet `oracle_adapter.so`
included — so the tests run on LiteSVM's mainnet feature set, where loads past data_len read the
realloc room's zeros. The SIMD-0460 fault rule of `Sbf.Load` is therefore modelled but not exercised by
this harness; compiled code never loads past data_len (it checks first), so the two modes agree on it.
