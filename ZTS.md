# ZTS log (Zeno Task Scheduler)

| date | task | first estimate | split | actual (time, LOC) | re-estimate / notes |
|---|---|---|---|---|---|
| 12-19 | move programs to percolator-antt (compiler-only split) | 2h, one batch (≤ 30 min per batch rule waived: mechanical) | none | ~1.5h; −950 decls svm / +950 perc; 13 modules + Core/* + 3 Opt pilots + split CorrectS / CorrectI / Meter; ELF insFull 92e2b3f8, ins f97775fd, insOpt 8814f660, oracle 92d5dea8 unchanged | coreElf nf hits ResourceLimit before and after (pre-existing) |
