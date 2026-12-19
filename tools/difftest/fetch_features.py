#!/usr/bin/env python3
"""Fetch the LIVE mainnet feature set and Rent sysvar, read-only, from the public RPC (no keys).

Every account owned by the Feature program is listed (getProgramAccounts); an account whose
bincode `Feature { activated_at: Option<u64> }` is `Some(slot)` is an ACTIVE feature. Writes
`mainnet-features.txt`: a header with the RPC slot, then `<feature id> <activation slot>` lines.
Also saves the ELF that mainnet runs for each program in PROGRAMS (upgradeable loader: the
programdata account after its 45-byte header) to mainnet-elf/<name>.so, so the harness runs the
deployed bytes rather than LiteSVM's bundled copies.
Usage: python3 -I fetch_features.py [out_file]
"""
import base64, json, os, struct, sys, urllib.request

RPC = "https://api.mainnet-beta.solana.com"
FEATURE_PROGRAM = "Feature111111111111111111111111111111111111"
PROGRAMS = {"token": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"}
B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def b58(b):
    n, s = int.from_bytes(b, "big"), ""
    while n:
        n, r = divmod(n, 58)
        s = B58[r] + s
    return "1" * (len(b) - len(b.lstrip(b"\0"))) + s


def fetch_elf(name, program_id):
    acct = rpc("getAccountInfo", [program_id, {"encoding": "base64"}])["value"]
    data = base64.b64decode(acct["data"][0])
    programdata = b58(data[4:36])
    raw = base64.b64decode(rpc("getAccountInfo", [programdata, {"encoding": "base64"}])["value"]["data"][0])
    os.makedirs("mainnet-elf", exist_ok=True)
    with open(f"mainnet-elf/{name}.so", "wb") as f:
        f.write(raw[45:])
    return programdata, struct.unpack("<Q", raw[4:12])[0]


def rpc(method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(RPC, body, {"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        out = json.load(r)
    if "error" in out:
        raise SystemExit(f"RPC error: {out['error']}")
    return out["result"]


def main():
    out_file = sys.argv[1] if len(sys.argv) > 1 else "mainnet-features.txt"
    res = rpc("getProgramAccounts", [FEATURE_PROGRAM, {"encoding": "base64", "withContext": True}])
    slot = res["context"]["slot"]
    version = rpc("getVersion", [])
    active, pending = [], 0
    for acc in res["value"]:
        data = base64.b64decode(acc["account"]["data"][0])
        if len(data) >= 9 and data[0] == 1:
            active.append((acc["pubkey"], struct.unpack("<Q", data[1:9])[0]))
        else:
            pending += 1
    active.sort()
    rent = rpc("getAccountInfo", ["SysvarRent111111111111111111111111111111111", {"encoding": "base64"}])
    rent_hex = base64.b64decode(rent["value"]["data"][0]).hex()
    with open(out_file, "w") as f:
        f.write(f"# live mainnet-beta feature set, fetched from {RPC} at slot {slot}\n")
        f.write(f"# rpc node: solana-core {version.get('solana-core')}, feature-set {version.get('feature-set')}\n")
        f.write(f"# {len(active)} active, {pending} accounts not yet activated (excluded)\n")
        f.write(f"# rent-sysvar {rent_hex}\n")
        for k, s in active:
            f.write(f"{k} {s}\n")
    print(f"{out_file}: {len(active)} active features at slot {slot} ({pending} pending)")
    for name, pid in PROGRAMS.items():
        pd, dslot = fetch_elf(name, pid)
        print(f"mainnet-elf/{name}.so: {pid} (programdata {pd}, deployed at slot {dslot})")


if __name__ == "__main__":
    main()
