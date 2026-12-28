# Performance Baselines

Numbers to compare against when a change touches a hot path. They are
baselines on a fixed fixture, not guarantees: the machine, disk and build
profile move them, so the budgets are loose upper bounds that only catch a
regression of an order of magnitude.

## Backend: fixed fixture library

`backend/tests/perf_baseline.rs` builds a library of 120 WAV fixture tracks
(`formats/track_format_wav.wav`), a playlist of 30 of them, an initialized USB
and times the commands the UI calls. Run it with:

```
cargo test -p backend --test perf_baseline -- --ignored --nocapture
```

Each measurement prints `PERF <name> <ms>`.

Measured on the development machine (Linux, debug test build, warm page
cache), 2026-12-28:

| Measurement | ms | Budget |
|---|---:|---:|
| `scan_cold` — `scan_library` over the 120-file folder | 9793 | 60 000 |
| `scan_incremental` — same, `incremental: true` | 9751 | 60 000 |
| `library_first_page_cold` — `browse_source_files` limit 150 | 7 | 250 |
| `library_first_page_warm` | 2 | 250 |
| `search_cold:Perf` — `browse_source_files` with a query | 2 | 250 |
| `search_warm:Perf` | 2 | 250 |
| `search_cold:Fixture 07` | 0 | 250 |
| `search_cold:zz-no-match` | 0 | 250 |
| `playlist_list` — `list_playlists` | 0 | 250 |
| `playlist_tracks` — `get_playlist_tracks` limit 150 | 2 | 250 |
| `export_first` — `export_to_usb_with_progress`, 30 tracks, artwork | 59 | 5 000 |
| `export_again` — the same export again | 62 | 5 000 |

The scan is dominated by reading the fixture files' tags and building the
listing; the incremental scan re-walks and re-reads them the same way because
the listing cache is in memory and this process is new.

## Frontend: startup to interactive, first library render, search

`vanilla-ui/tests/e2e/perf.spec.mjs` times, from navigation start, the point
where the playlists are in and the shell is interactive (`shell_ms`), the
first library rows drawn (`library_rows_ms`, with the backend answering
instantly — this is the render, not the backend), and a search keystroke to
the rows replaced (`search_ms`). It prints `PERF <name> <ms>` and checks them
against the budgets in the same table.

```
npm run test:e2e -- tests/e2e/perf.spec.mjs
```

Measured on the development machine (Playwright Chromium, 2026-12-28):

| Measurement | ms | Budget |
|---|---:|---:|
| `shell_ms` — navigation to the shell and sidebar drawn | 98 | 2 000 |
| `library_rows_ms` — navigation to the first library rows drawn | 111 | 3 000 |
| `search_ms` — a search input change to the matching rows drawn | 211 | 1 000 |

The marks are `globalThis.__perfMark(...)` calls in the startup path
(`startup_bootstrap.mjs`, `components/library/actions.mjs`) and in the track
list's first-page render (`components/track-list/track_list_controller.mjs`).

The warm start (`vanilla-ui/startup_cache.mjs`) is what makes
`library_rows_ms` independent of the backend: on a second visit the last
run's playlists and first page are shown before `list_playlists` and
`browse_source_files` answer. `tests/e2e/smoke.spec.mjs` ("the second start
shows the last run's library before the backend answers") pins that.

## Changing a baseline

Re-run the commands above on the same machine before and after the change;
update the table with both numbers. A budget is raised only with a note on
why the old one no longer holds (a bigger fixture, a new feature on the
path).
