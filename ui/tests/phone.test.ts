import { test } from "node:test";
import assert from "node:assert/strict";
import { home, noted, tunnel } from "../src/mobile/note.ts";

/** Written by the PC, see notes_can_only_be_read_with_the_key in phones.rs. */
const NOTE = "HS80L7+vXx9eYvDf6gbIUjL9ohHYlzrr+b+rUn2ZZitBmhm96lNcSkuWvIzRhgb/boZ2AdpfjY2FmPUcG5S1noskVJRXqc1LtO5RAWqaQZsi66hvXHv1Es3f+s3mpH8ocJbgldw6XhZmO3wTUeGzDnpaPGE=";

test("the phone reads the note of the PC, and only that one", async () => {
  let asked = "";
  globalThis.fetch = (async (u: string) => {
    asked = u;
    return new Response([{ event: "open" }, { event: "message", message: NOTE }, { event: "message", message: "aGVsbG8gdGhlcmUsIHRoaXMgaXMgbm90IGZyb20gdGhlIFBD" }].map((x) => JSON.stringify(x)).join("\n"));
  }) as typeof fetch;
  assert.deepEqual(await noted("sample"), { url: "https://nice-cat-9.trycloudflare.com", lan: ["192.168.1.20:4519"] });
  assert.match(asked, /^https:\/\/ntfy\.sh\/lumus[0-9a-f]{40}\/json\?/);
  assert.equal(await noted("another key"), null);
});
test("only places at home and tunnels of Lumus", () => {
  for (const p of ["192.168.1.20:4519", "gage-pc.local:4519"]) assert.ok(home(p), p);
  for (const p of ["evil.com:443", "192.168.1.20", "a b.local:1", 5, null]) assert.ok(!home(p), String(p));
  assert.equal(tunnel("https://a-b.trycloudflare.com"), "https://a-b.trycloudflare.com");
  for (const u of ["http://a.trycloudflare.com", "https://trycloudflare.com.evil.io", "https://a.trycloudflare.com/x", null]) assert.equal(tunnel(u), "", String(u));
});
