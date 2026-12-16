import test from "node:test";
import assert from "node:assert/strict";
import { makeTestCtx } from "./test_helpers.mjs";
import {
  arrangeCells,
  createColumnLayoutDialog,
  setGridColumns
} from "../components/shared/column_layout.mjs";

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

test("arrangeCells orders optional cells before the anchor and hides without removing them", () => {
  const ctx = makeTestCtx();
  const row = ctx.document.createElement("div");
  row.innerHTML = `
    <div data-column-id="action">action</div>
    <div data-column-id="size">size</div>
    <div data-column-id="name">name</div>
    <div data-column-id="tracks">tracks</div>`;
  arrangeCells(row, ["tracks", "size"], new Set(["size"]), {
    cellFor: (id) => row.querySelector(`:scope > [data-column-id="${id}"]`),
    anchor: ':scope > [data-column-id="action"]'
  });
  assert.deepEqual([...row.children].map((cell) => cell.dataset.columnId), ["tracks", "size", "action", "name"]);
  assert.equal(row.querySelector('[data-column-id="tracks"]').hidden, false);
  assert.equal(row.querySelector('[data-column-id="size"]').hidden, true);
});

test("setGridColumns builds --track-grid-cols from the visible header cells", () => {
  const ctx = makeTestCtx();
  const grid = ctx.document.createElement("div");
  const head = ctx.document.createElement("div");
  head.className = "track-grid-head";
  const row = ctx.document.createElement("div");
  row.className = "track-grid-row";
  row.innerHTML = `
    <div data-width="44px"></div>
    <div data-width="minmax(140px, 1.6fr)"></div>
    <div data-width="7ch" hidden></div>
    <div data-width="10ch"></div>`;
  head.append(row);
  grid.append(head);
  setGridColumns(grid);
  assert.equal(grid.style.getPropertyValue("--track-grid-cols"), "44px minmax(140px, 1.6fr) 10ch");
});

test("grouped column dialog renders one list per section and saves the edited order", async () => {
  const ctx = makeTestCtx();
  const saved = [];
  const columns = [
    { id: "tracks", labelKey: "ui-export-playlists-col-tracks", group: "app" },
    { id: "size", labelKey: "ui-export-playlists-col-size", group: "app" },
    { id: "rekordboxTracks", labelKey: "ui-export-playlists-col-tracks", group: "rekordbox" },
    { id: "status", labelKey: "ui-export-playlists-col-state", group: "usb" },
    { id: "last", labelKey: "ui-export-playlists-col-last-exported", group: "usb" }
  ];
  const groups = [
    { id: "app", labelKey: "ui-export-playlists-section-app" },
    { id: "rekordbox", labelKey: "ui-export-playlists-section-rekordbox" },
    { id: "usb", labelKey: "ui-common-usb" }
  ];
  const layout = {
    order: ["size", "tracks", "rekordboxTracks", "last", "status"],
    hidden: ["rekordboxTracks"]
  };
  let applied = layout;
  // A private dialog DOM so the app context's own track-column dialog
  // (bound to the same index.html nodes) does not also react to the change.
  const list = ctx.document.createElement("div");
  const overlay = ctx.document.createElement("div");
  const reset = ctx.document.createElement("button");
  const done = ctx.document.createElement("button");
  ctx.el.trackColumnsList = list;
  ctx.el.trackColumnsOverlay = overlay;
  ctx.el.trackColumnsResetBtn = reset;
  ctx.el.trackColumnsDoneBtn = done;
  const dialog = createColumnLayoutDialog(ctx, {
    canOpen: () => true,
    getLayout: async () => ({ columns, groups, layout }),
    saveLayout: async (next) => {
      saved.push(next);
      return { layout: next };
    },
    applyLayout: (next) => { applied = next; }
  });

  const NodeAbortController = globalThis.AbortController;
  globalThis.AbortController = ctx.dom.window.AbortController;
  try {
    dialog.open();
    await flush();

  const lists = [...ctx.el.trackColumnsList.querySelectorAll("ul.track-columns-group")];
  assert.deepEqual(lists.map((ul) => ul.dataset.columnGroup), ["app", "rekordbox", "usb"]);
  assert.deepEqual(
    lists.map((ul) => ul.querySelector(".check-list-group-name").textContent),
    ["App playlist", "rekordbox", "USB"]
  );
  assert.deepEqual(
    lists.map((ul) => [...ul.querySelectorAll(".track-columns-item")].map((item) => item.dataset.trackColumn)),
    [["size", "tracks"], ["rekordboxTracks"], ["last", "status"]]
  );
  assert.equal(lists[1].querySelector("input").checked, false);
  assert.equal(lists[0].querySelector("input").checked, true);

  // Ticking the external column saves the dialog's order and visibility.
  const externalBox = lists[1].querySelector("input");
  externalBox.checked = true;
  externalBox.dispatchEvent(new ctx.dom.window.Event("change", { bubbles: true }));
  await flush();
  assert.equal(saved.length, 1);
  assert.deepEqual(saved[0], {
    order: ["size", "tracks", "rekordboxTracks", "last", "status"],
    hidden: []
  });
  assert.deepEqual(applied, saved[0]);
  dialog.close();
  } finally {
    globalThis.AbortController = NodeAbortController;
  }
});
