# Contributing

Thanks for your interest in contributing to this project.

This repository is a local-first DJ library manager and USB export tool built with Rust, Tauri, and a vanilla frontend. Contributions are welcome in the form of bug reports, fixes, tests, documentation improvements, and focused feature work that fits the current project direction.

## Project License

This repository is licensed under `AGPL-3.0-or-later`. See `LICENSE`.

## Contribution License Policy

Unless explicitly stated otherwise, all contributions submitted to this repository are accepted under `AGPL-3.0-or-later` (inbound = outbound).

In practical terms:

- you keep your copyright in your contribution
- by submitting a contribution, you agree that your contribution may be distributed under `AGPL-3.0-or-later`
- inbound contributions are treated as outbound under `AGPL-3.0-or-later`

This is the project's default contribution policy. Do not submit code, assets, or other material unless you have the right to contribute it under these terms.

## What To Contribute

Useful contributions include:

- bug fixes
- tests and regression coverage
- documentation improvements
- UI behavior fixes
- backend correctness and safety improvements
- export/import diagnostics improvements
- narrowly scoped features that align with the documented project goals

Before starting larger work, it is best to open an issue or discussion first so the implementation direction can be aligned early.

## Before You Open A PR

Please try to:

1. read the relevant docs in `docs/`
2. keep changes focused and minimal
3. add or update tests when behavior changes
4. update documentation when user-visible or architectural behavior changes
5. avoid unrelated refactors in the same change

Relevant project docs include:

- `docs/LIBRARY_ANALYSIS.md`
- `docs/PLAYLISTS_PLAYBACK.md`
- `docs/USB_IMPORT.md`
- `docs/USB_EXPORT.md`
- `docs/DIAGNOSTICS_REPAIRS.md`
- `docs/COMMANDS.md`
- `docs/APP_DATA_MODEL.md`
- `docs/PDB.md`
- `docs/eDB.md`
- `docs/PERF.md`

## Development Notes

Project structure:

- `backend/` — Rust backend library and tests
- `desktop/` — Tauri desktop host
- `vanilla-ui/` — frontend shell and browser-side tests
- `docs/` — product, backend, command, and operational documentation

The app checks GitHub Releases for newer versions on startup (`vanilla-ui/update_check.mjs`). To flag a release as critical — shown as a prominent in-app banner instead of the default quiet notice — add `**Severity:** critical` right under that version's heading in `CHANGELOG.md`. For a release with notable new features, `**Severity:** feature` shows the same banner as "New features available" instead. See the comment at the top of that file.

Every `CHANGELOG.md` entry is prefixed with its category — `**New feature:**`, `**Fix:**`, `**Improvement:**`, or `**Chore:**`. When a release is flagged critical, mark the specific critical entry/entries with `(CRITICAL)` appended to their prefix (e.g. `**Fix (CRITICAL):**`) and have the `**Severity:**` line point at them, since not every entry in a critical release is necessarily itself critical. Full convention and examples are in the comment at the top of `CHANGELOG.md`.

In the backend, a value that names a file on this machine is a `Path` / `PathBuf` from where it's parsed until where it's stored or sent: internal functions take `&Path`, not `&str`. Convert at the boundaries only: API models (`models/`) and SQLite columns stay `String`, since they go to JSON or the database as text. Paths in rekordbox's own formats (`/Contents/…`, `/PIONEER/…` in the PDB, eDB and `master.db`) are strings relative to the USB or library folder, not paths on this machine, so they stay strings too.

## Suggested Workflow

1. create a branch for your change
2. make the smallest change that solves the problem cleanly
3. add or update tests where appropriate
4. run the relevant test suite
5. update docs if needed
6. open a pull request with a clear summary

## Testing

Run the backend tests from `backend/`:

```text
cargo test
```

Run the frontend tests from `vanilla-ui/`:

```text
npm test
```

If your change affects only one area, it is fine to mention exactly which tests you ran.

### Rust Coverage

Rust coverage is a local developer tool, not a CI or release gate. To generate
backend coverage, run:

```text
./scripts/rust-coverage.sh
```

Useful variants:

```text
./scripts/rust-coverage.sh --summary
./scripts/rust-coverage.sh --html
./scripts/rust-coverage.sh --lcov
```

The script writes reports under `target/llvm-cov/`. It uses `cargo-llvm-cov`
and either existing `LLVM_COV`/`LLVM_PROFDATA` settings, matching system LLVM
binaries, or a Rust toolchain with `llvm-tools-preview` installed.
Hardware-facing playback probes are skipped only under coverage instrumentation
so local coverage does not hang on machines without a usable audio stack.

## Commit And PR Guidance

A good pull request usually includes:

- a short description of the problem
- a short description of the approach
- notes about tests run
- notes about any follow-up work or known limitations

Try to keep pull requests reviewable. Smaller, focused PRs are much easier to merge safely than broad mixed changes.

## Code And Content Requirements

By contributing, you confirm that:

- you wrote the contribution yourself, or otherwise have the legal right to submit it
- you are not knowingly submitting material that violates another party's license, copyright, trademark, or other rights
- any dependency additions are appropriate for the repository's licensing and distribution model
- any copied or adapted third-party material is clearly attributed and legally compatible

## Third-Party Dependencies

Be careful when introducing new dependencies, especially if they:

- have strong copyleft terms
- have unusual redistribution conditions
- bundle non-code assets or runtimes
- affect release packaging obligations

If you add or change dependencies in a meaningful way, also update relevant documentation, including:

- `docs/THIRD_PARTY_LICENSES.md`
- any affected build or release documentation

## Security And Sensitive Content

Please do not include:

- secrets
- API keys
- private credentials
- proprietary datasets you do not have rights to share
- personally sensitive information

If you discover a security issue, prefer responsible disclosure over posting exploit details publicly in an issue.

## Scope And Direction

This project currently prioritizes:

- backend command behavior
- USB import/export correctness
- diagnostics and parity tooling
- local-first analysis and playback behavior
- stable, testable frontend flows

Contributions that fit this direction are more likely to be accepted quickly.

## Questions

If you are unsure whether a change is a good fit, open an issue or draft pull request and describe:

- the problem
- the proposed solution
- any tradeoffs or alternatives considered

That usually makes review much faster and reduces rework.

## Final Note

By submitting a pull request or other contribution to this repository, you agree to the contribution policy described above.
