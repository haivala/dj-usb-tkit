import test from "node:test";
import assert from "node:assert/strict";
import {
  registerBackendJobEvents,
  unregisterBackendJobEvents,
  bindBeforeUnloadCleanup
} from "../components/playback/actions.mjs";

test("registerBackendJobEvents unregisters old listeners and stores new ones", async () => {
  let oldJobUnlistenCalls = 0;
  let oldPlaybackUnlistenCalls = 0;
  let newJobUnlistenCalls = 0;
  let newPlaybackUnlistenCalls = 0;

  const state = {
    unlistenJobEvent: () => { oldJobUnlistenCalls += 1; },
    unlistenPlaybackEvent: () => { oldPlaybackUnlistenCalls += 1; }
  };

  const ctx = {
    state,
    isTauriRuntime: () => true,
    loadBlockedActions: async () => {},
    getTauriEventListen: async () => async (eventName, handler) => {
      assert.equal(typeof handler, "function");
      if (eventName === "job:event") return () => { newJobUnlistenCalls += 1; };
      if (eventName === "playback:event") return () => { newPlaybackUnlistenCalls += 1; };
      if (eventName === "backend:log") return () => {};
      if (eventName === "jobs:blocked") return () => {};
      if (eventName === "library:listing-changed") return () => {};
      throw new Error(`unexpected event ${eventName}`);
    },
    handleJobEvent: () => {},
    handleBackendLogEvent: () => {}
  };
  await registerBackendJobEvents(ctx);

  assert.equal(oldJobUnlistenCalls, 1);
  assert.equal(oldPlaybackUnlistenCalls, 1);
  assert.equal(typeof state.unlistenJobEvent, "function");
  assert.equal(typeof state.unlistenPlaybackEvent, "function");

  await unregisterBackendJobEvents(ctx);
  assert.equal(newJobUnlistenCalls, 1);
  assert.equal(newPlaybackUnlistenCalls, 1);
  assert.equal(state.unlistenJobEvent, null);
  assert.equal(state.unlistenPlaybackEvent, null);
});

test("beforeunload handler triggers backend unlisten cleanup", async () => {
  let beforeUnloadHandler = null;
  let unregisterCalls = 0;

  bindBeforeUnloadCleanup({
    state: { unlistenJobEvent: () => { unregisterCalls += 1; } },
    window: {
      addEventListener: (name, handler) => {
        if (name === "beforeunload") beforeUnloadHandler = handler;
      }
    }
  });

  assert.equal(typeof beforeUnloadHandler, "function");
  beforeUnloadHandler();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(unregisterCalls, 1);
});
