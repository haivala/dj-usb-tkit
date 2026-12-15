import test from "node:test";
import assert from "node:assert/strict";
import { makeTestCtx } from "./test_helpers.mjs";
import { applyUsbAutoconnectState } from "../components/usb/autoconnect.mjs";

test("stale autoconnect generations are ignored", () => {
  const ctx = makeTestCtx();
  ctx.state.usbAutoconnectGeneration = 5;
  ctx.state.usbDrives = [{ id: "keep", rootPath: "/keep", label: "Keep", mounted: true, known: true, canForget: true }];
  applyUsbAutoconnectState(ctx, { generation: 4, drives: [], selection: {} });
  assert.equal(ctx.state.usbAutoconnectGeneration, 5);
  assert.equal(ctx.state.usbDrives[0].id, "keep");
});

test("disconnected selection keeps the saved root and shows the disconnected style", () => {
  const ctx = makeTestCtx();
  applyUsbAutoconnectState(ctx, {
    generation: 1,
    drives: [],
    selection: { rootPath: "/Volumes/USB-TEST", name: "Club Stick", connected: false, valid: false },
  });
  assert.equal(ctx.state.usbRoot, "/Volumes/USB-TEST");
  assert.equal(ctx.state.usbRootConnected, false);
  assert.equal(ctx.state.usbRootValid, false);
  assert.equal(ctx.state.usbDeviceName, "Club Stick");
  assert.equal(ctx.el.usbRootPathText.textContent, "Club Stick");
  assert.ok(ctx.el.usbRootPathText.classList.contains("usb-path-disconnected"));
  assert.ok(!ctx.el.usbRootPathText.classList.contains("usb-path-valid"));
});

test("unknown mounted drives render without a prune button", () => {
  const ctx = makeTestCtx();
  applyUsbAutoconnectState(ctx, {
    generation: 1,
    drives: [
      { id: "mount:/Volumes/NEW", rootPath: "/Volumes/NEW", label: null, mounted: true, known: false, canForget: false },
    ],
    selection: {},
  });
  const row = ctx.el.usbRecentList.querySelector(".usb-cfg-recent-item");
  assert.ok(row);
  assert.ok(row.classList.contains("usb-cfg-recent-mounted"));
  assert.equal(row.querySelector(".usb-cfg-recent-btn").textContent, "/Volumes/NEW");
  assert.ok(row.querySelector(".usb-cfg-recent-prune-btn").classList.contains("hidden"));
});

test("the connected drive in the recent list gets the app accent class", () => {
  const ctx = makeTestCtx();
  const drives = [
    { id: "a", rootPath: "/Volumes/A", label: "A", mounted: true, known: true, canForget: true },
    { id: "b", rootPath: "/Volumes/B", label: "B", mounted: true, known: true, canForget: true },
  ];
  applyUsbAutoconnectState(ctx, {
    generation: 1,
    drives,
    selection: { rootPath: "/Volumes/A", name: "A", connected: true, valid: true },
  });
  const rows = () => [...ctx.el.usbRecentList.querySelectorAll(".usb-cfg-recent-item")];
  assert.ok(rows()[0].classList.contains("usb-cfg-recent-connected"));
  assert.equal(rows()[0].querySelector(".usb-cfg-recent-btn").getAttribute("aria-current"), "true");
  assert.ok(!rows()[1].classList.contains("usb-cfg-recent-connected"));
  assert.equal(rows()[1].querySelector(".usb-cfg-recent-btn").getAttribute("aria-current"), null);

  // A selection-only refresh moves the accent without resending the drive list.
  applyUsbAutoconnectState(ctx, {
    generation: 2,
    selection: { rootPath: "/Volumes/B", name: "B", connected: true, valid: true },
  });
  assert.ok(!rows()[0].classList.contains("usb-cfg-recent-connected"));
  assert.equal(rows()[0].querySelector(".usb-cfg-recent-btn").getAttribute("aria-current"), null);
  assert.ok(rows()[1].classList.contains("usb-cfg-recent-connected"));
  assert.equal(rows()[1].querySelector(".usb-cfg-recent-btn").getAttribute("aria-current"), "true");
});

test("connected state refresh without selectionData keeps the diagnostics view", () => {
  const ctx = makeTestCtx();
  ctx.state.usbRoot = "/Volumes/USB-TEST";
  ctx.el.usbHealthCard.open = true;
  ctx.el.usbHealthCard.classList.add("is-loading");
  ctx.el.usbDiagnosticsCard.classList.remove("hidden");
  applyUsbAutoconnectState(ctx, {
    generation: 2,
    drives: [],
    selection: { rootPath: "/Volumes/USB-TEST", name: "Club Stick", connected: true, valid: true },
  });
  assert.equal(ctx.el.usbHealthCard.open, true);
  assert.ok(ctx.el.usbHealthCard.classList.contains("is-loading"));
  assert.ok(!ctx.el.usbDiagnosticsCard.classList.contains("hidden"));
});
