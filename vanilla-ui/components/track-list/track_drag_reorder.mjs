import { t } from "../../ui_texts.mjs";
import { bindDragSession, placeDraggedItem } from "../../dnd_autoscroll.mjs";
import { errorText } from "../../ui_utils.mjs";

// Drag-to-reorder for a windowed track grid (the app playlist and the USB
// playlist). A row moves among the rendered rows while dragged; on drop the
// backend is told about the one move (`onMove`), then the list is re-read
// (`onSettled`).
//
// - canDrag(): whether a drag may start now (the row handle is only rendered
//   draggable when it may, this is the last check).
// - sortActive() / commitSort(): WYSIWYG -- a column sort the user is looking
//   at becomes the list's real order the moment a drag starts, so the drop
//   reorders what is on screen. commitSort may return a Promise; the move waits
//   for it.
// - onMove({ moveTrackId, beforeTrackId }) -> Promise: the single move.
//   `beforeTrackId` is null for "to the end".
// - onSettled(): re-read the list (after a move, or after a sort commit with no
//   positional change).
export function bindTrackDragReorder(body, ctl, {
  scrollContainer,
  canDrag = () => true,
  sortActive = () => false,
  commitSort = () => null,
  onMove,
  onSettled,
  emitStatus,
}) {
  const ROW = ".track-grid-row[data-track-id]";
  let dragOriginalOrder = null;
  let dragSortCommit = null; // Promise while a sorted-list drag commits its order, else null
  const reportError = (err) => {
    console.error(err);
    emitStatus(errorText(err));
  };
  const settle = () => Promise.resolve(onSettled()).catch((e) => console.error(e));
  const rowIds = () => Array.from(body.querySelectorAll(ROW)).map((r) => r.dataset.trackId);

  bindDragSession(body, {
    scrollContainer,
    handleSelector: "[data-playlist-track-drag-handle]",
    itemSelector: ROW,
    canStart: canDrag,
    dragData: (row) => row.dataset.trackId,
    onStart: () => {
      dragOriginalOrder = rowIds();
      dragSortCommit = sortActive()
        ? Promise.resolve(commitSort()).catch(reportError)
        : null;
      // Only the rows around the viewport are rendered; hold them still while
      // this row is moved among them (autoscroll only adds rows).
      ctl.freezeWindow(true);
    },
    onOver: (event, row) => placeDraggedItem(event, row, ROW),
    onEnd: (movedRow) => {
      ctl.freezeWindow(false);
      const newOrder = rowIds();
      const originalOrder = dragOriginalOrder;
      const pendingCommit = dragSortCommit;
      dragOriginalOrder = null;
      dragSortCommit = null;
      if (!originalOrder || newOrder.join("\u0000") === originalOrder.join("\u0000")) {
        // No positional change. Any active sort was still committed on dragstart;
        // reconcile the loaded page with the newly committed order.
        if (pendingCommit) pendingCommit.finally(settle);
        return;
      }
      // Single move: the backend repositions this one entry relative to its new
      // neighbour, over the whole list -- the DOM only holds loaded rows. The
      // next row can be a skeleton (its page not loaded yet): resolve it through
      // its slot in the list. The ids are entries: a track may repeat.
      const nextRow = movedRow.nextElementSibling;
      const beforeEntryId = nextRow?.classList?.contains("track-grid-row")
        ? (nextRow.dataset.trackId
          || ctl.view[Number(nextRow.dataset.trackIndex)]?.entryId
          || ctl.view[Number(nextRow.dataset.trackIndex)]?.id
          || null)
        : null;
      if (nextRow && !beforeEntryId) {
        emitStatus(t("ui-playlist-track-order-still-loading"));
        settle();
        return;
      }
      const moveEntryId = movedRow.dataset.trackId;
      (async () => {
        try {
          if (pendingCommit) await pendingCommit; // the sorted order must land before the move
          await onMove({ moveEntryId, beforeEntryId });
        } catch (err) {
          reportError(err);
        } finally {
          settle();
        }
      })();
    },
  });
}
