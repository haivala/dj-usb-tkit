// Native HTML5 drag-and-drop for the app's drag lists: the shared drag
// session (`bindDragSession`) and its auto-scroll, so a drag held near a
// scrollable list's edge -- or receiving wheel input -- keeps scrolling the list
// instead of getting stuck off-screen.
export function createDragAutoScroller(container, options = {}) {
  const { edgePx = 48, maxSpeed = 18, requestFrame, cancelFrame } = options;
  // Chromium (and other browsers) suspend requestAnimationFrame callbacks
  // for the duration of a native HTML5 drag-and-drop operation -- the OS-level
  // drag session takes over the tab's render loop, so rAF-scheduled scroll
  // ticks would simply never fire while a drag is in progress. A plain timer
  // keeps running during a drag, so that's the default scheduler here.
  const raf = requestFrame || ((cb) => window.setTimeout(cb, 16));
  const caf = cancelFrame || ((id) => window.clearTimeout(id));

  let frameId = null;
  let speed = 0;

  function tick() {
    frameId = null;
    if (speed === 0 || !container) return;
    container.scrollTop += speed;
    frameId = raf(tick);
  }

  function update(clientY) {
    if (!container) return;
    const rect = container.getBoundingClientRect();
    const distanceFromTop = clientY - rect.top;
    const distanceFromBottom = rect.bottom - clientY;

    if (distanceFromTop >= 0 && distanceFromTop < edgePx) {
      const proximity = (edgePx - distanceFromTop) / edgePx;
      speed = -Math.ceil(proximity * maxSpeed);
    } else if (distanceFromBottom >= 0 && distanceFromBottom < edgePx) {
      const proximity = (edgePx - distanceFromBottom) / edgePx;
      speed = Math.ceil(proximity * maxSpeed);
    } else {
      speed = 0;
    }

    if (speed !== 0 && frameId === null) {
      frameId = raf(tick);
    }
  }

  function stop() {
    speed = 0;
    if (frameId !== null) {
      caf(frameId);
      frameId = null;
    }
  }

  function onWheel(event) {
    if (!container) return;
    event.preventDefault();
    container.scrollTop += event.deltaY;
  }

  return {
    update,
    stop,
    attachWheel() {
      container?.addEventListener("wheel", onWheel, { passive: false });
    },
    detachWheel() {
      container?.removeEventListener("wheel", onWheel);
    }
  };
}

// One drag at a time on `list`: a drag starts on a `handleSelector` inside an
// `itemSelector` item (and only when `canStart()`), the item carries
// `.dragging` while it moves, and `scrollContainer` auto-scrolls. The hooks get
// the dragged item: `onStart(item)`, `onOver(event, item)` on every dragover,
// `onDrop(item)` on a drop, and `onEnd(item)` once the drag ends (dropped or
// not). `dragData(item)` is the drag's text/plain data.
export function bindDragSession(list, {
  scrollContainer = list,
  handleSelector,
  itemSelector,
  canStart = () => true,
  dragData,
  onStart = () => {},
  onOver,
  onDrop = () => {},
  onEnd,
}) {
  let dragItem = null;
  const autoScroller = createDragAutoScroller(scrollContainer);

  list.addEventListener("dragstart", (event) => {
    const handle = event.target.closest(handleSelector);
    const item = handle?.closest(itemSelector);
    if (!handle || !item || !canStart()) {
      event.preventDefault();
      return;
    }
    dragItem = item;
    onStart(item);
    item.classList.add("dragging");
    autoScroller.attachWheel();
    if (event.dataTransfer) {
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData("text/plain", dragData(item));
    }
  });

  list.addEventListener("dragover", (event) => {
    if (!dragItem) return;
    event.preventDefault();
    autoScroller.update(event.clientY);
    onOver(event, dragItem);
  });

  list.addEventListener("drop", (event) => {
    if (!dragItem) return;
    event.preventDefault();
    onDrop(dragItem);
  });

  list.addEventListener("dragend", () => {
    autoScroller.stop();
    autoScroller.detachWheel();
    if (!dragItem) return;
    const item = dragItem;
    dragItem = null;
    item.classList.remove("dragging");
    onEnd(item);
  });
}

// Moves the dragged item live to before or after the `itemSelector` item under
// the pointer, by which half of it the pointer is over.
export function placeDraggedItem(event, dragItem, itemSelector, { horizontal = false } = {}) {
  const target = event.target.closest(itemSelector);
  if (!target || target === dragItem) return;
  const rect = target.getBoundingClientRect();
  const before = horizontal
    ? event.clientX < rect.left + rect.width / 2
    : event.clientY < rect.top + rect.height / 2;
  if (before) {
    target.before(dragItem);
  } else {
    target.after(dragItem);
  }
}
