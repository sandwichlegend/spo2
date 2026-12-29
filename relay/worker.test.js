import assert from "node:assert";
import { test } from "node:test";
import worker, { login } from "./worker.js";

const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"]);
const pem = Buffer.from(await crypto.subtle.exportKey("pkcs8", pair.privateKey)).toString("base64");
const env = {
  APNS_KEY: pem, APNS_KEY_ID: "KEY", APNS_TEAM_ID: "TEAM",
  APNS_HOST: "apple", APNS_TOPIC: "topic", PACE: { limit: async () => ({ success: true }) },
};

test("Apple can check the login", async () => {
  const [head, body, signature] = (await login(env, 1_800_000_000)).split(".");
  const signed = new TextEncoder().encode(`${head}.${body}`);
  assert(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pair.publicKey, Buffer.from(signature, "base64url"), signed));
});

test("a server learns that an activity ended, and not of other trouble", async () => {
  const post = async (reason, body = { token: "ab".repeat(40), sealed: "00ff" }) => {
    globalThis.fetch = async () => Response.json({ reason }, { status: reason ? 400 : 200 });
    const text = JSON.stringify(body);
    return (await worker.fetch(new Request("https://relay", { method: "POST", body: text, headers: { "content-length": text.length } }), env)).status;
  };
  assert.equal(await post(), 200);
  assert.equal(await post("Unregistered", { token: "ab".repeat(32), sealed: "00ff", alert: true }), 410);
  assert.equal(await post("Unregistered"), 410);
  assert.equal(await post("TooManyProviderTokenUpdates"), 502);
  assert.equal(await post(undefined, { token: "../x", sealed: "00ff" }), 400);
  assert.equal(await post(undefined, { token: "ab".repeat(40), sealed: '{"cpu":12}' }), 400);
});
