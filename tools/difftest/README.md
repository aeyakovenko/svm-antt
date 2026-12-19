# difftest — LiteSVM (live mainnet features) vs the svm-antt runtime model

**Tested, not proved.** Agreement on these vectors is evidence that `svm.Runtime` (and the
`svm.Spl` handlers) behave as Agave does on mainnet; it is not a proof, and it says nothing about
inputs no vector exercises.

| piece | what it is |
|---|---|
| `fetch_features.py` | read-only, public RPC, no keys: every ACTIVE feature account of mainnet-beta (`getProgramAccounts` on the Feature program), the live Rent sysvar, and the deployed ELF of the SPL Token program (`mainnet-elf/`, not committed). Writes `mainnet-features.txt` (slot and node version in its header). |
| `puppet/` | a scripted sBPF v3 program (`cargo build-sbf`): its instruction data is a list of raw operations on its serialized input — set lamports / owner / data_len, store or load at any data offset (also past data_len), fail with a code — with no deserialization library, so Agave's own checks decide each outcome. |
| `model/` | an AnTT project mounting `svm`: `Puppet.antt` interprets the same script bytes over `svm.Runtime.Mem` and ends with `svm.Runtime.Ixn.postIx`; `Report.antt` prints a result as numbers; `Vectors.antt` is GENERATED. |
| `src/main.rs` | builds LiteSVM 0.18.2 with the live feature set installed BEFORE the builtins (`LiteSVM::new()` would use its own list), the live Rent sysvar, the mainnet token ELF and the puppet; runs every vector as a signed transaction; writes the same vectors as model terms; evaluates each with `antt nf`; compares outcome (success / failing instruction and `InstructionError` / `InsufficientFundsForRent` account) and every reported account's lamports, owner, data length and data checksum. |

```
python3 -I fetch_features.py              # refresh the live feature set, Rent, token ELF
(cd puppet && cargo build-sbf)
cargo run --release                       # all vectors; --only NAME for a subset
```

Error codes are compared in the model's encoding (`svm.Runtime.Err`): `Custom(n)` is `n`, a
builtin `ProgramError` variant is `k << 32`, a runtime-only `InstructionError` with
discriminant `d` is `(64 + d) << 32`. Evaluation cost: about 0.1 s per vector (`antt nf`).

Scope of the vectors: System Transfer / CreateAccount / Assign / Allocate (signatures, rent,
readonly, foreign-owned, data, account counts, multi-instruction atomicity); the
deserialization rules (lamports, owner, data length, 10 KiB growth limit, balance check,
duplicates); SIMD-0460 loads and stores (past data_len, readonly, foreign, grow-on-store);
the end-of-transaction rent-state rule (SIMD-0392 grandfathering, deletion at 0 lamports);
SPL Token Transfer / TransferChecked against `svm.Spl`. Not yet: CPI (see docs/RUNTIME.md).
