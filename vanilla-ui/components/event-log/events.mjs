import { catchErr } from "../../ui_utils.mjs";
import { STATIC_TABS } from "../../app_state.mjs";

// The page to go back to; a playlist deleted meanwhile falls back to the library.
function eventLogReturnTarget(state) {
  const view = state.eventLogReturnView;
  if (!view) return "library";
  if (STATIC_TABS.includes(view) || state.playlists.some((p) => p.id === view)) return view;
  return "library";
}

export function bindEventLogEvents(ctx) {
  const { el, eventLogStore, renderEventLog } = ctx;

  // With the Event Log open, the button goes back to the page it was opened from.
  el.eventLogBtn.addEventListener("click", () => {
    const target = ctx.state.activeTab === "event-log" ? eventLogReturnTarget(ctx.state) : "event-log";
    ctx.switchView(target).catch(catchErr(ctx.emitStatus));
  });

  el.eventLogLevelFilter.addEventListener("change", () => renderEventLog());
  el.eventLogSourceFilter.addEventListener("change", () => renderEventLog());
  el.eventLogClearBtn.addEventListener("click", () => {
    eventLogStore.clear();
    ctx.clearEventLogBadge();
    renderEventLog();
  });
  el.eventLogOpenFileBtn.addEventListener("click", () => ctx.openEventLogFile());
}
