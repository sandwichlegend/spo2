// Passes a server's sealed reading on to a Live Activity, or its sealed alert to an iPhone, through Apple. Only the iPhone can open them. It is here as
// only one place may hold the key that Apple wants. It keeps nothing. See docs/adr/0007-a-relay-for-live-activities.md.

import { p256 } from "@noble/curves/nist.js";

/// Apple gives an activity 4 KB in all.
const MOST = 4096;
/// After so many seconds without another reading, the activity says how old this one is.
const STALE = 120;
/// How long Apple may hold an alert for an iPhone that is out of reach.
const LATE = 60 * 60;
/// Apple takes a login for an hour, and refuses who makes new ones too often.
const LOGIN = 45 * 60;
/// What Apple says of an activity that has ended, an app that was removed, or one that isn't ours.
const GONE = ["BadDeviceToken", "DeviceTokenNotForTopic", "ExpiredToken", "Unregistered"];

const base64url = (bytes) => btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const encode = (value) => new TextEncoder().encode(typeof value === "string" ? value : JSON.stringify(value));

let made = { at: 0, login: "" };

/// The same for all copies of this program, as Cloudflare runs many: the time is rounded, and this kind of signature
/// has no random part. The one that browsers and Workers have built in does.
export async function login(env, now) {
  const at = Math.floor(now / LOGIN) * LOGIN;
  if (made.at !== at) {
    const der = Uint8Array.from(atob(env.APNS_KEY.replace(/-----[^-]+-----|\s/g, "")), (c) => c.charCodeAt(0));
    const key = await crypto.subtle.importKey("pkcs8", der, { name: "ECDSA", namedCurve: "P-256" }, true, ["sign"]);
    const { d } = await crypto.subtle.exportKey("jwk", key);
    const secret = Uint8Array.from(atob(d.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
    const text = `${base64url(encode({ alg: "ES256", kid: env.APNS_KEY_ID }))}.${base64url(encode({ iss: env.APNS_TEAM_ID, iat: at }))}`;
    made = { at, login: `${text}.${base64url(p256.sign(encode(text), secret))}` };
  }
  return made.login;
}

const say = (status, text) => new Response(`${text}\n`, { status });

export default {
  async fetch(request, env) {
    if (request.method !== "POST") return say(405, "This is where SpO2 sends readings and alerts for iPhones.");
    if (Number(request.headers.get("content-length") ?? Infinity) > MOST) return say(413, "too long");
    const { token, sealed, alert } = await request.json().catch(() => ({}));
    if (typeof token !== "string" || !/^[0-9a-f]{64,512}$/.test(token) || typeof sealed !== "string" || !/^[0-9a-f]+$/.test(sealed)) {
      return say(400, "not a reading");
    }
    if (!(await env.PACE.limit({ key: token })).success) return say(429, "too often");

    const now = Math.floor(Date.now() / 1000);
    // What the iPhone shows if it can't open the alert.
    const words = { title: "SpO2", body: "One of your computers is past a limit that you set." };
    const [type, topic, priority, life, body] = alert
      ? ["alert", env.APNS_TOPIC, "10", LATE, { aps: { alert: words, sound: "default", "mutable-content": 1 }, sealed }]
      // 10 would count towards what iOS allows an activity in an hour.
      : ["liveactivity", `${env.APNS_TOPIC}.push-type.liveactivity`, "5", STALE, { aps: { timestamp: now, event: "update", "stale-date": now + STALE, "content-state": { sealed } } }];
    const answer = await fetch(`https://${env.APNS_HOST}/3/device/${token}`, {
      method: "POST",
      headers: {
        authorization: `bearer ${await login(env, now)}`,
        "apns-push-type": type,
        "apns-topic": topic,
        "apns-priority": priority,
        // How long Apple may hold it for an iPhone that is out of reach.
        "apns-expiration": `${now + life}`,
      },
      body: JSON.stringify(body),
    });
    if (answer.ok) return say(200, "sent");
    const { reason } = await answer.json().catch(() => ({}));
    if (GONE.includes(reason)) return say(410, reason);
    // Never with the token, which is all it takes to reach an iPhone.
    console.error("Apple said", answer.status, reason);
    return say(502, reason ?? "no answer from Apple");
  },
};
