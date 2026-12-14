"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const { test } = require("node:test");
const { runInNewContext } = require("node:vm");

const parentOrigin = "https://script.google.com";
const origin = "https://example-script.googleusercontent.com";
const relay = readFileSync(join(__dirname, "../src-tauri/frontend/google.js"), "utf8")
  .replace("__SELFTEST__", "false")
  .replace("__GENERATION__", '"session"')
  .replace("__DEPLOYMENT__", '"/macros/s/example/exec"');

test("HTML Service can reopen its document without losing or duplicating the relay", () => {
  const document = {};
  const listeners = new Set();
  const forwarded = [];
  const received = [];
  const top = {postMessage: (msg, target) => forwarded.push([msg, target])};
  const window = {
    top,
    addEventListener(type, cb) {
      if (type === "message") listeners.add(cb);
    },
    postMessage: (msg, target) => received.push([msg, target])
  };
  let onRootChange;
  class MutationObserver {
    constructor(cb) { this.cb = cb; }
    observe(target, options) {
      assert.equal(target, document);
      assert.equal(options.childList, true);
      assert.ok(!options.subtree);
      onRootChange = this.cb;
    }
  }
  runInNewContext(relay, {window, location: {origin}, document, MutationObserver, URL});
  const emit = event => listeners.forEach(cb => cb(event));
  // document.open() clears the Window's registered event handlers.
  listeners.clear();
  onRootChange();
  onRootChange();
  const ready = {source: "sproutg-bridge", type: "BRIDGE_READY"};
  emit({origin, source: window, data: ready});
  assert.equal(forwarded.length, 1);
  assert.equal(forwarded[0][0].message, ready);
  assert.equal(forwarded[0][1], parentOrigin);
  const command = {source: "sproutg-desktop", type: "PING", bridgeNonce: "session"};
  const data = {sgRelay: "session", command};
  emit({origin: "https://example.org", source: top, data});
  emit({origin: parentOrigin, source: {}, data});
  emit({origin: parentOrigin, source: top, data: {...data, sgRelay: "old"}});
  assert.equal(received.length, 0);
  emit({origin: parentOrigin, source: top, data});
  assert.deepEqual(received, [[command, origin]]);
});
