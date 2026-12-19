# svm.sBPF.Core: percolator-lean's Core program in Prog

Goal: Percolator Core (`percolator.so`, percolator-lean `Percolator/Core/*.lean`) written in Prog. It must
compile through the proved compiler to bytes that behave like lean's Core binary: the same ABI, the same
order of checks, the same error codes, and no events (Core logs nothing since percolator-lean 06b4f17).
Later, bridge proofs to percolator-antt's Core model carry its theorems down to those bytes.

Style: the most straightforward Prog. Each handler is a list of `req`s and writes in the order of the Lean
source. Fragments are named after percolator-antt's model (`crHead`, `crDex`, `crVault`, `ciChecks`,
`dcChecks`, `dmpHead`, `sweepP`, ...), so the bridge can go element by element.

## Layout

| module | contents |
|---|---|
| `src/sBPF/Core/Common.antt` | error codes, layouts (`D_*` Dex, `M_*` Market, `F_*` Portfolio header, `G_*` leg), account-check fragments (`unpackP` = lean-svm `svm_accounts`, `ownedMagic`, `crDex`, `crVault`), checked adds and subs, `mulDiv` / `mulDivCeil` / `checkedMul` |
| `Core/Vault.antt` | ops 6 DepositCollateral, 8 DepositInsurance, 24 DepositBuffer (SPL TransferChecked CPI) |
| `Core/Life.antt` | ops 5 InitPortfolio, 14 StartWindDown, 16 ResolveMarket, 17 ClaimResolved, 19 CloseAccount, 22 SetPortfolioMatcher; `findLeg`, `freeLegIfEmpty`, `sweepP` |
| `Core/Oracle.antt` | op 4 UpdateOracle (`applySidePay`, `oraclePremium`) |
| `Core/Market.antt` | op 2 CreateMarket |
| `Core/Kernel.antt` | settlement kernels: `settleLeg` (settleAndRefreshLeg), `syncLeg`, firewall loss, write-off, winner realization with fronting, saturating mulDivs |
| `Core/Refresh.antt` | op 10 RefreshLeg (settle, and the bankrupt probe) |
| `Core/Fresh.antt` | freshness checks: `freshAgainst`, `freshLoop`, `requireIm`, `oracleFresh` (trailing-account search INTERIM, see below) |
| `Core/Clear.antt` | op 13 ClearDeadLeg (`closeSingleSide`) |
| `Core/Trade.antt` | trade kernels (tradeCore modes 0-3, tradeNetted) and op 11. Written and checked, but **not dispatched** (see Blockers) |
| `Core/Main.antt` | the dispatcher `core`, plain ELF `coreElf` |
| `Core/Measure.antt` | build targets `coreOptElf`, `coreShareElf` (shipped test build), sizes, per-handler `wfP` |
| `tools/sbpf/core/snap_core.rs` | snapshot generator over percolator-lean's svm-runner: the LEAN Core runs at the harness key sha256("program"), and every signer is name-seeded |
| `tools/sbpf/core/snap-*.json` | snapshots ("base": Dex, market with authorities, deposits, 2 funded portfolios; "traded": after a trade) from r16 (85709e4), bc2a0c6, 5803a0d (the last two are byte-identical builds) |
| `tools/sbpf/core/core-cases` | case builder: success paths, one case per check, double faults (check order) |
| `tools/sbpf/core/emit-core` | `emit` with a raised step limit and chunked byte lists (the printer's stack) |

Run:
```
tools/sbpf/core/emit-core src/sBPF/Core/Measure.antt coreShareElf core.so
tools/sbpf/core/core-cases tools/sbpf/core/snap-5803a0d.json cases.json
HARNESS=.../sbpf-harness tools/sbpf/abtest cases.json core.so .../frozen-5803a0d/percolator.so
```

## Status (against lean 5803a0d, LiteSVM 0.18.4, SIMD-0460)

| op | | cases | identical |
|---|---|---|---|
| 2 | CreateMarket | 48 | 48 |
| 4 | UpdateOracle | 52 | 52 |
| 5 | InitPortfolio | 14 | 14 |
| 6, 8, 24 | deposits | 108 | 108 |
| 10 | RefreshLeg | 43 | 43 |
| 13 | ClearDeadLeg | 21 | 21 |
| 14 | StartWindDown | 12 | 12 |
| 16 | ResolveMarket | 22 | 22 |
| 17 | ClaimResolved | 22 | 22 |
| 19 | CloseAccount | 24 | 22 |
| 22 | SetPortfolioMatcher | 10 | 10 |
| dispatch | | 8 | 8 |

383 cases, 381 identical in status, error code, post-accounts and logs. The 2 differences are CloseAccount on
an account with fewer than 4 data bytes. Lean reads the magic past data_len and faults (InvalidRealloc, all
CU), while Prog fails AccountDataTooSmall. Neither changes any state.

Not yet: 7 WithdrawCollateral, 9 WithdrawInsurance, 25 WithdrawBuffer, 21 ClaimReward, 12 Liquidate,
11 Trade (written), 23 TradeWithMatcher, 0 InitDex.

Builds (after op 13): plain `coreElf` is about 440+ KB and does NOT load: LiteSVM's verifier reports "jump out
of code", because the 16-bit jump range is exceeded. `coreOptElf` (compileOpt) runs. `coreShareElf`
(compileShare: alias checks and mulDivF's body shared) is 230 KB. Lean's Core is 114 KB.

CU: the deposits, UpdateOracle and RefreshLeg run within about 2x of lean. The ops that zero accounts take
4-6K CU vs 1-1.2K (58-122 checked word writes). All are far under budget.

## Blockers (proposals sent to antt-sbf / antt-opt)

1. **Run-time account operands.** Prog names accounts by literal index. Three things need an account chosen
   at run time: the trailing-account market search (ops 7, 11, 12, 13), op 23's k markets and extraAcc, and
   tradeCore over two portfolio orientations. INTERIM in `Fresh`: a leg's market is searched only among the
   literal accounts `arr`. Without the trailing search, the result equals lean's exactly when no trailing
   account holds that market. The account table also stops at 64.
2. **Procedures.** Kernels are inlined at every use. Plain instruction counts:
   - settleAndRefreshLeg: 17.6K;
   - requirePortfolioIm: 9.9K;
   - tradeCore: 356K;
   - tradeNetted: 1.43M;
   - op 11: 1.79M (14 MB).

   Opt.Share shares a statement as an Outline block, but blocks do not nest. So a kernel shared as a block
   carries its own mulDivF copies: sharing requireIm makes a 49.5K-instruction block, and op 11 alone comes
   to about 1.25 MB. Proposal: Prog `call j` over a procedure table, compiled as Outline sites with
   nesting.
3. **Jump range** of the plain build (wfP limits each `ite` branch to 32K instructions).
4. **4-byte seed.** The vault PDA seeds are ["dvlt" (4 B), dex key, bump]. `sVal` is 8 bytes, so ops 7, 9,
   21, 25 and op 12's fee transfer can't be expressed.
5. Small items: `exe i` (op 23), `dup i`, and the unroll threshold. The fresh loop's 8 copies after `Unroll`
   double op 13's size.

`invoke` is not yet `wfP`, so the CPI ops (6, 8, 24 so far) are tested but not covered by compile-ok.
