import assert from "node:assert/strict";
import { test } from "node:test";
import { candidates, isPrivateHost, needsWarning, normalize } from "../www/address.js";

test("normalize keeps scheme, host, port and path only", () => {
  assert.equal(normalize("HTTP://Media.Example.com:8420/"), "http://media.example.com:8420");
  assert.equal(normalize("https://example.com/truckbed/?a=1#x"), "https://example.com/truckbed");
  assert.equal(normalize("https://example.com:443"), "https://example.com");
  assert.equal(normalize("ftp://example.com"), null);
  assert.equal(normalize("https://user:secret@example.com"), null);
  assert.equal(normalize("not a url"), null);
});

test("a typed scheme is the only candidate", () => {
  assert.deepEqual(candidates(" http://192.168.1.10:8420/ "), ["http://192.168.1.10:8420"]);
  assert.deepEqual(candidates("https://media.example.com"), ["https://media.example.com"]);
  assert.deepEqual(candidates("javascript://alert(1)"), []);
  assert.deepEqual(candidates("file:///etc/passwd"), []);
});

test("without a scheme: https, then http, then http on the default port", () => {
  assert.deepEqual(candidates("media.example.com"), [
    "https://media.example.com",
    "http://media.example.com",
    "http://media.example.com:8420",
  ]);
  assert.deepEqual(candidates("192.168.1.10:8420"), ["https://192.168.1.10:8420", "http://192.168.1.10:8420"]);
  assert.deepEqual(candidates("[fd00::1]"), ["https://[fd00::1]", "http://[fd00::1]", "http://[fd00::1]:8420"]);
});

test("nothing usable gives no candidates", () => {
  assert.deepEqual(candidates(""), []);
  assert.deepEqual(candidates("   "), []);
  assert.deepEqual(candidates("my server"), []);
});

test("private hosts", () => {
  for (const host of [
    "localhost",
    "10.0.2.2",
    "127.0.0.1",
    "169.254.10.1",
    "172.16.0.1",
    "172.31.255.255",
    "192.168.0.10",
    "100.64.0.1",
    "100.127.255.254",
    "nas",
    "nas.local",
    "media.lan",
    "server.home.arpa",
    "box.tailnet-name.ts.net",
    "NAS.Local.",
    "[::1]",
    "[fd12:3456::1]",
    "[fe80::1]",
  ]) {
    assert.equal(isPrivateHost(host), true, host);
  }
});

test("public hosts", () => {
  for (const host of [
    "media.example.com",
    "8.8.8.8",
    "172.15.0.1",
    "172.32.0.1",
    "192.169.0.1",
    "100.63.255.255",
    "100.128.0.1",
    "11.0.0.1",
    "local.example.com",
    "[2001:db8::1]",
    "[fec0::1]",
  ]) {
    assert.equal(isPrivateHost(host), false, host);
  }
});

test("only plain http to a public address needs a warning", () => {
  assert.equal(needsWarning("http://media.example.com"), true);
  assert.equal(needsWarning("http://8.8.8.8:8420"), true);
  assert.equal(needsWarning("https://media.example.com"), false);
  assert.equal(needsWarning("http://192.168.1.10:8420"), false);
  assert.equal(needsWarning("http://nas:8420"), false);
});
