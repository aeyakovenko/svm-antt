// Build InsuranceModule instructions with percolator-cli's own builders (src/lean/insurance-module.ts).
// usage: PERCOLATOR_CLI=<path to percolator-cli> <cli>/node_modules/.bin/tsx tools/sbpf/ins-cli.mts < requests.json
// requests: [{op: "close"|"cancel"|"request", prog, receipt, owner, market?, cooldown?, delay?, kind?, shares?}]
// (keys as 64-hex); prints [{data: hex, keys: [{key: hex, signer, writable}]}] or {error} per request.
import { createRequire } from "node:module";
const cli = process.env.PERCOLATOR_CLI;
if (!cli) throw new Error("set PERCOLATOR_CLI");
const { PublicKey } = createRequire(`${cli}/package.json`)("@solana/web3.js");
const m = await import(`${cli}/src/lean/insurance-module.ts`);
const pk = (h: string) => new PublicKey(Buffer.from(h, "hex"));
const reqs = JSON.parse(await new Promise<string>((res) => { let s = ""; process.stdin.on("data", (d) => (s += d)); process.stdin.on("end", () => res(s)); }));
const out = reqs.map((r: any) => {
  try {
    const prog = pk(r.prog);
    const ix = r.op === "close" ? m.insCloseReceipt(prog, { receipt: pk(r.receipt), owner: pk(r.owner) })
      : r.op === "cancel" ? m.insCancelWithdraw(prog, { receipt: pk(r.receipt), owner: pk(r.owner) })
      : m.insRequestWithdraw(prog, { market: pk(r.market), receipt: pk(r.receipt), owner: pk(r.owner),
          poolCooldownSlots: BigInt(r.cooldown), poolWithdrawDelaySlots: BigInt(r.delay), poolKind: r.kind, shares: BigInt(r.shares) });
    return { data: Buffer.from(ix.data).toString("hex"),
      keys: ix.keys.map((k: any) => ({ key: Buffer.from(k.pubkey.toBytes()).toString("hex"), signer: k.isSigner, writable: k.isWritable })) };
  } catch (e: any) { return { error: String(e?.message ?? e) }; }
});
console.log(JSON.stringify(out));
