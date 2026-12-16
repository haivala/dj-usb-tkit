// The shared column-layout mechanism: a surface's optional columns are put in
// the backend-cleaned layout's order around a fixed anchor cell, hidden ones
// get `hidden` (they stay in the DOM so row filling never misses a cell), and
// the column editor dialog edits/saves that layout. Track lists and the Export
// playlists table both build on this module.

import { t } from "../../ui_texts.mjs";
import { cloneTemplate, errorText } from "../../ui_utils.mjs";
import { createDialogLifecycle } from "./dialog_lifecycle.mjs";
import { bindListDragReorder } from "./list_drag_reorder.mjs";

// Puts the ordered optional cells before the anchor cell and hides the ones in
// `hidden`. `cellFor(id)` finds a row's cell for a column; `anchor` is the
// fixed cell (element or selector) the optional cells sit before.
export function arrangeCells(row, order, hidden, { cellFor, anchor }) {
  const anchorCell = typeof anchor === "string" ? row.querySelector(anchor) : anchor;
  for (const id of order) {
    const cell = cellFor(id);
    if (!cell) continue;
    if (anchorCell) row.insertBefore(cell, anchorCell);
    else row.appendChild(cell);
    cell.hidden = hidden.has(id);
  }
}

// The grid's columns: the widths (`data-width`) of its shown header cells, in order.
export function setGridColumns(grid, headerRow) {
  const row = headerRow ?? grid.querySelector(".track-grid-head > .track-grid-row");
  if (!row) return;
  const cells = row.querySelectorAll(":scope > :not([hidden])");
  grid.style.setProperty("--track-grid-cols", [...cells].map((cell) => cell.dataset.width).filter(Boolean).join(" "));
}

// The editor dialog: one row per optional column (drag handle, checkbox,
// label), optionally split into sections (`groups`: [{ id, labelKey }]) so
// drag reordering is confined to a section. Every change is saved at once;
// only the newest save's answer is shown, so a late answer to an older one
// can't undo a newer change.
export function createColumnLayoutDialog(ctx, config) {
  const { el, document } = ctx;
  const list = el.trackColumnsList;
  const dialog = createDialogLifecycle(el.trackColumnsOverlay);
  let labels = new Map();
  let groups = [];
  let saveSeq = 0;

  function render(layout) {
    const hidden = new Set(layout.hidden);
    const order = layout.order.filter((id) => labels.has(id));
    const makeItem = (id) => {
      const row = cloneTemplate(document, "tplTrackColumnItem");
      row.dataset.trackColumn = id;
      const box = row.querySelector("input");
      box.checked = !hidden.has(id);
      const labelKey = labels.get(id)?.labelKey;
      row.querySelector(".add-to-name").textContent = labelKey ? t(labelKey) : id;
      return row;
    };
    const lists = [];
    if (groups.length) {
      for (const group of groups) {
        const ids = order.filter((id) => (labels.get(id)?.group ?? "") === group.id);
        const ul = document.createElement("ul");
        ul.className = "add-to-list track-columns-group";
        ul.dataset.columnGroup = group.id;
        const heading = document.createElement("li");
        heading.className = "check-list-group";
        const name = document.createElement("span");
        name.className = "check-list-group-name";
        name.textContent = group.labelKey ? t(group.labelKey) : group.id;
        heading.appendChild(name);
        ul.append(heading, ...ids.map(makeItem));
        lists.push(ul);
      }
    } else {
      const ul = document.createElement("ul");
      ul.className = "add-to-list track-columns-group";
      ul.append(...order.map(makeItem));
      lists.push(ul);
    }
    list.replaceChildren(...lists);
    for (const ul of lists) {
      bindListDragReorder(ul, {
        handleSelector: "[data-track-column-drag-handle]",
        itemSelector: ".track-columns-item",
        // The row is already where it was dropped.
        onMove: () => save(listedLayout()),
      });
    }
  }

  // The layout the list shows now.
  function listedLayout() {
    const rows = [...list.querySelectorAll(".track-columns-item")];
    return {
      order: rows.map((row) => row.dataset.trackColumn),
      hidden: rows.filter((row) => !row.querySelector("input").checked).map((row) => row.dataset.trackColumn),
    };
  }

  async function save(layout) {
    const seq = ++saveSeq;
    let data;
    try {
      data = await config.saveLayout(layout);
    } catch (err) {
      if (seq !== saveSeq) return;
      ctx.emitStatus(errorText(err));
      const applied = config.getAppliedLayout?.();
      if (dialog.isOpen() && applied) render(applied);
      return;
    }
    if (seq !== saveSeq) return;
    config.applyLayout(data.layout);
    const renderable = {
      order: data.layout.order.filter((id) => labels.has(id)),
      hidden: data.layout.hidden.filter((id) => labels.has(id)),
    };
    if (dialog.isOpen() && JSON.stringify(listedLayout()) !== JSON.stringify(renderable)) render(data.layout);
  }

  list.addEventListener("change", (event) => {
    if (event.target.closest?.("input[type='checkbox']")) save(listedLayout());
  });
  // An empty layout is the default one: the backend puts every column in its default place.
  el.trackColumnsResetBtn.addEventListener("click", () => save({ order: [], hidden: [] }));
  el.trackColumnsDoneBtn.addEventListener("click", () => dialog.close());

  return {
    close: () => dialog.close(),
    isOpen: () => dialog.isOpen(),
    async open() {
      if (config.canOpen && !config.canOpen()) return;
      // A surface with its own layout can say so; the default intro speaks of
      // the track lists' shared one.
      if (el.trackColumnsIntro) {
        el.trackColumnsIntro.textContent = t(config.introKey ?? "ui-track-columns-intro");
      }
      let data;
      try {
        data = await config.getLayout();
      } catch (err) {
        ctx.emitStatus(errorText(err));
        return;
      }
      labels = new Map(data.columns.map((c) => [c.id, c]));
      groups = data.groups ?? [];
      config.applyLayout(data.layout);
      render(data.layout);
      await dialog.open(list.querySelector("input"));
    },
  };
}

// The delegated column-button binding shared by every column-layout surface.
export function bindColumnLayoutButton(ctx, controller, selector) {
  ctx.document.addEventListener("click", (event) => {
    const button = event.target?.closest?.(selector);
    if (!button || button.disabled) return;
    const target = typeof controller === "function" ? controller() : controller;
    target.open().catch((err) => console.error("Column editor failed:", err));
  });
}
