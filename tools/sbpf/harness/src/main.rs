//! sbpf-harness: load an sBPF ELF into LiteSVM, run one instruction described by a JSON fixture,
//! and print the outcome (status, error, compute units, post accounts) as JSON.
//!
//! usage: sbpf-harness FIXTURE.json [PROGRAM.so]
//!
//! Fixture keys: `program` (path, relative to the fixture), `programs` (other programs to load:
//! [{name, path, key?}], e.g. a CPI callee; its key as for accounts), `features` ("mainnet" | "simd0460"),
//! `clock` {slot, unix_timestamp}, `accounts` [{name, owner, lamports, data (hex), executable,
//! signer, writable, key?}], `metas` (account names in instruction order, repeats allowed;
//! default: `accounts` in order), `data` (hex instruction data), `cu_limit`.
//! Keys: an account `name` maps to the keypair seeded by sha256(name); `key: "hex:<64 hex>"`
//! gives a raw key; `key: "pda:<prog name>:<seed hex>,<seed hex>,..."` a program address
//! (seeds are hex strings, or `@name` for that account's key). Owner `"$prog"` is the program
//! under test, `"system"` the System program, any other value an account name or `hex:`.
use {
    litesvm::LiteSVM,
    serde_json::{json, Value},
    sha2::{Digest, Sha256},
    solana_account::Account,
    solana_address::Address,
    solana_clock::Clock,
    solana_instruction::{account_meta::AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_message::Message,
    solana_signer::Signer,
    solana_transaction::Transaction,
    std::collections::HashMap,
    std::path::{Path, PathBuf},
};

fn seed_kp(name: &str) -> Keypair {
    let d: [u8; 32] = Sha256::digest(name.as_bytes()).into();
    Keypair::new_from_array(d)
}

fn hex_bytes(s: &str) -> Vec<u8> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("bad hex"))
        .collect()
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

struct Ctx {
    prog: Address,
    keys: HashMap<String, Address>,
}

impl Ctx {
    fn resolve(&self, s: &str) -> Address {
        if s == "$prog" {
            self.prog
        } else if s == "system" {
            Address::default()
        } else if let Some(h) = s.strip_prefix("hex:") {
            Address::new_from_array(hex_bytes(h).try_into().expect("32-byte key"))
        } else if let Some(k) = self.keys.get(s) {
            *k
        } else {
            seed_kp(s).pubkey()
        }
    }

    fn key_of(&self, name: &str, spec: Option<&str>) -> Address {
        match spec {
            None => seed_kp(name).pubkey(),
            Some(s) if s.starts_with("pda:") => {
                let rest = &s[4..];
                let (p, seeds) = rest.split_once(':').expect("pda:<prog>:<seeds>");
                let prog = self.resolve(p);
                let seeds: Vec<Vec<u8>> = seeds
                    .split(',')
                    .filter(|x| !x.is_empty())
                    .map(|x| match x.strip_prefix('@') {
                        Some(n) => self.resolve(n).to_bytes().to_vec(),
                        None => hex_bytes(x),
                    })
                    .collect();
                let refs: Vec<&[u8]> = seeds.iter().map(|v| v.as_slice()).collect();
                Address::create_program_address(&refs, &prog).expect("seeds give an on-curve point")
            }
            Some(s) => self.resolve(s),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fx_path = PathBuf::from(&args[1]);
    let fx: Value = serde_json::from_str(&std::fs::read_to_string(&fx_path).unwrap()).unwrap();
    let base = fx_path.parent().unwrap_or(Path::new("."));
    let so_path = match args.get(2) {
        Some(p) => PathBuf::from(p),
        None => base.join(fx["program"].as_str().expect("program")),
    };
    let elf = std::fs::read(&so_path).unwrap_or_else(|e| panic!("{}: {e}", so_path.display()));

    // "mainnet": LiteSVM's mainnet set; "vasa": + virtual_address_space_adjustments (SIMD-0460);
    // "simd0460": + account_data_direct_mapping too; "all": every feature.
    // The feature set must be chosen BEFORE the builtins: `with_builtins` builds the program-runtime
    // environments (VM config) from the feature set current at that point.
    let fs = match fx["features"].as_str() {
        Some("vasa") | Some("simd0460") => {
            let mut fs = LiteSVM::mainnet_feature_set();
            fs.activate(&agave_feature_set::virtual_address_space_adjustments::id(), 0);
            if fx["features"].as_str() == Some("simd0460") {
                fs.activate(&agave_feature_set::account_data_direct_mapping::id(), 0);
            }
            fs
        }
        Some("all") => agave_feature_set::FeatureSet::all_enabled(),
        _ => LiteSVM::mainnet_feature_set(),
    };
    let mut svm = LiteSVM::default()
        .with_feature_set(fs)
        .with_builtins()
        .with_lamports(1_000_000_000_000_000)
        .with_sysvars()
        .with_feature_accounts()
        .with_default_programs()
        .with_sigverify(true)
        .with_blockhash_check(true);
    if let Some(limit) = fx["cu_limit"].as_u64() {
        let mut cb = solana_compute_budget::compute_budget::ComputeBudget::new_with_defaults(false);
        cb.compute_unit_limit = limit;
        svm = svm.with_compute_budget(cb);
    }
    let prog = seed_kp("program").pubkey();
    let mut ctx = Ctx { prog, keys: HashMap::new() };
    svm.add_program(prog, &elf).expect("program load");

    if let Some(c) = fx.get("clock") {
        let mut clock: Clock = svm.get_sysvar();
        if let Some(s) = c["slot"].as_u64() {
            clock.slot = s;
            svm.warp_to_slot(s);
        }
        if let Some(t) = c["unix_timestamp"].as_i64() {
            clock.unix_timestamp = t;
        }
        svm.set_sysvar(&clock);
    }

    let accts = fx["accounts"].as_array().cloned().unwrap_or_default();
    // keys first (PDAs may name other accounts)
    for a in &accts {
        let name = a["name"].as_str().unwrap().to_string();
        let k = ctx.key_of(&name, a["key"].as_str());
        ctx.keys.insert(name, k);
    }
    // other programs (CPI callees), keyed like accounts
    for pr in fx["programs"].as_array().cloned().unwrap_or_default() {
        let name = pr["name"].as_str().expect("program name").to_string();
        let k = ctx.key_of(&name, pr["key"].as_str());
        ctx.keys.insert(name, k);
        let path = PathBuf::from(pr["path"].as_str().expect("program path"));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        svm.add_program(k, &bytes).expect("callee program load");
    }
    let mut signers: Vec<Keypair> = Vec::new();
    let mut flags: HashMap<String, (bool, bool)> = HashMap::new();
    for a in &accts {
        let name = a["name"].as_str().unwrap().to_string();
        let k = ctx.keys[&name];
        let signer = a["signer"].as_bool().unwrap_or(false);
        let writable = a["writable"].as_bool().unwrap_or(false);
        flags.insert(name.clone(), (signer, writable));
        if signer {
            signers.push(seed_kp(&name));
        }
        if a.get("lamports").is_some() || a.get("data").is_some() {
            let owner = ctx.resolve(a["owner"].as_str().unwrap_or("system"));
            svm.set_account(
                k,
                Account {
                    lamports: a["lamports"].as_u64().unwrap_or(1_000_000_000),
                    data: hex_bytes(a["data"].as_str().unwrap_or("")),
                    owner,
                    executable: a["executable"].as_bool().unwrap_or(false),
                    rent_epoch: 0,
                },
            )
            .unwrap();
        }
    }
    let metas: Vec<String> = match fx.get("metas") {
        Some(m) => m.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect(),
        None => accts.iter().map(|a| a["name"].as_str().unwrap().to_string()).collect(),
    };
    let ix = Instruction {
        program_id: prog,
        accounts: metas
            .iter()
            .map(|n| {
                let (s, w) = flags.get(n).copied().unwrap_or((false, false));
                let k = if n == "$prog" { prog } else { ctx.keys.get(n).copied().unwrap_or_else(|| ctx.resolve(n)) };
                if w { AccountMeta::new(k, s) } else { AccountMeta::new_readonly(k, s) }
            })
            .collect(),
        data: hex_bytes(fx["data"].as_str().unwrap_or("")),
    };
    let payer = seed_kp("payer");
    svm.airdrop(&payer.pubkey(), 100_000_000_000).unwrap();
    let mut all: Vec<&Keypair> = vec![&payer];
    all.extend(signers.iter());
    let tx = Transaction::new(&all, Message::new(&[ix], Some(&payer.pubkey())), svm.latest_blockhash());
    let res = svm.send_transaction(tx);
    let (status, err, meta) = match res {
        Ok(m) => ("ok", Value::Null, m),
        Err(f) => ("err", json!(format!("{:?}", f.err)), f.meta),
    };
    let mut post = serde_json::Map::new();
    for a in &accts {
        let name = a["name"].as_str().unwrap();
        if let Some(acc) = svm.get_account(&ctx.keys[name]) {
            post.insert(
                name.to_string(),
                json!({"lamports": acc.lamports, "owner": to_hex(acc.owner.as_ref()), "data": to_hex(&acc.data)}),
            );
        }
    }
    let out = json!({
        "status": status,
        "err": err,
        "cu": meta.compute_units_consumed,
        "logs": meta.logs,
        "return": to_hex(&meta.return_data.data),
        "accounts": post,
        "program_id": to_hex(prog.as_ref()),
        "keys": ctx.keys.iter().map(|(n, k)| (n.clone(), json!(to_hex(k.as_ref())))).collect::<serde_json::Map<_, _>>(),
        "clock": {"slot": svm.get_sysvar::<Clock>().slot, "unix_timestamp": svm.get_sysvar::<Clock>().unix_timestamp},
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
