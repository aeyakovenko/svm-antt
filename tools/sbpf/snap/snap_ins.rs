// Generator of tools/sbpf/snap/ins-{r16,up}.json: appended to percolator-lean's svm-runner/src/boring_tests.rs
// (it uses BoringEnv and the svm-runner builders), with `fn main` of svm-runner/src/main.rs replaced by
//   boring_tests::snap_ins(&read(args[1]) /* percolator.so */, &read(args[2]) /* insurance_module.so */, &args[3]);
// Run with the r16 binaries (frozen-85709e4) -> ins-r16.json and the upstream ea503af build -> ins-up.json.
// The snapshots are the accounts of a Core market with an InsuranceModule pool, created by the LEAN binaries,
// before ("fresh") and after ("deposited") a first deposit of 100; tools/sbpf/ins-cpi-cases builds the
// Deposit / Withdraw cases from them.
fn seed_kp(name: &str) -> Keypair {
    use sha2::{Digest, Sha256};
    let d: [u8; 32] = Sha256::digest(name.as_bytes()).into();
    Keypair::new_from_array(d)
}

fn hexs(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect() }

fn dump(svm: &LiteSVM, roles: &[(&str, Address)]) -> String {
    let mut parts = Vec::new();
    for (n, k) in roles {
        parts.push(match svm.get_account(k) {
            Some(a) => format!("\"{}\": {{\"key\": \"{}\", \"owner\": \"{}\", \"lamports\": {}, \"data\": \"{}\", \"executable\": {}}}",
                n, hexs(k.as_ref()), hexs(a.owner.as_ref()), a.lamports, hexs(&a.data), a.executable),
            None => format!("\"{}\": {{\"key\": \"{}\", \"absent\": true}}", n, hexs(k.as_ref())),
        });
    }
    format!("{{{}}}", parts.join(", "))
}

/// InsuranceModule Deposit / Withdraw fixtures: a market with a module pool, an LP with tokens and an
/// empty receipt (snapshot "fresh"), then after a first deposit of 100 (snapshot "deposited").
/// The module runs at the harness's program key (sha256("program")), the LP is sha256("owner"), the
/// receipt sha256("receipt"), so the sbpf harness can sign for them.
pub fn snap_ins(elf: &[u8], ins_mod_elf: &[u8], out: &str) {
    let mut e = BoringEnv::new(elf);
    let ins_prog = seed_kp("program").pubkey();
    e.svm.add_program(ins_prog, ins_mod_elf).expect("insurance_module ELF load failed");
    let lp = seed_kp("owner");
    e.svm.airdrop(&lp.pubkey(), 10_000_000_000).unwrap();
    let lp_tok = create_tok_acc(&mut e.svm, &e.mint, &lp.pubkey(), 1_000 * POS_SCALE);
    // markets whose insuranceAuth is a not-yet-created pool PDA (the InitPool cases), delay 0 and 100
    let funder = seed_kp("funder");
    e.svm.airdrop(&funder.pubkey(), 10_000_000_000).unwrap();
    let mut pre = Vec::new();
    for delay in [0u64, 100] {
        let mkt = create_prog_acc(&mut e.svm, &e.prog_id, MKT_SIZE);
        let (pool, bump) = derive_ins_pool_with_delay(&ins_prog, &mkt, 160, delay);
        send_ok(&mut e.svm,
            ix_create_market_full_ins(e.prog_id, e.dex, mkt, e.mint, e.oracle.pubkey(), e.admin.pubkey(),
                100 * POS_SCALE, 1000, 500, 100, 50, 74, 1_000_000 * POS_SCALE, 10, 50, 1, Some(e.admin.pubkey()), 0, None, Some(pool)),
            &e.payer, &[&e.payer, &e.admin]);
        pre.push(format!("\"pre{}\": {{\"bump\": {}, \"accounts\": {}}}", delay, bump,
            dump(&e.svm, &[("pool", pool), ("funder", funder.pubkey()), ("mkt", mkt), ("dex", e.dex), ("mint", e.mint), ("perc", e.prog_id)])));
    }
    // pool variants: (kind, delay) with a first deposit, and a RequestWithdraw when delay > 0
    let mut vars = Vec::new();
    for (kind, delay) in [(0u8, 100u64), (1u8, 0u64), (1u8, 100u64)] {
        let mkt = create_prog_acc(&mut e.svm, &e.prog_id, MKT_SIZE);
        let (vpool, vbump) = derive_pool_kind(&ins_prog, &mkt, 160, delay, kind);
        let cix = if kind == 0 {
            ix_create_market_full_ins(e.prog_id, e.dex, mkt, e.mint, e.oracle.pubkey(), e.admin.pubkey(),
                100 * POS_SCALE, 1000, 500, 100, 50, 74, 1_000_000 * POS_SCALE, 10, 50, 1, Some(e.admin.pubkey()), 0, None, Some(vpool))
        } else {
            ix_create_market_full_buf(e.prog_id, e.dex, mkt, e.mint, e.oracle.pubkey(), e.admin.pubkey(),
                100 * POS_SCALE, 1000, 500, 100, 50, 74, 1_000_000 * POS_SCALE, 10, 50, 1, Some(e.admin.pubkey()), 0, None, None, Some(vpool))
        };
        send_ok(&mut e.svm, cix, &e.payer, &[&e.payer, &e.admin]);
        send_ok(&mut e.svm, ix_ins_init_pool_kind(ins_prog, vpool, e.payer.pubkey(), mkt, e.dex, e.mint, e.prog_id, vbump, 160, 2_500_000, delay, kind),
            &e.payer, &[&e.payer]);
        let vrk = Keypair::new();
        create_prog_acc_at(&mut e.svm, vrk.pubkey(), &ins_prog, INS_REC_SIZE);
        send_ok(&mut e.svm,
            ix_ins_deposit_signed(ins_prog, vpool, vrk.pubkey(), lp.pubkey(), e.dex, mkt, lp_tok, e.mint, e.dex_vault, TOKEN_PROGRAM_ID, e.prog_id, 100 * POS_SCALE),
            &e.payer, &[&e.payer, &vrk, &lp]);
        let vroles = vec![("pool", vpool), ("receipt", vrk.pubkey()), ("owner", lp.pubkey()), ("dex", e.dex), ("mkt", mkt), ("srcTok", lp_tok),
            ("mint", e.mint), ("vault", e.dex_vault), ("tokProg", TOKEN_PROGRAM_ID), ("perc", e.prog_id)];
        let dep = dump(&e.svm, &vroles);
        let slot0: solana_clock::Clock = e.svm.get_sysvar();
        let mut req = String::from("null");
        if delay > 0 {
            send_ok(&mut e.svm, ix_ins_request_withdraw(ins_prog, vpool, vrk.pubkey(), lp.pubkey(), mkt, 3_000_000), &e.payer, &[&e.payer, &lp]);
            req = dump(&e.svm, &vroles);
        }
        vars.push(format!("\"var_k{}_d{}\": {{\"slot\": {}, \"deposited\": {}, \"requested\": {}}}", kind, delay, slot0.slot, dep, req));
    }
    let (btc, pool) = e.create_market_with_ins_module(ins_prog, 160, 100 * POS_SCALE, 10, 1000, 500, 100, 50, 400, None);
    let rk = seed_kp("receipt");
    create_prog_acc_at(&mut e.svm, rk.pubkey(), &ins_prog, INS_REC_SIZE);
    let roles = |r: Address| vec![("pool", pool), ("receipt", r), ("owner", lp.pubkey()), ("dex", e.dex), ("mkt", btc), ("srcTok", lp_tok),
        ("mint", e.mint), ("vault", e.dex_vault), ("tokProg", TOKEN_PROGRAM_ID), ("perc", e.prog_id)];
    let clock: solana_clock::Clock = e.svm.get_sysvar();
    let fresh = dump(&e.svm, &roles(rk.pubkey()));
    let pre_cu = send_ok(
        &mut e.svm,
        ix_ins_deposit_signed(ins_prog, pool, rk.pubkey(), lp.pubkey(), e.dex, btc, lp_tok, e.mint, e.dex_vault, TOKEN_PROGRAM_ID, e.prog_id, 100 * POS_SCALE),
        &e.payer, &[&e.payer, &rk, &lp],
    );
    let dep = dump(&e.svm, &roles(rk.pubkey()));
    let clock2: solana_clock::Clock = e.svm.get_sysvar();
    let j = format!("{{\"fresh\": {}, \"deposited\": {}, \"slot\": {}, \"slot2\": {}, \"deposit_cu\": {}, \"cooldown\": 160, \"kind\": 0, {}}}",
        fresh, dep, clock.slot, clock2.slot, pre_cu, pre.into_iter().chain(vars.into_iter()).collect::<Vec<_>>().join(", "));
    std::fs::write(out, j).unwrap();
    println!("snapshot written: {} (first deposit {} CU)", out, pre_cu);
}
