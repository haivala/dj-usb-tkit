const SHOW_DELAY_MS = 150;
const VIEWPORT_MARGIN = 8;
const GAP = 6;

// A control a running job blocks shows why (`data-blocked-reason`, action_blocks.mjs)
// in place of its own tooltip.
function closestTooltipTarget(node) {
  return typeof node?.closest === "function" ? node.closest("[data-blocked-reason], [data-tooltip]") : null;
}

export function initTooltips({ document, window }) {
  let tooltipEl = null;
  let activeTarget = null;
  let showTimer = null;
  // Watches for the active target being removed (a re-render replacing it) so
  // its tooltip doesn't linger orphaned. Only observes while a tooltip shows.
  const detachObserver = new window.MutationObserver(() => {
    if (activeTarget && !activeTarget.isConnected) hideTooltip();
  });

  function ensureTooltipEl() {
    if (tooltipEl) return tooltipEl;
    tooltipEl = document.getElementById("app-tooltip");
    return tooltipEl;
  }

  function positionTooltip(target) {
    const el = ensureTooltipEl();
    const targetRect = target.getBoundingClientRect();
    const tipRect = el.getBoundingClientRect();

    let top = targetRect.top - tipRect.height - GAP;
    if (top < VIEWPORT_MARGIN) {
      top = targetRect.bottom + GAP;
    }

    let left = targetRect.left + targetRect.width / 2 - tipRect.width / 2;
    const maxLeft = window.innerWidth - tipRect.width - VIEWPORT_MARGIN;
    left = Math.max(VIEWPORT_MARGIN, Math.min(left, maxLeft));

    el.style.top = `${Math.round(top)}px`;
    el.style.left = `${Math.round(left)}px`;
  }

  function showTooltip(target) {
    const text = target.dataset?.blockedReason || target.dataset?.tooltip;
    // A target re-rendered away during the show delay has an all-zero rect,
    // which would pin the tooltip to the viewport's top-left corner.
    if (!text || !target.isConnected) return;
    activeTarget = target;
    const el = ensureTooltipEl();
    el.textContent = text;
    el.classList.add("app-tooltip--visible");
    positionTooltip(target);
    target.setAttribute("aria-describedby", "app-tooltip");
    detachObserver.observe(document.body, { childList: true, subtree: true });
  }

  function hideTooltip() {
    if (showTimer !== null) {
      window.clearTimeout(showTimer);
      showTimer = null;
    }
    if (activeTarget) {
      activeTarget.removeAttribute("aria-describedby");
      activeTarget = null;
    }
    tooltipEl?.classList.remove("app-tooltip--visible");
    detachObserver.disconnect();
  }

  function scheduleShow(target) {
    if (showTimer !== null) {
      window.clearTimeout(showTimer);
    }
    showTimer = window.setTimeout(() => {
      showTimer = null;
      showTooltip(target);
    }, SHOW_DELAY_MS);
  }

  document.addEventListener("mouseover", (event) => {
    const target = closestTooltipTarget(event.target);
    if (!target || target === activeTarget) return;
    scheduleShow(target);
  });

  document.addEventListener("mouseout", (event) => {
    const target = closestTooltipTarget(event.target);
    if (!target) return;
    const related = event.relatedTarget;
    if (related && target.contains?.(related)) return;
    hideTooltip();
  });

  // Whether the last press was a key's: focus shows a tooltip only then. A
  // dialog gives focus back to the button that opened it when it closes; after
  // a click that isn't keyboard focus, so the tooltip stays hidden. (Engines
  // differ on `:focus-visible` for such focus, so it isn't used.)
  let keyboardFocus = true;
  document.addEventListener("keydown", () => { keyboardFocus = true; }, true);
  // A click hides the tooltip; it shows again on the next hover.
  document.addEventListener("pointerdown", () => {
    keyboardFocus = false;
    hideTooltip();
  }, true);

  document.addEventListener("focusin", (event) => {
    const target = closestTooltipTarget(event.target);
    if (!target || !keyboardFocus) return;
    showTooltip(target);
  });

  document.addEventListener("focusout", (event) => {
    const target = closestTooltipTarget(event.target);
    if (!target) return;
    hideTooltip();
  });

  document.addEventListener("scroll", () => hideTooltip(), true);

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") hideTooltip();
  });
}
