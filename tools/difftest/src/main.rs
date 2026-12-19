//! Differential tests: the same transactions on LiteSVM 0.18.4 configured with the LIVE mainnet
//! feature set and Rent sysvar (fetch_features.py), and on the svm-antt runtime model evaluated by
//! AnTT (`antt nf`). TESTED, NOT PROVED: agreement on these vectors is evidence that
//! `svm.Runtime` matches Agave, not a proof.
//!
//! usage: difftest [--features FILE] [--antt PATH] [--only NAME]
//! Writes model/src/Vectors.antt, evaluates every vector with `antt nf`, compares, exits 1 on any
//! mismatch.

use {
    agave_feature_set::{FeatureSet, FEATURE_NAMES},
    litesvm::LiteSVM,
    solana_account::Account,
    solana_address::Address,
    solana_instruction::{account_meta::AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_message::Message,
    solana_signer::Signer,
    solana_transaction::{InstructionError, Transaction, TransactionError},
    std::{collections::BTreeSet, fmt::Write as _, path::PathBuf, process::Command, str::FromStr},
};

const PUPPET: Address = Address::new_from_array([7u8; 32]);
// a second copy of the puppet, for A→B→A reentrancy
const PUPPET2: Address = Address::new_from_array([8u8; 32]);
const SYSTEM: Address = Address::new_from_array([0u8; 32]);
const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const P61: u64 = (1u64 << 61) - 1;

// ---------------------------------------------------------------- environment

struct Live {
    features: FeatureSet,
    rent: solana_rent::Rent,
    lamports_per_byte: u64,
    header: Vec<String>,
}

fn load_live(path: &PathBuf) -> Live {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e} (run fetch_features.py)", path.display()));
    let mut features = FeatureSet::default();
    let (mut n, mut unknown) = (0, vec![]);
    let mut rent_hex = None;
    let mut header = vec![];
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("# rent-sysvar ") {
            rent_hex = Some(h.trim().to_string());
        }
        if line.starts_with('#') {
            header.push(line.to_string());
            continue;
        }
        let mut it = line.split_whitespace();
        let (Some(id), Some(slot)) = (it.next(), it.next()) else { continue };
        let id = Address::from_str(id).expect("feature id");
        if !FEATURE_NAMES.contains_key(&id) {
            unknown.push(id);
        }
        features.activate(&id, slot.parse().expect("slot"));
        n += 1;
    }
    let rent_hex = rent_hex.expect("no `# rent-sysvar` line");
    let b: Vec<u8> = (0..rent_hex.len()).step_by(2).map(|i| u8::from_str_radix(&rent_hex[i..i + 2], 16).unwrap()).collect();
    let lamports_per_byte = u64::from_le_bytes(b[0..8].try_into().unwrap());
    #[allow(deprecated)]
    let rent = solana_rent::Rent { lamports_per_byte, exemption_threshold: b[8..16].try_into().unwrap(), burn_percent: b[16] };
    eprintln!("live features: {n} active ({} unknown to agave-feature-set 4.3.2, so they cannot change LiteSVM's behavior)", unknown.len());
    for u in &unknown {
        eprintln!("  unknown to 4.3.2: {u}");
    }
    Live { features, rent, lamports_per_byte, header }
}

fn new_svm(live: &Live) -> LiteSVM {
    // install the live features BEFORE the builtins (LiteSVM::new() would bake in its own list)
    let fs = if std::env::args().any(|a| a == "--bundled") { LiteSVM::mainnet_feature_set() } else { live.features.clone() };
    let mut svm = LiteSVM::default()
        .with_feature_set(fs)
        .with_builtins()
        .with_lamports(1_000_000_000_000_000)
        .with_sysvars()
        .with_feature_accounts()
        .with_default_programs()
        .with_sigverify(true)
        .with_blockhash_check(true);
    svm.set_sysvar(&live.rent);
    let elf = std::fs::read(manifest().join("puppet/target/deploy/difftest_puppet.so")).expect("build the puppet: cd puppet && cargo build-sbf");
    svm.add_program(PUPPET, &elf).expect("add puppet");
    svm.add_program(PUPPET2, &elf).expect("add puppet 2");
    // the token program mainnet runs (p-token), not LiteSVM's bundled copy
    let token = std::fs::read(manifest().join("mainnet-elf/token.so")).expect("run fetch_features.py (mainnet-elf/token.so)");
    svm.add_program(Address::from_str(TOKEN).unwrap(), &token).expect("add mainnet token program");
    svm
}

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// ---------------------------------------------------------------- numbers

/// a key as the little-endian number of its 32 bytes, in decimal
fn key_num(a: &Address) -> String {
    le_decimal(a.as_ref())
}

fn le_decimal(bytes: &[u8]) -> String {
    let mut digits = vec![0u32]; // base 1e9, little-endian
    for &b in bytes.iter().rev() {
        let mut carry = b as u64;
        for d in digits.iter_mut() {
            let v = (*d as u64) * 256 + carry;
            *d = (v % 1_000_000_000) as u32;
            carry = v / 1_000_000_000;
        }
        while carry > 0 {
            digits.push((carry % 1_000_000_000) as u32);
            carry /= 1_000_000_000;
        }
    }
    let mut s = format!("{}", digits.last().unwrap());
    for d in digits.iter().rev().skip(1) {
        write!(s, "{d:09}").unwrap();
    }
    s
}

fn ck(data: &[u8]) -> u64 {
    data.iter().fold(0u64, |h, &b| ((h as u128 * 257 + b as u128 + 1) % P61 as u128) as u64)
}

/// InstructionError -> the model's result code (svm.Runtime.Err)
fn ie_code(e: &InstructionError) -> String {
    const ORDER: [&str; 55] = [
        "GenericError", "InvalidArgument", "InvalidInstructionData", "InvalidAccountData", "AccountDataTooSmall", "InsufficientFunds",
        "IncorrectProgramId", "MissingRequiredSignature", "AccountAlreadyInitialized", "UninitializedAccount", "UnbalancedInstruction",
        "ModifiedProgramId", "ExternalAccountLamportSpend", "ExternalAccountDataModified", "ReadonlyLamportChange", "ReadonlyDataModified",
        "DuplicateAccountIndex", "ExecutableModified", "RentEpochModified", "NotEnoughAccountKeys", "AccountDataSizeChanged",
        "AccountNotExecutable", "AccountBorrowFailed", "AccountBorrowOutstanding", "DuplicateAccountOutOfSync", "Custom", "InvalidError",
        "ExecutableDataModified", "ExecutableLamportChange", "ExecutableAccountNotRentExempt", "UnsupportedProgramId", "CallDepth",
        "MissingAccount", "ReentrancyNotAllowed", "MaxSeedLengthExceeded", "InvalidSeeds", "InvalidRealloc", "ComputationalBudgetExceeded",
        "PrivilegeEscalation", "ProgramEnvironmentSetupFailure", "ProgramFailedToComplete", "ProgramFailedToCompile", "Immutable",
        "IncorrectAuthority", "BorshIoError", "AccountNotRentExempt", "InvalidAccountOwner", "ArithmeticOverflow", "UnsupportedSysvar",
        "IllegalOwner", "MaxAccountsDataAllocationsExceeded", "MaxAccountsExceeded", "MaxInstructionTraceLengthExceeded",
        "BuiltinProgramsMustConsumeComputeUnits", "BailOut",
    ];
    if let InstructionError::Custom(n) = e {
        return n.to_string();
    }
    // a variant a program can return keeps its builtin ProgramError code (to_builtin!(k) = k << 32)
    let builtin: &[(&str, u64)] = &[
        ("InvalidArgument", 2), ("InvalidInstructionData", 3), ("InvalidAccountData", 4), ("AccountDataTooSmall", 5),
        ("InsufficientFunds", 6), ("IncorrectProgramId", 7), ("MissingRequiredSignature", 8), ("AccountAlreadyInitialized", 9),
        ("UninitializedAccount", 10), ("NotEnoughAccountKeys", 11), ("AccountBorrowFailed", 12), ("MaxSeedLengthExceeded", 13),
        ("InvalidSeeds", 14), ("BorshIoError", 15), ("AccountNotRentExempt", 16), ("UnsupportedSysvar", 17), ("IllegalOwner", 18),
        ("MaxAccountsDataAllocationsExceeded", 19), ("InvalidRealloc", 20), ("MaxInstructionTraceLengthExceeded", 21),
        ("BuiltinProgramsMustConsumeComputeUnits", 22), ("InvalidAccountOwner", 23), ("ArithmeticOverflow", 24), ("Immutable", 25),
        ("IncorrectAuthority", 26),
    ];
    let name = format!("{e:?}");
    let name = name.split(['(', ' ']).next().unwrap().to_string();
    if let Some((_, k)) = builtin.iter().find(|(n, _)| *n == name) {
        return ((*k as u128) << 32).to_string();
    }
    let d = ORDER.iter().position(|n| *n == name).unwrap_or_else(|| panic!("unknown InstructionError {name}"));
    (((64 + d) as u128) << 32).to_string()
}

// ---------------------------------------------------------------- vectors

struct Acc {
    key: Address,
    lamports: u64,
    owner: Address,
    data: Vec<u8>,
    executable: bool,
}

struct Vector {
    /// SHA-256 preimages the model may hash (sol_sha256), as a table like `pdas`
    hashes: Vec<Vec<u8>>,
    /// PDA derivations (seeds, program) the model may evaluate: their SHA-256 values and curve
    /// test come from the harness (sha2 + curve25519-dalek), as a table
    pdas: Vec<(Vec<Vec<u8>>, Address)>,
    name: String,
    accounts: Vec<Acc>,
    signers: Vec<Keypair>,
    ixs: Vec<Instruction>,
    report: Vec<Address>,
    /// extra sBPF programs (key, ELF): loaded into LiteSVM, decoded onto the machine for the model
    programs: Vec<(Address, PathBuf)>,
    /// Clock override (slot, unix_timestamp)
    clock: Option<(u64, i64)>,
}

/// the harness's default Clock (slot, epoch_start_timestamp, epoch, leader_schedule_epoch, unix_timestamp)
static CLOCK0: std::sync::OnceLock<[u64; 5]> = std::sync::OnceLock::new();

fn kp(seed: u8) -> Keypair {
    Keypair::new_from_array([seed; 32])
}

fn acc(key: Address, lamports: u64, owner: Address, data: Vec<u8>) -> Acc {
    Acc { key, lamports, owner, data, executable: false }
}

fn sys_ix(tag: u32, body: &[u8], metas: Vec<AccountMeta>) -> Instruction {
    let mut d = tag.to_le_bytes().to_vec();
    d.extend_from_slice(body);
    Instruction { program_id: SYSTEM, accounts: metas, data: d }
}

fn w(k: Address, signer: bool) -> AccountMeta {
    AccountMeta::new(k, signer)
}
fn r(k: Address, signer: bool) -> AccountMeta {
    AccountMeta::new_readonly(k, signer)
}

/// puppet script builder
#[derive(Default, Clone)]
struct Script(Vec<u8>);
impl Script {
    fn setlam(mut self, i: u8, v: u64) -> Self { self.0.push(1); self.0.push(i); self.0.extend(v.to_le_bytes()); self }
    fn store(mut self, i: u8, off: u32, n: u8, v: u64) -> Self { self.0.push(2); self.0.push(i); self.0.extend(off.to_le_bytes()); self.0.push(n); self.0.extend(v.to_le_bytes()); self }
    fn load(mut self, i: u8, off: u32, n: u8) -> Self { self.0.push(3); self.0.push(i); self.0.extend(off.to_le_bytes()); self.0.push(n); self }
    fn owner(mut self, i: u8, o: Address) -> Self { self.0.push(4); self.0.push(i); self.0.extend_from_slice(o.as_ref()); self }
    fn setlen(mut self, i: u8, v: u64) -> Self { self.0.push(5); self.0.push(i); self.0.extend(v.to_le_bytes()); self }
    fn fail(mut self, c: u32) -> Self { self.0.push(7); self.0.extend(c.to_le_bytes()); self }
    fn lds(mut self, i: u8, off: u32, n: u8, sc: u8) -> Self { self.0.extend([10, i]); self.0.extend(off.to_le_bytes()); self.0.extend([n, sc]); self }
    fn sts(mut self, i: u8, off: u32, n: u8, sc: u8) -> Self { self.0.extend([11, i]); self.0.extend(off.to_le_bytes()); self.0.extend([n, sc]); self }
    /// syscall `id`; `ptrs` bit k marks argument k+1 as a scratch offset
    fn sys(self, id: u8, ptrs: u8, args: [u64; 5]) -> Self { self.sysg(id, ptrs, 0, args) }
    /// `aptrs` bit k marks argument k+1 as an account-data pointer, encoded (index << 32) | offset
    fn sysg(mut self, id: u8, ptrs: u8, aptrs: u8, args: [u64; 5]) -> Self { self.0.extend([12, id, ptrs, aptrs]); for a in args { self.0.extend(a.to_le_bytes()); } self }
    fn aptr(mut self, sc: u8, i: u8, off: u32) -> Self { self.0.extend([15, sc, i]); self.0.extend(off.to_le_bytes()); self }
    fn ptr(mut self, s1: u8, s2: u8) -> Self { self.0.extend([13, s1, s2]); self }
    fn sets(mut self, sc: u8, b: &[u8]) -> Self { self.0.extend([14, sc, b.len() as u8]); self.0.extend_from_slice(b); self }
    /// a VmSlice {ptr, len} at scratch `at`, pointing at scratch `to`
    fn slice(self, at: u8, to: u8, len: u64) -> Self { self.ptr(at, to).sets(at + 8, &len.to_le_bytes()) }
    /// op 17: a CPI passing no info for the `skip` indexes and overriding info data_len
    fn cpi2(mut self, skip: &[u8], lens: &[(u8, u64)], p: u8, metas: &[(u8, u8)], data: &[u8], seeds: &[&[&[u8]]]) -> Self {
        self.0.push(17);
        self.0.push(skip.len() as u8);
        self.0.extend_from_slice(skip);
        self.0.push(lens.len() as u8);
        for (i, l) in lens { self.0.push(*i); self.0.extend(l.to_le_bytes()); }
        let body = Script::default().cpi(p, metas, data, seeds);
        self.0.extend_from_slice(&body.0[1..]);
        self
    }
    /// CPI into the program at instruction-account index `p`; metas (index, flags: 1 signer, 2 writable)
    fn cpi(mut self, p: u8, metas: &[(u8, u8)], data: &[u8], seeds: &[&[&[u8]]]) -> Self {
        self.0.push(6);
        self.0.push(p);
        self.0.push(metas.len() as u8);
        for (i, f) in metas {
            self.0.push(*i);
            self.0.push(*f);
        }
        self.0.extend((data.len() as u16).to_le_bytes());
        self.0.extend_from_slice(data);
        self.0.push(seeds.len() as u8);
        for signer in seeds {
            self.0.push(signer.len() as u8);
            for seed in *signer {
                self.0.push(seed.len() as u8);
                self.0.extend_from_slice(seed);
            }
        }
        self
    }
}

fn puppet_ix(s: Script, metas: Vec<AccountMeta>) -> Instruction {
    Instruction { program_id: PUPPET, accounts: metas, data: s.0 }
}

fn vectors(lpb: u64) -> Vec<Vector> {
    let min = |len: u64| (128 + len) * lpb;
    let sol = 1_000_000_000u64;
    let mut v = vec![];
    let a = kp(11);
    let b = kp(12);
    let (ak, bk) = (a.pubkey(), b.pubkey());
    let c = Address::new_from_array([0x33; 32]);
    let d = Address::new_from_array([0x44; 32]);
    let e = Address::new_from_array([0x55; 32]);
    let other = Address::new_from_array([0x66; 32]);

    // ---- System program
    let mk = |name: &str, accounts: Vec<Acc>, signers: Vec<Keypair>, ixs: Vec<Instruction>, report: Vec<Address>| Vector {
        name: name.into(), accounts, signers, ixs, report, pdas: vec![], hashes: vec![], programs: vec![], clock: None,
    };
    v.push(mk("sys-transfer-ok", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &sol.to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-below-rent", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &(min(0) - 1).to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-exact-rent", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &min(0).to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-insufficient", vec![acc(ak, sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &(2 * sol).to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-unsigned", vec![acc(ak, sol, SYSTEM, vec![]), acc(c, sol, SYSTEM, vec![])], vec![],
        vec![sys_ix(2, &10u64.to_le_bytes(), vec![w(c, false), w(ak, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-from-data", vec![acc(ak, sol, SYSTEM, vec![1, 2, 3])], vec![kp(11)],
        vec![sys_ix(2, &10u64.to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-from-foreign-owned", vec![acc(ak, sol, PUPPET, vec![])], vec![kp(11)],
        vec![sys_ix(2, &10u64.to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-to-readonly", vec![acc(ak, 10 * sol, SYSTEM, vec![]), acc(c, sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &10u64.to_le_bytes(), vec![w(ak, true), r(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-zero-readonly-from", vec![acc(ak, 10 * sol, SYSTEM, vec![]), acc(bk, sol, SYSTEM, vec![])], vec![kp(12)],
        vec![sys_ix(2, &0u64.to_le_bytes(), vec![r(bk, true), w(ak, false)])], vec![ak, bk]));
    v.push(mk("sys-transfer-self", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &sol.to_le_bytes(), vec![w(ak, true), w(ak, true)])], vec![ak]));
    v.push(mk("sys-transfer-short-data", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &[1, 2, 3], vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-transfer-one-account", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &1u64.to_le_bytes(), vec![w(ak, true)])], vec![ak]));
    let create = |lam: u64, space: u64, owner: Address| {
        let mut body = lam.to_le_bytes().to_vec();
        body.extend(space.to_le_bytes());
        body.extend_from_slice(owner.as_ref());
        body
    };
    v.push(mk("sys-create-ok", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11), kp(12)],
        vec![sys_ix(0, &create(min(100), 100, PUPPET), vec![w(ak, true), w(bk, true)])], vec![ak, bk]));
    v.push(mk("sys-create-below-rent", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11), kp(12)],
        vec![sys_ix(0, &create(min(100) - 1, 100, PUPPET), vec![w(ak, true), w(bk, true)])], vec![ak, bk]));
    v.push(mk("sys-create-in-use", vec![acc(ak, 10 * sol, SYSTEM, vec![]), acc(bk, 1, SYSTEM, vec![])], vec![kp(11), kp(12)],
        vec![sys_ix(0, &create(min(100), 100, PUPPET), vec![w(ak, true), w(bk, true)])], vec![ak, bk]));
    v.push(mk("sys-create-to-unsigned", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(0, &create(min(100), 100, PUPPET), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-create-too-big", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11), kp(12)],
        vec![sys_ix(0, &create(sol, 10 * 1024 * 1024 + 1, PUPPET), vec![w(ak, true), w(bk, true)])], vec![ak, bk]));
    v.push(mk("sys-assign-ok", vec![acc(bk, sol, SYSTEM, vec![])], vec![kp(12)],
        vec![sys_ix(1, PUPPET.as_ref(), vec![w(bk, true)])], vec![bk]));
    v.push(mk("sys-assign-unsigned", vec![acc(c, sol, SYSTEM, vec![])], vec![],
        vec![sys_ix(1, PUPPET.as_ref(), vec![w(c, false)])], vec![c]));
    v.push(mk("sys-assign-same-owner-unsigned", vec![acc(c, sol, SYSTEM, vec![])], vec![],
        vec![sys_ix(1, SYSTEM.as_ref(), vec![w(c, false)])], vec![c]));
    v.push(mk("sys-assign-foreign", vec![acc(bk, sol, PUPPET, vec![])], vec![kp(12)],
        vec![sys_ix(1, other.as_ref(), vec![w(bk, true)])], vec![bk]));
    v.push(mk("sys-allocate-ok", vec![acc(bk, sol, SYSTEM, vec![])], vec![kp(12)],
        vec![sys_ix(8, &64u64.to_le_bytes(), vec![w(bk, true)])], vec![bk]));
    v.push(mk("sys-allocate-readonly", vec![acc(bk, sol, SYSTEM, vec![])], vec![kp(12)],
        vec![sys_ix(8, &64u64.to_le_bytes(), vec![r(bk, true)])], vec![bk]));
    v.push(mk("sys-allocate-has-data", vec![acc(bk, sol, SYSTEM, vec![9])], vec![kp(12)],
        vec![sys_ix(8, &64u64.to_le_bytes(), vec![w(bk, true)])], vec![bk]));
    v.push(mk("sys-two-ix-second-fails", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &sol.to_le_bytes(), vec![w(ak, true), w(c, false)]), sys_ix(2, &(100 * sol).to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));
    v.push(mk("sys-two-ix-ok", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        vec![sys_ix(2, &sol.to_le_bytes(), vec![w(ak, true), w(c, false)]), sys_ix(2, &sol.to_le_bytes(), vec![w(ak, true), w(c, false)])], vec![ak, c]));

    // ---- puppet: the deserialization rules and SIMD-0460 accesses
    let p = |name: &str, accounts: Vec<Acc>, s: Script, metas: Vec<AccountMeta>, report: Vec<Address>| Vector {
        name: name.into(), accounts, signers: vec![], ixs: vec![puppet_ix(s, metas)], report, pdas: vec![], hashes: vec![], programs: vec![], clock: None,
    };
    let own = |k: Address, lam: u64, len: usize| acc(k, lam, PUPPET, vec![0xab; len]);
    let foreign = |k: Address, lam: u64, len: usize| acc(k, lam, other, vec![0xcd; len]);
    let both = vec![c, d];
    v.push(p("pup-noop", vec![own(c, sol, 10), own(d, sol, 10)], Script::default(), vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-move-lamports", vec![own(c, sol, 10), own(d, sol, 10)], Script::default().setlam(0, sol - 5000).setlam(1, sol + 5000),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-unbalanced", vec![own(c, sol, 10), own(d, sol, 10)], Script::default().setlam(0, sol + 1),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-spend-foreign", vec![foreign(c, sol, 10), own(d, sol, 10)], Script::default().setlam(0, sol - 7).setlam(1, sol + 7),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-credit-foreign", vec![foreign(c, sol, 10), own(d, sol, 10)], Script::default().setlam(0, sol + 7).setlam(1, sol - 7),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-readonly-lamports", vec![own(c, sol, 10), own(d, sol, 10)], Script::default().setlam(0, sol - 7).setlam(1, sol + 7),
        vec![r(c, false), w(d, false)], both.clone()));
    v.push(p("pup-store-owned", vec![own(c, sol, 16)], Script::default().store(0, 3, 4, 0x0102_0304), vec![w(c, false)], vec![c]));
    v.push(p("pup-store-readonly", vec![own(c, sol, 16)], Script::default().store(0, 3, 4, 0x0102_0304), vec![r(c, false)], vec![c]));
    v.push(p("pup-store-foreign", vec![foreign(c, sol, 16)], Script::default().store(0, 3, 4, 0x0102_0304), vec![w(c, false)], vec![c]));
    v.push(p("pup-store-foreign-past-len", vec![foreign(c, sol, 16)], Script::default().store(0, 20, 1, 1), vec![w(c, false)], vec![c]));
    v.push(p("pup-load-in-data", vec![own(c, sol, 16)], Script::default().load(0, 8, 8), vec![r(c, false)], vec![c]));
    v.push(p("pup-load-past-readonly", vec![own(c, sol, 16)], Script::default().load(0, 12, 8), vec![r(c, false)], vec![c]));
    v.push(p("pup-load-past-foreign", vec![foreign(c, sol, 16)], Script::default().load(0, 16, 1), vec![w(c, false)], vec![c]));
    v.push(p("pup-load-past-writable", vec![own(c, sol, 16)], Script::default().load(0, 12, 8), vec![w(c, false)], vec![c]));
    v.push(p("pup-load-empty-account", vec![], Script::default().load(0, 0, 1), vec![r(e, false)], vec![e]));
    v.push(p("pup-grow-store-no-len", vec![own(c, sol, 16)], Script::default().store(0, 100, 8, u64::MAX), vec![w(c, false)], vec![c]));
    v.push(p("pup-grow-store-then-load", vec![own(c, sol, 16)], Script::default().store(0, 100, 1, 9).load(0, 200, 8), vec![w(c, false)], vec![c]));
    v.push(p("pup-grow-store-setlen", vec![own(c, sol, 16)], Script::default().store(0, 100, 8, 0x1122_3344_5566_7788).setlen(0, 108),
        vec![w(c, false)], vec![c]));
    v.push(p("pup-setlen-grow-max", vec![own(c, sol, 16)], Script::default().setlen(0, 16 + 10240), vec![w(c, false)], vec![c]));
    v.push(p("pup-setlen-grow-too-much", vec![own(c, sol, 16)], Script::default().setlen(0, 16 + 10241), vec![w(c, false)], vec![c]));
    v.push(p("pup-setlen-shrink", vec![own(c, sol, 16)], Script::default().setlen(0, 5), vec![w(c, false)], vec![c]));
    v.push(p("pup-setlen-readonly", vec![own(c, sol, 16)], Script::default().setlen(0, 5), vec![r(c, false)], vec![c]));
    v.push(p("pup-setlen-foreign", vec![foreign(c, sol, 16)], Script::default().setlen(0, 5), vec![w(c, false)], vec![c]));
    v.push(p("pup-store-past-reserved", vec![own(c, sol, 16)], Script::default().store(0, 16 + 10240 - 4, 4, 1), vec![w(c, false)], vec![c]));
    v.push(p("pup-store-at-reserved-end", vec![own(c, sol, 16)], Script::default().store(0, 16 + 10240, 1, 1), vec![w(c, false)], vec![c]));
    v.push(p("pup-store-straddle-reserved", vec![own(c, sol, 16)], Script::default().store(0, 16 + 10240 - 2, 4, 1), vec![w(c, false)], vec![c]));
    v.push(p("pup-load-at-reserved-end", vec![own(c, sol, 16)], Script::default().load(0, 16 + 10240, 1), vec![w(c, false)], vec![c]));
    v.push(p("pup-load-readonly-at-reserved-end", vec![own(c, sol, 16)], Script::default().load(0, 16 + 10240, 8), vec![r(c, false)], vec![c]));
    v.push(p("pup-assign-zeroed", vec![acc(c, sol, PUPPET, vec![0; 8])], Script::default().owner(0, other), vec![w(c, false)], vec![c]));
    v.push(p("pup-assign-nonzero", vec![own(c, sol, 8)], Script::default().owner(0, other), vec![w(c, false)], vec![c]));
    v.push(p("pup-assign-after-zeroing", vec![own(c, sol, 8)], Script::default().store(0, 0, 8, 0).owner(0, other), vec![w(c, false)], vec![c]));
    v.push(p("pup-assign-after-shrink", vec![own(c, sol, 8)], Script::default().setlen(0, 0).owner(0, other), vec![w(c, false)], vec![c]));
    v.push(p("pup-assign-readonly", vec![acc(c, sol, PUPPET, vec![0; 8])], Script::default().owner(0, other), vec![r(c, false)], vec![c]));
    v.push(p("pup-assign-foreign", vec![acc(c, sol, other, vec![0; 8])], Script::default().owner(0, PUPPET), vec![w(c, false)], vec![c]));
    v.push(p("pup-fail-custom", vec![own(c, sol, 8)], Script::default().store(0, 0, 1, 5).fail(42), vec![w(c, false)], vec![c]));
    v.push(p("pup-dup-accounts", vec![own(c, sol, 8), own(d, sol, 8)], Script::default().setlam(2, sol - 9).setlam(1, sol + 9).store(2, 0, 1, 7),
        vec![w(c, false), w(d, false), w(c, false)], both.clone()));
    v.push(p("pup-rent-below-min", vec![own(c, min(8), 8), own(d, sol, 8)], Script::default().setlam(0, min(8) - 1).setlam(1, sol + 1),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-rent-grandfathered", vec![own(c, min(8) - 100, 8), own(d, sol, 8)], Script::default().setlam(0, min(8) - 50).setlam(1, sol - 50),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-rent-paying-lowered", vec![own(c, min(8) - 100, 8), own(d, sol, 8)], Script::default().setlam(0, min(8) - 150).setlam(1, sol + 50),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-close-account", vec![own(c, min(8), 8), own(d, sol, 8)], Script::default().setlam(0, 0).setlam(1, sol + min(8)),
        vec![w(c, false), w(d, false)], both.clone()));
    v.push(p("pup-grow-needs-rent", vec![own(c, min(16), 16)], Script::default().setlen(0, 32), vec![w(c, false)], vec![c]));
    v.push(p("pup-bad-op", vec![own(c, sol, 8)], Script(vec![9]), vec![w(c, false)], vec![c]));

    // ---- SPL Token (the program LiteSVM ships) against svm.Spl
    let token = Address::from_str(TOKEN).unwrap();
    let mint = Address::new_from_array([0x77; 32]);
    let mint2 = Address::new_from_array([0x78; 32]);
    let mint_acc = |k: Address, decimals: u8| {
        let mut d = vec![0u8; 82];
        d[0] = 1; // mint authority Some(a)
        d[4..36].copy_from_slice(ak.as_ref());
        d[36..44].copy_from_slice(&1_000_000u64.to_le_bytes());
        d[44] = decimals;
        d[45] = 1;
        acc(k, sol, token, d)
    };
    let tok = |k: Address, m: Address, owner: Address, amount: u64, state: u8| {
        let mut d = vec![0u8; 165];
        d[0..32].copy_from_slice(m.as_ref());
        d[32..64].copy_from_slice(owner.as_ref());
        d[64..72].copy_from_slice(&amount.to_le_bytes());
        d[108] = state;
        acc(k, min(165), token, d)
    };
    let tix = |data: Vec<u8>, metas: Vec<AccountMeta>| Instruction { program_id: token, accounts: metas, data };
    let xfer = |amt: u64| { let mut d = vec![3u8]; d.extend(amt.to_le_bytes()); d };
    let xfer_c = |amt: u64, dec: u8| { let mut d = vec![12u8]; d.extend(amt.to_le_bytes()); d.push(dec); d };
    let t = |name: &str, accounts: Vec<Acc>, signers: Vec<Keypair>, ixs: Vec<Instruction>| Vector {
        name: name.into(), accounts, signers, ixs, report: vec![c, d], pdas: vec![], hashes: vec![], programs: vec![], clock: None,
    };
    let base = || vec![acc(ak, sol, SYSTEM, vec![]), mint_acc(mint, 6), tok(c, mint, ak, 100, 1), tok(d, mint, bk, 5, 1)];
    v.push(t("tok-transfer-ok", base(), vec![kp(11)], vec![tix(xfer(30), vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-all", base(), vec![kp(11)], vec![tix(xfer(100), vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-insufficient", base(), vec![kp(11)], vec![tix(xfer(101), vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-wrong-owner", base(), vec![kp(12)], vec![tix(xfer(1), vec![w(c, false), w(d, false), r(bk, true)])]));
    v.push(t("tok-transfer-unsigned", base(), vec![], vec![tix(xfer(1), vec![w(c, false), w(d, false), r(ak, false)])]));
    v.push(t("tok-transfer-self", base(), vec![kp(11)], vec![tix(xfer(7), vec![w(c, false), w(c, false), r(ak, true)])]));
    v.push(t("tok-transfer-mint-mismatch", vec![acc(ak, sol, SYSTEM, vec![]), tok(c, mint, ak, 100, 1), tok(d, mint2, bk, 5, 1)], vec![kp(11)],
        vec![tix(xfer(1), vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-frozen", vec![acc(ak, sol, SYSTEM, vec![]), tok(c, mint, ak, 100, 2), tok(d, mint, bk, 5, 1)], vec![kp(11)],
        vec![tix(xfer(1), vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-uninit-dest", vec![acc(ak, sol, SYSTEM, vec![]), tok(c, mint, ak, 100, 1), tok(d, mint, bk, 5, 0)], vec![kp(11)],
        vec![tix(xfer(1), vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-readonly-src", base(), vec![kp(11)], vec![tix(xfer(1), vec![r(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-short-data", base(), vec![kp(11)], vec![tix(vec![3, 1, 2], vec![w(c, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-transfer-two-accounts", base(), vec![], vec![tix(xfer(1), vec![w(c, false), w(d, false)])]));
    v.push(t("tok-checked-ok", base(), vec![kp(11)], vec![tix(xfer_c(30, 6), vec![w(c, false), r(mint, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-checked-decimals", base(), vec![kp(11)], vec![tix(xfer_c(30, 5), vec![w(c, false), r(mint, false), w(d, false), r(ak, true)])]));
    v.push(t("tok-checked-wrong-mint", vec![acc(ak, sol, SYSTEM, vec![]), mint_acc(mint, 6), mint_acc(mint2, 6), tok(c, mint, ak, 100, 1), tok(d, mint, bk, 5, 1)], vec![kp(11)],
        vec![tix(xfer_c(30, 6), vec![w(c, false), r(mint2, false), w(d, false), r(ak, true)])]));
    v.extend(cpi_vectors(lpb));
    v.extend(syscall_vectors());
    v.push(t("tok-checked-insufficient", base(), vec![kp(11)], vec![tix(xfer_c(300, 6), vec![w(c, false), r(mint, false), w(d, false), r(ak, true)])]));
    v
}

fn cpi_vectors(lpb: u64) -> Vec<Vector> {
    let min = |len: u64| (128 + len) * lpb;
    let sol = 1_000_000_000u64;
    let a = kp(11);
    let ak = a.pubkey();
    let c = Address::new_from_array([0x33; 32]);
    let d = Address::new_from_array([0x44; 32]);
    let other = Address::new_from_array([0x66; 32]);
    let own = |k: Address, lam: u64, len: usize| acc(k, lam, PUPPET, vec![0xab; len]);
    let transfer = |l: u64| { let mut x = 2u32.to_le_bytes().to_vec(); x.extend(l.to_le_bytes()); x };
    let seeds: &[&[u8]] = &[b"vault"];
    let (pda, bump) = Address::find_program_address(seeds, &PUPPET);
    let (opda, obump) = Address::find_program_address(seeds, &other);
    let bump_seed = [bump];
    let obump_seed = [obump];
    let pda_seeds: &[&[u8]] = &[b"vault", &bump_seed];
    let opda_seeds: &[&[u8]] = &[b"vault", &obump_seed];
    let derivs = vec![
        (pda_seeds.iter().map(|x| x.to_vec()).collect::<Vec<_>>(), PUPPET),
        (opda_seeds.iter().map(|x| x.to_vec()).collect::<Vec<_>>(), PUPPET),
    ];
    let mut v = vec![];
    // metas of the outer puppet instruction: index 0 = system program, 1.. = accounts
    let x = |name: &str, accounts: Vec<Acc>, signers: Vec<Keypair>, s: Script, metas: Vec<AccountMeta>, report: Vec<Address>| Vector {
        name: name.into(), accounts, signers, ixs: vec![puppet_ix(s, metas)], report, pdas: derivs.clone(), hashes: vec![], programs: vec![], clock: None,
    };
    let sysm = r(SYSTEM, false);
    v.push(x("cpi-sys-transfer-ok", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        Script::default().cpi(0, &[(1, 3), (2, 2)], &transfer(sol), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false)], vec![ak, c]));
    v.push(x("cpi-signer-escalation", vec![acc(ak, 10 * sol, SYSTEM, vec![]), acc(d, sol, SYSTEM, vec![])], vec![kp(11)],
        Script::default().cpi(0, &[(3, 3), (2, 2)], &transfer(sol), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false), w(d, false)], vec![ak, c, d]));
    v.push(x("cpi-writable-escalation", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        Script::default().cpi(0, &[(1, 3), (2, 2)], &transfer(sol), &[]),
        vec![sysm.clone(), w(ak, true), r(c, false)], vec![ak, c]));
    v.push(x("cpi-dup-meta-merged-escalation", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        Script::default().cpi(0, &[(1, 3), (2, 0), (2, 2)], &transfer(sol), &[]),
        vec![sysm.clone(), w(ak, true), r(c, false)], vec![ak, c]));
    v.push(x("cpi-pda-signer-ok", vec![acc(pda, 10 * sol, SYSTEM, vec![])], vec![],
        Script::default().cpi(0, &[(1, 3), (2, 2)], &transfer(sol), &[pda_seeds]),
        vec![sysm.clone(), w(pda, false), w(c, false)], vec![pda, c]));
    v.push(x("cpi-other-program-pda", vec![acc(opda, 10 * sol, SYSTEM, vec![])], vec![],
        Script::default().cpi(0, &[(1, 3), (2, 2)], &transfer(sol), &[pda_seeds]),
        vec![sysm.clone(), w(opda, false), w(c, false)], vec![opda, c]));
    v.push(x("cpi-pda-on-curve-seeds", vec![acc(pda, 10 * sol, SYSTEM, vec![])], vec![],
        Script::default().cpi(0, &[(1, 3), (2, 2)], &transfer(sol), &[opda_seeds]),
        vec![sysm.clone(), w(pda, false), w(c, false)], vec![pda, c]));
    v.push(x("cpi-pending-foreign-spend", vec![acc(ak, 10 * sol, SYSTEM, vec![]), own(d, sol, 8)], vec![kp(11)],
        Script::default().setlam(1, 10 * sol - 5).setlam(3, sol + 5).cpi(0, &[(1, 3), (2, 2)], &transfer(1), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false), w(d, false)], vec![ak, c, d]));
    v.push(x("cpi-pending-unbalanced", vec![acc(ak, 10 * sol, SYSTEM, vec![]), own(d, sol, 8)], vec![kp(11)],
        Script::default().setlam(3, sol + 5).cpi(0, &[(1, 3), (2, 2), (3, 2)], &transfer(1), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false), w(d, false)], vec![ak, c, d]));
    v.push(x("cpi-pending-unbalanced-unpassed", vec![acc(ak, 10 * sol, SYSTEM, vec![]), own(d, sol, 8)], vec![kp(11)],
        Script::default().setlam(3, sol + 5).cpi(0, &[(1, 3), (2, 2)], &transfer(1), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false), w(d, false)], vec![ak, c, d]));
    v.push(x("cpi-pending-balanced-passed", vec![acc(ak, 10 * sol, SYSTEM, vec![]), own(c, sol, 8), own(d, sol, 8)], vec![kp(11)],
        Script::default().setlam(2, sol - 5).setlam(3, sol + 5).cpi(0, &[(1, 3), (2, 2), (3, 2)], &transfer(1), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false), w(d, false)], vec![ak, c, d]));
    // puppet → puppet (self-recursion): the callee moves lamports between two owned accounts
    let pupm = r(PUPPET, false);
    let inner = Script::default().setlam(1, sol - 9).setlam(2, sol + 9);
    v.push(x("cpi-self-recursion", vec![own(c, sol, 8), own(d, sol, 8)], vec![],
        Script::default().cpi(0, &[(0, 0), (1, 2), (2, 2)], &inner.0, &[]),
        vec![pupm.clone(), w(c, false), w(d, false)], vec![c, d]));
    // nesting: depth 4 CPIs ok, 5 fails (CallDepth)
    let nest = |n: usize| {
        let mut s = Script::default().setlam(1, sol - 1).setlam(2, sol + 1);
        for _ in 0..n {
            s = Script::default().cpi(0, &[(0, 0), (1, 2), (2, 2)], &s.0, &[]);
        }
        s
    };
    v.push(x("cpi-depth-4", vec![own(c, sol, 8), own(d, sol, 8)], vec![], nest(4), vec![pupm.clone(), w(c, false), w(d, false)], vec![c, d]));
    v.push(x("cpi-depth-5", vec![own(c, sol, 8), own(d, sol, 8)], vec![], nest(5), vec![pupm.clone(), w(c, false), w(d, false)], vec![c, d]));
    // A → B → A: reentrancy
    let back = Script::default().cpi(1, &[(1, 0)], &Script::default().0, &[]);
    v.push(x("cpi-reentrancy", vec![own(c, sol, 8)], vec![],
        Script::default().cpi(0, &[(0, 0), (1, 0)], &back.0, &[]),
        vec![r(PUPPET2, false), r(PUPPET, false), w(c, false)], vec![c]));
    // callee writes data the caller owns? no: the callee is the same program (self-recursion) and
    // writes; the caller then reads past the old length after the callee grew it
    let grow = Script::default().setlen(1, 40);
    v.push(x("cpi-callee-grows-caller-loads", vec![own(c, sol, 8)], vec![],
        Script::default().cpi(0, &[(0, 0), (1, 2)], &grow.0, &[]).load(1, 32, 8),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-callee-grows-past-caller-limit", vec![own(c, min(30000), 8)], vec![],
        Script::default().setlen(1, 8 + 10240).cpi(0, &[(0, 0), (1, 2)], &Script::default().setlen(1, 8 + 10240 + 100).0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-callee-store-readonly", vec![own(c, sol, 8)], vec![],
        Script::default().cpi(0, &[(0, 0), (1, 0)], &Script::default().store(1, 0, 1, 5).0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-callee-writes-caller-sees", vec![own(c, sol, 8), own(d, sol, 8)], vec![],
        Script::default().cpi(0, &[(0, 0), (1, 2)], &Script::default().store(1, 0, 8, 0x0102030405060708).0, &[]).setlam(1, sol - 3).setlam(2, sol + 3),
        vec![pupm.clone(), w(c, false), w(d, false)], vec![c, d]));
    // return data across a CPI: reset at the callee's start, the caller sees what the callee left
    let get = |s: Script| s.sys(7, 5, [64, 50, 128, 0, 0]).sts(1, 0, 8, 248).sts(1, 8, 8, 64).sts(1, 16, 32, 128);
    v.push(x("cpi-return-callee-sets", vec![own(c, sol, 64)], vec![],
        get(Script::default().cpi(0, &[(0, 0)], &Script::default().sets(0, &[1, 2, 3]).sys(6, 1, [0, 3, 0, 0, 0]).0, &[])),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-return-reset-by-callee", vec![own(c, sol, 64)], vec![],
        get(Script::default().sets(0, &[9, 9]).sys(6, 1, [0, 2, 0, 0, 0]).cpi(0, &[(0, 0)], &Script::default().0, &[])),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-return-reset-by-system", vec![acc(ak, 10 * sol, SYSTEM, vec![]), own(c, sol, 64)], vec![kp(11)],
        Script::default().sets(0, &[9, 9]).sys(6, 1, [0, 2, 0, 0, 0]).cpi(0, &[(1, 3), (2, 2)], &transfer(1), &[])
          .sys(7, 5, [64, 50, 128, 0, 0]).sts(2, 0, 8, 248).sts(2, 8, 32, 128),
        vec![sysm.clone(), w(ak, true), w(c, false)], vec![c]));
    v.push(x("cpi-return-nested", vec![own(c, sol, 64)], vec![],
        get(Script::default().cpi(0, &[(0, 0)], &Script::default().cpi(0, &[(0, 0)], &Script::default().sets(0, &[4, 5]).sys(6, 1, [0, 2, 0, 0, 0]).0, &[]).0, &[])),
        vec![pupm.clone(), w(c, false)], vec![c]));
    // account infos: missing info (MissingAccount), data_len taken from the INFO (SIMD-0459)
    v.push(x("cpi-info-missing-writable", vec![acc(ak, 10 * sol, SYSTEM, vec![])], vec![kp(11)],
        Script::default().cpi2(&[2], &[], 0, &[(1, 3), (2, 2)], &transfer(sol), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false)], vec![ak, c]));
    v.push(x("cpi-info-missing-readonly", vec![acc(ak, 10 * sol, SYSTEM, vec![]), own(d, sol, 8)], vec![kp(11)],
        Script::default().cpi2(&[3], &[], 0, &[(1, 3), (2, 2), (3, 0)], &transfer(sol), &[]),
        vec![sysm.clone(), w(ak, true), w(c, false), w(d, false)], vec![ak, c, d]));
    v.push(x("cpi-info-len-grow", vec![own(c, sol, 16)], vec![],
        Script::default().cpi2(&[], &[(1, 116)], 0, &[(0, 0), (1, 2)], &Script::default().0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-info-len-too-big", vec![own(c, sol, 16)], vec![],
        Script::default().cpi2(&[], &[(1, 16 + 10241)], 0, &[(0, 0), (1, 2)], &Script::default().0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-info-len-readonly-callee", vec![own(c, sol, 16)], vec![],
        Script::default().cpi2(&[], &[(1, 116)], 0, &[(0, 0), (1, 0)], &Script::default().0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v.push(x("cpi-info-len-shrink", vec![own(c, sol, 16)], vec![],
        Script::default().cpi2(&[], &[(1, 4)], 0, &[(0, 0), (1, 2)], &Script::default().load(1, 0, 4).0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    // CU of a CPI: instruction data bytes (/250) and the info data_len of a passed account (/250)
    let bigd = |len: usize| acc(d, 10 * sol, PUPPET, vec![0; len]);
    let cpitx = |data: Vec<u8>| Script::default().cpi(0, &[(1, 3), (2, 2)], &data, &[]);
    let mut t1 = transfer(1); t1.extend(vec![0u8; 0]);
    let mut t2 = transfer(1); t2.extend(vec![0u8; 900]);
    v.push(x("cu-cpidata-a", vec![acc(ak, 10 * sol, SYSTEM, vec![]), bigd(16)], vec![kp(11)], cpitx(t1), vec![sysm.clone(), w(ak, true), w(c, false), r(d, false)], vec![ak, c]));
    v.push(x("cu-cpidata-b", vec![acc(ak, 10 * sol, SYSTEM, vec![]), bigd(16)], vec![kp(11)], cpitx(t2), vec![sysm.clone(), w(ak, true), w(c, false), r(d, false)], vec![ak, c]));
    let cpiacc = || Script::default().cpi(0, &[(1, 3), (2, 2), (3, 0)], &transfer(1), &[]);
    v.push(x("cu-cpiacct-a", vec![acc(ak, 10 * sol, SYSTEM, vec![]), bigd(16)], vec![kp(11)], cpiacc(), vec![sysm.clone(), w(ak, true), w(c, false), r(d, false)], vec![ak, c]));
    v.push(x("cu-cpiacct-b", vec![acc(ak, 10 * sol, SYSTEM, vec![]), bigd(10000)], vec![kp(11)], cpiacc(), vec![sysm.clone(), w(ak, true), w(c, false), r(d, false)], vec![ak, c]));
    // the ONE transaction meter: a callee's syscall cost shows in the caller's total
    let nested = |n: u64| Script::default().cpi(0, &[(0, 0), (3, 2)], &Script::default().sysg(3, 0, 3, [(1u64 << 32), (1u64 << 32) | 16, n, 0, 0]).0, &[]);
    v.push(x("cu-nestedmemmove-a", vec![own(c, sol, 8), own(d, 10 * sol, 10240)], vec![], nested(5000), vec![pupm.clone(), w(c, false), w(ak, false), w(d, false)], vec![c, d]));
    v.push(x("cu-nestedmemmove-b", vec![own(c, sol, 8), own(d, 10 * sol, 10240)], vec![], nested(10000), vec![pupm.clone(), w(c, false), w(ak, false), w(d, false)], vec![c, d]));
    v.push(x("cpi-pending-owner-then-callee", vec![acc(c, sol, PUPPET, vec![0; 8])], vec![],
        Script::default().owner(1, other).cpi(0, &[(0, 0), (1, 2)], &Script::default().0, &[]),
        vec![pupm.clone(), w(c, false)], vec![c]));
    v
}

fn syscall_vectors() -> Vec<Vector> {
    let sol = 1_000_000_000u64;
    let c = Address::new_from_array([0x33; 32]);
    let mut v = vec![];
    let x = |name: &str, s: Script, pdas: Vec<(Vec<Vec<u8>>, Address)>, hashes: Vec<Vec<u8>>| Vector {
        name: name.into(), accounts: vec![acc(c, sol, PUPPET, vec![0; 300])], signers: vec![],
        ixs: vec![puppet_ix(s, vec![w(c, false)])], report: vec![c], pdas, hashes, programs: vec![], clock: None,
    };
    let out = |s: Script| s.sts(0, 0, 255, 0).sts(0, 255, 1, 255);
    // past the slice entries (scratch 0..32 holds absolute pointers, which the model keeps as offsets)
    let out_hi = |s: Script| s.sts(0, 64, 192, 64);
    let z = [0u64; 5];
    v.push(x("sc-clock", out(Script::default().sys(1, 1, z)), vec![], vec![]));
    v.push(x("sc-clock-unaligned", out(Script::default().sys(1, 1, [4, 0, 0, 0, 0])), vec![], vec![]));
    v.push(x("sc-memcpy", out(Script::default().sets(0, &[1, 2, 3, 4, 5, 6, 7, 8]).sys(2, 3, [16, 0, 8, 0, 0])), vec![], vec![]));
    v.push(x("sc-memcpy-overlap", out(Script::default().sets(0, &[1, 2, 3, 4, 5, 6, 7, 8]).sys(2, 3, [4, 0, 8, 0, 0])), vec![], vec![]));
    v.push(x("sc-memcpy-adjacent", out(Script::default().sets(0, &[1, 2, 3, 4, 5, 6, 7, 8]).sys(2, 3, [8, 0, 8, 0, 0])), vec![], vec![]));
    v.push(x("sc-memmove-overlap", out(Script::default().sets(0, &[1, 2, 3, 4, 5, 6, 7, 8]).sys(3, 3, [4, 0, 8, 0, 0])), vec![], vec![]));
    v.push(x("sc-memset", out(Script::default().sys(4, 1, [3, 0x1ab, 10, 0, 0])), vec![], vec![]));
    v.push(x("sc-memcmp-lt", out(Script::default().sets(0, &[1, 2, 3]).sets(8, &[1, 5, 0]).sys(5, 11, [0, 8, 3, 40, 0])), vec![], vec![]));
    v.push(x("sc-memcmp-gt", out(Script::default().sets(0, &[1, 9, 3]).sets(8, &[1, 5, 0]).sys(5, 11, [0, 8, 3, 40, 0])), vec![], vec![]));
    v.push(x("sc-memcmp-eq", out(Script::default().sets(0, &[1, 2, 3]).sets(8, &[1, 2, 3]).sys(5, 11, [0, 8, 3, 40, 0])), vec![], vec![]));
    v.push(x("sc-memcmp-unaligned-result", out(Script::default().sys(5, 11, [0, 8, 3, 42, 0])), vec![], vec![]));
    v.push(x("sc-return-roundtrip", out(Script::default().sets(0, &[9, 8, 7, 6, 5]).sys(6, 1, [0, 5, 0, 0, 0]).sys(7, 5, [64, 3, 128, 0, 0])), vec![], vec![]));
    v.push(x("sc-return-get-all", out(Script::default().sets(0, &[9, 8, 7, 6, 5]).sys(6, 1, [0, 5, 0, 0, 0]).sys(7, 5, [64, 50, 128, 0, 0])), vec![], vec![]));
    v.push(x("sc-return-get-zero-len", out(Script::default().sets(0, &[9, 8, 7]).sys(6, 1, [0, 3, 0, 0, 0]).sys(7, 5, [64, 0, 128, 0, 0])), vec![], vec![]));
    v.push(x("sc-return-get-unset", out(Script::default().sys(7, 5, [64, 10, 128, 0, 0])), vec![], vec![]));
    v.push(x("sc-return-too-large", out(Script::default().sys(6, 1, [0, 1025, 0, 0, 0])), vec![], vec![]));
    v.push(x("sc-return-overwrite", out(Script::default().sets(0, &[1, 2, 3, 4]).sys(6, 1, [0, 4, 0, 0, 0]).sys(6, 1, [0, 2, 0, 0, 0]).sys(7, 5, [64, 10, 128, 0, 0])), vec![], vec![]));
    let sha = Script::default().slice(0, 64, 5).slice(16, 96, 3).sets(64, b"hello").sets(96, b"abc").sys(8, 5, [0, 2, 128, 0, 0]);
    v.push(x("sc-sha256", out_hi(sha), vec![], vec![b"helloabc".to_vec()]));
    v.push(x("sc-sha256-empty", out(Script::default().sys(8, 5, [0, 0, 128, 0, 0])), vec![], vec![vec![]]));
    v.push(x("sc-sha256-too-many", out(Script::default().sys(8, 5, [0, 20001, 128, 0, 0])), vec![], vec![]));
    v.push(x("sc-sha256-unaligned-vals", out(Script::default().sys(8, 5, [4, 1, 128, 0, 0])), vec![], vec![]));
    // PDA syscalls: seeds array at 0 (entries at 0 and 16), seed bytes at 64 / 72, program id at 96
    let (pda, bump) = Address::find_program_address(&[b"vault"], &PUPPET);
    let mut on_curve_bump = 255u8;
    while Address::create_program_address(&[b"vault", &[on_curve_bump]], &PUPPET).is_ok() { on_curve_bump -= 1; }
    let _ = pda;
    let with_bump = |b: u8| Script::default().slice(0, 64, 5).slice(16, 72, 1).sets(64, b"vault").sets(72, &[b]).sets(96, PUPPET.as_ref());
    let one = |b: u8| (vec![b"vault".to_vec(), vec![b]], PUPPET);
    v.push(x("sc-create-pda", out_hi(with_bump(bump).sys(9, 13, [0, 2, 96, 128, 0])), vec![one(bump)], vec![]));
    v.push(x("sc-create-pda-on-curve", out_hi(with_bump(on_curve_bump).sys(9, 13, [0, 2, 96, 128, 0])), vec![one(on_curve_bump)], vec![]));
    v.push(x("sc-create-pda-too-many-seeds", out(with_bump(bump).sys(9, 13, [0, 17, 96, 128, 0])), vec![], vec![]));
    v.push(x("sc-create-pda-long-seed", out(with_bump(bump).sets(8, &33u64.to_le_bytes()).sys(9, 13, [0, 2, 96, 128, 0])), vec![], vec![]));
    let find_derivs: Vec<_> = (bump..=255u8).map(|b| one(b)).collect();
    v.push(x("sc-find-pda", out_hi(with_bump(0).sys(10, 29, [0, 1, 96, 128, 160])), find_derivs, vec![]));
    v.push(x("sc-return-get-overlapping-outputs", out(Script::default().sets(0, &[9, 8, 7, 6, 5]).sys(6, 1, [0, 5, 0, 0, 0]).sys(7, 5, [64, 5, 96, 0, 0]).sys(7, 5, [100, 5, 96, 0, 0])), vec![], vec![]));
    v.push(x("sc-find-pda-overlapping-outputs", out_hi(with_bump(0).sys(10, 29, [0, 1, 96, 128, 140])), (bump..=255u8).map(|b| one(b)).collect(), vec![]));
    v.push(x("sc-log64", out(Script::default().sys(11, 0, [1, 2, 3, 4, 5])), vec![], vec![]));
    // ---- syscalls on account data (SIMD-0460 rules apply to the whole translated range)
    let d = Address::new_from_array([0x44; 32]);
    let other = Address::new_from_array([0x66; 32]);
    let y = |name: &str, s: Script, dacc: Acc, dmeta: AccountMeta, hashes: Vec<Vec<u8>>| Vector {
        name: name.into(), accounts: vec![acc(c, sol, PUPPET, vec![0; 300]), dacc], signers: vec![],
        ixs: vec![puppet_ix(s, vec![w(c, false), dmeta])], report: vec![c, d], pdas: vec![], hashes, programs: vec![], clock: None,
    };
    let a1 = |off: u64| (1u64 << 32) | off; // account index 1 (d)
    let src8 = Script::default().sets(0, &[1, 2, 3, 4, 5, 6, 7, 8]);
    let dd = |len: usize| acc(d, sol, PUPPET, vec![0xab; len]);
    v.push(y("sca-memcpy-into-owned", src8.clone().sysg(2, 2, 1, [a1(4), 0, 8, 0, 0]), dd(16), w(d, false), vec![]));
    v.push(y("sca-memcpy-into-readonly", src8.clone().sysg(2, 2, 1, [a1(4), 0, 8, 0, 0]), dd(16), r(d, false), vec![]));
    v.push(y("sca-memcpy-into-foreign", src8.clone().sysg(2, 2, 1, [a1(4), 0, 8, 0, 0]), acc(d, sol, other, vec![0; 16]), w(d, false), vec![]));
    v.push(y("sca-memcpy-past-len-owned", src8.clone().sysg(2, 2, 1, [a1(12), 0, 8, 0, 0]), dd(16), w(d, false), vec![]));
    v.push(y("sca-memcpy-past-len-owned-setlen", src8.clone().sysg(2, 2, 1, [a1(12), 0, 8, 0, 0]).setlen(1, 20), dd(16), w(d, false), vec![]));
    v.push(y("sca-memcpy-from-owned", out(Script::default().sysg(2, 1, 2, [0, a1(2), 8, 0, 0])), dd(16), r(d, false), vec![]));
    v.push(y("sca-memcpy-from-past-len-readonly", out(Script::default().sysg(2, 1, 2, [0, a1(12), 8, 0, 0])), dd(16), r(d, false), vec![]));
    v.push(y("sca-memcpy-from-past-len-writable", out(Script::default().sysg(2, 1, 2, [0, a1(12), 8, 0, 0])), dd(16), w(d, false), vec![]));
    v.push(y("sca-memcpy-within-account-overlap", Script::default().sysg(2, 0, 3, [a1(2), a1(0), 8, 0, 0]), dd(16), w(d, false), vec![]));
    v.push(y("sca-memmove-within-account", Script::default().sysg(3, 0, 3, [a1(2), a1(0), 8, 0, 0]), dd(16), w(d, false), vec![]));
    v.push(y("sca-memset-account", Script::default().sysg(4, 0, 1, [a1(3), 7, 5, 0, 0]), dd(16), w(d, false), vec![]));
    v.push(y("sca-memset-account-readonly", Script::default().sysg(4, 0, 1, [a1(3), 7, 5, 0, 0]), dd(16), r(d, false), vec![]));
    v.push(y("sca-memcmp-account", out(Script::default().sets(0, &[0xab, 0xab, 0x01]).sysg(5, 10, 1, [a1(0), 0, 3, 40, 0])), dd(16), r(d, false), vec![]));
    v.push(y("sca-set-return-from-account", out(Script::default().sysg(6, 0, 1, [a1(1), 6, 0, 0, 0]).sys(7, 5, [64, 50, 128, 0, 0])), dd(16), r(d, false), vec![]));
    v.push(y("sca-get-return-into-account", Script::default().sets(0, &[5, 6, 7]).sys(6, 1, [0, 3, 0, 0, 0]).sysg(7, 4, 1, [a1(2), 3, 128, 0, 0]), dd(16), w(d, false), vec![]));
    v.push(y("sca-sha256-account-slice", out_hi(Script::default().aptr(0, 1, 4).sets(8, &6u64.to_le_bytes()).sys(8, 5, [0, 1, 128, 0, 0])), dd(16), r(d, false), vec![vec![0xab; 6]]));
    v.push(y("sca-sha256-slice-past-len", out_hi(Script::default().aptr(0, 1, 12).sets(8, &6u64.to_le_bytes()).sys(8, 5, [0, 1, 128, 0, 0])), dd(16), r(d, false), vec![]));
    // ---- CU: pairs "cu-X-a" / "cu-X-b" run the same sBPF instructions and differ only in a size;
    // the difference of LiteSVM's compute_units_consumed must equal the model's syscall charges
    let big = || acc(d, 10 * sol, PUPPET, vec![0x11; 10240]);
    v.push(y("cu-memcpy-a", Script::default().sysg(3, 0, 3, [a1(0), a1(16), 5000, 0, 0]), big(), w(d, false), vec![]));
    v.push(y("cu-memcpy-b", Script::default().sysg(3, 0, 3, [a1(0), a1(16), 10000, 0, 0]), big(), w(d, false), vec![]));
    v.push(y("cu-memset-a", Script::default().sysg(4, 0, 1, [a1(0), 1, 100, 0, 0]), big(), w(d, false), vec![]));
    v.push(y("cu-memset-b", Script::default().sysg(4, 0, 1, [a1(0), 1, 9000, 0, 0]), big(), w(d, false), vec![]));
    let shacu = |n: u64| Script::default().aptr(0, 1, 0).sets(8, &n.to_le_bytes()).sys(8, 5, [0, 1, 128, 0, 0]);
    v.push(y("cu-sha256-a", shacu(100), big(), r(d, false), vec![vec![0x11; 100]]));
    v.push(y("cu-sha256-b", shacu(1000), big(), r(d, false), vec![vec![0x11; 1000]]));
    v.push(y("cu-setret-a", Script::default().sysg(6, 0, 1, [a1(0), 10, 0, 0, 0]), big(), r(d, false), vec![]));
    v.push(y("cu-setret-b", Script::default().sysg(6, 0, 1, [a1(0), 1000, 0, 0, 0]), big(), r(d, false), vec![]));
    v.push(y("cu-getret-a", Script::default().sysg(6, 0, 1, [a1(0), 1000, 0, 0, 0]).sysg(7, 4, 1, [a1(2000), 10, 128, 0, 0]), big(), w(d, false), vec![]));
    v.push(y("cu-getret-b", Script::default().sysg(6, 0, 1, [a1(0), 1000, 0, 0, 0]).sysg(7, 4, 1, [a1(2000), 900, 128, 0, 0]), big(), w(d, false), vec![]));
    v.push(y("cu-memcmp-a", Script::default().sysg(5, 8, 3, [a1(0), a1(100), 300, 40, 0]), big(), r(d, false), vec![]));
    v.push(y("cu-memcmp-b", Script::default().sysg(5, 8, 3, [a1(0), a1(100), 9000, 40, 0]), big(), r(d, false), vec![]));
    // find-PDA: one seed byte differs; bump counts differ
    let mut seeds_ab = vec![];
    for ch in b'a'..=b'z' {
        let (_, bmp) = Address::find_program_address(&[&[ch]], &PUPPET);
        seeds_ab.push((ch, bmp));
    }
    seeds_ab.sort_by_key(|x| std::cmp::Reverse(x.1));
    let (ca, ba) = seeds_ab[0];
    let (cb, bb) = *seeds_ab.last().unwrap();
    let findcu = |ch: u8| Script::default().slice(0, 64, 1).sets(64, &[ch]).sets(96, PUPPET.as_ref()).sys(10, 29, [0, 1, 96, 128, 160]);
    let derivs = |ch: u8, b: u8| (b..=255u8).map(|x| (vec![vec![ch], vec![x]], PUPPET)).collect::<Vec<_>>();
    let mut va = y("cu-findpda-a", findcu(ca), big(), r(d, false), vec![]); va.pdas = derivs(ca, ba); v.push(va);
    let mut vb = y("cu-findpda-b", findcu(cb), big(), r(d, false), vec![]); vb.pdas = derivs(cb, bb); v.push(vb);
    v.push(y("sca-clock-into-account", Script::default().sysg(1, 0, 1, [a1(0), 0, 0, 0, 0]), dd(48), w(d, false), vec![]));
    v
}

// ---------------------------------------------------------------- LiteSVM side

fn run_litesvm(live: &Live, v: &Vector) -> (Vec<String>, u64) {
    let mut svm = new_svm(live);
    for (k, path) in &v.programs {
        svm.add_program(*k, &std::fs::read(path).expect("program ELF")).expect("add program");
    }
    if let Some((slot, ts)) = v.clock {
        let mut c: solana_clock::Clock = svm.get_sysvar();
        c.slot = slot;
        svm.warp_to_slot(slot);
        c.unix_timestamp = ts;
        svm.set_sysvar(&c);
    }
    for a in &v.accounts {
        if v.programs.iter().any(|(k, _)| *k == a.key) { continue }
        svm.set_account(a.key, Account { lamports: a.lamports, data: a.data.clone(), owner: a.owner, executable: a.executable, rent_epoch: u64::MAX })
            .expect("set_account");
    }
    let payer = Keypair::new_from_array([200u8; 32]);
    svm.airdrop(&payer.pubkey(), 1_000_000_000_000).expect("airdrop");
    let msg = Message::new(&v.ixs, Some(&payer.pubkey()));
    let mut signers: Vec<&Keypair> = vec![&payer];
    signers.extend(v.signers.iter());
    let tx = Transaction::new(&signers, msg, svm.latest_blockhash());
    let res = svm.send_transaction(tx);
    let cu = match &res { Ok(m) => m.compute_units_consumed, Err(f) => f.meta.compute_units_consumed };
    let out = match res {
        Ok(_) => {
            let mut out = vec!["0".to_string()];
            for k in &v.report {
                let a = svm.get_account(k).filter(|a| a.lamports > 0).unwrap_or_default();
                out.push(a.lamports.to_string());
                out.push(key_num(&a.owner));
                out.push(a.data.len().to_string());
                out.push(ck(&a.data).to_string());
            }
            out
        }
        Err(f) => match f.err {
            TransactionError::InstructionError(i, e) => vec!["1".into(), i.to_string(), ie_code(&e)],
            TransactionError::InsufficientFundsForRent { account_index } => {
                let keys = Message::new(&v.ixs, Some(&payer.pubkey())).account_keys;
                vec!["2".into(), key_num(&keys[account_index as usize])]
            }
            other => vec![format!("unexpected:{other:?}")],
        },
    };
    (out, cu)
}

/// D3 (SIMD-0449): dump the account-pointer array after the program id and compare it with the
/// Serial layout (each entry = MM_INPUT + offset of the account's slot; a duplicate gets its
/// first occurrence's slot)
fn probe_tail(live: &Live) {
    let mut svm = new_svm(live);
    let c = Address::new_from_array([0x33; 32]);
    let d = Address::new_from_array([0x44; 32]);
    let lens = [(c, 300usize), (d, 5usize)];
    for (k, l) in lens { svm.set_account(k, Account { lamports: 1_000_000_000, data: vec![0; l], owner: PUPPET, executable: false, rent_epoch: u64::MAX }).unwrap(); }
    for ixd_len_pad in [0usize, 3] {
        let mut script = vec![16u8, 0];
        script.extend(100u32.to_le_bytes());
        // D2: the rent epoch after account 0's reserved space (300 + 10240 + pad 4) → data[200..208]
        script.extend([10u8, 0]); script.extend((300u32 + 10240 + 4).to_le_bytes()); script.extend([8u8, 0]);
        script.extend([11u8, 0]); script.extend(200u32.to_le_bytes()); script.extend([8u8, 0]);
        script.extend(vec![0xffu8; 0]);
        let mut data = script.clone();
        data.extend(vec![0u8; ixd_len_pad]); // extra bytes: op 0 is invalid, so end with a FAIL-free pad
        let data = if ixd_len_pad == 0 { data } else { let mut x = script.clone(); x.extend([14u8, 0, (ixd_len_pad as u8).saturating_sub(3)]); x.extend(vec![0u8; ixd_len_pad.saturating_sub(3)]); x };
        let metas = vec![w(c, false), r(d, false), w(c, false)];
        let payer = Keypair::new_from_array([200u8; 32]);
        svm.airdrop(&payer.pubkey(), 1_000_000_000_000).unwrap();
        let ix = Instruction { program_id: PUPPET, accounts: metas.clone(), data: data.clone() };
        let tx = Transaction::new(&[&payer], Message::new(&[ix], Some(&payer.pubkey())), svm.latest_blockhash());
        let r = svm.send_transaction(tx);
        svm.expire_blockhash();
        if let Err(e) = &r { println!("tx failed: {:?}", e.err); continue; }
        let got = svm.get_account(&c).unwrap().data;
        let entries: Vec<u64> = (0..4).map(|j| u64::from_le_bytes(got[100 + 8 * j..108 + 8 * j].try_into().unwrap())).collect();
        // expected from the Serial layout
        let mm = 1u64 << 34;
        let mut off = 8u64;
        let mut first: Vec<u64> = vec![];
        let keys = [c, d, c];
        let mut seen: Vec<(Address, u64)> = vec![];
        for k in keys {
            if let Some((_, o)) = seen.iter().find(|(x, _)| *x == k) { first.push(*o); off += 8; continue; }
            let len = lens.iter().find(|(x, _)| *x == k).unwrap().1 as u64;
            seen.push((k, off)); first.push(off);
            off += 88 + len + 10240 + (8 - len % 8) % 8 + 8;
        }
        let end = off + 8 + data.len() as u64 + 32;
        let pad = (8 - end % 8) % 8;
        let expect: Vec<u64> = first.iter().map(|o| mm + o).collect();
        println!("ixd len {} (tail starts at input + {} + pad {}): entries {:x?}, input {:x}", data.len(), end, pad, &entries[..3], entries[3]);
        println!("  serialized rent_epoch of account 0: {:#x}", u64::from_le_bytes(got[200..208].try_into().unwrap()));
        println!("  expected slot addresses {:x?} -> {}", expect, if entries[..3] == expect[..] && entries[3] == mm { "MATCH" } else { "MISMATCH" });
    }
}

/// The puppet's ELF as `svm.sBPF.Isa` code: (rodata bytes, instruction list as AnTT terms, entry pc).
/// Decoding is test tooling (the inverse of `svm.sBPF.Elf.enc`, incl. v3 `callx`).
fn puppet_code() -> (Vec<u8>, Vec<String>, u64) {
    decode_elf(&manifest().join("puppet/target/deploy/difftest_puppet.so"))
}

fn decode_elf(path: &std::path::Path) -> (Vec<u8>, Vec<String>, u64) {
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let u16_ = |o: usize| u16::from_le_bytes(d[o..o + 2].try_into().unwrap()) as usize;
    let u64_ = |o: usize| u64::from_le_bytes(d[o..o + 8].try_into().unwrap());
    let entry = u64_(24);
    let (phoff, phnum) = (u64_(32) as usize, u16_(56));
    let (mut ro, mut text) = (vec![], vec![]);
    for i in 0..phnum {
        let b = phoff + 56 * i;
        let (off, va, fs, ms) = (u64_(b + 8) as usize, u64_(b + 16), u64_(b + 32) as usize, u64_(b + 40) as usize);
        if u32::from_le_bytes(d[b..b + 4].try_into().unwrap()) != 1 { continue }
        let mut seg = d[off..off + fs].to_vec();
        seg.resize(ms, 0);
        if va == 0 { ro = seg } else if va == 1 << 32 { text = seg }
    }
    let alu = ["aadd", "asub", "amul", "adiv", "aor", "aand", "alsh", "ashr", "aneg", "amod", "axor", "amov", "asar"];
    let cnd = |c: u8| match c { 1 => "jeq", 2 => "jgt", 3 => "jge", 4 => "jset", 5 => "jne", 6 => "jsgt", 7 => "jsge", 0xa => "jlt", 0xb => "jle", 0xc => "jslt", 0xd => "jsle", _ => panic!("jmp code {c}") };
    let width = |op: u8| match op & 0x18 { 0x00 => 4, 0x08 => 2, 0x10 => 1, _ => 8 };
    let mut out = vec![];
    let mut i = 0;
    while i < text.len() {
        let op = text[i];
        let dst = text[i + 1] & 0xf;
        let src = text[i + 1] >> 4;
        let off = u16::from_le_bytes([text[i + 2], text[i + 3]]);
        let imm = u32::from_le_bytes(text[i + 4..i + 8].try_into().unwrap());
        let s_ = |op: u8| if op & 8 != 0 { format!("(reg {src})") } else { format!("(imm {imm})") };
        let t = match (op & 7, op) {
            (_, 0x18) => {
                let hi = u32::from_le_bytes(text[i + 12..i + 16].try_into().unwrap()) as u64;
                out.push(format!("lddw {dst} {}", imm as u64 + (hi << 32)));
                out.push(format!("lddw2 {hi}"));
                i += 16;
                continue;
            }
            (_, 0x87) => format!("alu64 aneg {dst} (imm 0)"),
            (_, 0x84) => format!("alu32 aneg {dst} (imm 0)"),
            (_, 0x05) => format!("ja {off}"),
            (_, 0x85) => if src == 1 { format!("call {imm}") } else { format!("syscall {imm}") },
            (_, 0x95) => "exit".to_string(),
            (_, 0x8d) => format!("callx {dst}"),
            (7, _) => format!("alu64 {} {dst} {}", alu[(op >> 4) as usize], s_(op)),
            (4, _) => format!("alu32 {} {dst} {}", alu[(op >> 4) as usize], s_(op)),
            (5, _) => format!("jmp {} {dst} {} {off}", cnd(op >> 4), s_(op)),
            (6, _) => format!("jmp32 {} {dst} {} {off}", cnd(op >> 4), s_(op)),
            (1, _) => format!("ldx {} {dst} {src} {off}", width(op)),
            (3, _) => format!("stx {} {dst} {src} {off}", width(op)),
            (2, _) => format!("st {} {dst} {off} {imm}", width(op)),
            _ => panic!("opcode {op:#x}"),
        };
        out.push(t);
        i += 8;
    }
    (ro, out, (entry - (1 << 32)) / 8)
}

// ---------------------------------------------------------------- model side

fn antt_list(xs: impl IntoIterator<Item = String>) -> String {
    let v: Vec<String> = xs.into_iter().collect();
    if v.is_empty() { "[]".into() } else { format!("[ {} ]", v.join(", ")) }
}

fn model_vector(i: usize, v: &Vector, payer: &Address, out: &mut String) {
    // the database: every listed account, the rest empty
    let mut db = "(λ (k : ℕ). empty)".to_string();
    for a in &v.accounts {
        db = format!(
            "(upd {db} {} (record {{ lamports = {}; owner = {}; executable = {}; bytes = {} }}))",
            key_num(&a.key), a.lamports, key_num(&a.owner), a.executable, antt_list(a.data.iter().map(|b| b.to_string()))
        );
    }
    // message-level privileges (Agave): writable / signer anywhere in the message
    let msg = Message::new(&v.ixs, Some(payer));
    let keys = &msg.account_keys;
    let mut ws = BTreeSet::new();
    let mut ss = BTreeSet::new();
    for (j, k) in keys.iter().enumerate() {
        if k == payer {
            continue;
        }
        #[allow(deprecated)]
        let wr = msg.is_maybe_writable(j, None);
        if wr {
            ws.insert(key_num(k));
        }
        if msg.is_signer(j) {
            ss.insert(key_num(k));
        }
    }
    let ws_l = antt_list(ws.iter().cloned());
    let ss_l = antt_list(ss.iter().cloned());
    let ixs: Vec<String> = v.ixs.iter().map(|ix| {
        format!(
            "record {{ prog = {}; accs = {}; signers = {ss_l}; writable = {ws_l}; ixd = {}; slot = 0; slot_ok = omega }}",
            key_num(&ix.program_id),
            antt_list(ix.accounts.iter().map(|m| key_num(&m.pubkey))),
            antt_list(ix.data.iter().map(|b| b.to_string())),
        )
    }).collect();
    writeln!(out, "-- {}", v.name).unwrap();
    writeln!(out, "abbrev db{i} : Db\ndb{i} = {db}\n").unwrap();
    writeln!(out, "abbrev ixs{i} : List Ix\nixs{i} = {}\n", antt_list(ixs.clone())).unwrap();
    let tx_l = antt_list(keys.iter().map(key_num));
    if v.name.starts_with("cu-") {
        writeln!(out, "abbrev fx{i} : Ix\nfx{i} = {}\n", ixs[0]).unwrap();
        writeln!(out, "u{i} : ℕ\nu{i} = difftest.Puppet.cuP SHA CLOCK (runAt {tx_l} 8) {tx_l} fx{i} db{i}\n").unwrap();
    }
    if !v.programs.is_empty() {
        // the fixture's programs on the machine (registry), System and SPL Token as models
        let mut reg = "std.Option.none".to_string();
        for (k, path) in v.programs.iter().rev() {
            let n = prog_name(path);
            reg = format!("cond (eqb p {}) (std.Option.some {n}) ({reg})", key_num(k));
        }
        // the Clock LiteSVM shows: its default, with the fixture's slot and unix_timestamp
        let c0 = *CLOCK0.get().expect("clock");
        let clk = match v.clock { Some((slot, ts)) => [slot, c0[1], c0[2], c0[3], ts as u64], None => c0 };
        writeln!(out, "hv{i} : List ℕ → Ix → Db → Res Db\nhv{i} tx ix db = bind (svm.Runtime.Machine.runOn SHA [ {}, {}, {}, {}, {} ] (λ p. {reg}) MODELS 2000000 tx 6 (ix.prog ∷ []) 1400000 ix db) (λ r. ok r.0)\n",
            clk[0], clk[1], clk[2], clk[3], clk[4]).unwrap();
        writeln!(out, "v{i} : List ℕ\nv{i} = report {} (run LPB (hv{i} {tx_l}) {ws_l} ixs{i} db{i})\n", antt_list(v.report.iter().map(key_num))).unwrap();
        return;
    }
    writeln!(out, "v{i} : List ℕ\nv{i} = report {} (run LPB (handler {tx_l}) {ws_l} ixs{i} db{i})\n", antt_list(v.report.iter().map(key_num))).unwrap();
}

/// an AnTT name for a program ELF
fn prog_name(path: &std::path::Path) -> String {
    let stem: String = path.file_stem().unwrap().to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let h = ck(path.to_string_lossy().as_bytes()) % 100000;
    format!("PROG_{stem}_{h}")
}

/// harness fixtures (tools/sbpf format: program, programs, accounts, metas, data, clock; keys
/// seeded by sha256(name), `hex:` raw, `pda:<prog>:<seeds>`) as vectors
fn fixture_vectors(path: &std::path::Path, prog_override: Option<PathBuf>) -> Vec<Vector> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("fixtures")).expect("json");
    let base = path.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let cases: Vec<serde_json::Value> = match v.get("cases") { Some(c) => c.as_array().unwrap().clone(), None => vec![v.clone()] };
    let seed_kp = |name: &str| { let d: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(name.as_bytes()).into(); Keypair::new_from_array(d) };
    let hexb = |s: &str| -> Vec<u8> { let s: String = s.chars().filter(|c| !c.is_whitespace()).collect(); (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect() };
    let mut out = vec![];
    for fx in cases {
        let prog = seed_kp("program").pubkey();
        let ppath = prog_override.clone().unwrap_or_else(|| base.join(fx["program"].as_str().expect("program")));
        let mut keys: std::collections::HashMap<String, Address> = Default::default();
        let resolve = |keys: &std::collections::HashMap<String, Address>, s: &str| -> Address {
            if s == "$prog" { prog } else if s == "system" { Address::default() }
            else if let Some(h) = s.strip_prefix("hex:") { Address::new_from_array(hexb(h).try_into().unwrap()) }
            else if let Some(k) = keys.get(s) { *k } else { seed_kp(s).pubkey() }
        };
        let key_of = |keys: &std::collections::HashMap<String, Address>, name: &str, spec: Option<&str>| -> Address {
            match spec {
                None => seed_kp(name).pubkey(),
                Some(sp) if sp.starts_with("pda:") => {
                    let (pn, seeds) = sp[4..].split_once(':').unwrap();
                    let pk = resolve(keys, pn);
                    let seeds: Vec<Vec<u8>> = seeds.split(',').filter(|x| !x.is_empty()).map(|x| match x.strip_prefix('@') { Some(n) => resolve(keys, n).to_bytes().to_vec(), None => hexb(x) }).collect();
                    let refs: Vec<&[u8]> = seeds.iter().map(|v| v.as_slice()).collect();
                    Address::create_program_address(&refs, &pk).expect("pda")
                }
                Some(sp) => resolve(keys, sp),
            }
        };
        let accts = fx["accounts"].as_array().cloned().unwrap_or_default();
        for a in &accts { let n = a["name"].as_str().unwrap().to_string(); let k = key_of(&keys, &n, a["key"].as_str()); keys.insert(n, k); }
        let mut programs = vec![(prog, ppath)];
        for pr in fx["programs"].as_array().cloned().unwrap_or_default() {
            let n = pr["name"].as_str().unwrap().to_string();
            let k = key_of(&keys, &n, pr["key"].as_str());
            keys.insert(n, k);
            programs.push((k, PathBuf::from(pr["path"].as_str().unwrap())));
        }
        let mut accounts = vec![];
        let mut signers = vec![];
        let mut flags: std::collections::HashMap<String, (bool, bool)> = Default::default();
        for a in &accts {
            let n = a["name"].as_str().unwrap().to_string();
            let k = keys[&n];
            let (sg, wr) = (a["signer"].as_bool().unwrap_or(false), a["writable"].as_bool().unwrap_or(false));
            flags.insert(n.clone(), (sg, wr));
            if sg { signers.push(seed_kp(&n)); }
            if a.get("lamports").is_some() || a.get("data").is_some() {
                accounts.push(Acc { key: k, lamports: a["lamports"].as_u64().unwrap_or(1_000_000_000), owner: resolve(&keys, a["owner"].as_str().unwrap_or("system")),
                                    data: hexb(a["data"].as_str().unwrap_or("")), executable: a["executable"].as_bool().unwrap_or(false) });
            }
        }
        let metas: Vec<String> = match fx.get("metas") { Some(m) => m.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect(),
                                                         None => accts.iter().map(|a| a["name"].as_str().unwrap().to_string()).collect() };
        let ix = Instruction { program_id: prog, data: hexb(fx["data"].as_str().unwrap_or("")),
            accounts: metas.iter().map(|n| { let (sg, wr) = flags.get(n).copied().unwrap_or((false, false));
                let k = if n == "$prog" { prog } else { keys.get(n).copied().unwrap_or_else(|| resolve(&keys, n)) };
                if wr { AccountMeta::new(k, sg) } else { AccountMeta::new_readonly(k, sg) } }).collect() };
        let clock = fx.get("clock").map(|c| (c["slot"].as_u64().unwrap_or(0), c["unix_timestamp"].as_i64().unwrap_or(0)));
        let report: Vec<Address> = accounts.iter().map(|a| a.key).filter(|k| !programs.iter().any(|(p, _)| p == k)).collect();
        let pdas = seed_hints(&accounts, &ix, &programs);
        out.push(Vector { name: format!("fx-{}", fx["name"].as_str().unwrap_or("case")), accounts, signers, ixs: vec![ix], report,
                          pdas, hashes: vec![], programs, clock });
    }
    out
}

/// The PDA signer seeds a fixture's programs may sign with, for the model's SHA table (the model
/// cannot hash). Candidates: a known tag ("ins_pool"/"buf_pool": the InsuranceModule pool;
/// "dvlt": Core's vault authority; "pvlt": the LP vault), one account key, then up to two u64 words
/// (8-byte windows of the instruction data, words at offsets 8 and 152 of account data), with the
/// canonical bump; kept when the address is one of the fixture's accounts.
fn seed_hints(accounts: &[Acc], ix: &Instruction, programs: &[(Address, PathBuf)]) -> Vec<(Vec<Vec<u8>>, Address)> {
    let mut keys: Vec<Address> = accounts.iter().map(|a| a.key).collect();
    keys.extend(ix.accounts.iter().map(|m| m.pubkey));
    keys.sort();
    keys.dedup();
    let mut words: Vec<[u8; 8]> = vec![];
    for o in 1..ix.data.len().saturating_sub(7) {
        words.push(ix.data[o..o + 8].try_into().unwrap());
    }
    for a in accounts {
        for o in [8usize, 152] {
            if a.data.len() >= o + 8 {
                words.push(a.data[o..o + 8].try_into().unwrap());
            }
        }
    }
    words.sort();
    words.dedup();
    let tags: [&[u8]; 4] = [b"ins_pool", b"buf_pool", b"dvlt", b"pvlt"];
    let mut out = vec![];
    for (prog, _) in programs {
        for tag in tags {
            for k in &keys {
                let mut try_seeds = |extra: Vec<&[u8]>| {
                    let mut seeds: Vec<&[u8]> = vec![tag, k.as_ref()];
                    seeds.extend(extra);
                    let (pda, bump) = Address::find_program_address(&seeds, prog);
                    if keys.contains(&pda) {
                        let mut v: Vec<Vec<u8>> = seeds.iter().map(|x| x.to_vec()).collect();
                        v.push(vec![bump]);
                        out.push((v, *prog));
                    }
                };
                try_seeds(vec![]);
                for w1 in &words {
                    try_seeds(vec![w1.as_slice()]);
                    for w2 in &words {
                        try_seeds(vec![w1.as_slice(), w2.as_slice()]);
                    }
                }
            }
        }
    }
    // InitPool's signer (lean-svm writeInsPoolPdaSeedsD): tag, market key, cooldown (data 2..10),
    // [delay (data 10..18)], bump (data 1), read from the instruction data as the program reads it:
    // past its end come the program id's bytes. Kept also when the seeds give an on-curve point,
    // which the runtime refuses (ProgramFailedToComplete), so the model's curve table needs it.
    if let Some((prog, _)) = programs.first() {
        let mut ext = ix.data.clone();
        ext.extend_from_slice(prog.as_ref());
        if ext.len() >= 18 {
            let (cd, dl, bump) = (ext[2..10].to_vec(), ext[10..18].to_vec(), vec![ext[1]]);
            for tag in [&b"ins_pool"[..], &b"buf_pool"[..]] {
                for k in &keys {
                    for with_dl in [false, true] {
                        let mut seeds: Vec<Vec<u8>> = vec![tag.to_vec(), k.as_ref().to_vec(), cd.clone()];
                        if with_dl { seeds.push(dl.clone()); }
                        seeds.push(bump.clone());
                        let refs: Vec<&[u8]> = seeds.iter().map(|x| x.as_slice()).collect();
                        match Address::create_program_address(&refs, prog) {
                            Ok(a) if !keys.contains(&a) => {}
                            _ => out.push((seeds, *prog)),
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn parse_nf(s: &str) -> Vec<String> {
    let body = s.lines().filter(|l| !l.contains("note:")).collect::<Vec<_>>().join(" ");
    body.split(|c: char| !c.is_ascii_digit()).filter(|t| !t.is_empty()).map(|t| t.to_string()).collect()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut features = manifest().join("mainnet-features.txt");
    let mut antt = PathBuf::from("../../../rattle-src/rattle/antt/target/release/antt");
    let mut only: Option<String> = None;
    let mut fixtures: Option<PathBuf> = None;
    let mut prog_override: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--features" => features = args.next().expect("FILE").into(),
            "--antt" => antt = args.next().expect("PATH").into(),
            "--only" => only = args.next(),
            "--fixtures" => fixtures = args.next().map(PathBuf::from),
            "--program" => prog_override = args.next().map(PathBuf::from),
            "--bundled" | "--machine" => {}
            "--probe-tail" => { probe_tail(&load_live(&features)); return; }
            "--compare-bundled" => {
                // LiteSVM's own mainnet list vs the live one (both as sets of ids)
                let live = load_live(&features);
                let bundled = LiteSVM::mainnet_feature_set();
                let b: BTreeSet<String> = bundled.active().keys().map(|k| k.to_string()).collect();
                let l: BTreeSet<String> = live.features.active().keys().map(|k| k.to_string()).collect();
                println!("bundled {} / live {}", b.len(), l.len());
                for k in l.difference(&b) { println!("live, not bundled: {k} {}", FEATURE_NAMES.get(&Address::from_str(k).unwrap()).unwrap_or(&"(unknown to 4.3.2)")); }
                for k in b.difference(&l) { println!("bundled, not live: {k} {}", FEATURE_NAMES.get(&Address::from_str(k).unwrap()).unwrap_or(&"?")); }
                return;
            }
            _ => panic!("unknown argument {a}"),
        }
    }
    if std::env::args().any(|a| a == "--bundled") {
        // run against LiteSVM 0.18.4's own mainnet list instead of the fetched one
        eprintln!("using LiteSVM's bundled mainnet feature set");
    }
    let antt = if antt.is_relative() { manifest().join(antt) } else { antt };
    let live = load_live(&features);
    for h in &live.header {
        eprintln!("{h}");
    }
    let payer = Keypair::new_from_array([200u8; 32]).pubkey();
    let all = match &fixtures { Some(f) => fixture_vectors(f, prog_override.clone()), None => vectors(live.lamports_per_byte) };
    let vs: Vec<Vector> = all.into_iter().filter(|v| only.as_ref().is_none_or(|o| v.name.contains(o.as_str()))).collect();

    let mut src = String::new();
    src.push_str("-- GENERATED by tools/difftest (cargo run --release): the difftest vectors as model inputs.\n");
    src.push_str("from Prim.Native.Nat use ℕ, suc, zero, ◌%◌\nfrom native.Bool use eqb\nfrom std.Bool use cond, true, false, ◌||◌\nfrom std.List use List, [], ◌∷◌\n");
    src.push_str("from svm.Account use Db, Ix, Res, ok, err, bind, upd, empty\nfrom svm.Runtime.Tx use run\nfrom difftest.Report use report\n");
    src.push_str("from svm.sBPF.Isa use alu64, alu32, lddw, lddw2, ldx, stx, st, ja, jmp, jmp32, call, syscall, callx, exit, reg, imm, aadd, asub, amul, adiv, aor, aand, alsh, ashr, aneg, amod, axor, amov, asar, jeq, jgt, jge, jset, jne, jsgt, jsge, jlt, jle, jslt, jsle\n\n");
    writeln!(src, "abbrev LPB : ℕ\nLPB = {}\n", live.lamports_per_byte).unwrap();
    writeln!(src, "abbrev PUPPET : ℕ\nPUPPET = {}\n", key_num(&PUPPET)).unwrap();
    writeln!(src, "abbrev TOKEN : ℕ\nTOKEN = {}\n", key_num(&Address::from_str(TOKEN).unwrap())).unwrap();
    writeln!(src, "abbrev PUPPET2 : ℕ\nPUPPET2 = {}\n", key_num(&PUPPET2)).unwrap();
    let (pro, pcode, pentry) = puppet_code();
    writeln!(src, "-- the puppet ELF as sBPF code (decoded by the harness), its rodata and entry\nabbrev PUPRO : List ℕ\nPUPRO = {}\n", antt_list(pro.iter().map(|b| b.to_string()))).unwrap();
    writeln!(src, "abbrev PUPCODE : List svm.sBPF.Isa.Insn\nPUPCODE = {}\n", antt_list(pcode.into_iter().map(|t| format!("({t})")))).unwrap();
    writeln!(src, "abbrev PUPENTRY : ℕ\nPUPENTRY = {pentry}\n").unwrap();
    // SHA-256 and the curve test, as a table of the derivations the vectors use
    let mut tbl = vec![];
    let mut curve = vec![];
    for v in &vs {
        for (seeds, prog) in &v.pdas {
            let mut pre: Vec<u8> = seeds.concat();
            pre.extend_from_slice(prog.as_ref());
            pre.extend_from_slice(b"ProgramDerivedAddress");
            let hash: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(&pre).into();
            let refs: Vec<&[u8]> = seeds.iter().map(|x| x.as_slice()).collect();
            if Address::create_program_address(&refs, prog).is_err() {
                curve.push(le_decimal(&hash));
            }
            tbl.push(format!("({}, {})", antt_list(pre.iter().map(|b| b.to_string())), le_decimal(&hash)));
        }
        for pre in &v.hashes {
            let hash: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(pre).into();
            tbl.push(format!("({}, {})", antt_list(pre.iter().map(|b| b.to_string())), le_decimal(&hash)));
        }
    }
    writeln!(src, "abbrev TBL : List (List ℕ × ℕ)\nTBL = {}\n", antt_list(tbl)).unwrap();
    writeln!(src, "abbrev CURVE : List ℕ\nCURVE = {}\n", antt_list(curve)).unwrap();
    src.push_str("look : List (List ℕ × ℕ) → List ℕ → ℕ\nlook [] a = 0\nlook ((p, v) ∷ r) a = cond (svm.Cpi.beqL p a) v (look r a)\n\n");
    src.push_str("SHA : svm.Runtime.Pda.Sha\nSHA = record { h = λ a. look TBL a % 115792089237316195423570985008687907853269984665640564039457584007913129639936; onCurve = λ k. svm.Account.mem k CURVE; lt = λ a. native.Nat.mod-lt _ omega }\n\n");
    let clock: solana_clock::Clock = new_svm(&live).get_sysvar();
    let i64u = |x: i64| (x as u64).to_string();
    writeln!(src, "abbrev CLOCK : List ℕ\nCLOCK = [ {}, {}, {}, {}, {} ]\n", clock.slot, i64u(clock.epoch_start_timestamp), clock.epoch, clock.leader_schedule_epoch, i64u(clock.unix_timestamp)).unwrap();
    let _ = CLOCK0.set([clock.slot, clock.epoch_start_timestamp as u64, clock.epoch, clock.leader_schedule_epoch, clock.unix_timestamp as u64]);
    src.push_str("-- the programs of the vectors: System, the two puppets, the SPL Token transfers; `f` bounds the CPI depth\n");
    src.push_str("-- an instruction's result: the accounts and the return data it leaves (program id, bytes)\n");
    src.push_str("-- a builtin leaves no return data and charges its fixed cost (System: 150)\n");
    src.push_str("abbrev noRet : ℕ → ℕ → Res Db → Res (Db × ℕ × List ℕ × ℕ)\nnoRet cu c r = bind (svm.Runtime.Budget.charge cu c) (λ m. bind r (λ d. ok (d, 0, [], m)))\n\n");
    src.push_str("runAt : List ℕ → ℕ → List ℕ → ℕ → Ix → Db → Res (Db × ℕ × List ℕ × ℕ)\nrunAt tx zero stack cu ix db = err 0\n");
    src.push_str("runAt tx (suc f) stack cu ix db = cond (eqb ix.prog 0) (noRet cu 150 (svm.Runtime.System.run ix db))\n");
    if std::env::args().any(|a| a == "--machine") {
        src.push_str("  (cond (eqb ix.prog PUPPET || eqb ix.prog PUPPET2) (svm.Runtime.Machine.runCode SHA CLOCK (record { code = PUPCODE; ro = PUPRO; entry = PUPENTRY }) 200000 (runAt tx f) tx stack cu ix db)\n");
    } else {
        src.push_str("  (cond (eqb ix.prog PUPPET || eqb ix.prog PUPPET2) (difftest.Puppet.runP SHA CLOCK (runAt tx f) tx stack cu ix db)\n");
    }
    src.push_str("  (noRet cu 0 (cond (eqb (svm.Bytes.rd 1 ix.ixd 0) 3) (svm.Spl.transfer ix db) (svm.Spl.transferChecked ix db))))\n\n");
    src.push_str("handler : List ℕ → Ix → Db → Res Db\nhandler tx ix db = bind (runAt tx 8 (ix.prog ∷ []) 1400000 ix db) (λ r. ok r.0)\n\n");
    // the fixtures' programs as machine code, and the modeled programs
    let mut done = BTreeSet::new();
    for v in &vs {
        for (_, path) in &v.programs {
            let n = prog_name(path);
            if !done.insert(n.clone()) { continue }
            let (ro, code, entry) = decode_elf(path);
            writeln!(src, "abbrev {n} : svm.Runtime.Machine.Code\n{n} = record {{ code = {}; ro = {}; entry = {entry} }}\n",
                antt_list(code.into_iter().map(|t| format!("({t})"))), antt_list(ro.iter().map(|b| b.to_string()))).unwrap();
        }
    }
    src.push_str("abbrev MODELS : ℕ → std.Option.Option ((Ix → Db → Res Db) × ℕ)\nMODELS p = cond (eqb p 0) (std.Option.some (svm.Runtime.System.run, 150))\n");
    src.push_str("  (cond (eqb p TOKEN) (std.Option.some ((λ ix db. cond (eqb (svm.Bytes.rd 1 ix.ixd 0) 3) (svm.Spl.transfer ix db) (svm.Spl.transferChecked ix db)), 0)) std.Option.none)\n\n");
    for (i, v) in vs.iter().enumerate() {
        model_vector(i, v, &payer, &mut src);
    }
    let model_dir = manifest().join("model");
    std::fs::write(model_dir.join("src/Vectors.antt"), &src).expect("write Vectors.antt");
    let chk = Command::new(&antt).current_dir(&model_dir).args(["check", "src"]).output().expect("run antt");
    if !chk.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&chk.stdout));
        eprintln!("{}", String::from_utf8_lossy(&chk.stderr));
        panic!("model vectors do not check");
    }

    // known divergences, each documented in docs/RUNTIME.md: they are reported, not failures.
    // The account-level model has none (D10 fixed in 055cf48). On the machine (--machine), a store
    // or syscall write past data_len that Agave answers by growing the account is refused (D13).
    const GROW: &str = "D13: the machine does not grow an account on a store past data_len";
    let machine_expected: &[(&str, &str)] = &[
        ("pup-grow-store-no-len", GROW), ("pup-grow-store-then-load", GROW), ("pup-grow-store-setlen", GROW),
        ("pup-store-past-reserved", GROW), ("pup-store-straddle-reserved", GROW),
        ("sca-memcpy-past-len-owned", GROW), ("sca-memcpy-past-len-owned-setlen", GROW),
    ];
    let expected: &[(&str, &str)] = if std::env::args().any(|a| a == "--machine") { machine_expected } else { &[] };
    let (mut pass, mut fail, mut known) = (0, 0, 0);
    let mut lite_cu = vec![];
    for (i, v) in vs.iter().enumerate() {
        let (lite, cu) = run_litesvm(&live, v);
        lite_cu.push(cu);
        let t = std::time::Instant::now();
        let out = Command::new(&antt).current_dir(&model_dir).args(["nf", "--step-limit", "4000000000", "--memory-limit", "48GiB", "src/Vectors.antt", &format!("v{i}")]).output().expect("antt nf");
        let ms = t.elapsed().as_millis();
        let model = parse_nf(&String::from_utf8_lossy(&out.stdout));
        if model == lite {
            pass += 1;
            println!("ok    {:32} {:>5} ms  {}", v.name, ms, lite.join(" "));
        } else if let Some((_, why)) = expected.iter().find(|(n, _)| *n == v.name) {
            known += 1;
            println!("known {:32} {:>5} ms  {why}\n  litesvm: {}\n  model:   {}", v.name, ms, lite.join(" "), model.join(" "));
        } else {
            fail += 1;
            println!("DIFF  {:32} {:>5} ms\n  litesvm: {}\n  model:   {}", v.name, ms, lite.join(" "), model.join(" "));
            if model.is_empty() {
                println!("  antt: {}", String::from_utf8_lossy(&out.stderr));
            }
        }
    }
    // CU pairs
    let mut cu_ok = 0;
    for (i, a) in vs.iter().enumerate() {
        let Some(stem) = a.name.strip_suffix("-a") else { continue };
        if !stem.starts_with("cu-") { continue }
        let Some(j) = vs.iter().position(|b| b.name == format!("{stem}-b")) else { continue };
        let mu = |k: usize| {
            let o = Command::new(&antt).current_dir(&model_dir).args(["nf", "src/Vectors.antt", &format!("u{k}")]).output().expect("antt nf");
            parse_nf(&String::from_utf8_lossy(&o.stdout)).last().cloned().unwrap_or_default().parse::<i64>().unwrap_or(-1)
        };
        let (ma, mb) = (mu(i), mu(j));
        let (la, lb) = (lite_cu[i] as i64, lite_cu[j] as i64);
        if lb - la == mb - ma {
            cu_ok += 1;
            println!("ok    {stem:32} CU difference {} (litesvm {la} → {lb}; model syscall charges {ma} → {mb})", lb - la);
        } else {
            fail += 1;
            println!("DIFF  {stem:32} CU difference litesvm {} ({la} → {lb}), model {} ({ma} → {mb})", lb - la, mb - ma);
        }
    }
    println!("{pass} agree, {known} known divergences (docs/RUNTIME.md), {cu_ok} CU pairs agree, {fail} unexpected differences");
    std::process::exit(if fail == 0 { 0 } else { 1 });
}
