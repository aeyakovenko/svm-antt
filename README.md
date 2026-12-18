# svm-antt

An experimental, **unaudited** model of the Solana runtime pieces that on-chain programs are
verified against, written in [AnTT](https://github.com/anthropics/rattle) (the proof checker of
Anthropic's Rattle, research preview). It is a port of the essentials of
[lean-svm](https://github.com/aeyakovenko/lean-svm) (`LeanSVM/Verify/World.lean`) and the home of
the generic lemmas that program proofs (see
[percolator-rattle](https://github.com/aeyakovenko/percolator-rattle)) reuse.

Work in progress (slice 1). See the end of this file for status.

## Check

The project mounts the AnTT standard library by relative path; lay the trees out as siblings:

```
build-tree/
  rattle-src/rattle/antt/   # AnTT checker + lib (antt/target/release/antt)
  svm-antt/                 # this repo
```

```
antt check --no-cache src   # exit 0: every declaration admitted, no holes, no axioms
```
