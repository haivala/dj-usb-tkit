import { test, expect, openUsb, uiTextCheck, useTestLanguage, requestsTo } from "./coverage-fixture.mjs";

// Counts the `fetch_usb_playlists` calls in `window.__playlistFetches`, and the
// track table fetches in `window.__trackFetches`.
function countPlaylistFetches(page) {
  return page.addInitScript(() => {
    window.__playlistFetches = 0;
    window.__trackFetches = 0;
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "fetch_usb_playlists") window.__playlistFetches += 1;
      if (command === "fetch_usb_playlist_tracks" || command === "fetch_usb_history_tracks") window.__trackFetches += 1;
    });
  });
}

// Empty USB lists, answered only once the test calls `window.__releaseLists()`.
function holdEmptyLists(page) {
  return page.addInitScript(() => {
    const released = new Promise((resolve) => { window.__releaseLists = resolve; });
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "fetch_usb_playlists") {
        await released;
        return backend.ok(backend.usbPlaylists());
      }
      if (command === "fetch_usb_histories") {
        await released;
        return backend.ok(backend.usbHistories());
      }
    });
  });
}

// Subscribes the app to the backend's events: `window.__emitJobEvent` fires a
// `job:event`, `window.__emitBackendLog` a `backend:log` (what the backend's
// `logging::log` sends for each warning it makes).
function listenForBackendEvents(page) {
  return page.addInitScript(() => window.__e2eBackend.useTauriRuntime());
}

function installTauriMock(page, mode) {
  return page.addInitScript(({ mode }) => {
    const backend = window.__e2eBackend;
    const state = {
      initialized: ["valid", "warning-mix", "toggle-usb", "reorder", "reorder-scroll", "progress-race"].includes(mode),
      pickCount: 0,
      usbPlaylists: mode === "valid" || mode === "warning-mix"
        ? [{ id: "usb-1", name: "Warmup", source: "mock-tauri", tracks: [{ title: "Track A", artist: "Artist 1", album: "Album X", bpm: 124, key: "8A" }] }]
        : mode === "reorder"
        ? ["Alpha", "Bravo", "Charlie"].map((name, i) => ({
            id: `usb-pl-${i + 1}`, name, source: "mock-tauri", tracks: [{ id: `t-${"abc"[i]}`, title: `Track ${"ABC"[i]}` }]
          }))
        : mode === "reorder-scroll"
        ? Array.from({ length: 40 }, (_, i) => ({
            id: `usb-pl-${i}`, name: `Playlist ${String(i).padStart(2, "0")}`, source: "mock-tauri", tracks: [{ title: "Track" }]
          }))
        : []
    };
    // Bravo holds three tracks to reorder: B, K, L. By artist they go L, B, K;
    // by title B, K, L (the order on the stick).
    if (mode === "reorder") {
      state.usbPlaylists[1].tracks = [
        { id: "t-b", title: "Track B Mike", artist: "Artist Lima" },
        { id: "t-k", title: "Track K Kilo", artist: "Artist Mike" },
        { id: "t-l", title: "Track L Lima", artist: "Artist Kilo" },
      ];
    }
    // Edit order: the pending order, as the backend holds it (null: no edit).
    let orderEdit = null;
    const orderEditState = () => {
      if (!orderEdit) return { active: false, changed: false, editedPlaylistIds: [], editingText: "" };
      const editedPlaylistIds = Object.keys(orderEdit.tracks).sort();
      const listChanged = !!orderEdit.playlists;
      const changed = listChanged || editedPlaylistIds.length > 0;
      return {
        active: true,
        changed,
        editedPlaylistIds,
        editingText: changed
          ? `Editing order: ${listChanged ? "playlist order" : ""}${listChanged && editedPlaylistIds.length ? " and " : ""}${editedPlaylistIds.length ? `${editedPlaylistIds.length} track order` : ""} changed`
          : "Editing order: nothing changed yet",
      };
    };
    const pendingPlaylists = () => {
      const byId = new Map(state.usbPlaylists.map((p) => [String(p.id), p]));
      const ordered = orderEdit?.playlists ? orderEdit.playlists.map((id) => byId.get(id)) : state.usbPlaylists;
      return ordered.map((p) => {
        const trackIds = orderEdit?.tracks[p.id];
        if (!trackIds) return p;
        const tracksById = new Map(p.tracks.map((track) => [track.id, track]));
        return { ...p, tracks: trackIds.map((id) => tracksById.get(id)) };
      });
    };
    const moveBefore = (ids, id, beforeId) => {
      const rest = ids.filter((item) => item !== id);
      rest.splice(beforeId == null ? rest.length : rest.indexOf(beforeId), 0, id);
      return rest;
    };
    const sortTracks = (tracks, by, dir) => tracks.slice().sort((a, b) =>
      String(a[by] || "").localeCompare(String(b[by] || "")) * (dir === "desc" ? -1 : 1));
    const setTrackOrder = (playlistId, ids) => {
      const base = state.usbPlaylists.find((p) => p.id === playlistId).tracks.map((track) => track.id);
      if (ids.join() === base.join()) delete orderEdit.tracks[playlistId];
      else orderEdit.tracks[playlistId] = ids;
    };
    const orderEditAnswer = (data = {}) => backend.ok({ statusText: "", warnings: [], warningText: "", ...data, orderEdit: orderEditState() });
    window.__usbAudioFormatCalls = [];
    let usbAudioFormats = [
      ["flac", "FLAC"], ["alac", "ALAC"], ["aiff", "AIFF"], ["wav", "WAV"], ["mp3", "MP3"], ["aac", "AAC"]
    ].map(([format, label]) => ({ format, label, allowed: true }));
    // As the backend sends them: the last ticked box locked, the hint.
    const formatsData = () => {
      const ticked = usbAudioFormats.filter((item) => item.allowed).length;
      return {
        formats: usbAudioFormats.map((item) => {
          const last = item.allowed && ticked === 1;
          return { ...item, locked: last, tooltip: last ? "At least one format stays ticked" : null };
        }),
        writable: true,
        hint: "The formats export puts on this USB · drag to set the order of preference",
      };
    };

    // The USB's Engine DJ library setting, and whether it's written for the
    // stick's PDB; the health card's Engine note follows both.
    window.__engineLibraryCalls = [];
    const engineLibrary = { enabled: false, written: false, firmware: "auto" };
    const firmwareHints = {
      auto: "Automatic writes for Engine 4.1 and newer",
      "engine-4.1": "Players on Engine 3 or 4.0 can't read it",
      "engine-3": "A player on Engine 4.1 or newer converts it",
    };
    const engineLibraryData = () => ({
      enabled: engineLibrary.enabled,
      firmware: engineLibrary.firmware,
      firmwareHint: firmwareHints[engineLibrary.firmware],
      writable: true,
      hint: "Rebuilt whenever this app changes this USB",
    });
    const engineNotes = () => (engineLibrary.enabled && !engineLibrary.written ? [{
      text: "The Engine DJ library is behind: Denon and Numark players show it as it was.",
      action: { id: "write_usb_engine_library", label: "Write Engine DJ Library Now" },
    }] : []);

    const diagnosticsPayload = {
      overallStatus: "WARN",
      statusLabel: "WARN", healthText: "USB health: warnings",
      summary: {
        verdict: "NEEDS_REPAIR",
        headline: "Needs repair",
        consequence: "Players may show this USB wrongly until it's repaired.",
        symptoms: ["1 track shows no waveform"],
        showRepair: true,
        repairHint: "The databases are backed up first.",
        uncheckedText: "Audio and analysis files haven't been checked:",
        uncheckedItems: ["Missing audio files"]
      },
      sectionGroups: [
        {
          title: "Databases",
          sections: [
            { title: "PDB", status: "PASS", checks: [] },
            {
              title: "Engine DJ",
              status: "WARN",
              checks: [
                { label: "Kept up to date", status: "WARN", detail: "\"Write Engine DJ library\" is off" }
              ]
            }
          ]
        },
        {
          title: "Library",
          sections: [
            {
              title: "Playlists",
              status: "PASS",
              checks: [
                { label: "Overall resolution", status: "PASS", detail: "3/3 entries resolve (100.0%) across 1 playlists" }
              ]
            },
            { title: "Analysis", status: "WARN", checks: [] }
          ]
        }
      ],
      playlistDetails: [
        { name: "Warmup", status: "PASS", pdbTracks: 3, edbTracks: 3, matchedText: "3 (100%)" }
      ],
      warnings: [],
      durationMs: 10,
      playlistUsbExportStatus: []
    };

    // What the backend's last USB check says about Edit order: a test sets
    // `window.__usbNeedsRepair` for a USB that needs Repair USB.
    const orderEditBlockedText = () => (window.__usbNeedsRepair
      ? "Some players show this USB's playlists differently, so a new order can't be saved. Run Repair USB in Health & Diagnostics first."
      : null);

    backend.install(async (command, _request, payload) => {
      if (command === "pick_usb_folder" && mode === "toggle-usb") {
        state.pickCount += 1;
        return state.pickCount % 2 === 1 ? "/Volumes/USB-TEST" : "/Volumes/USB-INVALID";
      }
      if (command === "create_playlist" && mode === "create-fails") {
        return { ok: false, error: { code: "INTERNAL", message: "disk full (mock)" } };
      }
      if (command === "create_playlist" && mode === "progress-race") {
        // Still saving well past the previous job's footer-hide delay.
        await new Promise((resolve) => setTimeout(resolve, 2500));
        return { ok: true, data: { playlistId: "p-new", name: payload?.request?.name } };
      }
      if (command === "run_usb_diagnostics") {
        return backend.ok(backend.usbDiagnostics({
          ...diagnosticsPayload,
          summary: { ...diagnosticsPayload.summary, notes: engineNotes() },
          orderEditBlockedText: orderEditBlockedText()
        }));
      }
      if (command === "set_usb_engine_library") {
        window.__engineLibraryCalls.push(payload.request);
        engineLibrary.enabled = payload.request.enabled;
        engineLibrary.firmware = payload.request.firmware;
        return backend.ok(engineLibraryData());
      }
      if (command === "write_usb_engine_library") {
        window.__engineLibraryCalls.push({ write: payload.request.usbRoot });
        engineLibrary.written = true;
        return backend.ok({ warnings: [], statusText: "Engine DJ library written (tracks: 3, analyzed: 3, playlists: 1)" });
      }
      if (command === "check_usb_files") {
        return backend.ok(backend.usbDiagnostics({
          overallStatus: "FAIL",
          statusLabel: "FAIL",
          statusText: "Files checked",
          durationText: "Completed in 1ms",
          summary: {
            verdict: "NEEDS_ATTENTION",
            headline: "Needs your attention",
            symptoms: ["1 track shows no waveform"],
            attention: ["1 track's audio file is missing"],
            showRepair: true,
            repairHint: "The databases are backed up first.",
            filesChecked: true
          },
          sectionGroups: [
            {
              title: "Comparison",
              sections: [
                {
                  title: "Track details",
                  status: "FAIL",
                  checks: [
                    {
                      label: "PDB metadata completeness",
                      status: "FAIL",
                      detail: "1 playlist-linked PDB track missing required player metadata",
                      link: "event-log"
                    }
                  ]
                }
              ]
            }
          ],
          playlistDetails: [
            { name: "Warmup", status: "FAIL", pdbTracks: 3, edbTracks: 2, matchedText: "2 (67%)" }
          ]
        }));
      }
      if (command === "repair_usb_diagnostics") {
        window.__repairRequests = [...(window.__repairRequests || []), payload.request];
        if (!payload.request.unindexedPlaylistName) {
          return backend.ok(backend.repair({
            statusText: "Name the playlist for the unlisted audio.",
            nameNeeded: { message: "2 audio files on this USB aren't in any playlist.", defaultName: "Unindexed" }
          }));
        }
        return backend.ok(backend.repair({
          statusText: "USB repaired",
          usbContentChanged: true,
          diagnostics: backend.usbDiagnostics({
            ...diagnosticsPayload,
            overallStatus: "PASS",
            summary: { verdict: "READY", headline: "Ready to play", repaired: ["Added 2 tracks to the playlist Found On Stick"] }
          })
        }));
      }
      if (command === "select_usb") {
        const path = String(payload?.request?.path || "");
        if (!path) {
          return backend.ok({
            valid: false,
            normalizedRoot: null,
            warnings: ["USB path is empty"]
          });
        }
        if (state.initialized) {
          const forceInvalid = mode === "toggle-usb" && String(path).includes("INVALID");
          if (forceInvalid) {
            return backend.ok({
              valid: false,
              normalizedRoot: path,
              canInitialize: true,
              statusText: "USB selected but not initialized.",
              initHintText: "USB folder is writable but missing External library structure (Missing vendor root folder)",
              warnings: ["Missing vendor root folder"]
            });
          }
          return backend.ok({
            valid: true,
            normalizedRoot: path,
            audioFormats: formatsData(),
            engineLibrary: engineLibraryData(),
            warnings: []
          });
        }
        return backend.ok({
          valid: false,
          normalizedRoot: path,
          canInitialize: true,
          statusText: "USB selected but not initialized.",
          initHintText: "Missing vendor root folder | Missing Contents directory",
          warnings: [
            { level: "warn", code: "usb.validate.missing-vendor-root", message: "Missing vendor root folder", source: "usb-validate" },
            { level: "warn", code: "usb.validate.missing-contents", message: "Missing Contents directory", source: "usb-validate" }
          ]
        });
      }
      if (command === "initialize_usb") {
        state.initialized = true;
        return backend.ok({
          path: payload?.request?.usbRoot || "",
          createdDirs: ["vendor-db", "Contents"]
        });
      }
      if (command === "fetch_usb_playlists") {
        const warnings = mode === "warning-mix"
          ? [
              {
                level: "info",
                code: "usb.playlists.info",
                message: "USB root in use: /Volumes/USB-TEST",
                source: "usb-import"
              },
              {
                level: "warn",
                code: "usb.playlists.partial",
                message: "Some analysis files are missing",
                source: "usb-import"
              },
              {
                level: "error",
                code: "usb.playlists.timeout",
                message: "Timed out reading artwork index",
                source: "usb-import"
              }
            ]
          : [];
        return backend.ok({
          items: pendingPlaylists().map((p) => ({
            ...p,
            trackCount: p.tracks.length,
            orderEdited: !!orderEdit?.tracks[p.id],
            selectedText: `USB playlist selected: ${p.name}`,
            removeConfirmText: `mock remove ${p.name}?`
          })),
          orderEdit: orderEditState(),
          orderEditBlockedText: orderEditBlockedText(),
          summaryText: `${state.usbPlaylists.length} playlists`,
          statusText: `USB playlists loaded: ${state.usbPlaylists.length}`,
          doneText: "Done",
          stats: {
            indexedTracks: 0,
            playlistReferencedTracks: 0,
            playlistEntries: state.usbPlaylists.reduce((sum, p) => sum + p.tracks.length, 0)
          },
          playlistUsbExportStatus: [],
          warnings,
          // The backend counts the warn/error entries (the info one isn't).
          warningText: mode === "warning-mix" ? "(2 warnings)" : ""
        });
      }
      if (command === "fetch_usb_playlist_tracks") {
        const { id, query, sortBy, sortDir } = payload?.request || {};
        let tracks = pendingPlaylists().find((p) => String(p.id) === String(id))?.tracks || [];
        if (query) tracks = tracks.filter((track) => track.title.toLowerCase().includes(query.toLowerCase()));
        if (sortBy) tracks = sortTracks(tracks, sortBy, sortDir);
        return backend.ok({ ...backend.listPage(tracks), listSummaryText: `${tracks.length} listed` });
      }
      if (command === "set_usb_audio_formats") {
        const sent = payload?.request?.formats || [];
        window.__usbAudioFormatCalls.push(sent);
        const labels = new Map(usbAudioFormats.map((item) => [item.format, item.label]));
        usbAudioFormats = sent.map(({ format, allowed }) => ({ format, allowed, label: labels.get(format) }));
        return { ok: true, data: formatsData() };
      }
      if (command === "begin_usb_order_edit") {
        orderEdit = { playlists: null, tracks: {} };
        return orderEditAnswer({ statusText: "Editing the order: nothing is written until Save order." });
      }
      if (command === "move_usb_playlist") {
        const { playlistId, beforePlaylistId, afterPlaylistId } = payload.request;
        const current = pendingPlaylists().map((p) => p.id);
        const others = current.filter((id) => id !== playlistId);
        const before = afterPlaylistId ? (others[others.indexOf(afterPlaylistId) + 1] ?? null) : beforePlaylistId;
        const ids = moveBefore(current, playlistId, before);
        orderEdit.playlists = ids.join() === state.usbPlaylists.map((p) => p.id).join() ? null : ids;
        // The list in its new order, as the backend answers.
        const tree = pendingPlaylists().map((p) => ({ kind: "playlist", id: p.id, parentId: "", depth: 0, name: p.name }));
        return orderEditAnswer({ tree });
      }
      if (command === "move_usb_playlist_track") {
        // Rows are entries: a track may repeat, so the entry id names the row.
        const { playlistId } = payload.request;
        const moveEntryId = payload.request.moveEntryId || payload.request.moveTrackId;
        const beforeEntryId = payload.request.beforeEntryId || payload.request.beforeTrackId;
        const ids = pendingPlaylists().find((p) => p.id === playlistId).tracks.map((track) => track.entryId || track.id);
        setTrackOrder(playlistId, moveBefore(ids, moveEntryId, beforeEntryId));
        return orderEditAnswer();
      }
      if (command === "sort_usb_playlist_tracks") {
        const { playlistId, sortBy, sortDir } = payload.request;
        const tracks = pendingPlaylists().find((p) => p.id === playlistId).tracks;
        setTrackOrder(playlistId, sortTracks(tracks, sortBy, sortDir).map((track) => track.id));
        return orderEditAnswer();
      }
      if (command === "cancel_usb_order_edit") {
        orderEdit = null;
        return orderEditAnswer({ statusText: "Order changes discarded" });
      }
      if (command === "commit_usb_order_edit") {
        state.usbPlaylists = pendingPlaylists();
        orderEdit = null;
        return orderEditAnswer({
          statusText: "Order saved to the USB",
          warnings: [{ level: "error", code: "usb.order-edit.engine-failed", message: "Engine DJ library not rebuilt", source: "usb-import" }],
          warningText: "(1 warning)"
        });
      }
      if (command === "remove_usb_playlist") {
        const playlistId = String(payload?.request?.playlistId || "");
        state.usbPlaylists = state.usbPlaylists.filter((p) => String(p.id) !== playlistId);
        const warnings = mode === "reorder"
          ? [{ level: "warn", code: "usb.remove.kept-file", message: "Removal kept a shared file", source: "usb-import" }]
          : [];
        // The backend logged them as it made them.
        for (const warning of warnings) window.__emitBackendLog?.(warning);
        return backend.ok({
          playlistName: payload?.request?.playlistName || "",
          statusText: `Removed USB playlist: ${payload?.request?.playlistName || ""}`,
          removedFromEdb: 1,
          removedFromPdb: 1,
          warnings,
          warningText: warnings.length ? `(${warnings.length} warning${warnings.length === 1 ? "" : "s"})` : ""
        });
      }
    });
  }, { mode });
}

// USB initialize flow: an invalid-but-writable root shows the backend's hint and status, and can be
// initialized and unlocked.
test("USB initialize", async ({ page }) => {
  await installTauriMock(page, "needs-init");
  await page.goto("/");

  await openUsb(page);

  await expect(page.locator("#usbInitRow")).not.toHaveClass(/hidden/);
  await expect(page.locator("#initializeUsbBtn")).toBeEnabled();
  await expect(page.locator("#usbInitHint")).toHaveText("Missing vendor root folder | Missing Contents directory");
  await expect(page.locator("#statusText")).toContainText("USB selected but not initialized.");
  // The heading's diagnostics buttons only show for a usable USB.
  await expect(page.locator("#usbDiagToolbar")).toBeHidden();

  await page.locator("#initializeUsbBtn").click();

  await expect(page.locator("#usbInitRow")).toHaveClass(/hidden/);
  await expect(page.locator("#usbSelectedControls")).not.toHaveClass(/hidden/);
  await expect(page.locator("#usbDiagToolbar")).toBeVisible();
  await expect(page.locator("#reDiagnoseBtn")).toBeVisible();
});

test("a ready USB shows its headline with Check files and no Repair USB", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.override(async (command) => {
      if (command === "run_usb_diagnostics") {
        return backend.ok(backend.usbDiagnostics({
          // connectUsb waits for this badge; the card follows the summary.
          overallStatus: "WARN", statusLabel: "WARN",
          summary: {
            headline: "Ready to play",
            uncheckedText: "Audio and analysis files haven't been checked:",
            uncheckedItems: ["Missing audio files", "Damaged analysis files"]
          }
        }));
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  const card = page.locator("#diagSections .usb-health-verdict");
  await expect(card.locator(".usb-health-headline")).toHaveClass(/diag-check-pass/);
  await expect(card.locator(".usb-health-headline-text")).toHaveText("Ready to play");
  await expect(card.locator(".usb-health-consequence")).toBeHidden();
  await expect(card.locator(".usb-health-symptoms")).toBeHidden();
  await expect(card.locator(".usb-health-notes")).toBeHidden();
  await expect(card.locator(".usb-health-repair-btn")).toBeHidden();
  await expect(card.locator(".usb-health-unchecked-items li")).toHaveText(["Missing audio files", "Damaged analysis files"]);
  await expect(card.locator(".usb-health-check-files-btn")).toBeVisible();
});

// USB playlist removal confirm path handles cancel and confirm; the Event Log header button counts
// errors logged while closed; the log shows console warnings and CSP events, not console.log or
// startup's developer lines, with one filter option per source; an open Event Log updates live: new
// entries on top, repeats coalesce, rows are kept; Diagnostics and Check files render without warning
// panel; USB audio formats: ticks and drag order are saved, and the last ticked format can't be
// unticked.
test("USB playlist removal and the Event Log", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.goto("/");
  {
    // Navigate to USB, select folder, then go to playlists
    await openUsb(page);

    // Open a diagnostics report first -- a successful removal must clear it,
    // since it no longer reflects the (now stale) playlist set it reported on.
    const usbHealthCard = page.locator("#usbHealthCard");
    await usbHealthCard.evaluate((node) => { node.open = true; });
    await page.locator("#reDiagnoseBtn").click();
    await expect(page.locator("#diagSections")).not.toBeEmpty();

    await page.locator('.nav-item[data-view="usb-playlists"]').click();
    await expect(page.locator('[data-usb-playlist="usb-1"]')).toBeVisible();

    // The remove × only shows on the hovered row.
    await expect(page.locator('[data-usb-remove-playlist="usb-1"]')).toBeHidden();
    await page.locator('[data-usb-playlist="usb-1"]').hover();
    await page.locator('[data-usb-remove-playlist="usb-1"]').click();
    await expect(page.locator("#confirmOverlay")).toBeVisible();
    await expect(page.locator("#confirmMessage")).toHaveText("mock remove Warmup?");
    await page.locator("#confirmCancelBtn").click();
    await expect(page.locator("#confirmOverlay")).toBeHidden();
    await expect(page.locator('[data-usb-playlist="usb-1"]')).toBeVisible();

    await page.locator('[data-usb-playlist="usb-1"]').hover();
    await page.locator('[data-usb-remove-playlist="usb-1"]').click();
    await page.locator("#confirmOkBtn").click();

    await expect(page.locator("#statusText")).toContainText("Removed USB playlist: Warmup");
    await expect(page.locator("#usbPlaylists")).toBeEmpty();
    await expect(page.locator("#usbPlaylists")).toHaveAttribute("data-loaded");
    await expect(page.locator("#diagSections")).toBeEmpty();
    await expect(page.locator("#diagOverallStatus")).toBeEmpty();
  }

  await page.reload();
  {
    const badge = page.locator("#eventLogBadge");
    await page.locator("#eventLogBtn").click();
    await expect(badge).toBeHidden();
    await page.locator('.nav-item[data-view="library"]').click();

    await page.evaluate(() => console.warn("badge-test-warning"));
    await expect(badge).toBeHidden();

    await page.evaluate(() => {
      console.error("badge-test-error-1");
      console.error("badge-test-error-2");
    });
    await expect(badge).toHaveText("2");
    await expect(page.locator("#eventLogBtn")).toHaveAttribute("aria-label", "Event Log, 2 new errors");

    await page.locator("#eventLogBtn").click();
    await expect(badge).toBeHidden();
    await expect(page.locator("#eventLogBtn")).toHaveClass(/active/);

    // Errors logged while the log is open are seen, not counted.
    await page.evaluate(() => console.error("badge-test-error-3"));
    await page.locator('.nav-item[data-view="library"]').click();
    await expect(badge).toBeHidden();

    // With the log open, the button goes back to the page it was opened from.
    await page.locator('.nav-item[data-view="usb"]').click();
    await page.locator("#eventLogBtn").click();
    await expect(page.locator("#eventLogBtn")).toHaveAttribute("aria-label", "Back to the previous page");
    await expect(page.locator("#eventLogBtn")).toHaveAttribute("data-tooltip", "Back to the previous page");
    await page.locator("#eventLogBtn").click();
    await expect(page.locator('.nav-item[data-view="usb"]')).toHaveClass(/active/);
    await expect(page.locator("#eventLogBtn")).not.toHaveClass(/active/);
    await expect(page.locator("#eventLogBtn")).toHaveAttribute("aria-label", "Event Log");
    await page.locator('.nav-item[data-view="library"]').click();

    const marker = `console-mirror-${Date.now()}`;
    await page.evaluate((text) => {
      // Repeated "console"-sourced warnings: the source filter still lists it once.
      console.warn(text);
      console.warn(`${text}-again`);
      console.log(`${text}-log`);
      const evt = new Event("securitypolicyviolation");
      Object.defineProperty(evt, "violatedDirective", { value: "style-src", configurable: true });
      Object.defineProperty(evt, "blockedURI", { value: "inline", configurable: true });
      window.dispatchEvent(evt);
    }, marker);

    await page.locator("#eventLogBtn").click();
    const list = page.locator("#eventLogList");
    await expect(list).toContainText(`${marker}-again`);
    await expect(list).toContainText("CSP violation: style-src");
    await expect(list).not.toContainText(`${marker}-log`);
    await expect(list).not.toContainText("Frontend console bridge initialized");
    await expect(list).not.toContainText("Initial view ready");
    await expect(page.locator('#eventLogSourceFilter option[value="console"]')).toHaveCount(1);
  }

  await page.reload();
  {
    await page.locator("#eventLogBtn").click();

    const rows = page.locator("#eventLogList .event-log-row");
    await page.evaluate(() => console.warn("live-first"));
    await expect(rows.first()).toContainText("live-first");
    // Tag a row node: an incremental update must leave it in place.
    await rows.first().evaluate((row) => { row.__kept = true; });

    await page.evaluate(() => console.warn("live-second"));
    await expect(rows.first()).toContainText("live-second");
    expect(await rows.nth(1).evaluate((row) => row.__kept === true && row.textContent.includes("live-first"))).toBe(true);

    // A repeat moves the existing entry back to the top with its count.
    await page.evaluate(() => console.warn("live-first"));
    await expect(rows.first()).toContainText("live-first");
    await expect(rows.first().locator(".event-log-count")).toHaveText("x2");
    await expect(page.locator("#eventLogList .event-log-row", { hasText: "live-first" })).toHaveCount(1);

    // Entries hidden by the level filter don't show up.
    await page.locator("#eventLogLevelFilter").selectOption("error");
    await page.evaluate(() => console.warn("live-filtered-out"));
    await expect(page.locator("#eventLogList")).not.toContainText("live-filtered-out");
    await page.locator("#eventLogLevelFilter").selectOption("all");

    // A flood while open stays capped at the store's 500 entries.
    await page.evaluate(() => {
      for (let i = 0; i < 1200; i += 1) console.warn(`live-flood-${i}`);
    });
    await expect(page.locator("#eventLogSummary")).toContainText("500 events");
    await expect(rows).toHaveCount(500);
    await expect(rows.first()).toContainText("live-flood-1199");
  }

  await page.reload();
  {
    await openUsb(page);
    const usbHealthCard = page.locator("#usbHealthCard");
    await usbHealthCard.evaluate((node) => {
      node.open = true;
    });
    await page.locator("#reDiagnoseBtn").click();
    // The health card: headline, what players show, the repair and the files left unchecked.
    const card = page.locator("#diagSections .usb-health-verdict");
    await expect(card.locator(".usb-health-headline")).toHaveClass(/diag-check-fail/);
    await expect(card.locator(".usb-health-headline-text")).toHaveText("Needs repair");
    await expect(card.locator(".usb-health-symptoms li")).toHaveText(["1 track shows no waveform"]);
    await expect(card.locator(".usb-health-attention")).toBeHidden();
    await expect(card.locator(".usb-health-repair-btn")).toHaveText("Repair USB");
    await expect(card.locator(".usb-health-repair-hint")).toHaveText("The databases are backed up first.");
    await expect(card.locator(".usb-health-unchecked-items li")).toHaveText(["Missing audio files"]);
    const technical = page.locator("#diagSections .diag-technical");
    await expect(technical).not.toHaveAttribute("open");
    await technical.locator("summary").click();
    // The check compares the playlists too.
    await expect(page.locator("#diagSections .diag-group-title")).toHaveText(["Databases", "Library", "Playlists compared"]);
    await expect(page.locator("#diagSections .diag-group").first().locator(".diag-section-title")).toHaveText(["PDB", "Engine DJ"]);
    await expect(page.locator("#diagSections")).toContainText("Overall resolution");
    await expect(page.locator("#diagSections")).toContainText("Kept up to date");
    await expect(page.locator("#diagRawWarnings")).toHaveCount(0);
    await expect(page.locator("#eventLogDot")).toBeHidden();
    // The health dots show the result, with the backend's text.
    await expect(page.locator("#usbHealthDot")).toHaveClass(/health-warn/);
    await expect(page.locator("#usbHealthDot")).toHaveAttribute("data-tooltip", "USB health: warnings");
    await expect(page.locator("#usbHeaderHealthDot")).toHaveClass(/health-warn/);
    // Errors the mock logged take the badge's place; see them so the dot can show.
    await page.locator("#eventLogBtn").click();
    await page.locator('.nav-item[data-view="usb"]').click();

    await card.locator(".usb-health-check-files-btn").click();
    // Check files: what reading the files found, and no more unchecked block.
    await expect(page.locator("#diagOverallStatus")).toHaveText("FAIL");
    await expect(card.locator(".usb-health-headline")).toHaveClass(/diag-check-warn/);
    await expect(card.locator(".usb-health-attention li")).toHaveText(["1 track's audio file is missing"]);
    await expect(card.locator(".usb-health-unchecked")).toBeHidden();
    const filesTechnical = page.locator("#diagSections .diag-technical");
    await expect(filesTechnical).not.toHaveAttribute("open");
    await filesTechnical.locator("summary").click();
    await expect(page.locator("#diagSections .diag-group-title")).toHaveText(["Comparison", "Playlists compared"]);
    await expect(filesTechnical).toContainText("PDB metadata completeness");
    // Per-playlist comparison table: no Issues column; Matched is the backend's text.
    const playlistRow = filesTechnical.locator("tbody tr");
    await expect(playlistRow.locator("td")).toHaveText(["", "Warmup", "3", "2", "2 (67%)"]);
    // A check that links to the Event Log puts a dot on the header button until the log is opened.
    const eventLogDot = page.locator("#eventLogDot");
    await expect(eventLogDot).toBeVisible();
    await filesTechnical.locator(".diag-log-link").click();
    await expect(page.locator("#panel-event-log")).toHaveClass(/active/);
    await expect(eventLogDot).toBeHidden();
    await page.locator('.nav-item[data-view="usb"]').click();
    // Rediagnose goes back to the databases-only check.
    await page.locator("#reDiagnoseBtn").click();
    await expect(card.locator(".usb-health-unchecked")).toBeVisible();
    await expect(page.locator("#diagRawWarnings")).toHaveCount(0);
  }

  await page.reload();
  {
    await openUsb(page);

    const chips = page.locator("#usbAudioFormatsList .usb-cfg-setting-chip");
    const names = page.locator("#usbAudioFormatsList .usb-cfg-setting-name");
    await expect(page.locator("#usbAudioFormatsRow")).toBeVisible();
    await expect(names).toHaveText(["FLAC", "ALAC", "AIFF", "WAV", "MP3", "AAC"]);
    const boxes = page.locator("#usbAudioFormatsList .usb-cfg-setting-check");
    for (let i = 0; i < 6; i += 1) await expect(boxes.nth(i)).toBeChecked();

    const lastAudioFormatCall = () => page.evaluate(() => window.__usbAudioFormatCalls.at(-1));

    await boxes.nth(0).uncheck();
    await expect.poll(lastAudioFormatCall).toEqual([
      { format: "flac", allowed: false },
      { format: "alac", allowed: true },
      { format: "aiff", allowed: true },
      { format: "wav", allowed: true },
      { format: "mp3", allowed: true },
      { format: "aac", allowed: true },
    ]);

    // Untick all but AAC: its box is then the last ticked one and locks.
    for (const index of [1, 2, 3, 4]) {
      await boxes.nth(index).uncheck();
      await expect(boxes.nth(index)).not.toBeChecked();
    }
    await expect(boxes.nth(5)).toBeChecked();
    await expect(boxes.nth(5)).toBeDisabled();
    await expect(chips.nth(5).locator(".usb-cfg-setting-label")).toHaveAttribute("data-tooltip", "At least one format stays ticked");
    await boxes.nth(4).check();
    await expect(boxes.nth(5)).toBeEnabled();

    // Drag MP3 (chip 4) to the left half of FLAC (chip 0): it goes first.
    const handle = chips.nth(4).locator("[data-usb-audio-format-drag-handle]");
    const sourceBox = await handle.boundingBox();
    const targetBox = await chips.nth(0).boundingBox();
    await page.mouse.move(sourceBox.x + sourceBox.width / 2, sourceBox.y + sourceBox.height / 2);
    await page.mouse.down();
    await page.mouse.move(sourceBox.x + sourceBox.width / 2 - 10, sourceBox.y + sourceBox.height / 2, { steps: 5 });
    await page.mouse.move(targetBox.x + targetBox.width * 0.25, targetBox.y + targetBox.height / 2, { steps: 10 });
    await page.mouse.up();

    await expect(names).toHaveText(["MP3", "FLAC", "ALAC", "AIFF", "WAV", "AAC"]);
    await expect.poll(async () => (await lastAudioFormatCall()).map((item) => item.format))
      .toEqual(["mp3", "flac", "alac", "aiff", "wav", "aac"]);
  }
});

test("the USB's Engine DJ library setting, and the diagnostics' button that writes it now", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.goto("/");
  await openUsb(page);

  const box = page.locator("#usbEngineLibraryCheckbox");
  await expect(page.locator("#usbEngineLibraryRow")).toBeVisible();
  await expect(page.locator("#usbEngineLibraryHint")).toHaveText("Rebuilt whenever this app changes this USB");
  await expect(page.locator("#usbEngineLibraryRow .usb-cfg-setting-name")).toHaveText("Denon Prime / Numark Mixstream");
  await expect(box).not.toBeChecked();
  // The Engine DJ version is chosen only for a library this app writes.
  const firmware = page.locator("#usbEngineFirmwareRow");
  await expect(firmware).toBeHidden();
  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  const notes = page.locator("#diagSections .usb-health-note");
  await expect(notes).toHaveCount(0);

  // On: saved on the stick, then the check again, whose note offers to write
  // it now rather than at the next export.
  await box.check();
  await expect.poll(() => page.evaluate(() => window.__engineLibraryCalls)).toEqual([
    { usbRoot: "/Volumes/USB-TEST", enabled: true, firmware: "auto" },
  ]);
  await expect(box).toBeChecked();
  await expect(firmware).toBeVisible();
  await expect(firmware.locator("input[value=auto]")).toBeChecked();
  await expect(page.locator("#usbEngineFirmwareHint")).toHaveText("Automatic writes for Engine 4.1 and newer");

  // For older players: saved with the checkbox as it is, and the backend's
  // hint for the choice shown.
  await firmware.getByText("Engine 3 or 4.0").click();
  await expect.poll(() => page.evaluate(() => window.__engineLibraryCalls.at(-1))).toEqual(
    { usbRoot: "/Volumes/USB-TEST", enabled: true, firmware: "engine-3" },
  );
  await expect(firmware.locator("input[value='engine-3']")).toBeChecked();
  await expect(page.locator("#usbEngineFirmwareHint")).toHaveText("A player on Engine 4.1 or newer converts it");
  await expect(box).toBeChecked();
  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  await expect(notes).toContainText("The Engine DJ library is behind");
  const writeNow = notes.locator(".usb-health-note-action");
  await expect(writeNow).toHaveText("Write Engine DJ Library Now");
  await writeNow.click();
  await expect(notes).toHaveCount(0);
  await expect(page.locator("#statusText")).toContainText("Engine DJ library written (tracks: 3, analyzed: 3, playlists: 1)");
  expect(await page.evaluate(() => window.__engineLibraryCalls.at(-1))).toEqual({ write: "/Volumes/USB-TEST" });
});

test("USB playlists and history tabs show their empty text only after a read finds nothing", async ({ page }) => {
  await installTauriMock(page, "valid");
  await holdEmptyLists(page);
  await countPlaylistFetches(page);
  await page.goto("/");

  await openUsb(page);
  const tabs = [
    { view: "usb-playlists", list: "#usbPlaylists", empty: "No playlists on this USB." },
    { view: "usb-history", list: "#historyList", empty: "No history on this USB." }
  ];
  for (const { view, list } of tabs) {
    await page.locator(`.nav-item[data-view="${view}"]`).click();
    await expect(page.locator(`#panel-${view}`)).toHaveClass(/active/);
    await expect(page.locator(list)).toBeEmpty();
    await expect(page.locator(list)).not.toHaveAttribute("data-loaded");
  }

  await page.evaluate(() => window.__releaseLists());
  for (const { view, list, empty } of tabs) {
    await page.locator(`.nav-item[data-view="${view}"]`).click();
    await expect(page.locator(list)).toHaveAttribute("data-loaded");
    await expect(page.locator(list)).toBeEmpty();
    expect(await page.locator(list).evaluate((node) => getComputedStyle(node, "::before").content)).toBe(`"${empty}"`);
    await expect(page.locator(`#panel-${view} .split > .right`)).toBeHidden();
  }
  await expect(page.locator("#exportHistoryTracklistBtn")).toBeHidden();
  expect(await page.evaluate(() => window.__trackFetches)).toBe(0);
});

test("USB playlists status shows the backend's warning count, linked to the Event Log", async ({ page }) => {
  await installTauriMock(page, "warning-mix");
  await page.goto("/");

  await openUsb(page, "usb-playlists");

  // The first playlist opens by itself, and that doesn't replace the status.
  await expect(page.locator('[data-usb-playlist="usb-1"]')).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading .track-list-heading-name")).toHaveText("Warmup");
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);
  await expect(page.locator("#statusText")).toContainText("USB playlists loaded: 1 | (2 warnings)");
  await expect(page.locator("#statusText .status-warning-link")).toHaveText("(2 warnings)");
});

test("USB lists read after leaving their pages open the first item on return, and keep it on the next return", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    const released = new Promise((resolve) => { window.__releaseReads = resolve; });
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "fetch_usb_playlists") await released;
      if (command === "fetch_usb_histories") {
        await released;
        return backend.ok(backend.usbHistories({ items: [{ id: "h-1", name: "HISTORY 001", tracks: [{ title: "Track A" }] }] }));
      }
      if (command === "fetch_usb_history_tracks") return backend.ok(backend.listPage([backend.track({ title: "Track A", usbMediaPath: "/Contents/track-a.mp3" })]));
    });
  });
  await countPlaylistFetches(page);
  await page.goto("/");

  const nav = (view) => page.locator(`.nav-item[data-view="${view}"]`);
  await nav("usb").click();
  await page.locator("#usbEmptyState .empty-state-action").click();
  await nav("usb-playlists").click();
  await nav("usb-history").click();
  await nav("usb").click();

  await page.evaluate(() => window.__releaseReads());
  const lists = [
    { view: "usb-playlists", row: "#usbPlaylists button", heading: "#usbPlaylistHeading", name: "Warmup", body: "#usbPlaylistTracks" },
    { view: "usb-history", row: "#historyList button", heading: "#historyHeading", name: "HISTORY 001", body: "#historyTracks" },
  ];
  for (const { row } of lists) {
    await expect(page.locator(row)).toHaveCount(1);
    await expect(page.locator(row)).not.toHaveClass(/active/);
  }
  expect(await page.evaluate(() => window.__trackFetches)).toBe(0);

  for (const [index, { view, row, heading, name, body }] of lists.entries()) {
    for (let open = 0; open < 2; open += 1) {
      await nav(view).click();
      await expect(page.locator(row)).toHaveClass(/active/);
      await expect(page.locator(`${heading} .track-list-heading-name`)).toHaveText(name);
      await expect(page.locator(`${body} .track-grid-row`)).toHaveCount(1);
      await nav("usb").click();
    }
    expect(await page.evaluate(() => window.__trackFetches)).toBe(index + 1);
  }
  expect(await page.evaluate(() => window.__playlistFetches)).toBe(1);
});

// Removing a USB playlist keeps the open one; removing the open one opens nothing, even clicking
// its page again, until the page is opened again.
test("removing the open USB playlist", async ({ page }) => {
  await installTauriMock(page, "reorder");
  await listenForBackendEvents(page);
  await countPlaylistFetches(page);
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "fetch_usb_playlist_tracks") await window.__tracksGate;
    });
  });
  await page.goto("/");

  const nav = page.locator('.nav-item[data-view="usb-playlists"]');
  await openUsb(page);
  await nav.click();
  const first = page.locator('[data-usb-playlist="usb-pl-1"]');
  await expect(first).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);

  const rows = page.locator("#usbPlaylists button");
  // The heading keeps its count while the open playlist's table loads again.
  await page.evaluate(() => {
    window.__tracksGate = new Promise((resolve) => { window.__releaseTracks = resolve; });
  });
  await page.locator('[data-usb-playlist="usb-pl-2"]').hover();
  await page.locator('[data-usb-remove-playlist="usb-pl-2"]').click();
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#statusText")).toContainText("Removed USB playlist: Bravo");
  await expect(rows).toHaveCount(2);
  await expect(page.locator("#usbPlaylistHeading .track-list-heading-count")).toHaveText("1 listed");
  await page.evaluate(() => { window.__tracksGate = null; window.__releaseTracks(); });
  await expect(first).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading .track-list-heading-name")).toHaveText("Alpha");
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toContainText("Track A");

  await first.hover();
  await page.locator('[data-usb-remove-playlist="usb-pl-1"]').click();
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#statusText")).toContainText("Removed USB playlist: Alpha");
  await expect(rows).toHaveCount(1);
  await expect(page.locator("#usbPlaylists button.active")).toHaveCount(0);

  await nav.click();
  await page.waitForTimeout(100);
  await expect(page.locator("#usbPlaylists button.active")).toHaveCount(0);
  expect(await page.evaluate(() => window.__trackFetches)).toBe(2);

  await page.locator('.nav-item[data-view="usb"]').click();
  await nav.click();
  await expect(page.locator('[data-usb-playlist="usb-pl-3"]')).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);
  expect(await page.evaluate(() => window.__trackFetches)).toBe(3);

  // A removal's warnings reach the Event Log its status line links to.
  await page.locator("#eventLogBtn").click();
  await expect(page.locator("#eventLogList")).toContainText("Removal kept a shared file");
});

test("a failed USB list read retries when the page is opened again", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    let fetches = 0;
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "fetch_usb_playlists") {
        fetches += 1;
        if (fetches === 1) return { ok: false, error: { code: "IO", message: "read failed" } };
      }
    });
  });
  await page.goto("/");
  await openUsb(page);

  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(page.locator("#statusText")).toContainText("read failed");
  await expect(page.locator("#usbPlaylists")).toBeEmpty();

  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(page.locator('[data-usb-playlist="usb-1"]')).toBeVisible();
});

test("USB sub-nav reveal/hide and fallback to USB panel", async ({ page }) => {
  await installTauriMock(page, "toggle-usb");
  await page.goto("/");

  const usbPlaylistsNav = page.locator('.nav-sub-item[data-view="usb-playlists"]');
  await expect(usbPlaylistsNav).not.toHaveClass(/revealed/);
  await expect(usbPlaylistsNav).toBeHidden(); // Keyboard can't reach it either.

  await openUsb(page);
  await expect(usbPlaylistsNav).toHaveClass(/revealed/);

  await usbPlaylistsNav.click();
  await expect(page.locator("#panel-usb-playlists")).toHaveClass(/active/);

  // Backups opens from the USB page toolbar; the sidebar keeps USB highlighted.
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#usbBackupsBtn").click();
  await expect(page.locator("#panel-backups")).toHaveClass(/active/);
  await expect(page.locator('.nav-item[data-view="usb"]')).toHaveClass(/active/);

  // Second folder pick simulates disconnect/invalid USB in toggle mode.
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#selectUsbFolderBtn").click();
  await expect(usbPlaylistsNav).not.toHaveClass(/revealed/);
  await expect(page.locator("#panel-usb")).toHaveClass(/active/);
});

test("Rediagnose USB opens Health & Diagnostics whatever the result", async ({ page }) => {
  await installTauriMock(page, "valid");
  // A passing check, which the automatic run on USB select leaves collapsed.
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, next) => {
      const result = await next();
      if (command === "run_usb_diagnostics") result.data = { ...result.data, overallStatus: "PASS", statusLabel: "PASS", healthText: "USB health: good" };
      return result;
    });
  });
  await page.goto("/");

  await openUsb(page);
  const usbHealthCard = page.locator("#usbHealthCard");
  await expect(page.locator("#diagOverallStatus")).toHaveText("PASS");
  await expect(usbHealthCard).not.toHaveAttribute("open");

  await page.locator("#reDiagnoseBtn").click();
  await expect(usbHealthCard).toHaveAttribute("open");
  await expect(usbHealthCard).not.toHaveClass(/is-loading/);
});

// Repair USB asks for the unlisted audio's playlist name when the backend
// needs one: Cancel repairs nothing, OK sends the name, then the re-check shows.
test("Repair USB and its playlist name dialog", async ({ page }) => {
  await installTauriMock(page, "valid");
  await countPlaylistFetches(page);
  await page.goto("/");

  await openUsb(page);

  // Load playlists first -- a repair that changed the USB must clear them,
  // since it may have rewritten the PDB playlist tree they came from.
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(page.locator('[data-usb-playlist="usb-1"]')).toBeVisible();
  await page.locator('.nav-item[data-view="usb"]').click();

  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  const card = page.locator("#diagSections .usb-health-verdict");
  const dialog = page.locator("#repairNameOverlay");
  const input = page.locator("#repairNameInput");
  const ok = page.locator("#repairNameOkBtn");

  await card.locator(".usb-health-repair-btn").click();
  await expect(dialog).toBeVisible();
  await expect(page.locator("#repairNameMessage")).toHaveText("2 audio files on this USB aren't in any playlist.");
  await expect(input).toHaveValue("Unindexed");
  await page.locator("#repairNameCancelBtn").click();
  await expect(dialog).toBeHidden();
  expect(await page.evaluate(() => window.__repairRequests)).toEqual([{ usbRoot: "/Volumes/USB-TEST" }]);
  await expect(card.locator(".usb-health-headline-text")).toHaveText("Needs repair");

  await card.locator(".usb-health-repair-btn").click();
  await expect(dialog).toBeVisible();
  // No name, no repair.
  await input.fill("  ");
  await expect(ok).toBeDisabled();
  await input.fill("Found On Stick");
  await expect(ok).toBeEnabled();
  await ok.click();
  await expect(dialog).toBeHidden();
  expect(await page.evaluate(() => window.__repairRequests.at(-1))).toEqual({
    usbRoot: "/Volumes/USB-TEST",
    unindexedPlaylistName: "Found On Stick"
  });
  await expect(card.locator(".usb-health-headline-text")).toHaveText("Ready to play");
  await expect(card.locator(".usb-health-repaired li")).toHaveText(["Added 2 tracks to the playlist Found On Stick"]);
  await expect(card.locator(".usb-health-repair-btn")).toBeHidden();
  await expect(card.locator(".usb-health-check-files-btn")).toBeHidden();
  await expect(page.locator("#statusText")).toContainText("USB repaired");
  expect(await page.evaluate(() => window.__playlistFetches)).toBe(1);

  // The repair cleared the list, so opening the page reads it again.
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(page.locator('[data-usb-playlist="usb-1"]')).toBeVisible();
  expect(await page.evaluate(() => window.__playlistFetches)).toBe(2);
});

test("a repair whose check re-run failed still applies the export status it returns", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__playlistLoads = 0;
    const backend = window.__e2eBackend;
    backend.seed({ playlists: [{ id: "pl-1", name: "Local Set" }] });
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "list_playlists") window.__playlistLoads += 1;
      if (command === "run_usb_diagnostics") {
        return backend.ok(backend.usbDiagnostics({
          overallStatus: "WARN", statusLabel: "WARN",
          summary: { verdict: "NEEDS_REPAIR", headline: "Needs repair", showRepair: true }
        }));
      }
      if (command === "repair_usb_diagnostics") {
        return backend.ok({
          usbContentChanged: true,
          statusText: "USB repaired",
          playlists: [{ id: "pl-1", name: "Local Set", source: "local" }],
          playlistUsbExportStatus: [{ playlistId: "pl-1", playlistName: "Local Set", usbSelected: true, sameNameExistsOnUsb: true, markLabel: "On this USB" }]
        });
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  const mark = page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-1"] .nav-playlist-status');
  await expect(mark).not.toHaveClass(/exported/);
  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  // The repair must not need a second command to refresh the export status.
  const loadsBeforeRepair = await page.evaluate(() => window.__playlistLoads);
  await page.locator("#diagSections .usb-health-repair-btn").click();
  await expect(page.locator("#statusText")).toContainText("USB repaired");
  await expect(page.locator("#statusText")).not.toContainText("Diagnostics refreshed");
  // The same USB is still selected, so its diagnostics panel stays.
  await expect(page.locator("#usbDiagnosticsCard")).toBeVisible();

  await expect(mark).toHaveClass(/exported/);
  await expect(mark).toHaveAttribute("aria-label", "On this USB");
  expect(await page.evaluate(() => window.__playlistLoads)).toBe(loadsBeforeRepair);
});

// Drops on the target row's top, middle or bottom: before it, inside it (a
// folder) or after it.
async function dragViaHandle(page, fromHandleSelector, toRowSelector, dropAt) {
  const source = page.locator(fromHandleSelector);
  const target = page.locator(toRowSelector);
  const sourceBox = await source.boundingBox();
  const targetBox = await target.boundingBox();
  await page.mouse.move(sourceBox.x + sourceBox.width / 2, sourceBox.y + sourceBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(sourceBox.x + sourceBox.width / 2, sourceBox.y + sourceBox.height / 2 + 10, { steps: 5 });
  const at = { top: 0.15, middle: 0.5, bottom: 0.85 }[dropAt];
  const targetY = targetBox.y + targetBox.height * at;
  await page.mouse.move(targetBox.x + targetBox.width / 2, targetY, { steps: 10 });
  await page.mouse.up();
}

const usbTrackIds = (page) => page.locator("#usbPlaylistTracks .track-grid-row[data-track-id]")
  .evaluateAll((rows) => rows.map((row) => row.dataset.trackId));
const usbTrackHandle = (trackId) => `#usbPlaylistTracks .track-grid-row[data-track-id="${trackId}"] [data-playlist-track-drag-handle]`;
const usbTrackRow = (trackId) => `#usbPlaylistTracks .track-grid-row[data-track-id="${trackId}"]`;

// The stick's folders: the list is the backend's tree, indented as in the sidebar. In Edit
// order a playlist or a folder (with what it holds) drops before or after any row, into that
// row's folder, or inside a folder; a move the backend refuses re-reads the list.
test("USB playlists in folders: tree rows and Edit order between folders", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    const playlist = (id, name) => ({ id, name, source: "PDB", trackCount: 1, totalDurationMs: 0, durationUnknownCount: 0 });
    const row = (kind, id, parentId, depth, name) => ({ kind, id, parentId, depth, name });
    const sets = row("folder", "usb-f-sets", "", 0, "Sets");
    const old = row("folder", "usb-f-old", "", 0, "Old");
    window.__moves = [];
    let tree = [
      sets,
      row("playlist", "usb-pl-1", "usb-f-sets", 1, "Warm"),
      row("playlist", "usb-pl-2", "usb-f-sets", 1, "Peak"),
      old,
      row("playlist", "usb-pl-3", "", 0, "Top"),
    ];
    // The backend's answer to each move, in turn.
    const answers = [
      // Top before Warm: into Sets.
      [sets, row("playlist", "usb-pl-3", "usb-f-sets", 1, "Top"), row("playlist", "usb-pl-1", "usb-f-sets", 1, "Warm"),
        row("playlist", "usb-pl-2", "usb-f-sets", 1, "Peak"), old],
      // Peak inside Old.
      [sets, row("playlist", "usb-pl-3", "usb-f-sets", 1, "Top"), row("playlist", "usb-pl-1", "usb-f-sets", 1, "Warm"),
        old, row("playlist", "usb-pl-2", "usb-f-old", 1, "Peak")],
      // Sets inside Old, with what it holds.
      [old, row("playlist", "usb-pl-2", "usb-f-old", 1, "Peak"), row("folder", "usb-f-sets", "usb-f-old", 1, "Sets"),
        row("playlist", "usb-pl-3", "usb-f-sets", 2, "Top"), row("playlist", "usb-pl-1", "usb-f-sets", 2, "Warm")],
    ];
    backend.override(async (command, request) => {
      if (command === "fetch_usb_playlists") {
        window.__fetches = (window.__fetches || 0) + 1;
        return backend.ok(backend.usbPlaylists({
          items: [playlist("usb-pl-1", "Sets / Warm"), playlist("usb-pl-2", "Sets / Peak"), playlist("usb-pl-3", "Top")],
          tree,
        }));
      }
      if (command === "begin_usb_order_edit") {
        return backend.ok({ orderEdit: backend.orderEditState({ active: true, editingText: "Editing" }), statusText: "" });
      }
      if (command === "move_usb_playlist") {
        window.__moves.push(request);
        if (!answers.length) return backend.fail("There is already a playlist or folder named “Warm” there", "VALIDATION");
        tree = answers.shift();
        return backend.ok({ orderEdit: backend.orderEditState({ active: true, changed: true, editingText: "Editing" }), tree });
      }
    });
  });
  await page.goto("/");
  await openUsb(page);
  await page.locator('.nav-item[data-view="usb-playlists"]').click();

  const items = page.locator("#usbPlaylists > li");
  const lines = () => items.evaluateAll((lis) => lis.map((li) => `${"  ".repeat(Number(li.dataset.depth))}${li.querySelector(".playlist-label").textContent}`));
  await expect.poll(lines).toEqual(["Sets", "  Warm", "  Peak", "Old", "Top"]);
  expect(await items.evaluateAll((lis) => lis.map((li) => `${li.dataset.treeKind} ${li.style.getPropertyValue("--nav-depth")}`)))
    .toEqual(["folder 0", "playlist 1", "playlist 1", "folder 0", "playlist 0"]);
  await expect(items.first().locator(".nav-folder-toggle.is-open")).toHaveCount(1);
  // The page opens the first playlist, not the folder before it.
  const warm = page.locator('[data-usb-playlist="usb-pl-1"]');
  await expect(warm).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading")).toContainText("Warm");
  // A folder row opens nothing: Warm stays open.
  await items.first().locator("button").click();
  await expect(warm).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading")).toContainText("Warm");

  await page.locator("#usbEditOrderBtn").click();
  const handle = (id) => `#usbPlaylists > li[data-tree-id="${id}"] [data-usb-drag-handle]`;
  const rowOf = (id) => `#usbPlaylists > li[data-tree-id="${id}"]`;
  const move = (fields) => ({
    usbRoot: "/Volumes/USB-TEST", beforePlaylistId: null, afterPlaylistId: null, intoFolderId: null, ...fields,
  });
  // Top onto the top of Warm: before it, into Sets.
  await dragViaHandle(page, handle("usb-pl-3"), rowOf("usb-pl-1"), "top");
  await expect.poll(lines).toEqual(["Sets", "  Top", "  Warm", "  Peak", "Old"]);
  expect(await page.evaluate(() => window.__moves)).toEqual([move({ playlistId: "usb-pl-3", beforePlaylistId: "usb-pl-1" })]);
  // Peak onto the middle of Old: inside it.
  await dragViaHandle(page, handle("usb-pl-2"), rowOf("usb-f-old"), "middle");
  await expect.poll(lines).toEqual(["Sets", "  Top", "  Warm", "Old", "  Peak"]);
  expect((await page.evaluate(() => window.__moves)).at(-1)).toEqual(move({ playlistId: "usb-pl-2", intoFolderId: "usb-f-old" }));
  // A folder drops nowhere in itself: Sets onto Warm sends nothing.
  await dragViaHandle(page, handle("usb-f-sets"), rowOf("usb-pl-1"), "middle");
  expect(await page.evaluate(() => window.__moves)).toHaveLength(2);
  // Sets onto the middle of Old: inside it, with what it holds.
  await dragViaHandle(page, handle("usb-f-sets"), rowOf("usb-f-old"), "middle");
  await expect.poll(lines).toEqual(["Old", "  Peak", "  Sets", "    Top", "    Warm"]);
  expect((await page.evaluate(() => window.__moves)).at(-1)).toEqual(move({ playlistId: "usb-f-sets", intoFolderId: "usb-f-old" }));
  // A move the backend refuses: its reason shows and the list is read again.
  const fetches = await page.evaluate(() => window.__fetches);
  await dragViaHandle(page, handle("usb-pl-1"), rowOf("usb-f-old"), "bottom");
  await expect(page.locator("#statusText")).toContainText("There is already a playlist or folder named “Warm” there");
  await expect.poll(() => page.evaluate(() => window.__fetches)).toBeGreaterThan(fetches);
  await expect.poll(lines).toEqual(["Old", "  Peak", "  Sets", "    Top", "    Warm"]);
});

// Edit order: playlists and tracks are put in a new order (drag or sort) and nothing is sent to
// be written until Save order; Cancel drops it. Going to any other page with unsaved changes,
// the other USB pages too, asks to save, discard or stay.
test("USB playlist reorder", async ({ page }) => {
  await installTauriMock(page, "reorder");
  await countPlaylistFetches(page);
  await page.goto("/");

  await openUsb(page);

  // Open a diagnostics report first -- a successful save must clear it,
  // since it no longer reflects the playlist order it reported on.
  const usbHealthCard = page.locator("#usbHealthCard");
  await usbHealthCard.evaluate((node) => { node.open = true; });
  await page.locator("#reDiagnoseBtn").click();
  await expect(page.locator("#diagSections")).not.toBeEmpty();

  await page.locator('.nav-item[data-view="usb-playlists"]').click();

  const rows = page.locator("#usbPlaylists [data-usb-playlist]");
  const editBtn = page.locator("#usbEditOrderBtn");
  const saveBtn = page.locator("#usbSaveOrderBtn");
  const cancelBtn = page.locator("#usbCancelOrderBtn");
  const editText = page.locator("#usbOrderEditText");
  const trackHeader = page.locator('[data-body-id="usbPlaylistTracks"] [role="columnheader"][data-sort-key="artist"]');
  const dialog = page.locator("#confirmOverlay");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0)).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);

  // Browsing: no drag handles, and a sort only changes the view.
  await expect(page.locator("#usbPlaylists [data-usb-drag-handle]").first()).toBeHidden();
  await expect(page.locator("#usbPlaylistTracks [data-playlist-track-drag-handle]")).toHaveCount(0);
  await expect(saveBtn).toBeHidden();
  await rows.nth(1).click();
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(3);
  await trackHeader.click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-l", "t-b", "t-k"]);
  expect(await requestsTo(page, "sort_usb_playlist_tracks")).toHaveLength(0);
  // Back to the order on the stick.
  for (let i = 0; i < 4; i += 1) await trackHeader.click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-b", "t-k", "t-l"]);
  await rows.nth(0).click();

  // The columns can't change while editing (a header sort is the pending order then).
  const columnsBtn = page.locator('#panel-usb-playlists [data-track-columns-button]');
  const selectCell = page.locator("#usbPlaylistTracks .track-grid-row .td-select").first();
  const browseSelectX = (await selectCell.boundingBox()).x;
  await expect(columnsBtn).toBeEnabled();
  await editBtn.click();
  await expect.poll(async () => (await selectCell.boundingBox()).x).toBeGreaterThan(browseSelectX + 10);
  await expect(editText).toHaveText("Editing order: nothing changed yet");
  await expect(saveBtn).toBeDisabled();
  await expect(columnsBtn).toBeDisabled();
  await expect(columnsBtn).toHaveAttribute("data-tooltip", "Save or cancel the order edit first to change the columns");
  await expect(cancelBtn).toBeVisible();
  await expect(page.locator("#usbPlaylists [data-usb-drag-handle]").first()).toBeVisible();
  await expect(page.locator("#usbPlaylistTracks [data-playlist-track-drag-handle]")).toHaveCount(1);

  // Drag "Alpha" (row 0) to below "Charlie" (row 2), moving it to the end.
  await dragViaHandle(page, "#usbPlaylists li:nth-child(1) [data-usb-drag-handle]", "#usbPlaylists li:nth-child(3)", "bottom");
  await expect(rows.nth(0)).toContainText("Bravo");
  await expect(rows.nth(1)).toContainText("Charlie");
  await expect(rows.nth(2)).toContainText("Alpha");
  expect(await requestsTo(page, "move_usb_playlist")).toEqual([
    { usbRoot: "/Volumes/USB-TEST", playlistId: "usb-pl-1", beforePlaylistId: null, afterPlaylistId: "usb-pl-3", intoFolderId: null }
  ]);
  await expect(editText).toHaveText("Editing order: playlist order changed");
  await expect(saveBtn).toBeEnabled();
  // The moved playlist stays open.
  await expect(rows.nth(2)).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading .track-list-heading-name")).toHaveText("Alpha");

  // A track drag in Bravo: B to the end.
  await rows.nth(0).click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-b", "t-k", "t-l"]);
  await dragViaHandle(page, usbTrackHandle("t-b"), usbTrackRow("t-l"), "bottom");
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-k", "t-l", "t-b"]);
  expect(await requestsTo(page, "move_usb_playlist_track")).toEqual([
    { usbRoot: "/Volumes/USB-TEST", playlistId: "usb-pl-2", moveEntryId: "t-b", beforeEntryId: null }
  ]);
  await expect(rows.nth(0).locator(".playlist-order-edited")).toBeVisible();
  await expect(rows.nth(1).locator(".playlist-order-edited")).toBeHidden();
  await expect(editText).toHaveText("Editing order: playlist order and 1 track order changed");

  // A sort click makes the sort the pending order: through the header's cycle (artist up and
  // down, then title up and down), the pages are fetched in their natural (pending) order.
  const fetchesBefore = (await requestsTo(page, "fetch_usb_playlist_tracks")).length;
  for (const [sortBy, sortDir, order] of [
    ["artist", "asc", ["t-l", "t-b", "t-k"]],
    ["artist", "desc", ["t-k", "t-b", "t-l"]],
    ["title", "asc", ["t-b", "t-k", "t-l"]],
    ["title", "desc", ["t-l", "t-k", "t-b"]],
  ]) {
    await trackHeader.click();
    await expect.poll(() => usbTrackIds(page)).toEqual(order);
    expect((await requestsTo(page, "sort_usb_playlist_tracks")).at(-1)).toEqual({ usbRoot: "/Volumes/USB-TEST", playlistId: "usb-pl-2", sortBy, sortDir });
  }
  await expect(trackHeader).toHaveClass(/sort-desc/);
  // The cycle's unsorted state keeps the pending order.
  await trackHeader.click();
  await expect(trackHeader).not.toHaveClass(/sort-(asc|desc)/);
  await page.waitForTimeout(100);
  expect(await usbTrackIds(page)).toEqual(["t-l", "t-k", "t-b"]);
  expect(await requestsTo(page, "sort_usb_playlist_tracks")).toHaveLength(4);
  const fetches = (await requestsTo(page, "fetch_usb_playlist_tracks")).slice(fetchesBefore);
  expect(fetches.length).toBeGreaterThan(0);
  expect(fetches.every((request) => request.sortBy === null)).toBe(true);

  // A drag after a sort click moves the row without sorting again, and forgets the header choice.
  await trackHeader.click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-l", "t-b", "t-k"]);
  await dragViaHandle(page, usbTrackHandle("t-k"), usbTrackRow("t-l"), "top");
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-k", "t-l", "t-b"]);
  expect(await requestsTo(page, "sort_usb_playlist_tracks")).toHaveLength(5);
  expect((await requestsTo(page, "move_usb_playlist_track")).at(-1)).toEqual(
    { usbRoot: "/Volumes/USB-TEST", playlistId: "usb-pl-2", moveEntryId: "t-k", beforeEntryId: "t-l" }
  );
  await expect(trackHeader).not.toHaveClass(/sort-(asc|desc)/);

  // Searching: the handles stay, disabled.
  await page.locator("#usbTrackSearch").fill("Lima");
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);
  const disabledHandle = page.locator("#usbPlaylistTracks .td-drag .drag-handle");
  await expect(disabledHandle).toHaveClass(/disabled/);
  await expect(disabledHandle).toHaveAttribute("data-tooltip", "Clear the search to drag tracks");
  await page.locator("#usbTrackSearch").fill("");
  await expect(page.locator("#usbPlaylistTracks [data-playlist-track-drag-handle]")).toHaveCount(3);

  // Leaving with unsaved changes, for any page: Escape, a backdrop click and Stay keep the edit
  // and the page.
  const libraryNav = page.locator('.nav-item[data-view="library"]');
  const dismissals = [
    () => page.keyboard.press("Escape"),
    () => dialog.click({ position: { x: 5, y: 5 } }),
    () => page.locator("#confirmCancelBtn").click(),
  ];
  for (const [i, view] of ["library", "usb", "usb-history", "usb-player-menu"].entries()) {
    await page.locator(`.nav-item[data-view="${view}"]`).click();
    await expect(dialog).toBeVisible();
    await expect(page.locator("#confirmTitle")).toHaveText("Unsaved order");
    await expect(page.locator("#confirmOkBtn")).toHaveText("Save order");
    await expect(page.locator("#confirmAltBtn")).toHaveText("Discard changes");
    await expect(page.locator("#confirmCancelBtn")).toHaveText("Stay");
    await dismissals[i % dismissals.length]();
    await expect(dialog).toBeHidden();
    await expect(page.locator("#panel-usb-playlists")).toHaveClass(/active/);
  }
  expect(await requestsTo(page, "commit_usb_order_edit")).toHaveLength(0);
  expect(await requestsTo(page, "cancel_usb_order_edit")).toHaveLength(0);
  await expect(editText).toContainText("changed");

  // Discard: the edit is cancelled, then the view switches.
  await libraryNav.click();
  await page.locator("#confirmAltBtn").click();
  await expect(page.locator("#panel-library")).toHaveClass(/active/);
  expect(await requestsTo(page, "cancel_usb_order_edit")).toHaveLength(1);
  expect(await requestsTo(page, "commit_usb_order_edit")).toHaveLength(0);
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(rows.nth(0)).toContainText("Alpha");
  await expect(editBtn).toBeVisible();
  await expect(page.locator("#usbPlaylists [data-usb-drag-handle]").first()).toBeHidden();

  // Save from the dialog: the edit is saved, then the view switches.
  await editBtn.click();
  await dragViaHandle(page, "#usbPlaylists li:nth-child(1) [data-usb-drag-handle]", "#usbPlaylists li:nth-child(3)", "bottom");
  await expect(rows.nth(2)).toContainText("Alpha");
  await libraryNav.click();
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#panel-library")).toHaveClass(/active/);
  expect(await requestsTo(page, "commit_usb_order_edit")).toEqual([{ usbRoot: "/Volumes/USB-TEST" }]);
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(rows.nth(2)).toContainText("Alpha");
  await expect(editBtn).toBeVisible();

  // With nothing changed, leaving just ends the edit.
  await page.waitForTimeout(1200); // let the previous USB read's completion message clear
  await expect(page.locator("#progressFooter")).not.toHaveClass(/active/);
  await editBtn.click();
  await libraryNav.click();
  await expect(page.locator("#panel-library")).toHaveClass(/active/);
  await expect(dialog).toBeHidden();
  await expect(page.locator("#progressFooter")).not.toHaveClass(/active/);
  expect(await requestsTo(page, "cancel_usb_order_edit")).toHaveLength(2);
  await page.locator('.nav-item[data-view="usb-playlists"]').click();

  // Save order: the status line with its warnings, the stale diagnostics gone.
  await editBtn.click();
  await dragViaHandle(page, "#usbPlaylists li:nth-child(3) [data-usb-drag-handle]", "#usbPlaylists li:nth-child(1)", "top");
  await expect(rows.nth(0)).toContainText("Alpha");
  await saveBtn.click();
  await expect(page.locator("#statusText")).toContainText("Order saved to the USB");
  await expect(page.locator("#statusText .status-warning-link")).toHaveText("(1 warning)");
  await expect(page.locator("#diagSections")).toBeEmpty();
  await expect(page.locator("#diagOverallStatus")).toBeEmpty();
  await expect(editBtn).toBeVisible();
  await expect(columnsBtn).toBeEnabled();
  await expect(rows.nth(0)).toContainText("Alpha");

  // Cancel: the order on the stick comes back.
  await editBtn.click();
  await dragViaHandle(page, "#usbPlaylists li:nth-child(1) [data-usb-drag-handle]", "#usbPlaylists li:nth-child(3)", "bottom");
  await expect(rows.nth(2)).toContainText("Alpha");
  await cancelBtn.click();
  await expect(page.locator("#statusText")).toContainText("Order changes discarded");
  await expect(rows.nth(0)).toContainText("Alpha");
  await expect(editBtn).toBeVisible();
  await expect(columnsBtn).toBeEnabled();
  await expect(columnsBtn).toHaveAttribute("data-tooltip", "Show, hide and reorder columns");
  expect(await requestsTo(page, "cancel_usb_order_edit")).toHaveLength(3);

  // A view sort from before the edit becomes the pending order when a drag starts, then the
  // row moves among what was on screen.
  await rows.nth(1).click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-b", "t-k", "t-l"]);
  await trackHeader.click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-l", "t-b", "t-k"]);
  const sortsBefore = (await requestsTo(page, "sort_usb_playlist_tracks")).length;
  await editBtn.click();
  // Let the drag column finish entering before starting the native drag: its
  // target rows slide sideways with it.
  await expect.poll(async () => (await selectCell.boundingBox()).x).toBeGreaterThan(browseSelectX + 20);
  await page.waitForTimeout(200);
  await dragViaHandle(page, usbTrackHandle("t-k"), usbTrackRow("t-l"), "top");
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-k", "t-l", "t-b"]);
  expect((await requestsTo(page, "sort_usb_playlist_tracks")).slice(sortsBefore)).toEqual([
    { usbRoot: "/Volumes/USB-TEST", playlistId: "usb-pl-2", sortBy: "artist", sortDir: "asc" }
  ]);
  expect((await requestsTo(page, "move_usb_playlist_track")).at(-1)).toEqual(
    { usbRoot: "/Volumes/USB-TEST", playlistId: "usb-pl-2", moveEntryId: "t-k", beforeEntryId: "t-l" }
  );
  await expect(trackHeader).not.toHaveClass(/sort-(asc|desc)/);
  await cancelBtn.click();
  await expect.poll(() => usbTrackIds(page)).toEqual(["t-b", "t-k", "t-l"]);
});

test("cancelling an untouched USB order edit does not show progress", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.goto("/");
  await openUsb(page, "usb-playlists");

  const progress = page.locator("#progressFooter");
  const editBtn = page.locator("#usbEditOrderBtn");
  const readsBeforeCancel = (await requestsTo(page, "fetch_usb_playlists")).length;
  await editBtn.click();
  await expect(page.locator("#usbOrderEditText")).toHaveText("Editing order: nothing changed yet");
  await page.locator("#usbCancelOrderBtn").click();
  await expect(page.locator("#statusText")).toContainText("Order changes discarded");
  await expect(progress).not.toHaveClass(/active/);
  expect(await requestsTo(page, "fetch_usb_playlists")).toHaveLength(readsBeforeCancel);
});

// A failed save re-reads the list, shows the error and keeps the edit on, also when it was the
// leave dialog's Save (the view stays). The save's failure shows even when the re-read fails.
test("Edit order stays off while the USB check finds playlists players show differently", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => { window.__usbNeedsRepair = true; });
  await page.goto("/");
  await openUsb(page);
  await page.locator('.nav-item[data-view="usb-playlists"]').click();

  const editBtn = page.locator("#usbEditOrderBtn");
  const editTooltip = page.locator("#usbEditOrderTooltip");
  await expect(editBtn).toBeDisabled();
  await expect(editTooltip).toHaveAttribute("data-tooltip", /Run Repair USB in Health & Diagnostics first/);
  await editTooltip.hover();
  await expect(page.locator("#app-tooltip")).toHaveText(/Run Repair USB in Health & Diagnostics first/);

  // The next check finds nothing to repair: Edit order unlocks with it.
  await page.evaluate(() => { window.__usbNeedsRepair = false; });
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  await page.locator("#reDiagnoseBtn").click();
  await expect(page.locator("#diagOverallStatus")).not.toBeEmpty();
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(editBtn).toBeEnabled();
  await expect(editTooltip).not.toHaveAttribute("data-tooltip");
});

test("failed USB playlist reorder", async ({ page }) => {
  await installTauriMock(page, "reorder");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.override(async (command) => {
      if (command === "commit_usb_order_edit") return backend.fail("Failed to save the order: write failed", "IO");
      // `__stickGone`: the read after the failed save fails too.
      if (command === "fetch_usb_playlists" && window.__stickGone) return backend.fail("stick gone", "IO");
    });
  });
  await countPlaylistFetches(page);
  await page.goto("/");

  await openUsb(page, "usb-playlists");

  const rows = page.locator("#usbPlaylists [data-usb-playlist]");
  const saveBtn = page.locator("#usbSaveOrderBtn");
  await expect(rows.nth(0)).toHaveClass(/active/);
  await page.locator("#usbEditOrderBtn").click();
  await dragViaHandle(page, "#usbPlaylists li:nth-child(1) [data-usb-drag-handle]", "#usbPlaylists li:nth-child(3)", "bottom");
  await expect(rows.nth(2)).toContainText("Alpha");
  const fetchesBefore = await page.evaluate(() => window.__playlistFetches);

  await saveBtn.click();
  await expect(page.locator("#statusText")).toContainText("Failed to save the order: write failed");
  await expect.poll(() => page.evaluate(() => window.__playlistFetches)).toBe(fetchesBefore + 1);
  // Still editing, the pending order still shown.
  await expect(saveBtn).toBeEnabled();
  await expect(page.locator("#usbOrderEditText")).toHaveText("Editing order: playlist order changed");
  await expect(rows.nth(2)).toContainText("Alpha");
  await expect(rows.nth(2)).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading .track-list-heading-name")).toHaveText("Alpha");

  // Save from the leave dialog fails: no view switch.
  await page.locator('.nav-item[data-view="library"]').click();
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#statusText")).toContainText("Failed to save the order: write failed");
  await expect(page.locator("#panel-usb-playlists")).toHaveClass(/active/);
  await expect(saveBtn).toBeEnabled();

  // The stick went away: the save's failure, not the read's, and the read's
  // failure on the progress bar.
  await page.evaluate(() => { window.__stickGone = true; });
  await saveBtn.click();
  await expect(page.locator("#progressText")).toHaveText("USB load failed");
  await expect(page.locator("#progressFooter")).toHaveClass(/error/);
  await expect(page.locator("#statusText")).toContainText("Failed to save the order: write failed");
  // The failure stays until its × closes it.
  await page.locator("#progressDismiss").click();
  await expect(page.locator("#progressFooter")).not.toHaveClass(/active/);
});

test("USB playlist drag auto-scrolls the list when held near its bottom edge", async ({ page }) => {
  await installTauriMock(page, "reorder-scroll");
  await page.goto("/");

  await openUsb(page, "usb-playlists");

  const list = page.locator("#usbPlaylists");
  await expect(page.locator("#usbPlaylists [data-usb-playlist]")).toHaveCount(40);

  const initialScrollTop = await list.evaluate((node) => node.scrollTop);
  expect(initialScrollTop).toBe(0);

  // The progress footer briefly overlaps the bottom of the viewport after a
  // refresh -- wait for it to clear so it doesn't swallow the drag events
  // meant for the list underneath it.
  await expect(page.locator("#progressFooter")).not.toHaveClass(/active/, { timeout: 3000 });

  await page.locator("#usbEditOrderBtn").click();
  const handle = page.locator('#usbPlaylists li:nth-child(1) [data-usb-drag-handle]');
  const handleBox = await handle.boundingBox();
  const listBox = await list.boundingBox();

  await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2 + 10, { steps: 5 });

  // Move down toward the bottom edge of the scrollable list, then dwell
  // there -- native dragover keeps firing periodically while the pointer
  // stays over a valid drop target, which is what drives auto-scroll (see
  // dnd_autoscroll.mjs).
  const endX = listBox.x + listBox.width / 2;
  const endY = listBox.y + listBox.height - 4;
  await page.mouse.move(endX, endY, { steps: 15 });
  for (let i = 0; i < 15; i += 1) {
    await page.mouse.move(endX, endY - (i % 2), { steps: 1 });
    await page.waitForTimeout(80);
  }

  await page.waitForFunction(
    () => document.querySelector("#usbPlaylists").scrollTop > 0,
    null,
    { timeout: 3000 }
  );
  const scrolledTop = await list.evaluate((node) => node.scrollTop);
  await page.mouse.up();

  expect(scrolledTop).toBeGreaterThan(0);
});

test("USB toggle race ends in deterministic final state, with nothing left of the previous USB", async ({ page }) => {
  await installTauriMock(page, "toggle-usb");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.seed({ playlists: [{ id: "pl-1", name: "Local Set" }] });
    backend.override(async (command, _request, _payload, next) => {
      const playlistUsbExportStatus = [{ playlistId: "pl-1", playlistName: "Local Set", usbSelected: true, sameNameExistsOnUsb: true, markLabel: "On this USB" }];
      if (command === "fetch_usb_playlists") {
        const backend = window.__e2eBackend;
        return backend.ok(backend.usbPlaylists({ items: [{ id: "usb-1", name: "Warmup", tracks: [] }], playlistUsbExportStatus }));
      }
      const result = await next();
      if (command === "run_usb_diagnostics") {
        result.data = { ...result.data, playlistUsbExportStatus };
      }
      return result;
    });
  });
  await page.goto("/");

  const usbPlaylistsNav = page.locator('.nav-sub-item[data-view="usb-playlists"]');
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#usbEmptyState .empty-state-action").click(); // valid (1)
  await expect(usbPlaylistsNav).toHaveClass(/revealed/);

  await page.locator("#selectUsbFolderBtn").click(); // invalid (2)
  await page.locator("#selectUsbFolderBtn").click(); // valid (3)
  await usbPlaylistsNav.click();
  await expect(page.locator("#panel-usb-playlists")).toHaveClass(/active/);
  await expect(page.locator('[data-usb-playlist="usb-1"]')).toBeVisible();
  await expect(page.locator("#usbCountsText")).not.toBeEmpty();
  await page.locator('.nav-sub-item[data-view="usb-history"]').click();
  await expect(page.locator("#historyList")).toHaveAttribute("data-loaded");
  const mark = page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-1"] .nav-playlist-status');
  await expect(mark).toHaveClass(/exported/);
  await page.locator('.nav-item[data-view="usb"]').click();
  await expect(page.locator("#usbDiagnosticsCard")).toBeVisible();
  await page.locator("#selectUsbFolderBtn").click(); // invalid (4)

  await expect(usbPlaylistsNav).not.toHaveClass(/revealed/);
  await expect(page.locator("#panel-usb")).toHaveClass(/active/);
  // The lists are cleared and unread, so they show nothing rather than "no playlists".
  await expect(page.locator("#usbPlaylists")).toBeEmpty();
  await expect(page.locator("#usbPlaylists")).not.toHaveAttribute("data-loaded");
  await expect(page.locator("#usbCountsText")).toBeEmpty();
  await expect(page.locator("#historyList")).toBeEmpty();
  await expect(page.locator("#historyList")).not.toHaveAttribute("data-loaded");
  await expect(page.locator("#historyCountsText")).toBeEmpty();
  await expect(mark).not.toHaveClass(/exported/);
  await expect(page.locator("#usbDiagnosticsCard")).toBeHidden();
});

test("a USB list read overtaken by a USB change drops its late response", async ({ page }) => {
  await installTauriMock(page, "toggle-usb");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    const playlist = (name) => ({ id: name, name, source: "mock-tauri", tracks: [] });
    const released = new Promise((resolve) => { window.__releaseFirstRead = resolve; });
    let fetches = 0;
    backend.override(async (command, _request, _payload, next) => {
      if (command !== "fetch_usb_playlists") return next();
      fetches += 1;
      if (fetches > 1) return backend.ok(backend.usbPlaylists({ items: [playlist("Fresh")] }));
      await released;
      return backend.ok(backend.usbPlaylists({ items: [playlist("Stale")] }));
    });
  });
  await page.goto("/");

  const usbPlaylistsNav = page.locator('.nav-sub-item[data-view="usb-playlists"]');
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#usbEmptyState .empty-state-action").click(); // valid
  await usbPlaylistsNav.click(); // the first read starts and stays open

  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#selectUsbFolderBtn").click(); // invalid
  await expect(usbPlaylistsNav).not.toHaveClass(/revealed/);
  await page.locator("#selectUsbFolderBtn").click(); // valid
  await expect(usbPlaylistsNav).toHaveClass(/revealed/);
  await usbPlaylistsNav.click();
  await expect(page.locator('[data-usb-playlist="Fresh"]')).toBeVisible();

  await page.evaluate(async () => {
    window.__releaseFirstRead();
    await new Promise((resolve) => setTimeout(resolve, 50));
  });
  await expect(page.locator('[data-usb-playlist="Fresh"]')).toBeVisible();
  await expect(page.locator('[data-usb-playlist="Stale"]')).toHaveCount(0);
});

test("a job started right after another finished keeps its progress footer", async ({ page }) => {
  await installTauriMock(page, "progress-race");
  await page.goto("/");

  await openUsb(page, "usb-playlists");
  // The read finished; its footer is due to hide 1.2s from now.
  await expect(page.locator("#progressText")).toContainText("Done");

  // Every text the footer shows, in order: the done text is up for only 350 ms.
  await page.evaluate(() => {
    const node = document.getElementById("progressText");
    window.__progressTexts = [];
    new MutationObserver(() => window.__progressTexts.push(node.textContent))
      .observe(node, { childList: true, characterData: true, subtree: true });
  });
  await page.locator("#addPlaylistBtn").click();
  await page.locator(".nav-new-input").fill("Race");
  await page.locator(".nav-new-input").press("Enter");
  await expect(page.locator("#progressText")).toContainText("Saving playlist");

  // Past the read's hide delay, the still-running save keeps the footer.
  await page.waitForTimeout(1500);
  await expect(page.locator("#progressFooter")).toHaveClass(/active/);
  await expect(page.locator("#progressText")).toContainText("Saving playlist");

  // The job's own texts: running first, done once the save is in.
  await expect.poll(() => page.evaluate(() => window.__progressTexts)).toContain("Creating playlist done");
  const texts = await page.evaluate(() => window.__progressTexts);
  expect(texts.indexOf("Creating playlist...")).toBeGreaterThanOrEqual(0);
  expect(texts.indexOf("Creating playlist...")).toBeLessThan(texts.indexOf("Creating playlist done"));
});

test("a failed playlist create leaves its failed text on the progress footer", async ({ page }) => {
  await installTauriMock(page, "create-fails");
  await page.goto("/");

  await page.locator("#addPlaylistBtn").click();
  await page.locator(".nav-new-input").fill("Doomed");
  await page.locator(".nav-new-input").press("Enter");

  await expect(page.locator("#progressText")).toHaveText("Creating playlist failed");
  await expect(page.locator("#progressFooter")).toHaveClass(/error/);
  await expect(page.locator("#progressFooter")).toHaveClass(/dismissable/);
});

async function connectUsb(page) {
  await openUsb(page);
  await expect(page.locator("#diagOverallStatus")).toHaveText("WARN");
}

// What a running job blocks comes from the backend (`jobs:blocked`, the table in
// job_conflicts.rs): every control of a blocked group is off, says why, and ignores clicks,
// until the groups are free again. Controls keep their own enabled state meanwhile.
// A reload of the window (a language change) while an order edit is open: the backend
// still has it, so naming the drive is off from the start, without a `jobs:blocked`.
test("a reloaded window asks what's blocked", async ({ page }) => {
  await installTauriMock(page, "valid");
  await listenForBackendEvents(page);
  await page.addInitScript(() => {
    window.__e2eBackend.override(async (command) => {
      if (command === "get_blocked_actions") {
        return { ok: true, data: { blockedActions: { "usb-name": "Save or cancel the order edit first." } } };
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  await page.locator('.nav-item[data-view="usb"]').click();

  const badge = page.locator("#usbNameBadge");
  await expect(badge).toHaveAttribute("data-blocked-reason", "Save or cancel the order edit first.");
  await page.evaluate(() => window.__emitBlockedActions({}));
  await expect(badge).not.toHaveAttribute("data-blocked-reason");
});

test("a running job blocks its action groups", async ({ page }) => {
  await installTauriMock(page, "valid");
  await listenForBackendEvents(page);
  await page.addInitScript(() => {
    window.__picks = 0;
    window.__validates = 0;
    const backend = window.__e2eBackend;
    backend.seed({ playlists: [{ id: "pl-1", name: "Local Set" }] });
    backend.override(async (command, _request, _payload, next) => {
      if (command === "pick_usb_folder") window.__picks += 1;
      if (command === "select_usb") {
        window.__validates += 1;
        // Another drive shows up as recent once the first is connected.
        const selected = await next();
        return { ...selected, data: { ...selected.data, devices: [{ id: "dev-1", rootPath: "/Volumes/OTHER", label: "Other", mounted: false }] } };
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  await page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-1"]').click();
  await page.locator('.nav-item[data-view="usb"]').click();

  const select = page.locator("#selectUsbFolderBtn");
  const recent = page.locator('#usbRecentList button[data-usb-recent-path="/Volumes/OTHER"]');
  const exportBtn = page.locator("#exportPlaylistBtn");
  const counts = () => page.evaluate(() => ({ picks: window.__picks, validates: window.__validates }));
  const blocked = (blockedActions) => page.evaluate((b) => window.__emitBlockedActions(b), blockedActions);
  // Each Health & Diagnostics button starts a job on the stick.
  const health = ["#reDiagnoseBtn", "#diagSections .usb-health-repair-btn", "#diagSections .usb-health-check-files-btn"]
    .map((selector) => page.locator(selector));
  const healthEnabled = () => Promise.all(health.map((button) => button.isEnabled()));
  await expect(recent).toBeEnabled();
  await expect(exportBtn).toBeEnabled();
  await expect(page.locator("#reDiagnoseBtn")).toBeEnabled();
  const idleHealth = await healthEnabled();

  const reason = "Wait for the export to finish.";
  await blocked({ "switch-usb": reason, export: reason, usb: reason });
  await expect(select).toBeDisabled();
  await expect(select).toHaveAttribute("data-blocked-reason", reason);
  await expect(recent).toBeDisabled();
  await expect(exportBtn).toBeDisabled();
  for (const button of health) await expect(button).toBeDisabled();

  // A click changes nothing and says why.
  const before = await counts();
  for (const selector of ["#selectUsbFolderBtn", '#usbRecentList button[data-usb-recent-path="/Volumes/OTHER"]']) {
    await page.evaluate((selector) => {
      document.querySelector("#statusText").textContent = "";
      document.querySelector(selector).click();
    }, selector);
    await expect(page.locator("#statusText")).toContainText(reason);
  }
  expect(await counts()).toEqual(before);

  // Only the groups the backend names: the analysis buttons and naming the drive stay on.
  await expect(page.locator("#analyzeLibraryBtn")).toBeEnabled();
  await expect(page.locator("#usbNameBadge")).not.toHaveAttribute("data-blocked-reason");

  // An open order edit blocks naming the drive (and installing an update), not the rest.
  const editReason = "Save or cancel the order edit first.";
  await blocked({ "usb-name": editReason });
  await expect(page.locator("#usbNameBadge")).toHaveAttribute("data-blocked-reason", editReason);
  await expect(page.locator("#usbNameBadge")).toHaveAttribute("aria-disabled", "true");
  await expect(exportBtn).toBeEnabled();

  await blocked({});
  await expect(select).toBeEnabled();
  await expect(select).not.toHaveAttribute("data-blocked-reason");
  await expect(recent).toBeEnabled();
  await expect(exportBtn).toBeEnabled();
  // Back to what their own reports say.
  await expect.poll(healthEnabled).toEqual(idleHealth);
});

test("a job's footer", async ({ page }) => {
  await installTauriMock(page, "valid");
  await listenForBackendEvents(page);
  await page.goto("/");
  await connectUsb(page);

  // The footer follows the running job only (the backend caps its percent at 100),
  // with the job's detail (counts, speed) next to the elapsed time and its
  // message on the right; a failed job's reason is on the status line (the
  // backend logs it itself).
  const job = (jobId, event, percent, message, detail) => page.evaluate(
    (e) => window.__emitJobEvent(e),
    { jobId, jobType: "export", stage: "copy", event, percent, message, ...(detail ? { detail } : {}) }
  );
  const fill = page.locator("#progressFill");
  await job("export-9", "job.started", 5, "Copying files");
  await expect(fill).toHaveAttribute("style", /width: 5%/);
  const detail = page.locator("#progressDetail");
  await job("export-9", "job.progress", 40, "USB: Copying Track One.mp3", "3/40 · 2.6 MB/s");
  await expect(page.locator("#progressText")).toHaveText("USB: Copying Track One.mp3");
  await expect(detail).toHaveText("3/40 · 2.6 MB/s");
  await expect(detail).toBeVisible();
  await job("other-job", "job.progress", 80, "Wrong job", "9/9");
  await page.waitForTimeout(100);
  await expect(fill).toHaveAttribute("style", /width: 40%/);
  await expect(page.locator("#progressText")).not.toContainText("Wrong job");
  await expect(detail).toHaveText("3/40 · 2.6 MB/s");
  await job("export-9", "job.progress", 100, "Copying files");
  await expect(fill).toHaveAttribute("style", /width: 100%/);
  await expect(detail).toBeHidden();
  await job("export-9", "job.failed", 100, "Export failed: disk gone");
  await expect(page.locator("#statusText")).toContainText("Export failed: disk gone");
  await page.locator("#eventLogBtn").click();
  await expect(page.locator("#eventLogList")).not.toContainText("Export failed: disk gone");
});

// A stored USB isn't shown as selected, or read, until it's validated, and the drive name badge
// does nothing meanwhile.
test("stored USB before validation", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.localStorage.setItem("djusbtkit.usbRoot", "/Volumes/USB-TEST");
    window.__validates = 0;
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "select_usb") window.__validates += 1;
    });
  });
  await page.goto("/");
  await page.locator('.nav-item[data-view="usb"]').click();

  await expect(page.locator("#usbRootPathText")).toHaveText("/Volumes/USB-TEST");
  await expect(page.locator("#usbRootPathText")).toHaveClass(/usb-path-disconnected/);
  await expect(page.locator("#usbSelectedControls")).toBeHidden();
  await expect(page.locator("#usbInitRow")).toBeHidden();
  await expect(page.locator('.nav-sub-item[data-view="usb-playlists"]')).not.toHaveClass(/revealed/);
  expect(await page.evaluate(() => window.__validates)).toBe(0);

  await expect(page.locator("#usbNameBadgeLabel")).toHaveText("Not connected");
  // A real mouse still lands on it: Playwright only refuses because of aria-disabled.
  await page.locator("#usbNameBadgeLabel").click({ force: true });
  await page.waitForTimeout(100);
  await expect(page.locator("#driveNameOverlay")).toBeHidden();
});

// Restoring a backup: cancel and failure change nothing; success clears the report and lists and
// applies the playlists and backups it answers with.
test("restoring a backup", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__playlistReads = 0;
    window.__restores = 0;
    window.__deletes = [];
    window.__backupLists = 0;
    window.__checks = 0;
    const backup = { timestamp: "2020-01-01_00-00-00", timeText: "the time", reasonText: "the reason", detailText: "the detail", restoreConfirmText: "Restore it?", deleteConfirmText: "Delete it?", files: ["export.pdb"], reason: "export", sizeBytes: 1024, location: "usb" };
    const backups = (summaryText) => ({ summaryText, emptyText: "none", items: [backup] });
    const backend = window.__e2eBackend;
    backend.seed({ playlists: [{ id: "pl-1", name: "Local Set" }] });
    backend.override(async (command, _request, payload, next) => {
      if (command === "list_usb_backups") {
        window.__backupLists += 1;
        return { ok: true, data: backups("the summary") };
      }
      if (command === "fetch_usb_playlists") window.__playlistReads += 1;
      if (command === "run_usb_diagnostics") {
        window.__checks += 1;
        // Every check answers with the export marks as they are: after the
        // restore, "Local Set" is on the USB.
        if (window.__restoredMarks) {
          const answer = await next();
          // Without the mock's own playlists, so its fill keeps these marks.
          const { __mockFilledPlaylists, playlists, folders, sidebar, ...check } = answer.data;
          return { ...answer, data: { ...check, playlistUsbExportStatus: window.__restoredMarks } };
        }
      }
      if (command === "delete_usb_backup") {
        window.__deletes.push(payload.request.timestamp);
        return { ok: true, data: { deleted: true, statusText: "Deleted PDB backup", backups: backups("after the delete") } };
      }
      if (command === "restore_usb_backup") {
        window.__restores += 1;
        if (window.__failRestore) return { ok: false, error: { code: "IO", message: "Restore failed: disk gone" } };
        window.__restoredMarks = [{ playlistId: "pl-1", playlistName: "Local Set", usbSelected: true, sameNameExistsOnUsb: true, markLabel: "On this USB" }];
        return backend.ok({
          restored: true,
          statusText: "Restored eDB and PDB from backup",
          backups: backups("after the restore"),
          playlistUsbExportStatus: [{ playlistId: "pl-1", playlistName: "Local Set", usbSelected: true, sameNameExistsOnUsb: true, markLabel: "On this USB" }]
        });
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);

  const usbRow = page.locator('[data-usb-playlist="usb-1"]');
  const report = page.locator("#diagOverallStatus");
  const mark = page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-1"] .nav-playlist-status');
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(usbRow).toBeVisible();
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#usbBackupsBtn").click();
  const restoreBtn = page.locator(".backups-restore-btn");

  await restoreBtn.click();
  await page.locator("#confirmCancelBtn").click();
  await expect(page.locator("#confirmOverlay")).toBeHidden();
  expect(await page.evaluate(() => window.__restores)).toBe(0);

  // The row and summary show what the backend sends.
  await expect(page.locator("#backupsSummary")).toHaveText("the summary");
  await expect(page.locator(".event-log-time").first()).toHaveText("the time");
  await expect(page.locator(".event-log-source").first()).toHaveText("the reason");
  await expect(page.locator(".event-log-message").first()).toHaveText("the detail");

  // Deleting a backup leaves the report alone.
  await page.locator(".backups-delete-btn").click();
  await expect(page.locator("#confirmMessage")).toHaveText("Delete it?");
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#statusText")).toContainText("Deleted PDB backup");
  expect(await page.evaluate(() => window.__deletes)).toEqual(["2020-01-01_00-00-00"]);
  await expect(report).toHaveText("WARN");
  // The list came with the delete's answer: no second read.
  await expect(page.locator("#backupsSummary")).toHaveText("after the delete");
  expect(await page.evaluate(() => window.__backupLists)).toBe(1);

  await page.evaluate(() => { window.__failRestore = true; });
  await restoreBtn.click();
  await expect(page.locator("#confirmMessage")).toHaveText("Restore it?");
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#statusText")).toContainText("Restore failed: disk gone");
  await expect(usbRow).toHaveCount(1);
  await expect(report).toHaveText("WARN");
  await expect(mark).not.toHaveClass(/exported/);

  await page.evaluate(() => { window.__failRestore = false; });
  const checksBefore = await page.evaluate(() => window.__checks);
  await restoreBtn.click();
  await page.locator("#confirmOkBtn").click();
  await expect(page.locator("#statusText")).toContainText("Restored eDB and PDB from backup");
  // The restored databases get the check USB select runs: a fresh report.
  await expect.poll(() => page.evaluate(() => window.__checks)).toBe(checksBefore + 1);
  await expect(report).toHaveText("WARN");
  await expect(usbRow).toHaveCount(0);
  await expect(mark).toHaveClass(/exported/);
  await expect(mark).toHaveAttribute("aria-label", "On this USB");
  await expect(page.locator("#backupsSummary")).toHaveText("after the restore");
  // Opening the list, then the failed restore's re-read; the successful one
  // brought its list along.
  expect(await page.evaluate(() => window.__backupLists)).toBe(2);

  // Opening the page reads the restored list.
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(usbRow).toBeVisible();
  expect(await page.evaluate(() => window.__playlistReads)).toBe(2);
});

test("a repair that changes nothing keeps the loaded USB playlists and shows the refreshed report", async ({ page }) => {
  await installTauriMock(page, "valid");
  await countPlaylistFetches(page);
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.override(async (command) => {
      if (command === "run_usb_diagnostics") {
        return backend.ok(backend.usbDiagnostics({
          overallStatus: "WARN", statusLabel: "WARN",
          summary: { verdict: "NEEDS_REPAIR", headline: "Needs repair", showRepair: true }
        }));
      }
      if (command === "repair_usb_diagnostics") {
        return backend.ok(backend.repair({
          usbContentChanged: false,
          statusText: "Repair finished: nothing changed",
          diagnostics: backend.usbDiagnostics({ overallStatus: "FAIL", statusLabel: "FAIL", healthText: "USB health: issues found" })
        }));
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);
  await page.locator('.nav-item[data-view="usb"]').click();

  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  await page.locator("#diagSections .usb-health-repair-btn").click();
  await expect(page.locator("#statusText")).toContainText("Repair finished: nothing changed");
  await expect(page.locator("#diagOverallStatus")).toHaveText("FAIL");

  // Coming back keeps the open playlist and its table, with no new fetch.
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect(page.locator('[data-usb-playlist="usb-1"]')).toHaveClass(/active/);
  await expect(page.locator("#usbPlaylistHeading .track-list-heading-name")).toHaveText("Warmup");
  await expect(page.locator("#usbPlaylistTracks .track-grid-row")).toHaveCount(1);
  expect(await page.evaluate(() => window.__playlistFetches)).toBe(1);
  expect(await page.evaluate(() => window.__trackFetches)).toBe(1);
});

// The player menu editor selects in one list at a time, its buttons follow the selected item, and
// an edit clears the diagnostics report only when it changed the stick.
test("player menu editor", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__menuUpdated = false;
    const backend = window.__e2eBackend;
    const config = (extra) => backend.ok({
      currentItems: [
        backend.playerMenuItem(132, { name: "PLAYLIST", removable: false, canMoveDown: true }),
        backend.playerMenuItem(139, { name: "KEY", canMoveUp: true })
      ],
      availableItems: [
        backend.playerMenuItem(133, { name: "BPM", removable: false }),
        backend.playerMenuItem(134, { name: "RATING" })
      ],
      ...extra
    });
    backend.override(async (command) => {
      if (command === "get_usb_player_menu_config") return config({ updated: false, statusText: "Player menu loaded" });
      if (command === "update_usb_player_menu_config") {
        const updated = window.__menuUpdated;
        return config({ updated, statusText: updated ? "Player menu updated" : "Player menu unchanged" });
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  await page.locator('.nav-item[data-view="usb-player-menu"]').click();
  const item = (list, kind) => page.locator(`#${list} .player-menu-item[data-menu-kind='${kind}']`);
  const add = page.locator("#usbPlayerMenuAddBtn");
  const remove = page.locator("#usbPlayerMenuRemoveBtn");

  await item("usbPlayerMenuAvailable", 133).click();
  await expect(add).toBeEnabled();
  await expect(remove).toBeDisabled();

  await item("usbPlayerMenuCurrent", 139).click();
  await expect(item("usbPlayerMenuCurrent", 139)).toHaveClass(/is-selected/);
  await expect(item("usbPlayerMenuAvailable", 133)).not.toHaveClass(/is-selected/);
  await expect(add).toBeDisabled();
  await expect(remove).toBeEnabled();
  await expect(page.locator("#usbPlayerMenuUpBtn")).toBeEnabled();
  await expect(page.locator("#usbPlayerMenuDownBtn")).toBeDisabled();

  // The backend says this one can't be removed: it looks locked before it's
  // selected, and can still be selected and moved.
  await expect(item("usbPlayerMenuCurrent", 132)).toHaveClass(/is-locked/);
  await expect(item("usbPlayerMenuCurrent", 139)).not.toHaveClass(/is-locked/);
  await expect(item("usbPlayerMenuAvailable", 133)).not.toHaveClass(/is-locked/);
  await item("usbPlayerMenuCurrent", 132).click();
  await expect(item("usbPlayerMenuCurrent", 132)).toHaveClass(/is-selected/);
  await expect(remove).toBeDisabled();
  await expect(page.locator("#usbPlayerMenuDownBtn")).toBeEnabled();

  const report = page.locator("#diagOverallStatus");
  const status = page.locator("#statusText");
  const addRating = async () => {
    await item("usbPlayerMenuAvailable", 134).click();
    await add.click();
  };
  await addRating();
  await expect(status).toContainText("Player menu unchanged");
  await expect(report).toHaveText("WARN");

  await page.evaluate(() => { window.__menuUpdated = true; });
  await addRating();
  await expect(status).toContainText("Player menu updated");
  await expect(report).toHaveText("");
});

// Background colour shows nothing selected when the databases differ, a stick that can't take one
// says why, and choosing one sets it and redraws from the answer.
test("background colour", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__color = { pdbColor: 6, edbColor: 6, writable: true };
    window.__colorCalls = [];
    window.__colorUpdated = false;
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, payload, _next) => {
      if (command === "get_usb_background_color") {
        if (window.__colorFails) return backend.fail("Failed to read the background colour: colour read failed", "IO");
        return backend.ok(window.__color);
      }
      if (command === "set_usb_background_color") {
        const { color } = payload.request;
        window.__colorCalls.push(payload.request);
        const now = window.__colorUpdated ? color : 0;
        const statusText = window.__colorUpdated ? "Background colour set to Green" : "Background colour unchanged";
        return backend.ok({ pdbColor: now, edbColor: now, updated: window.__colorUpdated, statusText });
      }
    });
  });
  await page.goto("/");
  await connectUsb(page);
  const openMenu = async (color) => {
    await page.locator('.nav-item[data-view="usb"]').click();
    await page.evaluate((color) => { window.__color = color; }, color);
    await page.locator('.nav-item[data-view="usb-player-menu"]').click();
  };
  const chips = page.locator("#usbBackgroundColorChips .bg-color-chip");
  const selected = page.locator("#usbBackgroundColorChips .bg-color-chip.is-selected");
  const note = page.locator("#usbBackgroundColorNote");

  await openMenu({ pdbColor: 6, edbColor: 6, writable: true });
  await expect(chips).toHaveCount(9);
  await expect(chips.nth(5).locator(".bg-color-chip-dot")).toHaveCSS("background-color", "rgb(69, 184, 79)");
  await expect(selected).toHaveAttribute("data-color", "6");
  await expect(chips.first()).toBeEnabled();
  await expect(note).toBeHidden();

  await openMenu({ pdbColor: 6, edbColor: 0, writable: true, noteText: "the note about two colours" });
  await expect(selected).toHaveCount(0);
  await expect(note).toHaveText("the note about two colours");

  await openMenu({ pdbColor: null, edbColor: 0, writable: false, noteText: "no t19 page" });
  await expect(chips.first()).toBeDisabled();
  await expect(note).toHaveText("no t19 page");

  // A failed read says so.
  await page.locator('.nav-item[data-view="usb"]').click();
  await page.evaluate(() => { window.__colorFails = true; });
  await page.locator('.nav-item[data-view="usb-player-menu"]').click();
  await expect(chips).toHaveCount(0);
  await expect(page.locator("#statusText")).toContainText("Failed to read the background colour: colour read failed");

  // Choosing one: an unchanged answer keeps the old chip and the report.
  await page.evaluate(() => { window.__colorFails = false; });
  await openMenu({ pdbColor: 0, edbColor: 0, writable: true });
  const chip = (color) => page.locator(`#usbBackgroundColorChips .bg-color-chip[data-color='${color}']`);
  await expect(chip(0)).toHaveClass(/is-selected/);
  await chip(5).click();
  await expect(page.locator("#statusText")).toContainText("Background colour unchanged");
  await expect(chip(0)).toHaveClass(/is-selected/);
  await expect(page.locator("#diagOverallStatus")).toHaveText("WARN");

  await page.evaluate(() => { window.__colorUpdated = true; });
  await chip(5).click();
  await expect(page.locator("#statusText")).toContainText("Background colour set to Green");
  await expect(chip(5)).toHaveClass(/is-selected/);
  await expect(chip(0)).not.toHaveClass(/is-selected/);
  await expect(page.locator("#diagOverallStatus")).toHaveText("");
  expect(await page.evaluate(() => window.__colorCalls)).toEqual([
    { usbRoot: "/Volumes/USB-TEST", color: 5 },
    { usbRoot: "/Volumes/USB-TEST", color: 5 }
  ]);
});

test("when the UI's texts can't be loaded, the page shows one line and the window still opens", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__showWindowCalls = 0;
    const backend = window.__e2eBackend;
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "get_ui_texts") return { ok: false, error: { code: "INTERNAL_ERROR", message: "catalog missing" } };
      if (command === "show_window") window.__showWindowCalls += 1;
    });
  });
  await page.goto("/");

  await expect(page.locator("body > .ui-texts-failed")).toHaveText(/couldn't load its texts/);
  await expect(page.locator("body > *")).toHaveCount(1);
  await expect.poll(() => page.evaluate(() => window.__showWindowCalls)).toBe(1);
});

test("in the test language, the USB pages, Backups, Event Log and Settings show only catalog text and data", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    const historyTracks = [backend.track({ title: "Session Opener", artist: "Made-up Artist", durationMs: 200000, usbMediaPath: "/Contents/session-opener.mp3" })];
    backend.override(async (command, _request, _payload, _next) => {
      if (command === "browse_source_files") return backend.ok({ total: 0, items: [] });
      if (command === "get_transcode_folder") return backend.ok({ path: "/data/transcodes", isDefault: true });
      if (command === "fetch_usb_histories") {
        return backend.ok(backend.usbHistories({
          items: [{ id: "hist-1", name: "HISTORY 001", createdAt: "2026-08-01", tracks: historyTracks }],
          summaryText: "the histories summary"
        }));
      }
      if (command === "fetch_usb_history_tracks") {
        return backend.ok({ ...backend.listPage(historyTracks), listSummaryText: "the history list summary" });
      }
      if (command === "get_usb_player_menu_config") {
        return backend.ok(backend.playerMenuConfig({
          currentItems: [backend.playerMenuItem(132, { name: "PLAYLIST", removable: false, canMoveDown: true })],
          availableItems: [backend.playerMenuItem(133, { name: "BPM" })]
        }));
      }
      if (command === "list_usb_backups") {
        return backend.ok({ summaryText: "the summary", emptyText: "none", items: [{ timestamp: "2020-01-01_00-00-00", timeText: "the time", reasonText: "the reason", detailText: "the detail", restoreConfirmText: "Restore it?", deleteConfirmText: "Delete it?", files: ["export.pdb"], reason: "export", sizeBytes: 1024, location: "usb" }] });
      }
    });
  });
  await useTestLanguage(page);
  await page.goto("/");
  const check = uiTextCheck(page);
  await check.collect();
  // The USB page before a USB is chosen.
  await page.locator('.nav-item[data-view="usb"]').click();
  await expect(page.locator("#usbEmptyState")).toBeVisible();
  await check.collect();

  await connectUsb(page);
  await page.locator("#usbHealthCard").evaluate((node) => { node.open = true; });
  await check.collect();
  await page.locator("#diagSections .usb-health-check-files-btn").click();
  await expect(page.locator("#diagSections .usb-health-attention")).toBeVisible();
  await page.locator("#diagSections .diag-technical summary").click();
  await expect(page.locator("#diagSections tbody")).toBeVisible();
  await page.locator("#diagSections .usb-health-repair-btn").click();
  await expect(page.locator("#repairNameOverlay")).toBeVisible();
  await check.collect();
  await page.locator("#repairNameCancelBtn").click();

  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await page.locator('[data-usb-playlist="usb-1"]').click();
  await expect(page.locator("#panel-usb-playlists")).toContainText("Track A");
  await check.collect();

  await page.locator('.nav-item[data-view="usb-history"]').click();
  await expect(page.locator("#panel-usb-history")).toContainText("Session Opener");
  await check.collect();

  await page.locator('.nav-item[data-view="usb-player-menu"]').click();
  await expect(page.locator("#panel-usb-player-menu")).toContainText("PLAYLIST");
  await check.collect();

  await page.locator('.nav-item[data-view="usb"]').click();
  await page.locator("#usbBackupsBtn").click();
  await expect(page.locator("#backupsSummary")).toHaveText("the summary");
  await check.collect();

  await page.locator("#eventLogBtn").click();
  await expect(page.locator("#panel-event-log")).toHaveClass(/active/);
  await check.collect();

  await page.locator("#settingsBtn").click();
  await expect(page.locator("#settingsDrawer")).toBeVisible();
  await check.collect();

  await check.expectNoEnglish();
});

// Backend log entries: level, source and spacing are normalized, so repeats coalesce; different
// messages with the same details don't; Clear empties the log.
test("backend log entries", async ({ page }) => {
  await installTauriMock(page, "valid");
  await listenForBackendEvents(page);
  await page.goto("/");
  await page.locator("#eventLogBtn").click();
  const rows = page.locator("#eventLogList .event-log-row");
  await page.evaluate(() => {
    const log = window.__emitBackendLog;
    log({ level: "WARNING", source: "USB-Diagnostics", code: "USB.DIAG.EMPTY", message: "  analysis file appears empty  " });
    log({ level: "warn", source: "usb-diagnostics", code: "usb.diag.empty", message: "analysis   file appears empty" });
    log({ level: "warn", source: "usb-diagnostics", code: "usb.diagnostics.unindexed-audio", message: "unindexed audio file: /Contents/A/one.mp3", details: "context: preview" });
    log({ level: "warn", source: "usb-diagnostics", code: "usb.diagnostics.unindexed-audio", message: "unindexed audio file: /Contents/B/two.mp3", details: "context: preview" });
  });
  const empty = rows.filter({ hasText: "analysis file appears empty" });
  await expect(empty).toHaveCount(1);
  await expect(empty.locator(".event-log-count")).toHaveText("x2");
  // The code lower-cased, the message trimmed.
  await expect(empty.locator(".event-log-message")).toHaveText("[usb.diag.empty] analysis file appears empty x2");
  await expect(rows.filter({ hasText: "unindexed audio file" })).toHaveCount(2);
  // "WARNING" and "USB-Diagnostics" are the warn level and the usb-diagnostics source.
  await page.locator("#eventLogLevelFilter").selectOption("warn");
  await page.locator("#eventLogSourceFilter").selectOption("usb-diagnostics");
  await expect(rows).toHaveCount(3);
  await page.locator("#eventLogLevelFilter").selectOption("all");
  await page.locator("#eventLogSourceFilter").selectOption("all");

  await page.locator("#eventLogClearBtn").click();
  await expect(page.locator("#eventLogSummary")).toHaveText("0 events");
  await expect(page.locator("#eventLogList")).toHaveText("No events");
});

// Logging: console.log/info go to the log file only, warnings (any arguments) and uncaught errors
// and rejections to the Event Log; a backend entry isn't written to the file again.
test("frontend logging", async ({ page }) => {
  await installTauriMock(page, "valid");
  await listenForBackendEvents(page);
  await page.goto("/");
  const fileLines = () => page.evaluate(() => window.__calls
    .filter((c) => c.command === "append_frontend_log")
    .map((c) => `${c.payload?.level ?? c.request?.level} ${c.payload?.message ?? c.request?.message}`));

  await page.evaluate(() => {
    console.log("file-only-log");
    console.info("file-only-info");
    console.warn("count:", 42, { key: "val" });
    // A caught Error logged as is: its message, not "{}".
    console.error(new TypeError("caught-failure"));
    setTimeout(() => { throw new Error("thrown-uncaught"); });
    Promise.reject(new Error("async failure"));
    // A Tauri command's error arrives as a plain string.
    Promise.reject("command refused");
    window.__emitBackendLog({ level: "warn", source: "backend", code: "backend.thing", message: "from the backend" });
  });
  await page.locator("#eventLogBtn").click();
  const list = page.locator("#eventLogList");
  await expect(list).toContainText('count: 42 {"key":"val"}');
  await expect(list).toContainText("TypeError: caught-failure");
  await expect(list).toContainText("thrown-uncaught");
  await expect(list).toContainText("async failure");
  await expect(list).toContainText("command refused");
  await expect(list).toContainText("from the backend");
  await expect(list).not.toContainText("file-only-log");
  await expect(list).not.toContainText("file-only-info");
  // Uncaught ones are errors.
  await page.locator("#eventLogLevelFilter").selectOption("error");
  await expect(list).toContainText("async failure");
  await expect(list).toContainText("thrown-uncaught");
  await expect(list).not.toContainText("count: 42");

  const lines = await fileLines();
  expect(lines).toContainEqual("debug [console] [console.event] file-only-log");
  expect(lines).toContainEqual("debug [console] [console.event] file-only-info");
  expect(lines).toContainEqual('warn [console] [console.event] count: 42 {"key":"val"}');
  // The file line carries the stack too, on the same line.
  const caught = lines.filter((line) => line.startsWith("error [console] [console.event] TypeError: caught-failure "));
  expect(caught).toHaveLength(1);
  expect(caught[0]).toContain(" at ");
  expect(caught[0].split("caught-failure")).toHaveLength(2);
  expect(lines.some((line) => line.includes("from the backend"))).toBe(false);
});

for (const outcome of ["success", "empty", "failure", "reopened"]) {
  test(`export playlists page: loading overview (${outcome})`, async ({ page }) => {
    await installTauriMock(page, "valid");
    await page.addInitScript(() => {
      const backend = window.__e2eBackend;
      window.__overviewRequests = [];
      backend.override(async (command) => {
        if (command !== "get_batch_export_overview") return;
        return new Promise((resolve) => {
          window.__overviewRequests.push((result) => {
            if (result === "failure") {
              resolve(backend.fail("Overview read failed", "IO"));
              return;
            }
            resolve(backend.ok({
              usbName: result,
              rows: result === "empty" ? [] : [{
                playlistId: "pl-loaded", name: result, trackCount: 2,
                durationText: "8:00", sizeText: "20 MB",
                status: "new", statusText: "Not on USB yet", lastExportedText: "Never",
              }],
              forceTrackOrderAvailable: true,
            }));
          });
        });
      });
    });
    await page.goto("/");
    await openUsb(page);
    await page.locator("#exportPlaylistsBtn").click();
    const panel = page.locator("#panel-export-playlists");
    const loading = panel.locator(".track-grid-loading");
    const rows = panel.locator(".export-playlists-row");
    await expect(panel).toBeVisible();
    await expect(loading).toBeVisible();
    await expect(loading).toHaveText("Loading playlists...");
    await expect(page.locator("#exportPlaylistsList")).toHaveAttribute("aria-busy", "true");
    await expect(page.locator("#exportPlaylistsEmpty")).toBeHidden();
    await expect(rows).toHaveCount(0);
    for (const id of ["exportPlaylistsRunBtn", "exportPlaylistsSelectAll", "exportPlaylistsSelectChangedBtn",
      "exportPlaylistsForceOrder", "exportPlaylistsForceTrackOrder"]) {
      await expect(page.locator(`#${id}`)).toBeDisabled();
    }
    await expect.poll(() => page.evaluate(() => window.__overviewRequests.length)).toBe(1);
    if (outcome === "reopened") {
      await page.locator('.nav-item[data-view="library"]').click();
      await page.locator("#exportPlaylistsBtn").click();
      await expect.poll(() => page.evaluate(() => window.__overviewRequests.length)).toBe(2);
      await page.evaluate(() => window.__overviewRequests[0]("Old overview"));
      await expect(loading).toBeVisible();
      await expect(rows).toHaveCount(0);
      await page.evaluate(() => window.__overviewRequests[1]("Current overview"));
    } else {
      await page.evaluate((result) => window.__overviewRequests[0](result), outcome);
    }
    await expect(loading).toBeHidden();
    await expect(page.locator("#exportPlaylistsList")).not.toHaveAttribute("aria-busy", "true");
    if (outcome === "failure" || outcome === "empty") {
      await expect(rows).toHaveCount(0);
      await expect(page.locator("#exportPlaylistsRunBtn")).toBeDisabled();
      if (outcome === "empty") await expect(page.locator("#exportPlaylistsEmpty")).toBeVisible();
      else await expect(page.locator("#exportPlaylistsEmpty")).toBeHidden();
    } else {
      await expect(rows).toHaveCount(1);
      await expect(rows).toContainText(outcome === "reopened" ? "Current overview" : "success");
      await expect(rows.locator("input")).toBeChecked();
      await expect(page.locator("#exportPlaylistsRunBtn")).toBeEnabled();
    }
  });
}

test("export playlists page: Analyze Missing Tracks makes the waiting playlists exportable", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__analyzeRequests = [];
    const backend = window.__e2eBackend;
    // The analysis job's events reach the app only through the Tauri runtime.
    backend.useTauriRuntime();
    let analyzed = false;
    const row = (playlistId, name, disabledReason = null) => ({
      playlistId, name, trackCount: 2, durationText: "8:00", sizeText: "20 MB",
      lastExportedText: "Never", status: "new", statusText: "Not on USB yet", disabledReason, needsAnalysis: !!disabledReason
    });
    backend.override(async (command, _request, payload) => {
      if (command === "get_batch_export_overview") {
        const waiting = analyzed ? null : "some tracks aren't analyzed yet";
        return backend.ok({
          rows: [row("pl-a", "Alpha"), row("pl-b", "Bravo"), row("pl-c", "Charlie", waiting)],
          usbName: "TEST STICK",
          forceTrackOrderAvailable: false,
          forceTrackOrderTooltip: "",
          unanalyzedCount: analyzed ? 0 : 2,
          analyzeMissingLabel: "Analyze Missing Tracks (2)",
          analyzeMissingTooltip: "Add the missing analysis",
        });
      }
      if (command === "get_playlists_export_space") {
        return backend.ok({ exportSpace: { summaryText: `${payload.request.playlistIds.length} playlists to copy`, fits: true } });
      }
      if (command === "analyze_new_tracks") {
        window.__analyzeRequests.push(payload.request);
        const job = { jobId: "job-analysis", jobType: "analysis", stage: "analyze_new_tracks" };
        setTimeout(() => {
          window.__emitJobEvent({ ...job, event: "job.started", message: "Analyzing" });
          analyzed = true;
          window.__emitJobEvent({ ...job, event: "job.completed", current: 2, total: 2, percent: 100,
            message: "Analysis finished: analyzed 2, failed 0" });
        }, 0);
        return backend.ok({ jobId: job.jobId, queued: 2, skipped: 0, message: "Analyzing 2 tracks", replaced: [], tracks: [] });
      }
    });
  });
  await page.goto("/");
  await openUsb(page);
  await page.locator("#exportPlaylistsBtn").click();

  const rows = page.locator("#exportPlaylistsList .export-playlists-row");
  const check = (name) => rows.filter({ hasText: name }).locator(".export-playlists-check");
  const analyze = page.locator("#exportPlaylistsAnalyzeBtn");
  await expect(check("Charlie")).toBeEnabled();
  await expect(rows.filter({ hasText: "Charlie" }).locator(".export-playlists-status")).toHaveText("some tracks aren't analyzed yet");
  await expect(analyze).toBeVisible();
  await expect(analyze).toHaveText("Analyze Missing Tracks");
  // As on the playlist page, it takes the export button's place.
  await expect(page.locator("#exportPlaylistsRunBtn")).toBeHidden();
  await check("Charlie").uncheck();
  await expect(analyze).toBeHidden();
  await expect(page.locator("#exportPlaylistsRunBtn")).toBeVisible();
  await check("Alpha").uncheck();
  await check("Bravo").uncheck();
  await expect(analyze).toBeHidden();
  await expect(page.locator("#exportPlaylistsRunBtn")).toBeDisabled();
  await check("Alpha").check();
  await check("Charlie").check();
  await expect(analyze).toBeVisible();
  await expect(page.locator("#exportPlaylistsRunBtn")).toBeHidden();

  await analyze.click();
  // The backend picks missing tracks only from the selection.
  await expect.poll(() => page.evaluate(() => window.__analyzeRequests.length)).toBe(1);
  const [request] = await page.evaluate(() => window.__analyzeRequests);
  expect(request).toMatchObject({ trackIds: [], playlistIds: ["pl-a", "pl-c"] });

  // Once the analysis ends, the page reads the stick again: Charlie can be
  // exported and is chosen, Bravo stays unticked.
  await expect(check("Charlie")).toBeEnabled();
  await expect(check("Charlie")).toBeChecked();
  await expect(check("Alpha")).toBeChecked();
  await expect(check("Bravo")).not.toBeChecked();
  await expect(analyze).toBeHidden();
  await expect(page.locator("#exportPlaylistsRunBtn")).toBeVisible();
  await expect(page.locator("#exportPlaylistsRunBtn")).toHaveText("Export 2 playlists to TEST STICK");
});

test("export playlists page: a row per playlist, selection, order ticks and one export", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__batchExports = [];
    const backend = window.__e2eBackend;
    const shortStatus = { onStick: "Same", onStickChanged: "Differs", new: "Not on USB" };
    const row = (playlistId, name, status, statusText, disabledReason = null) =>
      ({
        playlistId, name, trackCount: 3, durationText: "12:00", sizeText: "30 MB",
        lastExportedText: status === "new" ? "Never" : "2026-11-01 20:00 · TEST STICK",
        lastExportedTimeText: status === "new" ? "" : "2026-11-01 20:00",
        lastExportedDriveText: status === "new" ? "" : "TEST STICK",
        status, statusText, disabledReason,
        statusLabel: status === "onStick" ? shortStatus[status] : `${shortStatus[status]} · 3 tracks · 30 MB`
      });
    // Charlie and Delta are in the library folder Sets.
    const playlist = (id, depth = 0) => ({ kind: "playlist", id, depth, name: "", playlistIds: [] });
    const tree = [
      playlist("pl-a"), playlist("pl-b"),
      { kind: "folder", id: "pf-sets", depth: 0, name: "Sets", playlistIds: ["pl-c", "pl-d"] },
      playlist("pl-c", 1), playlist("pl-d", 1),
    ];
    backend.override(async (command, _request, payload) => {
      if (command === "get_batch_export_overview") {
        return backend.ok({
          rows: [
            row("pl-a", "Alpha", "onStick", "On USB, matches"),
            row("pl-b", "Bravo", "onStickChanged", "On USB, differs"),
            row("pl-c", "Charlie", "new", "Not on USB yet"),
            row("pl-d", "Delta", "new", "Not on USB yet", "no tracks"),
          ],
          tree,
          folders: [{ folderId: "pf-sets", status: "new", statusText: "Not on USB yet", statusLabel: "Not on USB" }],
          usbName: "TEST STICK",
          forceTrackOrderAvailable: false,
          forceTrackOrderTooltip: "Mirror export always writes the app's track order.",
        });
      }
      if (command === "get_playlists_export_space") {
        const { playlistIds, purge } = payload.request;
        return backend.ok({ exportSpace: {
          summaryText: `${playlistIds.length} playlists to copy`,
          fits: true,
          purgeConfirmText: purge ? `mock purge keeps ${playlistIds.length}` : null
        } });
      }
      if (command === "export_playlists_to_usb") {
        window.__batchExports.push(payload.request);
        return backend.ok({ statusText: "Export complete: 3 playlists", warningText: "", warnings: [] });
      }
    });
  });
  await page.goto("/");
  await expect(page.locator("#exportPlaylistsItem")).toBeHidden();
  await openUsb(page);
  await expect(page.locator("#exportPlaylistsItem")).toBeVisible();
  await page.locator("#exportPlaylistsBtn").click();

  await expect(page.locator("#exportPlaylistsTitle")).toHaveText("Export playlists to TEST STICK");
  const rows = page.locator("#exportPlaylistsList .export-playlists-row");
  await expect(rows).toHaveCount(4);
  await expect(rows.locator(".export-playlists-name")).toHaveText(["Alpha", "Bravo", "Charlie", "Delta"]);
  await expect(rows.first().locator(".export-playlists-last")).toHaveText("TEST STICK");
  await expect(rows.first().locator(".export-playlists-last-icon")).toHaveAttribute("data-tooltip", "2026-11-01 20:00");
  await expect(rows.first().locator(".export-playlists-last-drive")).toHaveAttribute("data-tooltip", "TEST STICK");
  await expect(rows.nth(2).locator(".export-playlists-last")).toHaveText("Never");
  await expect(rows.locator(".export-playlists-last-icon")).toHaveCount(2);
  await expect(rows.locator(".export-playlists-status")).toHaveText([
    "Same", "Differs · 3 tracks · 30 MB", "Not on USB · 3 tracks · 30 MB", "no tracks"
  ]);
  await expect(rows.first().locator(".export-playlists-status")).toHaveAttribute("data-tooltip", "On USB, matches");
  await expect(rows.nth(1).locator(".export-playlists-status")).toHaveAttribute("data-tooltip", "On USB, differs");
  await expect(rows.locator(".export-playlists-status-icon svg")).toHaveCount(4);
  await expect(rows.first().locator(".export-playlists-length")).toHaveText("12:00");
  const check = (name) => rows.filter({ hasText: name }).locator(".export-playlists-check");
  for (const name of ["Alpha", "Bravo", "Charlie"]) await expect(check(name)).toBeChecked();
  // A playlist that can't be exported can't be chosen.
  await expect(check("Delta")).toBeDisabled();
  await expect(check("Delta")).not.toBeChecked();

  const run = page.locator("#exportPlaylistsRunBtn");
  const forceOrder = page.locator("#exportPlaylistsForceOrder");
  const selectAll = page.locator("#exportPlaylistsSelectAll");
  await expect(selectAll).toBeChecked();
  await expect(page.locator("#exportPlaylistsCount")).toHaveText("3 of 3 selected");
  await expect(forceOrder).toBeEnabled();
  await expect(page.locator("#exportPlaylistsForceTrackOrder")).toBeDisabled();
  await expect(page.locator("#exportPlaylistsForceTrackOrderRow")).toHaveAttribute("data-tooltip", "Mirror export always writes the app's track order.");
  await expect(run).toHaveText("Export 3 playlists to TEST STICK");
  await expect(page.locator("#exportPlaylistsSpace")).toHaveText("3 playlists to copy");

  // A folder's playlists are listed under its row, indented as in the
  // sidebar; its box (or a click on the row) ticks the ones that can be exported.
  const folder = page.locator("#exportPlaylistsList .export-playlists-folder");
  await expect(folder).toHaveCount(1);
  await expect(folder.locator(".export-playlists-folder-label")).toHaveText("Sets");
  await expect(page.locator("#exportPlaylistsList > *")).toHaveText([/Alpha/, /Bravo/, /Sets/, /Charlie/, /Delta/]);
  // Its status, from its playlists (the backend's), in the Status column.
  await expect(folder.locator(".export-playlists-status")).toHaveText("Not on USB");
  await expect(folder.locator(".export-playlists-status")).toHaveAttribute("data-tooltip", "Not on USB yet");
  await expect(folder).toHaveAttribute("data-status", "new");
  expect(await page.locator("#exportPlaylistsList > *").evaluateAll((rows) =>
    rows.map((row) => row.style.getPropertyValue("--list-depth")))).toEqual(["0", "0", "0", "1", "1"]);
  const folderBox = folder.locator("input");
  await expect(folderBox).toHaveAttribute("aria-label", "Select all Sets");
  await expect(folderBox).toBeChecked();
  await folderBox.uncheck();
  await expect(check("Charlie")).not.toBeChecked();
  await expect(page.locator("#exportPlaylistsCount")).toHaveText("2 of 3 selected");
  await folder.locator(".export-playlists-folder-name").click();
  await expect(check("Charlie")).toBeChecked();
  await expect(folderBox).toBeChecked();
  await expect(check("Delta")).not.toBeChecked();
  await expect(page.locator("#exportPlaylistsCount")).toHaveText("3 of 3 selected");

  // Not everything chosen: no forced playlist order.
  await forceOrder.check();
  // A click on the row ticks and unticks it, like its box.
  await rows.filter({ hasText: "Bravo" }).locator(".export-playlists-name").click();
  await expect(check("Bravo")).not.toBeChecked();
  await expect(selectAll).toHaveJSProperty("indeterminate", true);
  await expect(forceOrder).toBeDisabled();
  await expect(forceOrder).not.toBeChecked();
  await expect(page.locator("#exportPlaylistsForceOrderHint")).toHaveText("Select all playlists to use it");
  await expect(run).toHaveText("Export 2 playlists to TEST STICK");
  await expect(page.locator("#exportPlaylistsSpace")).toHaveText("2 playlists to copy");

  await page.locator("#exportPlaylistsSelectChangedBtn").click();
  await expect(check("Alpha")).not.toBeChecked();
  await expect(check("Bravo")).toBeChecked();
  await expect(check("Charlie")).toBeChecked();
  // The header box chooses everything, then (clicked again) nothing.
  await selectAll.click();
  await expect(selectAll).toBeChecked();
  await selectAll.click();
  await expect(selectAll).not.toBeChecked();
  await expect(run).toBeDisabled();

  await selectAll.click();
  await forceOrder.check();
  await run.click();
  await expect(page.locator("#statusText")).toContainText("Export complete: 3 playlists");
  const exports = await page.evaluate(() => window.__batchExports);
  expect(exports).toHaveLength(1);
  expect(exports[0]).toMatchObject({
    playlistIds: ["pl-a", "pl-b", "pl-c"],
    forcePlaylistOrder: true,
    forceTrackOrder: false,
    purge: false,
  });
  // The page reads the stick again and starts over with everything chosen.
  await expect(forceOrder).not.toBeChecked();
  await expect(run).toHaveText("Export 3 playlists to TEST STICK");

  // Purge asks first, with the backend's text of what it deletes; Cancel
  // exports nothing.
  const purge = page.locator("#exportPlaylistsPurge");
  await expect(purge).not.toBeChecked();
  await purge.check();
  await expect(run).toHaveText("Purge and export 3 playlists to TEST STICK");
  await expect(run).toHaveAttribute("data-danger");
  await run.click();
  await expect(page.locator("#confirmTitle")).toHaveText("Purge the USB?");
  await expect(page.locator("#confirmMessage")).toHaveText("mock purge keeps 3");
  await expect(page.locator("#confirmOkBtn")).toHaveText("Purge and export");
  await page.locator("#confirmCancelBtn").click();
  expect(await page.evaluate(() => window.__batchExports.length)).toBe(1);
  await run.click();
  await page.locator("#confirmOkBtn").click();
  await expect.poll(() => page.evaluate(() => window.__batchExports.length)).toBe(2);
  expect((await page.evaluate(() => window.__batchExports))[1]).toMatchObject({
    playlistIds: ["pl-a", "pl-b", "pl-c"],
    purge: true,
  });
  await expect(purge).not.toBeChecked();
  await expect(run).toHaveText("Export 3 playlists to TEST STICK");
  await expect(run).not.toHaveAttribute("data-danger");
});

test("export playlists page: sections, column editor, sorting and external counts", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    window.__batchExports = [];
    const backend = window.__e2eBackend;
    backend.seed({
      playlists: [
        { id: "pl-a", name: "Alpha", tracks: [] },
        { id: "pl-b", name: "Bravo", tracks: [] },
        { id: "pl-c", name: "Charlie", tracks: [] },
        { id: "pl-d", name: "Delta", tracks: [] }
      ],
      libraryCounts: {
        rekordbox: { available: true, byPlaylist: {
          "pl-a": { playlistName: "Alpha RB", trackCount: 2, durationMs: 600000, match: "importedSource" },
          "pl-b": { playlistName: "Bravo", trackCount: 5, durationMs: 120000, match: "sameName" }
        } },
        mixxx: { available: true, byPlaylist: {
          "pl-a": { playlistName: "Alpha MX", trackCount: 3, durationMs: 180000, match: "sameName" }
        } }
      }
    });
    const row = (playlistId, name, trackCount, durationMs, sizeBytes, status, lastExportedAt) => ({
      playlistId, name, trackCount,
      durationMs, durationText: `${Math.floor(durationMs / 60000)}:00`,
      sizeBytes, sizeText: `${sizeBytes} MB`,
      lastExportedAt,
      lastExportedText: lastExportedAt ? "2026-11-01 20:00 · TEST STICK" : "Never",
      lastExportedTimeText: lastExportedAt ? "2026-11-01 20:00" : "",
      lastExportedDriveText: lastExportedAt ? "TEST STICK" : "",
      status, statusText: status === "new" ? "Not on USB yet" : status === "onStick" ? "On USB, matches" : "On USB, differs",
      statusLabel: status === "new" ? "Not on USB" : status === "onStick" ? "Same" : "Differs"
    });
    const sources = [
      { source: "app", label: "App" },
      { source: "rekordbox", label: "rekordbox" },
      { source: "mixxx", label: "Mixxx" }
    ];
    window.__overviewRequests = [];
    window.__spaceRequests = [];
    backend.override(async (command, request, payload) => {
      if (command === "get_batch_export_overview") window.__overviewRequests.push(payload.request ?? null);
      if (command === "detect_external_rekordbox_db") return backend.ok({ found: true, path: "/tmp/rb", imported: false });
      if (command === "detect_external_mixxx_db") return backend.ok({ found: true, path: "/tmp/mx", imported: false });
      if (command === "get_batch_export_overview" && payload.request?.source === "mixxx") {
        // A library's lists, straight from its database: one needs analysis
        // first, which the export runs.
        return backend.ok({
          source: "mixxx",
          sources,
          sourceLabel: "Mixxx",
          rows: [
            { ...row("mixxx:playlist:1", "Warmup", 3, 540000, 15, "new", ""), analyzeCount: 2,
              statusText: "Not on USB yet · Export analyzes 2 tracks first", statusLabel: "Not on USB · 2 to analyze" },
            row("mixxx:crate:4", "Peak", 2, 360000, 12, "onStick", "2026-11-03T20:00:00Z")
          ],
          tree: [
            { kind: "playlist", id: "mixxx:playlist:1", depth: 0, name: "", playlistIds: [] },
            { kind: "playlist", id: "mixxx:crate:4", depth: 0, name: "", playlistIds: [] }
          ],
          folders: [],
          usbName: "TEST STICK",
          forceTrackOrderAvailable: false
        });
      }
      if (command === "get_batch_export_overview") {
        return backend.ok({
          source: "app",
          sources,
          sourceLabel: "App playlist",
          rows: [
            row("pl-a", "Alpha", 3, 1200000, 30, "onStick", "2026-11-01T20:00:00Z"),
            row("pl-b", "Bravo", 1, 480000, 10, "onStickChanged", "2026-11-02T20:00:00Z"),
            row("pl-c", "Charlie", 4, 720000, 20, "new", ""),
            row("pl-d", "Delta", 0, 0, 0, "new", "")
          ],
          tree: [
            { kind: "playlist", id: "pl-a", depth: 0, name: "", playlistIds: [] },
            { kind: "playlist", id: "pl-b", depth: 0, name: "", playlistIds: [] },
            { kind: "folder", id: "pf-sets", depth: 0, name: "Sets", playlistIds: ["pl-c", "pl-d"] },
            { kind: "playlist", id: "pl-c", depth: 1, name: "", playlistIds: [] },
            { kind: "playlist", id: "pl-d", depth: 1, name: "", playlistIds: [] }
          ],
          folders: [{ folderId: "pf-sets", status: "new", statusText: "Not on USB yet", statusLabel: "Not on USB" }],
          usbName: "TEST STICK",
          forceTrackOrderAvailable: false
        });
      }
      if (command === "get_playlists_export_space") {
        window.__spaceRequests.push(payload.request);
        return backend.ok({ exportSpace: { summaryText: `${payload.request.playlistIds.length} playlists to copy`, fits: true } });
      }
      if (command === "export_playlists_to_usb") {
        window.__batchExports.push(payload.request);
        return backend.ok({ statusText: "Export complete", warningText: "", warnings: [] });
      }
    });
  });
  await page.goto("/");
  await openUsb(page);
  await page.locator("#exportPlaylistsBtn").click();

  const panel = page.locator("#panel-export-playlists");
  const columnRow = panel.locator(".export-playlists-column-row");
  const section = (group) => panel.locator(`.export-playlists-section-row [data-section-group="${group}"]`);
  const visibleColumnIds = () => columnRow.evaluate((row) =>
    [...row.children].filter((cell) => !cell.hidden).map((cell) => cell.dataset.columnId));
  const displayedNames = () => page.locator("#exportPlaylistsList > *").evaluateAll((items) =>
    items.map((item) => item.classList.contains("export-playlists-folder")
      ? item.querySelector(".export-playlists-folder-label").textContent
      : item.querySelector(".export-playlists-name").textContent));

  // Sections and short headings: only app and USB columns are shown by default.
  await expect(panel.locator(".export-playlists-row")).toHaveCount(4);
  await expect(section("app")).toBeVisible();
  await expect(section("app")).toHaveText("App playlist");
  await expect(section("usb")).toBeVisible();
  await expect(section("usb")).toHaveText("USB");
  await expect(section("rekordbox")).toBeHidden();
  await expect(section("mixxx")).toBeHidden();
  await expect(columnRow.locator('[data-column-id="tracks"]')).toHaveText("Tracks");
  await expect(columnRow.locator('[data-column-id="status"]')).toHaveText("State");
  await expect(columnRow.locator('[data-column-id="last"]')).toHaveText("Last");
  await expect(columnRow.locator('[data-column-id="rekordboxTracks"]')).toBeHidden();
  await expect(columnRow.locator('[data-column-id="mixxxTracks"]')).toBeHidden();
  // No external column is shown: no count request yet.
  expect(await requestsTo(page, "get_batch_export_library_counts")).toHaveLength(0);

  // Folder rows span the app section and leave its extra cells blank.
  const folder = page.locator("#exportPlaylistsList .export-playlists-folder");
  await expect(folder).toHaveCount(1);
  await expect(folder.locator('[data-column-id="name"]')).toHaveCSS("grid-column", /span 4/);
  await expect(folder.locator('[data-column-id="tracks"]')).toBeHidden();
  await expect(folder.locator('[data-column-id="status"]')).toBeVisible();
  await expect(folder.locator(".export-playlists-status")).toHaveText("Not on USB");

  // Column editor: one list per section, external columns hidden by default.
  await panel.locator("[data-export-columns-button]").click();
  const dialog = page.locator("#trackColumnsOverlay");
  await expect(dialog).toBeVisible();
  const item = (id) => page.locator(`#trackColumnsList [data-track-column="${id}"]`);
  await expect(page.locator("#trackColumnsList .track-columns-group")).toHaveCount(4);
  await expect(page.locator("#trackColumnsList .check-list-group-name")).toHaveText(["App playlist", "In rekordbox (compared with the app playlist)", "In Mixxx (compared with the app playlist)", "USB"]);
  await expect(item("rekordboxTracks").locator("input")).not.toBeChecked();
  await expect(item("mixxxTracks").locator("input")).not.toBeChecked();

  // Show rekordbox's Tracks column: only rekordbox is read, then the cells fill.
  await item("rekordboxTracks").locator("input").check();
  await expect.poll(async () => (await requestsTo(page, "get_batch_export_library_counts")).length).toBe(1);
  expect((await requestsTo(page, "get_batch_export_library_counts"))[0]).toEqual({ libraries: ["rekordbox"] });
  await expect(section("rekordbox")).toBeVisible();
  await expect(section("rekordbox")).toHaveText("In rekordbox");
  await expect(section("rekordbox")).toHaveAttribute("data-tooltip", /to compare them/);
  const row = (name) => page.locator("#exportPlaylistsList .export-playlists-row").filter({ hasText: name });
  const rbCell = (name) => row(name).locator('[data-column-id="rekordboxTracks"]');
  await expect(rbCell("Alpha")).toContainText("2");
  await expect(rbCell("Alpha").locator(".export-playlists-count-marker")).toHaveAttribute("data-match", "importedSource");
  await expect(rbCell("Alpha")).toHaveAttribute("data-tooltip", "Imported from this rekordbox playlist: Alpha RB (2 tracks)");
  // The app playlist has 3 tracks and rekordbox 2: the count differs, so the warning shows.
  await expect(rbCell("Alpha").locator(".export-playlists-count-warning")).toBeVisible();
  await expect(rbCell("Bravo")).toContainText("5");
  await expect(rbCell("Bravo").locator(".export-playlists-count-marker")).toHaveText("=");
  await expect(rbCell("Bravo")).toHaveAttribute("data-tooltip", "Same name as this rekordbox playlist: Bravo (5 tracks)");
  await expect(rbCell("Bravo").locator(".export-playlists-count-warning")).toBeVisible();
  await expect(rbCell("Charlie")).toHaveText("—");
  await expect(rbCell("Charlie")).toHaveAttribute("data-tooltip", "No matching rekordbox playlist");

  // Show rekordbox's Length column: cached counts already hold the duration.
  await item("rekordboxLength").locator("input").check();
  const rbLenCell = (name) => row(name).locator('[data-column-id="rekordboxLength"]');
  await expect(rbLenCell("Alpha")).toHaveText("10:00");
  await expect(rbLenCell("Alpha")).toHaveAttribute("data-tooltip", "Imported from this rekordbox playlist: Alpha RB (10:00)");
  await expect(rbLenCell("Bravo")).toHaveText("2:00");
  await expect(rbLenCell("Bravo")).toHaveAttribute("data-tooltip", "Same name as this rekordbox playlist: Bravo (2:00)");
  await expect(rbLenCell("Charlie")).toHaveText("—");
  await expect(rbLenCell("Charlie")).toHaveAttribute("data-tooltip", "No matching rekordbox playlist");
  expect(await requestsTo(page, "get_batch_export_library_counts")).toHaveLength(1);

  // Show Mixxx's: a separate request, cached for the session; its length
  // column reuses the same cached durations.
  await item("mixxxTracks").locator("input").check();
  await expect.poll(async () => (await requestsTo(page, "get_batch_export_library_counts")).length).toBe(2);
  expect((await requestsTo(page, "get_batch_export_library_counts"))[1]).toEqual({ libraries: ["mixxx"] });
  await expect(section("mixxx")).toBeVisible();
  const mxTracksCell = row("Alpha").locator('[data-column-id="mixxxTracks"]');
  await expect(mxTracksCell).toHaveAttribute("data-tooltip", "Same name as this Mixxx playlist: Alpha MX (3 tracks)");
  // Both have 3 tracks: no warning.
  await expect(mxTracksCell.locator(".export-playlists-count-warning")).toHaveCount(0);
  await item("mixxxLength").locator("input").check();
  const mxLenCell = row("Alpha").locator('[data-column-id="mixxxLength"]');
  await expect(mxLenCell).toHaveText("3:00");
  await expect(mxLenCell).toHaveAttribute("data-tooltip", "Same name as this Mixxx playlist: Alpha MX (3:00)");
  expect(await requestsTo(page, "get_batch_export_library_counts")).toHaveLength(2);

  // Reorder inside the app section: Length before Tracks; the save keeps it.
  const appList = page.locator('#trackColumnsList .track-columns-group[data-column-group="app"]');
  const from = await appList.locator('[data-track-column="length"] [data-track-column-drag-handle]').boundingBox();
  const to = await appList.locator('[data-track-column="tracks"]').boundingBox();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2 - 5, { steps: 5 });
  await page.mouse.move(to.x + to.width / 2, to.y + to.height * 0.25, { steps: 10 });
  await page.mouse.up();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "length", "tracks", "size", "rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last", "action"]);
  const saved = await page.evaluate(() => window.__calls.filter((c) => c.command === "set_export_playlist_columns").at(-1).request);
  expect(saved.layout.order).toEqual(["length", "tracks", "size", "rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last"]);

  // Hide Size; the folder's name spans the remaining app columns.
  await item("size").locator("input").uncheck();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "length", "tracks", "rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last", "action"]);
  await page.locator("#trackColumnsDoneBtn").click();
  await expect(dialog).toBeHidden();
  await expect(folder.locator('[data-column-id="name"]')).toHaveCSS("grid-column", /span 3/);
  await expect(folder.locator('[data-column-id="size"]')).toBeHidden();
  await expect(folder.locator('[data-column-id="length"]')).toBeHidden();
  await expect(folder.locator('[data-column-id="tracks"]')).toBeHidden();

  // Sort by Tracks: ascending, descending, then back to the folder tree.
  const header = (key) => columnRow.locator(`[data-sort-key="${key}"]`);
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets", "Charlie", "Delta"]);
  await header("tracks").click();
  await expect.poll(displayedNames).toEqual(["Sets / Delta", "Bravo", "Alpha", "Sets / Charlie"]);
  await expect(header("tracks")).toHaveClass(/sort-asc/);
  await expect(folder).toHaveCount(0);
  await header("tracks").click();
  await expect.poll(displayedNames).toEqual(["Sets / Charlie", "Alpha", "Bravo", "Sets / Delta"]);
  await expect(header("tracks")).toHaveClass(/sort-desc/);
  await header("tracks").click();
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets", "Charlie", "Delta"]);
  await expect(header("tracks")).not.toHaveClass(/sort-asc|sort-desc/);

  // Sort by an external count: missing counts sort last in both directions.
  await header("rekordboxTracks").click();
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets / Charlie", "Sets / Delta"]);
  await expect(rbCell("Alpha")).toContainText("2");
  await header("rekordboxTracks").click();
  await expect.poll(displayedNames).toEqual(["Bravo", "Alpha", "Sets / Charlie", "Sets / Delta"]);
  await expect(folder).toHaveCount(0);

  // Sort by an external length: Alpha is longer (10:00) than Bravo (2:00),
  // so the order differs from the count sort; missing lengths sort last.
  await header("rekordboxLength").click();
  await expect.poll(displayedNames).toEqual(["Bravo", "Alpha", "Sets / Charlie", "Sets / Delta"]);
  await expect(rbLenCell("Alpha")).toHaveText("10:00");
  await header("rekordboxLength").click();
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets / Charlie", "Sets / Delta"]);
  await expect(folder).toHaveCount(0);
  await header("rekordboxLength").click();
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets", "Charlie", "Delta"]);
  // Back to a count sort so hiding that column clears the sort below.
  await header("rekordboxTracks").click();
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets / Charlie", "Sets / Delta"]);

  // Exporting while sorted still sends the app's order.
  await page.locator("#exportPlaylistsRunBtn").click();
  await expect.poll(() => page.evaluate(() => window.__batchExports.length)).toBe(1);
  expect((await page.evaluate(() => window.__batchExports))[0].playlistIds).toEqual(["pl-a", "pl-b", "pl-c", "pl-d"]);

  // Hiding the active sort column clears the sort and restores the folder tree;
  // Mixxx's counts stay cached (no new request).
  const countsBefore = (await requestsTo(page, "get_batch_export_library_counts")).length;
  await panel.locator("[data-export-columns-button]").click();
  await expect(dialog).toBeVisible();
  await item("rekordboxTracks").locator("input").uncheck();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "length", "tracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last", "action"]);
  await expect(columnRow.locator(".sort-asc, .sort-desc")).toHaveCount(0);
  await page.locator("#trackColumnsDoneBtn").click();
  await expect(dialog).toBeHidden();
  await expect.poll(displayedNames).toEqual(["Alpha", "Bravo", "Sets", "Charlie", "Delta"]);
  expect(await requestsTo(page, "get_batch_export_library_counts")).toHaveLength(countsBefore);

  // The source switch: the app, then each detected library.
  const switcher = panel.locator("#exportPlaylistsSource");
  await expect(switcher).toBeVisible();
  await expect(switcher.locator("label")).toHaveText(["App", "rekordbox", "Mixxx"]);
  await expect(switcher.locator('input[value="app"]')).toBeChecked();
  await expect(panel.locator("#exportPlaylistsSourceLabel")).toHaveText("Export from");
  await expect(switcher.locator("label").filter({ hasText: "Mixxx" })).toHaveAttribute("data-tooltip", /without importing them/);
  await expect(section("usb")).toHaveCSS("background-image", /linear-gradient/);

  // Mixxx's lists: the first section names Mixxx, and only the five
  // columns a library list has show (Size stays hidden as saved); no count
  // columns, no count sections, no count request.
  await switcher.locator("label").filter({ hasText: "Mixxx" }).click();
  await expect.poll(async () => (await page.evaluate(() => window.__overviewRequests)).at(-1)).toEqual({ source: "mixxx" });
  await expect.poll(displayedNames).toEqual(["Warmup", "Peak"]);
  await expect(switcher.locator('input[value="mixxx"]')).toBeChecked();
  await expect(section("app")).toHaveText("Mixxx");
  await expect(section("rekordbox")).toBeHidden();
  await expect(section("mixxx")).toBeHidden();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "length", "tracks", "status", "last", "action"]);
  expect(await requestsTo(page, "get_batch_export_library_counts")).toHaveLength(countsBefore);
  // The list that needs analysis can be chosen: the export analyzes first.
  await expect(row("Warmup").locator(".export-playlists-check")).toBeEnabled();
  await expect(row("Warmup").locator(".export-playlists-status")).toContainText("2 to analyze");
  await expect(page.locator("#exportPlaylistsRunBtn")).toBeVisible();
  await expect(page.locator("#exportPlaylistsAnalyzeBtn")).toBeHidden();

  // No column editor there: the App layout's own columns show.
  await expect(panel.locator("[data-export-columns-button]")).toBeHidden();

  // The size line and the export name the source.
  await expect.poll(async () => (await page.evaluate(() => window.__spaceRequests)).at(-1)?.source).toBe("mixxx");
  await page.locator("#exportPlaylistsRunBtn").click();
  await expect.poll(() => page.evaluate(() => window.__batchExports.length)).toBe(2);
  const mixxxExport = (await page.evaluate(() => window.__batchExports))[1];
  expect(mixxxExport.source).toBe("mixxx");
  expect(mixxxExport.playlistIds).toEqual(["mixxx:playlist:1", "mixxx:crate:4"]);

  // Back to the app: the count columns' layout is as it was.
  await switcher.locator("label").filter({ hasText: "App" }).click();
  await expect.poll(async () => (await page.evaluate(() => window.__overviewRequests)).at(-1)).toEqual({ source: "app" });
  await expect(section("app")).toHaveText("App playlist");
  await expect(panel.locator("[data-export-columns-button]")).toBeVisible();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "length", "tracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last", "action"]);
  await expect(section("mixxx")).toBeVisible();
});

test("export playlists page: a library not detected at startup has no toggle or section", async ({ page }) => {
  await installTauriMock(page, "valid");
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.seed({
      playlists: [
        { id: "pl-a", name: "Alpha", tracks: [] },
        { id: "pl-b", name: "Bravo", tracks: [] }
      ],
      // The saved layout shows both external columns, but rekordbox is absent.
      exportPlaylistColumns: {
        order: ["tracks", "length", "size", "rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last"],
        hidden: ["mixxxLength"]
      },
      libraryCounts: {
        rekordbox: { available: false, byPlaylist: {} },
        mixxx: { available: true, byPlaylist: {
          "pl-a": { playlistName: "Alpha MX", trackCount: 4, durationMs: 180000, match: "importedSource" }
        } }
      }
    });
    backend.override(async (command) => {
      if (command === "detect_external_rekordbox_db") return backend.ok({ found: false, path: null, imported: false });
      if (command === "detect_external_mixxx_db") return backend.ok({ found: true, path: "/tmp/mx", imported: false });
      if (command === "get_batch_export_overview") {
        return backend.ok({
          rows: [
            { playlistId: "pl-a", name: "Alpha", trackCount: 2, durationMs: 120000, durationText: "2:00", sizeBytes: 5, sizeText: "5 MB",
              lastExportedAt: "", lastExportedText: "Never", status: "new", statusText: "Not on USB yet" },
            { playlistId: "pl-b", name: "Bravo", trackCount: 1, durationMs: 60000, durationText: "1:00", sizeBytes: 2, sizeText: "2 MB",
              lastExportedAt: "", lastExportedText: "Never", status: "new", statusText: "Not on USB yet" }
          ],
          usbName: "TEST STICK",
          forceTrackOrderAvailable: false
        });
      }
    });
  });
  await page.goto("/");
  await openUsb(page);
  await page.locator("#exportPlaylistsBtn").click();
  const panel = page.locator("#panel-export-playlists");
  const columnRow = panel.locator(".export-playlists-column-row");
  const visibleColumnIds = () => columnRow.evaluate((row) =>
    [...row.children].filter((cell) => !cell.hidden).map((cell) => cell.dataset.columnId));

  // The saved rekordboxTracks column is dropped; only Mixxx is read.
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "tracks", "length", "size", "mixxxTracks", "status", "last", "action"]);
  await expect(panel.locator('.export-playlists-section-row [data-section-group="rekordbox"]')).toBeHidden();
  await expect(panel.locator('.export-playlists-section-row [data-section-group="mixxx"]')).toBeVisible();
  await expect.poll(async () => (await requestsTo(page, "get_batch_export_library_counts")).length).toBe(1);
  expect((await requestsTo(page, "get_batch_export_library_counts"))[0]).toEqual({ libraries: ["mixxx"] });
  const mixxxCell = page.locator("#exportPlaylistsList .export-playlists-row").filter({ hasText: "Alpha" }).locator('[data-column-id="mixxxTracks"]');
  await expect(mixxxCell).toHaveAttribute("data-tooltip", "Imported from this Mixxx playlist: Alpha MX (4 tracks)");

  await panel.locator("[data-export-columns-button]").click();
  const dialog = page.locator("#trackColumnsOverlay");
  await expect(dialog).toBeVisible();
  await expect(page.locator("#trackColumnsList .track-columns-group")).toHaveCount(3);
  await expect(page.locator("#trackColumnsList .check-list-group-name")).toHaveText(["App playlist", "In Mixxx (compared with the app playlist)", "USB"]);
  await expect(page.locator('#trackColumnsList [data-track-column="rekordboxTracks"]')).toHaveCount(0);

  // Hiding and showing Mixxx makes no new request: its counts are cached.
  const item = (id) => page.locator(`#trackColumnsList [data-track-column="${id}"]`);
  await item("mixxxTracks").locator("input").uncheck();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "tracks", "length", "size", "status", "last", "action"]);
  await expect(panel.locator('.export-playlists-section-row [data-section-group="mixxx"]')).toBeHidden();
  await item("mixxxTracks").locator("input").check();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "tracks", "length", "size", "mixxxTracks", "status", "last", "action"]);
  await expect(mixxxCell).toHaveAttribute("data-tooltip", "Imported from this Mixxx playlist: Alpha MX (4 tracks)");
  await item("mixxxLength").locator("input").check();
  await expect.poll(visibleColumnIds).toEqual(["select", "name", "tracks", "length", "size", "mixxxTracks", "mixxxLength", "status", "last", "action"]);
  const mixxxLengthCell = page.locator("#exportPlaylistsList .export-playlists-row").filter({ hasText: "Alpha" }).locator('[data-column-id="mixxxLength"]');
  await expect(mixxxLengthCell).toHaveText("3:00");
  await expect(mixxxLengthCell).toHaveAttribute("data-tooltip", "Imported from this Mixxx playlist: Alpha MX (3:00)");
  expect(await requestsTo(page, "get_batch_export_library_counts")).toHaveLength(1);

  // Saving keeps the unavailable column in the stored layout for next time.
  await item("mixxxTracks").locator("input").uncheck();
  await expect.poll(async () => (await requestsTo(page, "set_export_playlist_columns")).length).toBeGreaterThan(0);
  const saved = await page.evaluate(() => window.__calls.filter((c) => c.command === "set_export_playlist_columns").at(-1).request);
  expect(saved.layout.order).toEqual(["tracks", "length", "size", "rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength", "status", "last"]);
  expect(saved.layout.hidden).toEqual(["mixxxTracks"]);
});

// A running export owns the progress bar: leaving its page for the USB lists
// re-reads them, and that read must neither take the bar's text nor hide it
// while the export still runs.
test("a USB list read leaves a running export's progress bar alone", async ({ page }) => {
  await installTauriMock(page, "valid");
  await listenForBackendEvents(page);
  await page.addInitScript(() => {
    const backend = window.__e2eBackend;
    backend.override(async (command) => {
      if (command === "get_batch_export_overview") {
        return backend.ok({
          rows: [{
            playlistId: "pl-a", name: "Alpha", trackCount: 3, durationText: "12:00",
            sizeText: "30 MB", lastExportedText: "Never",
            status: "new", statusText: "Not on USB yet", disabledReason: null
          }],
          usbName: "TEST STICK", forceTrackOrderAvailable: true
        });
      }
      if (command === "get_playlists_export_space") {
        return backend.ok({ exportSpace: { summaryText: "1 playlists to copy", fits: true } });
      }
      if (command === "export_playlists_to_usb") {
        const job = { jobId: "job-export", jobType: "export", stage: "export_playlists_to_usb" };
        window.__exportJob = job;
        setTimeout(() => window.__emitJobEvent({
          ...job, event: "job.started", message: "Exporting playlists"
        }), 0);
        // Never settles here: the test ends the job itself.
        return new Promise(() => {});
      }
    });
  });
  await page.goto("/");
  await openUsb(page);
  await page.locator("#exportPlaylistsBtn").click();
  const progress = page.locator("#progressFooter");
  await page.locator("#exportPlaylistsRunBtn").click();
  await expect(progress).toHaveClass(/active/);
  await expect(page.locator("#progressText")).toHaveText("Exporting playlists");

  const readsBefore = (await requestsTo(page, "fetch_usb_playlists")).length;
  await page.locator('.nav-item[data-view="usb-playlists"]').click();
  await expect.poll(async () => (await requestsTo(page, "fetch_usb_playlists")).length).toBe(readsBefore + 1);
  // The read's own "read" text never takes over, and its idle hide never
  // blanks the bar.
  await expect(page.locator("#progressText")).toHaveText("Exporting playlists");
  await page.waitForTimeout(1600);
  await expect(progress).toHaveClass(/active/);
  await expect(page.locator("#progressText")).toHaveText("Exporting playlists");

  // The job's own events still reach the bar, and ending it still hides it.
  await page.evaluate(() => window.__emitJobEvent({
    ...window.__exportJob, event: "job.progress", current: 1, total: 2, percent: 50, message: "Copying 1 of 2"
  }));
  await expect(page.locator("#progressText")).toHaveText("Copying 1 of 2");
  await expect(page.locator("#progressFill")).toHaveCSS("width", /[0-9.]+px/);
  await page.evaluate(() => window.__emitJobEvent({
    ...window.__exportJob, event: "job.completed", current: 2, total: 2, percent: 100, message: "Export complete"
  }));
  await expect(progress).not.toHaveClass(/active/, { timeout: 3000 });
});
