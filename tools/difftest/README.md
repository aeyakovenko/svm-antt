# difftest — LiteSVM (live mainnet features) vs the svm-antt runtime model

**Tested, not proved.** Agreement on these vectors is evidence that `svm.Runtime` (and the
`svm.Spl` handlers) behave as Agave does on mainnet; it is not a proof, and it says nothing about
inputs no vector exercises. Caveat: LiteSVM 0.18.4 runs Agave 4.3.2 while mainnet nodes run
4.5.x, so what is tested is "live feature set ∩ gates 4.3.2 knows"; docs/RUNTIME.md lists the
live gates 4.3.2 does not know (4 recent ones, none touching the modeled rules).

| piece | what it is |
|---|---|
| `fetch_features.py` | read-only, public RPC, no keys: every ACTIVE feature account of mainnet-beta (`getProgramAccounts` on the Feature program), the live Rent sysvar, and the deployed ELF of the SPL Token program (`mainnet-elf/`, not committed). Writes `mainnet-features.txt` (slot and node version in its header). |
| `puppet/` | a scripted sBPF v3 program (`cargo build-sbf`), deployed twice (for A→B→A): its instruction data is a list of raw operations on its serialized input — set lamports / owner / data_len, store or load at any data offset (also past data_len), CPI (`sol_invoke_signed_c`, nested scripts, signer seeds), fail with a code — with no deserialization library, so Agave's own checks decide each outcome. |
| `model/` | an AnTT project mounting `svm`: `Puppet.antt` interprets the same script bytes over `svm.Runtime.Mem`, models the CPI (`svm.Runtime.Invoke` checks, translation, the account sync before and after the callee) and ends with `svm.Runtime.Ixn.postIx`; `Report.antt` prints a result as numbers; `Vectors.antt` is GENERATED (SHA-256 and the curve test enter as a table the harness computes for the PDAs the vectors use). |
| `src/main.rs` | builds LiteSVM 0.18.4 with the live feature set installed BEFORE the builtins (`LiteSVM::new()` would use its own list), the live Rent sysvar, the mainnet token ELF and the puppet; runs every vector as a signed transaction; writes the same vectors as model terms; evaluates each with `antt nf`; compares outcome (success / failing instruction and `InstructionError` / `InsufficientFundsForRent` account) and every reported account's lamports, owner, data length and data checksum. |

Setup for any LiteSVM harness on this repo (shared with tools/sbpf):
`LiteSVM::default().with_feature_set(<live list from mainnet-features.txt>).with_builtins()
.with_lamports(..).with_sysvars().with_feature_accounts().with_default_programs()`, then
`set_sysvar(&<live Rent>)` and load mainnet-elf/token.so at the token id
(`new_svm` in src/main.rs). The features must be set BEFORE `with_builtins`.

```
python3 -I fetch_features.py              # refresh the live feature set, Rent, token ELF
cargo run --release -- --compare-bundled  # live list vs LiteSVM's bundled one
cargo run --release -- --bundled          # run on LiteSVM's bundled list instead
(cd puppet && cargo build-sbf)
cargo run --release                       # all vectors; --only NAME for a subset
```

Error codes are compared in the model's encoding (`svm.Runtime.Err`): `Custom(n)` is `n`, a
builtin `ProgramError` variant is `k << 32`, a runtime-only `InstructionError` with
discriminant `d` is `(64 + d) << 32`. Evaluation cost: about 0.1 s per vector (`antt nf`).

Scope: 169 vectors and 7 CU pairs (System, deserialization and SIMD-0460, CPI, syscalls
on stack and account data, SPL Token); see docs/RUNTIME.md. Known divergences, if any, are
listed in `src/main.rs` and reported as `known`; the exit status is 0 iff no other difference
appears.
