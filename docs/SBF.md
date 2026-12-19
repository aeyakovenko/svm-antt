# svm.Sbf: a verified compiler from a first-order handler language to sBPF v3

Status: work in progress (milestones M1–M5 below).

## Layout

| module | role |
|---|---|
| `src/Sbf/Isa.antt` | M1: the sBPF v3 machine (solana-sbpf 0.23 interpreter): ALU64/ALU32, lddw, loads/stores with region checks, jumps, jmp32, internal call/exit with frames, static syscalls through an abstract host |
| `src/Sbf/Load.antt` | the loader's input-region table over `svm.Serial.image` (SIMD-0460: account data mapped to data_len, realloc room unmapped) |
| `src/Sbf/IsaTest.antt` | M1 fixtures: hand-assembled programs run by `refl` |
| `tools/sbf/harness` | LiteSVM 0.18.2 runner: loads an ELF, runs one instruction from a JSON fixture, prints status / error / CU / post accounts |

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
