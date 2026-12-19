//! difftest puppet: executes a script of raw operations on its serialized input (ABI v1, aligned
//! loader). No deserialization library: every pointer is computed from the buffer as Agave lays
//! it out, so the runtime's checks (deserialization, SIMD-0460 region rules, CPI sync) are what
//! decide the outcome.
//!
//! Script (instruction data), a sequence of ops, all integers little-endian:
//!   0x01 SETLAM  i:u8 v:u64            lamports of account i := v
//!   0x02 STORE   i:u8 off:u32 n:u8 v:u64  the n low bytes of v (LE) at data(i)+off (may be past data_len)
//!   0x03 LOAD    i:u8 off:u32 n:u8      volatile load of n bytes at data(i)+off
//!   0x04 OWNER   i:u8 k:[32]            owner of account i := k
//!   0x05 SETLEN  i:u8 v:u64             serialized data_len of account i := v (realloc)
//!   0x06 CPI     p:u8 m:u8 (i:u8 f:u8)*m dl:u16 d*dl s:u8 (q:u8 (l:u8 b*l)*q)*s
//!                 invoke program account p with metas (f bit0 signer, bit1 writable), data d,
//!                 and s signer-seed lists; all non-duplicate accounts are passed as infos
//!   0x07 FAIL    c:u32                  return Custom(c)
//!   0x08 SETRET  n:u16 b*n              sol_set_return_data
//!   0x11 CPI2    ns:u8 skip*ns nl:u8 (i:u8 len:u64)*nl, then op 6's operands: a CPI that passes no
//!                                          info for the skipped account indexes and overrides the
//!                                          info data_len of the listed ones
//!   A 256-byte, 8-aligned stack scratch buffer serves the syscall ops:
//!   0x0A LDS     i:u8 off:u32 n:u8 s:u8   scratch[s..s+n] := data(i)[off..off+n] (byte loads)
//!   0x0B STS     i:u8 off:u32 n:u8 s:u8   data(i)[off..off+n] := scratch[s..s+n] (byte stores)
//!   0x0C SYS     id:u8 f:u8 g:u8 a1..a5:u64  syscall `id` with args a1..a5; arg k is a scratch
//!                                          pointer (scratch + ak) when bit k-1 of f is set, an
//!                                          account-data pointer (data(ak >> 32) + (ak & 0xffffffff))
//!                                          when bit k-1 of g is set; r0 is written to scratch[248..256]
//!                                          ids: 1 clock, 2 memcpy, 3 memmove, 4 memset, 5 memcmp,
//!                                          6 set_return_data, 7 get_return_data, 8 sha256,
//!                                          9 create_program_address, 10 try_find_program_address,
//!                                          11 log_64
//!   0x0D PTR     s1:u8 s2:u8              scratch[s1..s1+8] := le(scratch + s2)
//!   0x0E SETS    s:u8 n:u8 b*n            scratch[s..s+n] := b
//!   0x0F APTR    s:u8 i:u8 off:u32        scratch[s..s+8] := le(data(i) + off)
//!   0x10 TAIL    i:u8 off:u32             data(i)[off..] := the 8 * n bytes after the program id
//!                                          rounded up to 8 (the SIMD-0449 account-pointer array),
//!                                          then le(input) (the input's own address)
#![no_std]

const MAX_ACCTS: usize = 32;
const MAX_PERMITTED_DATA_INCREASE: usize = 10240;

#[repr(C)]
struct SolAccountMeta { pubkey: *const u8, is_writable: bool, is_signer: bool }
#[repr(C)]
struct SolInstruction { program_id: *const u8, accounts: *const SolAccountMeta, accounts_len: u64, data: *const u8, data_len: u64 }
#[repr(C)]
#[derive(Clone, Copy)]
struct SolAccountInfo { key: *const u8, lamports: *mut u64, data_len: u64, data: *mut u8, owner: *const u8, rent_epoch: u64, is_signer: bool, is_writable: bool, executable: bool }
#[repr(C)]
#[derive(Clone, Copy)]
struct SolBytes { addr: *const u8, len: u64 }

use solana_define_syscall::define_syscall;
define_syscall!(fn sol_invoke_signed_c(ix: *const u8, infos: *const u8, n_infos: u64, seeds: *const u8, n_seeds: u64) -> u64);
define_syscall!(fn sol_set_return_data(data: *const u8, len: u64));
define_syscall!(fn sol_get_clock_sysvar(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_memcpy_(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_memmove_(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_memset_(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_memcmp_(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_get_return_data(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_sha256(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_create_program_address(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_try_find_program_address(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);
define_syscall!(fn sol_log_64_(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64);


#[derive(Clone, Copy)]
struct Acc { hdr: *mut u8 }
impl Acc {
    unsafe fn key(&self) -> *const u8 { self.hdr.add(8) }
    unsafe fn owner(&self) -> *mut u8 { self.hdr.add(40) }
    unsafe fn lamports(&self) -> *mut u64 { self.hdr.add(72) as *mut u64 }
    unsafe fn data_len(&self) -> *mut u64 { self.hdr.add(80) as *mut u64 }
    unsafe fn data(&self) -> *mut u8 { self.hdr.add(88) }
}

unsafe fn rd_u64(p: *const u8) -> u64 { core::ptr::read_unaligned(p as *const u64) }
unsafe fn rd_u32(p: *const u8) -> u32 { core::ptr::read_unaligned(p as *const u32) }
unsafe fn rd_u16(p: *const u8) -> u16 { core::ptr::read_unaligned(p as *const u16) }

#[no_mangle]
pub unsafe extern "C" fn entrypoint(input: *mut u8) -> u64 {
    let n = rd_u64(input) as usize;
    let mut accs = [Acc { hdr: core::ptr::null_mut() }; MAX_ACCTS];
    let mut p = input.add(8);
    for i in 0..n {
        let dup = *p;
        if dup != 0xff {
            accs[i] = accs[dup as usize];
            p = p.add(8);
        } else {
            accs[i] = Acc { hdr: p };
            // the ORIGINAL data_len fixes the slot size (the program may change the field)
            let len = rd_u64(p.add(80)) as usize;
            let pad = (8 - len % 8) % 8;
            p = p.add(88 + len + MAX_PERMITTED_DATA_INCREASE + pad + 8);
        }
    }
    let dlen = rd_u64(p) as usize;
    let mut d = p.add(8);
    let end = d.add(dlen);
    let tail = { let t = end.add(32) as usize; ((t + 7) & !7) as *const u8 };
    let mut scratch = [0u64; 32];
    let sp = scratch.as_mut_ptr() as *mut u8;
    let mut infos = [SolAccountInfo { key: core::ptr::null(), lamports: core::ptr::null_mut(), data_len: 0, data: core::ptr::null_mut(), owner: core::ptr::null(), rent_epoch: 0, is_signer: false, is_writable: false, executable: false }; MAX_ACCTS];
    while d < end {
        let op = *d;
        d = d.add(1);
        match op {
            1 => { let a = accs[*d as usize]; *a.lamports() = rd_u64(d.add(1)); d = d.add(9); }
            2 => {
                let a = accs[*d as usize]; let off = rd_u32(d.add(1)) as usize; let k = *d.add(5) as usize;
                let v = rd_u64(d.add(6));
                for j in 0..k { core::ptr::write_volatile(a.data().add(off + j), (v >> (8 * j)) as u8); }
                d = d.add(14);
            }
            3 => {
                let a = accs[*d as usize]; let off = rd_u32(d.add(1)) as usize; let k = *d.add(5) as usize;
                let mut acc = 0u8;
                for j in 0..k { acc ^= core::ptr::read_volatile(a.data().add(off + j)); }
                core::hint::black_box(acc);
                d = d.add(6);
            }
            4 => { let a = accs[*d as usize]; for j in 0..32 { *a.owner().add(j) = *d.add(1 + j); } d = d.add(33); }
            5 => { let a = accs[*d as usize]; *a.data_len() = rd_u64(d.add(1)); d = d.add(9); }
            6 | 17 => {
                // op 17: ns:u8 skip*ns nl:u8 (idx:u8 len:u64)*nl, then op 6's body
                let mut skip = [false; MAX_ACCTS];
                let mut ovr: [Option<u64>; MAX_ACCTS] = [None; MAX_ACCTS];
                if op == 17 {
                    let ns = *d as usize;
                    for j in 0..ns { skip[*d.add(1 + j) as usize] = true; }
                    d = d.add(1 + ns);
                    let nl = *d as usize;
                    for j in 0..nl { ovr[*d.add(1 + 9 * j) as usize] = Some(rd_u64(d.add(2 + 9 * j))); }
                    d = d.add(1 + 9 * nl);
                }
                let prog = accs[*d as usize];
                let m = *d.add(1) as usize;
                d = d.add(2);
                let mut mbuf: [core::mem::MaybeUninit<SolAccountMeta>; MAX_ACCTS] = core::mem::MaybeUninit::uninit().assume_init();
                for j in 0..m {
                    let a = accs[*d as usize]; let f = *d.add(1);
                    mbuf[j] = core::mem::MaybeUninit::new(SolAccountMeta { pubkey: a.key(), is_writable: f & 2 != 0, is_signer: f & 1 != 0 });
                    d = d.add(2);
                }
                let idl = rd_u16(d) as usize;
                let idata = d.add(2);
                d = d.add(2 + idl);
                // signer seeds
                let s = *d as usize;
                d = d.add(1);
                let mut seeds: [SolBytes; 64] = [SolBytes { addr: core::ptr::null(), len: 0 }; 64];
                let mut signers: [SolBytes; 8] = [SolBytes { addr: core::ptr::null(), len: 0 }; 8];
                let mut used = 0usize;
                for t in 0..s {
                    let q = *d as usize;
                    d = d.add(1);
                    signers[t] = SolBytes { addr: seeds.as_ptr().add(used) as *const u8, len: q as u64 };
                    for _ in 0..q {
                        let l = *d as usize;
                        seeds[used] = SolBytes { addr: d.add(1), len: l as u64 };
                        used += 1;
                        d = d.add(1 + l);
                    }
                }
                // one info per distinct account, in input order
                let mut ni = 0usize;
                for i in 0..n {
                    let a = accs[i];
                    if skip[i] { continue; }
                    let mut seen = false;
                    for j in 0..ni { if infos[j].key == a.key() as *const u8 { seen = true; } }
                    if seen { continue; }
                    infos[ni] = SolAccountInfo { key: a.key(), lamports: a.lamports(), data_len: ovr[i].unwrap_or(*a.data_len()), data: a.data(), owner: a.owner(), rent_epoch: u64::MAX, is_signer: *a.hdr.add(1) != 0, is_writable: *a.hdr.add(2) != 0, executable: *a.hdr.add(3) != 0 };
                    ni += 1;
                }
                let ix = SolInstruction { program_id: prog.key(), accounts: mbuf.as_ptr() as *const SolAccountMeta, accounts_len: m as u64, data: idata, data_len: idl as u64 };
                let r = sol_invoke_signed_c(&ix as *const SolInstruction as *const u8, infos.as_ptr() as *const u8, ni as u64, signers.as_ptr() as *const u8, s as u64);
                if r != 0 { return r; }
                // the runtime updates the serialized data_len of accounts the callee resized
            }
            7 => { return rd_u32(d) as u64; }
            8 => { let k = rd_u16(d) as usize; sol_set_return_data(d.add(2), k as u64); d = d.add(2 + k); }
            10 => {
                let a = accs[*d as usize]; let off = rd_u32(d.add(1)) as usize; let k = *d.add(5) as usize; let s = *d.add(6) as usize;
                for j in 0..k { core::ptr::write_volatile(sp.add(s + j), core::ptr::read_volatile(a.data().add(off + j))); }
                d = d.add(7);
            }
            11 => {
                let a = accs[*d as usize]; let off = rd_u32(d.add(1)) as usize; let k = *d.add(5) as usize; let s = *d.add(6) as usize;
                for j in 0..k { core::ptr::write_volatile(a.data().add(off + j), core::ptr::read_volatile(sp.add(s + j))); }
                d = d.add(7);
            }
            12 => {
                let id = *d; let f = *d.add(1); let g = *d.add(2);
                let mut a = [0u64; 5];
                for k in 0..5 {
                    let v = rd_u64(d.add(3 + 8 * k));
                    a[k] = if f & (1 << k) != 0 { (sp as u64) + v }
                        else if g & (1 << k) != 0 { (accs[(v >> 32) as usize].data() as u64) + (v & 0xffff_ffff) }
                        else { v };
                }
                d = d.add(43);
                let r = match id {
                    1 => sol_get_clock_sysvar(a[0], a[1], a[2], a[3], a[4]),
                    2 => sol_memcpy_(a[0], a[1], a[2], a[3], a[4]),
                    3 => sol_memmove_(a[0], a[1], a[2], a[3], a[4]),
                    4 => sol_memset_(a[0], a[1], a[2], a[3], a[4]),
                    5 => sol_memcmp_(a[0], a[1], a[2], a[3], a[4]),
                    6 => { sol_set_return_data(a[0] as *const u8, a[1]); 0 }
                    7 => sol_get_return_data(a[0], a[1], a[2], a[3], a[4]),
                    8 => sol_sha256(a[0], a[1], a[2], a[3], a[4]),
                    9 => sol_create_program_address(a[0], a[1], a[2], a[3], a[4]),
                    10 => sol_try_find_program_address(a[0], a[1], a[2], a[3], a[4]),
                    11 => sol_log_64_(a[0], a[1], a[2], a[3], a[4]),
                    _ => return 2u64 << 32,
                };
                core::ptr::write_unaligned(sp.add(248) as *mut u64, r);
            }
            13 => { let s1 = *d as usize; let s2 = *d.add(1) as usize; core::ptr::write_unaligned(sp.add(s1) as *mut u64, (sp as u64) + s2 as u64); d = d.add(2); }
            15 => { let s = *d as usize; let a = accs[*d.add(1) as usize]; let off = rd_u32(d.add(2)) as u64;
                core::ptr::write_unaligned(sp.add(s) as *mut u64, (a.data() as u64) + off); d = d.add(6); }
            16 => { let a = accs[*d as usize]; let off = rd_u32(d.add(1)) as usize;
                for j in 0..(8 * n) { core::ptr::write_volatile(a.data().add(off + j), *tail.add(j)); }
                core::ptr::write_unaligned(a.data().add(off + 8 * n) as *mut u64, input as u64);
                d = d.add(5); }
            14 => { let s = *d as usize; let k = *d.add(1) as usize; for j in 0..k { *sp.add(s + j) = *d.add(2 + j); } d = d.add(2 + k); }
            _ => { return 2u64 << 32; } // InvalidArgument
        }
    }
    0
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }
