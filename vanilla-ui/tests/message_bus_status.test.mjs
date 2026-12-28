import test from "node:test";
import assert from "node:assert/strict";
import { createEventLogStore } from "../event_log.mjs";
import { emitStatus } from "../message_bus.mjs";
import { storeEventLogEntry } from "../components/event-log/actions.mjs";

function makeStatusCtx() {
  const appended = [];
  const store = createEventLogStore();
  const ctx = {
    state: { startupPhase: true, activeTab: "usb", eventLogUnseenErrors: 0 },
    el: {
      statusText: {
        ownerDocument: { createTextNode: (text) => text },
        replaceChildren() {}
      }
    },
    eventLogStore: store,
    isTauriRuntime: () => true,
    invoke: async (_command, payload) => { appended.push(payload.message); },
    renderEventLogBadge() {}
  };
  ctx.storeEventLogEntry = (entry) => storeEventLogEntry(ctx, entry);
  return { ctx, appended, store };
}

test("distinct startup status messages are logged separately", () => {
  const { ctx, appended, store } = makeStatusCtx();
  emitStatus(ctx, "USB root selected");
  emitStatus(ctx, "Checking USB...");
  emitStatus(ctx, "Diagnostics complete");

  assert.deepEqual(
    store.list().map((entry) => entry.message),
    ["USB root selected", "Checking USB...", "Diagnostics complete"]
  );
  assert.equal(appended.length, 3);
  assert.ok(appended[0].includes("USB root selected"));
  assert.ok(appended[1].includes("Checking USB..."));
  assert.ok(appended[2].includes("Diagnostics complete"));
});

test("repeated identical startup status coalesces without logging stale text", () => {
  const { ctx, appended, store } = makeStatusCtx();
  emitStatus(ctx, "Checking USB...");
  emitStatus(ctx, "Checking USB...");

  assert.equal(store.list().length, 1);
  assert.equal(store.list()[0].count, 2);
  assert.equal(store.list()[0].message, "Checking USB...");
  assert.equal(appended.length, 2);
  assert.ok(appended.every((line) => line.includes("Checking USB...")));
});

test("event log messages keep their line breaks", () => {
  const store = createEventLogStore();
  store.push({
    level: "warn",
    source: "library",
    code: "library.warning-duplicate-file",
    message: "Same file in multiple places:\n\n  1. /a\n  2. /b\n\n  The library uses the first file. Either copy can be safely deleted."
  });

  assert.equal(
    store.list()[0].message,
    "Same file in multiple places:\n\n1. /a\n2. /b\n\nThe library uses the first file. Either copy can be safely deleted."
  );
});
