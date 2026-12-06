// Common lifecycle for result-returning overlays. Content and validation stay
// with the caller; listeners exist only while the overlay is open.
//
// `listen(target, type, handler)`, called after `open`, adds a listener that
// lasts until the dialog closes.
export function createDialogLifecycle(overlay, { cancelValue = null, onClose = () => {} } = {}) {
  const document = overlay.ownerDocument;
  let resolveFn = null;
  let previousFocus = null;
  let listeners = null;

  function listen(target, type, handler, options = {}) {
    target.addEventListener(type, handler, { ...options, signal: listeners.signal });
  }

  function close(result = cancelValue) {
    if (!resolveFn) return;
    const resolve = resolveFn;
    resolveFn = null;
    overlay.hidden = true;
    listeners?.abort();
    listeners = null;
    onClose();
    if (previousFocus?.isConnected) previousFocus.focus();
    previousFocus = null;
    resolve(result);
  }

  return {
    isOpen: () => !!resolveFn,
    close,
    listen,
    open(focusTarget) {
      close();
      previousFocus = document.activeElement;
      const result = new Promise((resolve) => { resolveFn = resolve; });
      overlay.hidden = false;
      listeners = new AbortController();
      listen(document, "keydown", (event) => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        close();
      });
      listen(overlay, "click", (event) => {
        if (event.target === overlay) close();
      });
      focusTarget?.focus();
      return result;
    },
  };
}
