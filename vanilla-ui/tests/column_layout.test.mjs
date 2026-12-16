import test from "node:test";
import assert from "node:assert/strict";
import { makeTestCtx } from "./test_helpers.mjs";
import { setGridColumns } from "../components/shared/column_layout.mjs";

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
