// Generator of tools/sbpf/core/snap-*.json: appended to percolator-lean's svm-runner/src/boring_tests.rs
// (it uses the svm-runner builders), with `fn main` of svm-runner/src/main.rs replaced by
//   boring_tests::snap_core(&std::fs::read(args[1]).unwrap() /* percolator.so */, &args[2]);
// The LEAN Core runs at the harness's program key sha256("program"); every signer is a name-seeded key
// (sha256(name)), so tools/sbpf/harness can sign for it. Snapshots: "base" (Dex, one market with
// insurance / buffer / reward authorities, insurance and buffer deposits, two funded portfolios) and
// "traded" (after a trade between the two portfolios).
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

pub fn snap_core(elf: &[u8], out: &str) {
    let mut svm = mainnet_svm();
    let prog = seed_kp("program").pubkey();
    svm.add_program(prog, elf).expect("ELF load failed");
    let mut slot = 100u64;
    set_slot(&mut svm, slot);
    let payer = seed_kp("payer");
    let admin = seed_kp("admin");
    let oracle = seed_kp("oracle");
    let depositor = seed_kp("depositor");
    let t1 = seed_kp("trader1");
    let t2 = seed_kp("trader2");
    let ins_auth = seed_kp("insAuth");
    let buf_auth = seed_kp("bufAuth");
    let rew_rec = seed_kp("rewRec");
    for kp in [&payer, &admin, &oracle, &depositor, &t1, &t2, &ins_auth, &buf_auth, &rew_rec] {
        svm.airdrop(&kp.pubkey(), 10_000_000_000).unwrap();
    }
    let mint = seed_kp("mint").pubkey();
    svm.set_account(mint, Account { lamports: 10_000_000, data: make_spl_mint(6, 100_000_000_000_000, &admin.pubkey()),
        owner: TOKEN_PROGRAM_ID, executable: false, rent_epoch: 0 }).unwrap();
    let dex = seed_kp("dex").pubkey();
    create_prog_acc_at(&mut svm, dex, &prog, DEX_SIZE);
    let (vault, bump) = derive_dex_vault(&prog, &dex);
    send_ok(&mut svm, ix_init_dex(prog, dex, admin.pubkey(), mint, vault, TOKEN_PROGRAM_ID, SYSTEM_PROGRAM_ID, bump, 6, 0, SPL_TOKEN_RENT_MIN),
        &payer, &[&payer, &admin]);
    let mkt = seed_kp("mkt").pubkey();
    create_prog_acc_at(&mut svm, mkt, &prog, MKT_SIZE);
    send_ok(&mut svm,
        ix_create_market_full_buf(prog, dex, mkt, mint, oracle.pubkey(), admin.pubkey(),
            100 * POS_SCALE, 1000, 500, 100, 50, 74, 1_000_000 * POS_SCALE, 10, 50, 1,
            Some(rew_rec.pubkey()), 0, Some(5000), Some(ins_auth.pubkey()), Some(buf_auth.pubkey())),
        &payer, &[&payer, &admin]);
    let tok = |svm: &mut LiteSVM, name: &str, owner: &Address, amt: u64| {
        let a = seed_kp(name).pubkey();
        svm.set_account(a, Account { lamports: 10_000_000, data: make_spl_token_account(&mint, owner, amt),
            owner: TOKEN_PROGRAM_ID, executable: false, rent_epoch: 0 }).unwrap();
        a
    };
    let dep_tok = tok(&mut svm, "depTok", &depositor.pubkey(), 100_000 * POS_SCALE);
    let t1_tok = tok(&mut svm, "t1Tok", &t1.pubkey(), 100_000 * POS_SCALE);
    let t2_tok = tok(&mut svm, "t2Tok", &t2.pubkey(), 100_000 * POS_SCALE);
    let ins_tok = tok(&mut svm, "insTok", &ins_auth.pubkey(), 0);
    let buf_tok = tok(&mut svm, "bufTok", &buf_auth.pubkey(), 0);
    let rew_tok = tok(&mut svm, "rewTok", &rew_rec.pubkey(), 0);
    send_ok(&mut svm, ix_deposit_insurance(prog, dex, mkt, depositor.pubkey(), dep_tok, mint, vault, TOKEN_PROGRAM_ID, 1_000 * POS_SCALE),
        &payer, &[&payer, &depositor]);
    send_ok(&mut svm, ix_deposit_buffer(prog, dex, mkt, depositor.pubkey(), dep_tok, mint, vault, TOKEN_PROGRAM_ID, 500 * POS_SCALE),
        &payer, &[&payer, &depositor]);
    let pfl1 = seed_kp("pfl1").pubkey();
    let pfl2 = seed_kp("pfl2").pubkey();
    let pfl3 = seed_kp("pfl3").pubkey();
    for p in [pfl1, pfl2, pfl3] { create_prog_acc_at(&mut svm, p, &prog, 976); }
    send_ok(&mut svm, ix_init_portfolio(prog, dex, pfl1, t1.pubkey()), &payer, &[&payer, &t1]);
    send_ok(&mut svm, ix_init_portfolio(prog, dex, pfl2, t2.pubkey()), &payer, &[&payer, &t2]);
    send_ok(&mut svm, ix_deposit_collateral(prog, dex, pfl1, t1.pubkey(), t1_tok, mint, vault, TOKEN_PROGRAM_ID, 10_000 * POS_SCALE),
        &payer, &[&payer, &t1]);
    send_ok(&mut svm, ix_deposit_collateral(prog, dex, pfl2, t2.pubkey(), t2_tok, mint, vault, TOKEN_PROGRAM_ID, 10_000 * POS_SCALE),
        &payer, &[&payer, &t2]);
    let roles: Vec<(&str, Address)> = vec![("dex", dex), ("mkt", mkt), ("vault", vault), ("mint", mint), ("depTok", dep_tok),
        ("t1Tok", t1_tok), ("t2Tok", t2_tok), ("insTok", ins_tok), ("bufTok", buf_tok), ("rewTok", rew_tok),
        ("pfl1", pfl1), ("pfl2", pfl2), ("pfl3", pfl3), ("tokProg", TOKEN_PROGRAM_ID)];
    let base = dump(&svm, &roles);
    let base_slot = slot;
    slot += 5;
    set_slot(&mut svm, slot);
    send_ok(&mut svm, ix_trade(prog, dex, mkt, pfl1, t1.pubkey(), pfl2, t2.pubkey(), 0, 10 * POS_SCALE), &payer, &[&payer, &t1, &t2]);
    let traded = dump(&svm, &roles);
    std::fs::write(out, format!("{{\"bump\": {}, \"base_slot\": {}, \"traded_slot\": {}, \"base\": {}, \"traded\": {}}}\n",
        bump, base_slot, slot, base, traded)).unwrap();
}
