//! Check files and Repair USB: detect every issue on the stick, then (for a
//! repair) apply every fix found.

use super::*;
use crate::i18n::{Arg, IntoArg as _, Text, tr};
use crate::service::export_helpers::read_edb_content_fields;
use crate::service::usb::export_stamps::ExportedPlaylistStamp;

/// A proposal that writes one file -- the shape most fixes
/// share. Fixes that differ override fields with struct-update syntax.
/// `title` and `description` go to the CLI tools and the Technical details.
fn fix_proposal(
    id: &str,
    title: impl crate::i18n::IntoArg,
    description: impl crate::i18n::IntoArg,
) -> RepairFixProposal {
    RepairFixProposal {
        id: id.to_string(),
        title: crate::i18n::shown(title),
        description: crate::i18n::shown(description),
        estimated_writes: 1,
        estimated_deletes: 0,
        link: None,
        work_items: 1,
    }
}

/// The unindexed-audio fix's playlist name when the user leaves it as is.
pub(super) fn unindexed_playlist_default_name() -> String {
    tr::repair_fix_unindexed_default_name().render()
}

/// The playlist the unindexed-audio fix fills: the name typed into its row,
/// cleaned like any other metadata, or the default when blank.
pub(super) fn unindexed_playlist_name(typed: Option<&String>) -> String {
    typed
        .map(|name| {
            crate::pdb::text::sanitize_metadata(name.trim())
                .trim()
                .to_string()
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(unindexed_playlist_default_name)
}

/// What the detect phase found, handed to the apply phase.
pub(super) struct DetectedRepairs {
    /// The playlist the unindexed-audio fix fills: the name typed into its
    /// row, else the default.
    pub(super) unindexed_playlist: String,
    pub(super) empty_analysis_paths: Vec<std::path::PathBuf>,
    pub(super) parsed_pdb: Option<std::sync::Arc<ParsedPdb>>,
    pub(super) bpm_key_mismatches: Vec<BpmKeyMismatch>,
    /// The BPM/key fix takes the BPM from the analysis files' beat grids;
    /// off for a database-only job, which takes the newest row's.
    pub(super) bpm_from_analysis: bool,
    /// Each database's rows its own playlists and history don't hold.
    pub(super) stray_tracks: StrayTracks,
    pub(super) app_master_db_id: Option<u32>,
    /// Tracks `update_app_analysis_files` found; the apply finds them again.
    pub(super) app_bundle_updates: usize,
    /// The FLAC seek-data fix's targets (MP3s are the app-analysis fix's).
    pub(super) missing_seek_data: Vec<(SeekFormat, Vec<MissingSeekData>)>,
    pub(super) pdb_damaged_headers: Vec<DamagedPageHeader>,
    pub(super) pdb_inconsistent_footers: Vec<InconsistentFooterPage>,
    pub(super) pdb_ec_conflicts: Vec<EcDataPageConflict>,
    pub(super) pdb_truncated_chains: Vec<TruncatedTableChain>,
    pub(super) pdb_torn_growth: PdbTornGrowthReport,
    pdb_t19_template_state: bool,
    pub(super) pdb_empty_duplicate_playlists: Vec<EmptyDuplicatePlaylist>,
    pub(super) pdb_track_row_repair: PdbTrackRowRepair,
    pub(super) pdb_misaligned: MisalignedRows,
    pub(super) pdb_header_compatibility_repair: Option<PdbHeaderCompatibilityRepair>,
    pub(super) missing_audio_paths: Vec<String>,
    pub(super) unindexed_audio_files: Vec<String>,
    pub(super) duplicate_audio_copies: Vec<DuplicateAudioCopy>,
    pub(super) moved_audio_relinks: Vec<MovedAudioRelink>,
    pub(super) damaged_tracks: NulDamagedTracks,
    pub(super) track_rebuilds: TrackRebuilds,
    pub(super) playlist_name_sources: PlaylistNameSources,
    pub(super) playlist_tree_repairs: PlaylistTreeRepairs,
    /// The history sync as detected; apply plans it again on the databases
    /// the earlier fixes leave.
    pub(super) history_sync: HistorySyncPlan,
    /// Played tracks only one database has, which the history sync copies
    /// to the other first.
    pub(super) unshared_played_tracks: usize,
    pub(super) strict_upgrade_targets: HashSet<String>,
    /// Empty folders only one database has, which strict parity adds to the
    /// other even when every playlist matches.
    pub(super) folders_missing: bool,
    pub(super) missing_database: Option<staging::DbKind>,
}

/// What the detect phase found: the check (with its findings and Check
/// files'), and what the apply needs.
struct Detection {
    check: RunUsbDiagnosticsData,
    findings: Findings,
    found: DetectedRepairs,
    proposed_fixes: Vec<RepairFixProposal>,
    unsupported_items: Vec<RepairUnsupportedItem>,
    detected_issues: Vec<String>,
    warnings: Vec<WarningEntry>,
    estimated_file_writes: usize,
    estimated_file_deletes: usize,
}

/// The check's result with Check files' findings, and its fixes as a
/// Technical details section.
/// After a repair, `report` says what it fixed.
fn files_check_data(
    check: RunUsbDiagnosticsData,
    findings: &Findings,
    report: Option<&RepairReport>,
    fixes: Vec<RepairFixProposal>,
    unsupported: Vec<RepairUnsupportedItem>,
    detected_issues: Vec<String>,
) -> RunUsbDiagnosticsData {
    let mut data = with_findings(
        check,
        findings,
        true,
        report,
        Some(files_section_group(&fixes, &unsupported)),
    );
    data.found_fixes = fixes;
    data.unsupported_items = unsupported;
    data.detected_issues = detected_issues;
    data
}

/// Technical details for Check files: each fix Repair USB would run, then
/// what it can't fix. Bookkeeping is left out, as everywhere.
fn files_section_group(
    fixes: &[RepairFixProposal],
    unsupported: &[RepairUnsupportedItem],
) -> DiagSectionGroup {
    let mut checks = fixes
        .iter()
        .filter(|fix| !is_bookkeeping_fix(&fix.id))
        .map(|fix| {
            let check = DiagCheck::named(fix.title.clone(), DiagStatus::Warn, &fix.description);
            match &fix.link {
                Some(link) => check.with_link(link.clone()),
                None => check,
            }
        })
        .chain(unsupported.iter().map(|item| {
            let check = DiagCheck::named(item.issue.clone(), DiagStatus::Fail, &item.reason);
            match &item.link {
                Some(link) => check.with_link(link.clone()),
                None => check,
            }
        }))
        .collect::<Vec<_>>();
    if checks.is_empty() {
        checks.push(DiagCheck::new(
            tr::repair_check_nothing_found(),
            DiagStatus::Pass,
            tr::repair_check_nothing_found_detail(),
        ));
    }
    DiagSectionGroup {
        title: tr::repair_check_group().render(),
        sections: vec![DiagSection {
            key: "",
            title: tr::repair_check_section().render(),
            status: DiagStatus::of_checks(&checks),
            checks,
            counts: None,
        }],
    }
}

/// How many files a repair deletes or unlists, for its result lines.
struct Deletions {
    missing_audio: usize,
    duplicate_copies: usize,
}

/// What a repair did, in the symptom lines' words: each finding the check
/// after it no longer has is fixed, each it still has wasn't. Deletions are
/// named.
fn repair_report(
    before: &Findings,
    after: &Findings,
    outcomes: &FixOutcomes,
    deletions: &Deletions,
) -> RepairReport {
    let mut report = RepairReport::default();
    for (symptom, count) in before.symptoms() {
        match after.symptoms().find(|(s, _)| *s == symptom) {
            None => report
                .repaired
                .push(tr::usb_repaired_line(symptom.line(count))),
            Some((_, left)) => report
                .failed
                .push(tr::usb_repair_failed_line(symptom.line(left))),
        }
    }
    if deletions.missing_audio > 0 && outcomes.applied_fix(&tr::repair_fix_missing_audio()) {
        report.repaired.push(tr::usb_repaired_missing_audio_removed(
            deletions.missing_audio,
        ));
    }
    if deletions.duplicate_copies > 0 && outcomes.applied_fix(&tr::repair_fix_duplicate_copies()) {
        report.repaired.push(tr::usb_repaired_duplicates_deleted(
            deletions.duplicate_copies,
        ));
    }
    report
}

/// The repair's share of the progress bar for each of its phases: the check
/// before it, the apply (backup, fixes, save) and the check after it. The
/// apply writes to the stick file by file, so it gets nearly all of it.
const DETECT_RANGE: (usize, usize) = (0, 8);
const APPLY_RANGE: (usize, usize) = (8, 96);
const RECHECK_RANGE: (usize, usize) = (96, 100);

/// Progress through the repair's apply phase. The backup, every fix and the
/// save split its range by their work: a fix by its `work_items`, the backup
/// and the save one step each. Multi-file fixes report items within theirs.
pub(super) struct ApplyProgress<'a> {
    emit: &'a mut dyn crate::progress::ProgressFn,
    range: (usize, usize),
    /// Each proposed fix's work, by its title (the preview row's, in the
    /// current language). A fix proposed twice runs once, with both shares.
    work: HashMap<String, usize>,
    /// All the phase's work.
    total: usize,
    /// The work before the current segment.
    done: usize,
    /// The current segment's work.
    units: usize,
    /// The highest value sent: the bar never moves back.
    last: usize,
    title: String,
}

impl<'a> ApplyProgress<'a> {
    pub(super) fn new(
        emit: &'a mut dyn crate::progress::ProgressFn,
        range: (usize, usize),
        fixes: &[RepairFixProposal],
    ) -> Self {
        let mut work = HashMap::<String, usize>::new();
        for fix in fixes {
            *work.entry(fix.title.clone()).or_default() += fix.work_items.max(1);
        }
        // The backup and the save.
        let total = work.values().sum::<usize>() + 2;
        Self {
            emit,
            range,
            work,
            total,
            done: 0,
            units: 0,
            last: range.0,
            title: String::new(),
        }
    }

    /// `completed` of `of` through the current segment.
    fn percent(&self, completed: usize, of: usize) -> usize {
        let (lo, hi) = self.range;
        let of = of.max(1);
        let position = self.done * of + self.units * completed.min(of);
        (lo + (hi - lo) * position / (self.total * of)).min(hi)
    }

    fn send(&mut self, percent: usize, label: &str) {
        self.last = self.last.max(percent);
        (self.emit)(self.last, 100, label);
    }

    /// Ends the current segment and starts one of `units`.
    fn segment(&mut self, units: usize) {
        self.done += self.units;
        self.units = units;
    }

    /// The fix's title is the preview row's, in the current language. A fix
    /// the preview didn't propose counts one step, at the end of the range.
    fn start(&mut self, title: &Text) {
        self.title = title.render();
        let units = self.work.remove(&self.title).unwrap_or(1);
        self.segment(units);
        let label = tr::repair_progress_applying(&self.title).render();
        self.send(self.percent(0, 1), &label);
    }

    fn item_done(&mut self, completed: usize, total: usize) {
        if total == 0 {
            return;
        }
        let completed = completed.min(total);
        let label = crate::progress::count(
            tr::repair_progress_applying(&self.title).render(),
            completed,
            total,
        );
        self.send(self.percent(completed, total), &label);
    }

    /// An item whose file is being read: its name and the read speed.
    fn item_reading(&mut self, done: usize, total: usize, file: &str, mb_per_s: Option<f64>) {
        if total == 0 {
            return;
        }
        let done = done.min(total);
        let label = crate::progress::count_speed(
            tr::repair_progress_applying_file(&self.title, file).render(),
            (done + 1).min(total),
            total,
            mb_per_s,
        );
        self.send(self.percent(done, total), &label);
    }

    /// A seek-data apply's progress (`SeekApplyEvent`).
    fn seek_event(&mut self, event: SeekApplyEvent<'_>) {
        match event {
            SeekApplyEvent::Reading {
                done,
                total,
                file,
                mb_per_s,
            } => self.item_reading(done, total, file, mb_per_s),
            SeekApplyEvent::ItemDone { done, total } => self.item_done(done, total),
        }
    }

    fn finish(&mut self) {
        let label = tr::repair_progress_finished(&self.title).render();
        self.send(self.percent(1, 1), &label);
    }

    /// The database backup, the phase's first step.
    fn backup(&mut self) {
        self.segment(1);
        let label = tr::repair_progress_backup().render();
        self.send(self.percent(0, 1), &label);
    }

    /// The backup's copy of one database file, by its bytes.
    fn backup_copy(&mut self, copy: &crate::service::usb::backups::BackupCopy) {
        let label = crate::progress::bytes_speed(
            tr::repair_progress_backup_file(copy.database).render(),
            copy.done_bytes,
            copy.total_bytes,
            copy.mb_per_s,
        );
        let percent = self.percent(
            usize::try_from(copy.done_bytes).unwrap_or(usize::MAX),
            usize::try_from(copy.total_bytes).unwrap_or(usize::MAX),
        );
        self.send(percent, &label);
    }

    /// Opening the staged copies, after the backup: no work of its own.
    fn open(&mut self) {
        let label = tr::repair_progress_open().render();
        self.send(self.percent(1, 1), &label);
    }

    /// Saving the staged copies to the stick, the phase's last step.
    fn save(&mut self) {
        self.segment(1);
        let label = tr::repair_progress_save().render();
        self.send(self.percent(0, 1), &label);
    }
}

/// What a fix did, after its title.
pub(super) enum Detail {
    /// What a user reads: one catalog key holding all its values.
    Text(Text),
    /// What a user reads, composed of several catalog texts: rendered both ways up front, each
    /// part in the same language (see [`Detail::composed`]).
    Rendered { shown: String, english: String },
    /// File-format detail (pages, tables, rows): for the log file and the response only.
    /// The Event Log line names the fix without it.
    Format { shown: String, english: String },
}

impl Detail {
    /// A detail built from several catalog texts by `compose`, which renders each with the
    /// renderer it gets.
    pub(super) fn composed(compose: impl Fn(fn(&Text) -> String) -> String) -> Self {
        Self::Rendered {
            shown: compose(Text::render),
            english: compose(Text::render_english),
        }
    }

    /// A file-format detail built from catalog texts by `compose`, left out of the Event Log.
    pub(super) fn format(compose: impl Fn(fn(&Text) -> String) -> String) -> Self {
        Self::Format {
            shown: compose(Text::render),
            english: compose(Text::render_english),
        }
    }

    /// `None` for file-format detail when it's left out (the Event Log).
    fn render(&self, english: bool, with_file_detail: bool) -> Option<String> {
        match self {
            Self::Text(text) => Some(crate::i18n::renderer(english)(text)),
            Self::Rendered { shown, english: en } => Some(if english { en } else { shown }.clone()),
            Self::Format { shown, english: en } => {
                with_file_detail.then(|| if english { en } else { shown }.clone())
            }
        }
    }
}

/// A failed fix's or step's error is kept as an argument, so it renders in the language of
/// the line it goes into.
enum FixResult {
    Applied(Detail),
    NothingToApply,
    Failed(Arg),
    /// Ran, but some of its items failed: the line is the applied one's.
    PartlyFailed(Detail),
    /// Applied to the staged copies, but saving them to the USB failed.
    NotSaved(Detail),
    /// Never run: the repaired databases weren't saved.
    NotRun,
}

impl FixResult {
    /// Applied when `wrote`, else nothing to apply.
    fn applied_if(wrote: bool, detail: Detail) -> Self {
        if wrote {
            Self::Applied(detail)
        } else {
            Self::NothingToApply
        }
    }
}

enum Outcome {
    Fix {
        title: Text,
        result: FixResult,
    },
    /// Nothing ran: the staged PDB couldn't be read.
    ReadFailed(Arg),
    /// Saving to the USB failed; its own warning is already in the Event Log.
    SaveFailed(Arg),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum OutcomeKind {
    Applied,
    Skipped,
    Failed,
}

impl Outcome {
    fn kind(&self) -> OutcomeKind {
        match self {
            Outcome::Fix { result, .. } => match result {
                FixResult::Applied(_) => OutcomeKind::Applied,
                FixResult::NothingToApply => OutcomeKind::Skipped,
                FixResult::Failed(_)
                | FixResult::PartlyFailed(_)
                | FixResult::NotSaved(_)
                | FixResult::NotRun => OutcomeKind::Failed,
            },
            Outcome::ReadFailed(_) | Outcome::SaveFailed(_) => OutcomeKind::Failed,
        }
    }

    /// The outcome's line, every part rendered in one language. The Event Log's leaves out
    /// file-format detail.
    fn render(&self, english: bool, with_file_detail: bool) -> String {
        let r = crate::i18n::renderer(english);
        let applied = |title: &str, detail: &Detail| match detail.render(english, with_file_detail)
        {
            Some(detail) => r(&tr::repair_outcome_applied(title, detail)),
            None => title.to_string(),
        };
        match self {
            Outcome::Fix { title, result } => {
                let title = r(title);
                match result {
                    FixResult::Applied(detail) | FixResult::PartlyFailed(detail) => {
                        applied(&title, detail)
                    }
                    FixResult::NothingToApply => r(&tr::repair_outcome_nothing_to_apply(title)),
                    FixResult::Failed(err) => r(&tr::repair_outcome_failed(title, err.clone())),
                    FixResult::NotSaved(detail) => {
                        r(&tr::repair_outcome_not_saved(applied(&title, detail)))
                    }
                    FixResult::NotRun => r(&tr::repair_outcome_not_run(title)),
                }
            }
            Outcome::ReadFailed(err) => r(&tr::repair_outcome_read_failed(err.clone())),
            Outcome::SaveFailed(err) => r(&tr::repair_outcome_save_failed(err.clone())),
        }
    }
}

/// One outcome per fix: applied, skipped or failed. Each keeps its parts, so the Event Log
/// line is all in the current language and the log file's all English.
#[derive(Default)]
pub(super) struct FixOutcomes {
    outcomes: Vec<Outcome>,
}

impl FixOutcomes {
    /// Report the fix that is about to run, then record its outcome: applied
    /// with the detail `apply` returns, or failed. Skipped fixes do not
    /// consume a progress step.
    pub(super) fn record_with_progress(
        &mut self,
        progress: &mut ApplyProgress<'_>,
        title: Text,
        found: bool,
        apply: impl FnOnce(&mut ApplyProgress<'_>) -> BackendResult<Detail>,
    ) {
        self.run(progress, title, found, |progress| {
            apply(progress).map(FixResult::Applied)
        });
    }

    /// [`Self::record_with_progress`] for a fix whose result is more than
    /// applied: nothing to apply, or partly failed.
    fn run(
        &mut self,
        progress: &mut ApplyProgress<'_>,
        title: Text,
        found: bool,
        apply: impl FnOnce(&mut ApplyProgress<'_>) -> BackendResult<FixResult>,
    ) {
        if !found {
            return;
        }
        progress.start(&title);
        let result = apply(progress).unwrap_or_else(|err| FixResult::Failed(err.into_arg()));
        self.push(title, result);
        progress.finish();
    }

    fn push(&mut self, title: Text, result: FixResult) {
        self.outcomes.push(Outcome::Fix { title, result });
    }

    /// The databases could not be saved to the USB, so nothing applied
    /// reached it: every applied fix is reported as failed.
    fn not_saved(&mut self, err: &BackendError) {
        for outcome in &mut self.outcomes {
            if let Outcome::Fix { result, .. } = outcome {
                *result = match std::mem::replace(result, FixResult::NotRun) {
                    FixResult::Applied(detail) => FixResult::NotSaved(detail),
                    other => other,
                };
            }
        }
        self.outcomes.push(Outcome::SaveFailed(err.into_arg()));
    }

    /// The fix titled `title` ran and its result was saved.
    fn applied_fix(&self, title: &Text) -> bool {
        self.outcomes.iter().any(|outcome| {
            matches!(outcome, Outcome::Fix { title: t, result: FixResult::Applied(_) } if t.key() == title.key())
        })
    }

    pub(super) fn count(&self, kind: OutcomeKind) -> usize {
        self.outcomes.iter().filter(|o| o.kind() == kind).count()
    }

    /// The lines of one kind, in the current language, for the response and the
    /// summary after the repair.
    pub(super) fn lines(&self, kind: OutcomeKind) -> Vec<String> {
        self.outcomes
            .iter()
            .filter(|o| o.kind() == kind)
            .map(|o| o.render(false, true))
            .collect()
    }

    /// One Event Log line per outcome, so a log a user sends shows what the
    /// repair did. The file gets English with the file-format detail. A failed save is
    /// left out: its warning is already there.
    pub(super) fn log(&self, warnings: &mut Vec<WarningEntry>) {
        for outcome in &self.outcomes {
            if matches!(outcome, Outcome::SaveFailed(_)) {
                continue;
            }
            let (level, code, wrap): (Level, &str, fn(String) -> Text) = match outcome.kind() {
                OutcomeKind::Applied => (Level::Info, "usb.repair.applied", |o| {
                    tr::repair_log_applied(o)
                }),
                OutcomeKind::Skipped => (Level::Info, "usb.repair.skipped", |o| {
                    tr::repair_log_skipped(o)
                }),
                OutcomeKind::Failed => (Level::Error, "usb.repair.failed", |o| {
                    tr::repair_log_failed(o)
                }),
            };
            let shown = wrap(outcome.render(false, false)).render();
            let english = wrap(outcome.render(true, true)).render_english();
            warnings.push(logging::log_rendered(
                level,
                "usb-repair",
                code,
                shown,
                &english,
            ));
        }
    }
}

/// The staged PDB a repair run works on, read once. The page-level fixes
/// patch `bytes` in memory; a fix that reads or writes the staged file itself
/// goes through [`StagedPdb::on_file`]. The bytes reach the staged file only
/// when such a fix needs them and once at the end, before write-back.
pub(super) struct StagedPdb {
    path: std::path::PathBuf,
    pub(super) bytes: Vec<u8>,
    on_disk: Vec<u8>,
    /// What the USB held when the run started, for undoing a write-back;
    /// `None` when it had no PDB. (A write session keeps its own.)
    #[cfg(test)]
    original: Option<Vec<u8>>,
}

impl StagedPdb {
    pub(super) fn load(usb_root: &Path) -> BackendResult<Self> {
        let path = staging::staged_write_path(usb_root, staging::DbKind::Pdb)?;
        let has_pdb = staging::UsbDatabases::present(usb_root)?
            .as_ref()
            .is_some_and(|databases| databases.pdb().is_some());
        let bytes = if has_pdb {
            std::fs::read(&path)?
        } else {
            Vec::new()
        };
        #[cfg(test)]
        let original = has_pdb.then(|| bytes.clone());
        Ok(Self {
            path,
            on_disk: bytes.clone(),
            #[cfg(test)]
            original,
            bytes,
        })
    }

    /// Runs a page-level fix on a copy, keeping its changes only when it
    /// succeeds, so a fix that fails halfway leaves the PDB as it was.
    pub(super) fn patch<T>(
        &mut self,
        fix: impl FnOnce(&mut Vec<u8>) -> BackendResult<T>,
    ) -> BackendResult<T> {
        let mut work = self.bytes.clone();
        let result = fix(&mut work)?;
        self.bytes = work;
        Ok(result)
    }

    /// Runs a fix that reads or writes the staged PDB file: the current
    /// bytes are saved there first and read back afterwards.
    fn on_file<T>(&mut self, fix: impl FnOnce() -> BackendResult<T>) -> BackendResult<T> {
        self.save()?;
        let result = fix();
        self.reload()?;
        result
    }

    pub(super) fn save(&mut self) -> BackendResult<()> {
        if self.bytes != self.on_disk {
            std::fs::write(&self.path, &self.bytes)?;
            self.on_disk.clone_from(&self.bytes);
        }
        Ok(())
    }

    fn reload(&mut self) -> BackendResult<()> {
        if self.path.is_file() {
            self.bytes = std::fs::read(&self.path)?;
            self.on_disk.clone_from(&self.bytes);
        }
        Ok(())
    }
}

/// Saves both staged databases to the USB, or neither, after putting the
/// PDB's in-memory bytes into its staged file (see
/// `usb::staging::write_back_both_or_neither`).
#[cfg(test)]
pub(super) fn write_back_both_or_neither(
    usb_root: &Path,
    pdb: &mut StagedPdb,
) -> BackendResult<()> {
    pdb.save()?;
    staging::write_back_both_or_neither(usb_root, Some(pdb.original.as_deref()), [true, true])
}

impl BackendService {
    /// Repair USB: runs every detector (the check and Check files), then,
    /// with a backup first, every fix found, and checks again. A USB with
    /// unlisted audio and no `unindexed_playlist_name` in the request writes
    /// nothing and returns `name_needed`.
    pub fn repair_usb_diagnostics_with_progress<F>(
        &self,
        req: RepairUsbDiagnosticsRequest,
        mut on_progress: F,
    ) -> BackendResult<RepairUsbDiagnosticsData>
    where
        F: crate::progress::ProgressFn,
    {
        let start = std::time::Instant::now();
        let _usb_write_guard = self.lock_usb_writes();
        let usb_root = resolve_usb_root(req.usb_root.as_deref())?;
        let detection =
            self.detect_usb_repairs(&usb_root, DETECT_RANGE, req.db_only, &mut on_progress)?;
        let Detection {
            check,
            findings: before,
            mut found,
            proposed_fixes,
            unsupported_items,
            mut detected_issues,
            mut warnings,
            mut estimated_file_writes,
            estimated_file_deletes,
        } = detection;

        if !found.unindexed_audio_files.is_empty() && req.unindexed_playlist_name.is_none() {
            let count = found.unindexed_audio_files.len();
            on_progress(100, 100, &tr::repair_progress_name_needed().render());
            let duration_ms = start.elapsed().as_millis() as u64;
            let diagnostics = files_check_data(
                check,
                &before,
                None,
                proposed_fixes.clone(),
                unsupported_items.clone(),
                detected_issues.clone(),
            );
            return Ok(RepairUsbDiagnosticsData {
                name_needed: Some(RepairNameNeeded {
                    count,
                    default_name: unindexed_playlist_default_name(),
                    message: tr::usb_repair_name_needed(count).render(),
                }),
                detected_issues,
                proposed_fixes,
                unsupported_items,
                applied_fixes: Vec::new(),
                skipped_fixes: Vec::new(),
                failed_fixes: Vec::new(),
                estimated_file_writes,
                estimated_file_deletes,
                warnings,
                duration_ms,
                status_text: tr::repair_name_needed_status().render(),
                diagnostics: Some(Box::new(diagnostics)),
                usb_content_changed: false,
            });
        }
        found.unindexed_playlist = unindexed_playlist_name(req.unindexed_playlist_name.as_ref());

        on_progress(APPLY_RANGE.0, 100, &tr::repair_progress_apply().render());
        let mut progress = ApplyProgress::new(&mut on_progress, APPLY_RANGE, &proposed_fixes);
        progress.backup();
        // Every fix writes the staged copies of this one session: one
        // read-write eDB connection (opened on first use, so SQLCipher key
        // negotiation happens once), and the in-memory PDB.
        let session = self.usb_write_session_reporting(
            &_usb_write_guard,
            &usb_root,
            staging::SessionBackup::WithRetention {
                reason: "Before repair",
                playlist_count: None,
            },
            &mut warnings,
            &mut |copy| progress.backup_copy(&copy),
        );
        let deletions = Deletions {
            missing_audio: found.missing_audio_paths.len(),
            duplicate_copies: found.duplicate_audio_copies.len(),
        };
        let outcomes = self.apply_fixes(
            session,
            found,
            &mut warnings,
            &mut estimated_file_writes,
            &mut progress,
        );
        detected_issues.sort();
        detected_issues.dedup();
        // The apply's write session dropped the parse caches, even after a
        // fix that rewrote only analysis files (no signature the caches are
        // keyed by changes), so the check below reads afresh.
        outcomes.log(&mut warnings);

        // The check again, Check files included: what it no longer finds is
        // what the repair fixed.
        let after = match self.detect_usb_repairs(
            &usb_root,
            RECHECK_RANGE,
            req.db_only,
            &mut on_progress,
        ) {
            Ok(after) => Some(after),
            Err(err) => {
                logging::debug(
                    "usb-repair",
                    format!("Post-repair check failed: {err}", err = err.english()),
                );
                None
            }
        };
        let usb_content_changed = outcomes.count(OutcomeKind::Applied) > 0;
        on_progress(100, 100, &tr::repair_progress_applied().render());
        let duration_ms = start.elapsed().as_millis() as u64;
        let (applied, failed) = (
            outcomes.count(OutcomeKind::Applied),
            outcomes.count(OutcomeKind::Failed),
        );
        let status_text = if after.is_some() {
            tr::repair_apply_complete_refreshed(applied, failed, duration_ms)
        } else {
            tr::repair_apply_complete(applied, failed, duration_ms)
        }
        .render();
        let diagnostics = after.map(|after| {
            let report = repair_report(&before, &after.findings, &outcomes, &deletions);
            Box::new(files_check_data(
                after.check,
                &after.findings,
                Some(&report),
                after.proposed_fixes,
                after.unsupported_items,
                after.detected_issues,
            ))
        });
        Ok(RepairUsbDiagnosticsData {
            name_needed: None,
            detected_issues,
            proposed_fixes,
            unsupported_items,
            applied_fixes: outcomes.lines(OutcomeKind::Applied),
            skipped_fixes: outcomes.lines(OutcomeKind::Skipped),
            failed_fixes: outcomes.lines(OutcomeKind::Failed),
            estimated_file_writes,
            estimated_file_deletes,
            warnings,
            duration_ms,
            status_text,
            diagnostics,
            usb_content_changed,
        })
    }

    /// Check files: the check plus every detector that reads the stick's
    /// audio and analysis files, the same ones Repair USB runs. Writes
    /// nothing.
    pub fn check_usb_files_with_progress<F>(
        &self,
        req: CheckUsbFilesRequest,
        mut on_progress: F,
    ) -> BackendResult<RunUsbDiagnosticsData>
    where
        F: crate::progress::ProgressFn,
    {
        let _usb_write_guard = self.lock_usb_writes();
        let usb_root = resolve_usb_root(req.usb_root.as_deref())?;
        let detection = self.detect_usb_repairs(&usb_root, (2, 98), false, &mut on_progress)?;
        on_progress(100, 100, &tr::job_check_usb_files_completed().render());
        let mut data = files_check_data(
            detection.check,
            &detection.findings,
            None,
            detection.proposed_fixes,
            detection.unsupported_items,
            detection.detected_issues,
        );
        data.warnings = detection.warnings;
        Ok(data)
    }

    /// Every detector, the check's and Check files', on the USB as it is.
    /// `range`: the progress span (percent) it reports in. `db_only`: skip the
    /// detectors that read the stick's audio and analysis files, for a
    /// database-only snapshot.
    fn detect_usb_repairs<F>(
        &self,
        usb_root: &Path,
        range: (usize, usize),
        db_only: bool,
        on_progress: &mut F,
    ) -> BackendResult<Detection>
    where
        F: crate::progress::ProgressFn,
    {
        let usb_root = usb_root.to_path_buf();
        let (lo, hi) = range;
        // The check's steps, then the detector stages below (`note_stage`),
        // one step each: `done` of `of` through them, scaled into `range`.
        const DETECTOR_STAGES: usize = 7;
        let check_steps = crate::service::diagnostics::CHECK_STEPS;
        let steps = check_steps + DETECTOR_STAGES;
        let mut on_progress = |done: usize, of: usize, m: &str| {
            on_progress(lo + (hi - lo) * done.min(of) / of.max(1), 100, m);
        };
        // Open the eDB and stage the PDB exactly once for the whole detect
        // phase, then hand the same connection/path to the check below (and
        // to this function's own eDB reads further down) instead of each
        // independently re-staging/re-opening from the USB device -- see
        // `run_usb_diagnostics_with_progress_impl`. The ~15 PDB detectors
        // further down read this same staged copy too.
        let mut edb_open_warnings = Vec::<WarningEntry>::new();
        let edb_conn = open_edb_from_usb_root(&usb_root, &mut edb_open_warnings);
        let staged_pdb_path = staging::UsbDatabases::present(&usb_root)?
            .as_ref()
            .and_then(|databases| databases.pdb())
            .map(Path::to_path_buf);

        on_progress(0, 1, &tr::repair_progress_baseline().render());
        let (check, check_findings) = self.run_usb_diagnostics_with_progress_impl(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_root.to_string_lossy().to_string()),
                db_only: false,
            },
            edb_conn.as_ref(),
            staged_pdb_path.as_deref(),
            |c, t, m| on_progress(c * check_steps, t.max(1) * steps, m),
        )?;

        let collect = tr::repair_progress_collect().render();
        on_progress(check_steps, steps, &collect);
        let mut stage_started = std::time::Instant::now();
        let mut stages_done = 0;
        let mut note_stage = |name: &str| {
            crate::service::usb::log_stage_timing("usb-repair", name, &mut stage_started, 3_000);
            stages_done += 1;
            on_progress(check_steps + stages_done, steps, &collect);
        };
        let mut p = Proposals {
            warnings: check.warnings.clone(),
            ..Proposals::default()
        };
        p.warnings.append(&mut edb_open_warnings);

        let empty_analysis_paths = if db_only {
            Vec::new()
        } else {
            detect_analysis_folder(&usb_root, &mut p)
        };
        note_stage("scan analysis folder");
        if !db_only {
            detect_drive_layout(&usb_root, &mut p);
        }

        // The parse the diagnostics and parity baselines above read
        // (`parsed_staged_pdb`): the staged PDB hasn't changed since.
        // Without a PDB the detectors read the eDB in the same shape, so a
        // finding is offered in the same pass as the rebuild that creates
        // the PDB (the fixes after it work on the rebuilt one).
        let parsed_pdb = match staged_pdb_path.as_deref() {
            Some(path) => self
                .parsed_staged_pdb(path)
                .ok()
                .map(|staged| std::sync::Arc::clone(&staged.parsed)),
            None => edb_conn
                .as_ref()
                .and_then(|conn| crate::edb::edb_as_parsed_pdb(conn).ok())
                .map(std::sync::Arc::new),
        };
        // Both databases, as the history sync needs them.
        let both_databases = parsed_pdb
            .as_deref()
            .filter(|_| staged_pdb_path.is_some())
            .zip(edb_conn.as_ref());
        // Played tracks only one database has: the history sync copies them
        // (needs both databases), before the analysis fixes run. The
        // analysis detectors below read the PDB as the sync leaves it, so a
        // track it copies there is checked in the same pass.
        let unshared_played = both_databases
            .map(|(parsed, conn)| {
                crate::service::usb::history::unshared_played_tracks(parsed, conn)
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let pdb_after_sync = match (parsed_pdb.as_ref(), edb_conn.as_ref()) {
            (Some(parsed), Some(conn)) if !unshared_played.edb.is_empty() => {
                Some(std::sync::Arc::new(pdb_with_played_tracks_copied(
                    parsed,
                    conn,
                    &unshared_played.edb,
                )))
            }
            _ => parsed_pdb.clone(),
        };
        let app_master_db_id = self.app_master_db_id();
        // A database-only job has no analysis files: the BPM is the newest
        // row's, as the database-only check compares it.
        let bpm_key_mismatches = detect_bpm_key(
            &usb_root,
            parsed_pdb.as_deref(),
            edb_conn.as_ref(),
            !db_only,
            app_master_db_id,
            &mut p,
        );
        note_stage("BPM/key check with analysis files");
        let analysis_ownership = if db_only {
            AnalysisOwnership::default()
        } else {
            detect_shared_analysis(
                &usb_root,
                pdb_after_sync.as_deref(),
                app_master_db_id,
                &mut p,
            )
        };
        note_stage("analysis ownership check");
        // App-written beat grids in the pre-0.3.7 format: one of the things
        // `update_app_analysis_files` updates.
        let outdated_grids: Vec<std::path::PathBuf> = if db_only {
            Vec::new()
        } else {
            pdb_after_sync
                .as_ref()
                .map(|parsed| match staged_pdb_path.as_deref() {
                    // Cached per staged PDB: only while no copied track is added.
                    Some(path) if unshared_played.edb.is_empty() => {
                        self.outdated_beat_grids(&usb_root, path, parsed)
                    }
                    _ => std::sync::Arc::new(
                        crate::service::diagnostics::detect_outdated_beat_grids(&usb_root, parsed),
                    ),
                })
                .as_deref()
                .and_then(|found| found.as_deref())
                .unwrap_or_default()
                .iter()
                .map(|grid| grid.dat.clone())
                .collect()
        };
        note_stage("beat grid check");
        let (mp3_missing_seek, missing_seek_data) = if db_only {
            (Vec::new(), Vec::new())
        } else {
            self.detect_seek_data(&usb_root, pdb_after_sync.as_deref(), &mut p)
        };
        note_stage("seek data check");
        let app_bundle_updates = if db_only {
            Vec::new()
        } else {
            self.detect_app_bundles(
                &usb_root,
                pdb_after_sync.as_deref(),
                app_master_db_id,
                &AppBundleFindings {
                    ownership: &analysis_ownership,
                    outdated_grids: &outdated_grids,
                    mp3_missing_seek: &mp3_missing_seek,
                },
                &mut p,
            )
        };
        note_stage("app analysis files check");
        let pages = self.detect_pdb_pages(
            &usb_root,
            staged_pdb_path.as_deref(),
            parsed_pdb.as_deref(),
            edb_conn.as_ref(),
            &mut p,
        );
        note_stage("PDB checks");
        let audio = if db_only {
            AudioFindings::default()
        } else {
            detect_audio(&usb_root, parsed_pdb.as_deref(), edb_conn.as_ref(), &mut p)
        };
        let (history_sync, unshared_played_tracks) =
            detect_history_sync(both_databases, unshared_played.len(), &mut p);
        let parity = detect_strict_parity(
            &usb_root,
            &check,
            &check_findings,
            edb_conn.is_some(),
            &mut p,
        );
        // Needs both databases: with one missing, strict parity rebuilds it
        // from the other instead.
        let stray_tracks = both_databases
            .filter(|_| parity.missing_database.is_none())
            .map(|(parsed, conn)| detect_stray_tracks(parsed, conn))
            .transpose()?
            .unwrap_or_default();
        propose_stray_tracks(&stray_tracks, &mut p);
        note_stage("stray tracks");

        let found = DetectedRepairs {
            unindexed_playlist: unindexed_playlist_default_name(),
            empty_analysis_paths,
            parsed_pdb,
            bpm_key_mismatches,
            bpm_from_analysis: !db_only,
            stray_tracks,
            app_master_db_id,
            app_bundle_updates: app_bundle_updates.len(),
            missing_seek_data,
            pdb_damaged_headers: pages.damaged_headers,
            pdb_inconsistent_footers: pages.inconsistent_footers,
            pdb_ec_conflicts: pages.ec_conflicts,
            pdb_truncated_chains: pages.truncated_chains,
            pdb_torn_growth: pages.torn_growth,
            pdb_t19_template_state: pages.t19_template_state,
            pdb_empty_duplicate_playlists: pages.empty_duplicate_playlists,
            pdb_track_row_repair: pages.track_row_repair,
            pdb_misaligned: pages.misaligned,
            pdb_header_compatibility_repair: pages.header_compatibility_repair,
            missing_audio_paths: audio.missing_audio_paths,
            unindexed_audio_files: audio.unindexed_audio_files,
            duplicate_audio_copies: audio.duplicate_audio_copies,
            moved_audio_relinks: audio.moved_audio_relinks,
            damaged_tracks: audio.damaged_tracks,
            track_rebuilds: audio.track_rebuilds,
            playlist_name_sources: pages.playlist_name_sources,
            playlist_tree_repairs: pages.playlist_tree_repairs,
            history_sync,
            unshared_played_tracks,
            strict_upgrade_targets: parity.targets,
            folders_missing: parity.folders_missing,
            missing_database: parity.missing_database,
        };
        let Proposals {
            mut detected_issues,
            fixes: proposed_fixes,
            mut unsupported,
            warnings,
            file_writes: estimated_file_writes,
            file_deletes: estimated_file_deletes,
        } = p;
        detected_issues.sort();
        detected_issues.dedup();
        {
            let mut seen = HashSet::<String>::new();
            unsupported.retain(|item| seen.insert(format!("{}|{}", item.issue, item.reason)));
        }
        let mut findings = check_findings;
        findings.merge(detected_findings(&found, &proposed_fixes, &unsupported));
        Ok(Detection {
            check,
            findings,
            found,
            proposed_fixes,
            unsupported_items: unsupported,
            detected_issues,
            warnings,
            estimated_file_writes,
            estimated_file_deletes,
        })
    }

    /// This app's export id: the owner of a bundle it shares with another
    /// track (`scan_analysis_ownership`).
    fn app_master_db_id(&self) -> Option<u32> {
        self.db
            .connect()
            .ok()
            .and_then(|conn| {
                Self::ensure_local_u32_setting(&conn, SETTING_EXPORT_MASTER_DB_ID, "master-db-id")
                    .ok()
            })
            .and_then(|id| u32::try_from(id).ok())
    }

    /// Seek data the analysis files lack, MP3s (for the app-analysis fix)
    /// and the other formats (each its own fix). Only the analysis files are
    /// read here: the fix is offered for every bundle without seek data, and
    /// the audio is parsed once, by the apply. A file the apply had to skip
    /// is remembered (`SeekSkipMemory`) and listed as unsupported instead of
    /// offered again.
    fn detect_seek_data(
        &self,
        usb_root: &Path,
        parsed: Option<&ParsedPdb>,
        p: &mut Proposals,
    ) -> (
        Vec<MissingSeekData>,
        Vec<(SeekFormat, Vec<MissingSeekData>)>,
    ) {
        let seek_skips = SeekSkipMemory::open(&self.db.data_dir(), usb_root);
        let missing_seek_data: Vec<(SeekFormat, Vec<MissingSeekData>)> =
            [SeekFormat::Mp3, SeekFormat::Flac]
                .into_iter()
                .map(|format| {
                    let missing = parsed
                        .map(|parsed| detect_missing_seek_data(usb_root, parsed, format))
                        .unwrap_or_default();
                    let (fixable, unfixable) =
                        partition_remembered_seek_skips(missing, &seek_skips);
                    // The FLAC fix is bookkeeping: a file it can't index is
                    // no finding either (the apply logged it when it skipped).
                    if !unfixable.is_empty() && !is_bookkeeping_fix(format.fix_id()) {
                        p.unsupported(
                            tr::repair_unsupported_seek_data(unfixable.len(), format.name()),
                            tr::repair_unsupported_seek_data_reason(),
                        );
                        for (target, skip) in &unfixable {
                            let (name, reason, path) =
                                (format.name(), skip.describe(), &target.track_path);
                            let line = if skip.asks_for_report() {
                                tr::repair_warning_seek_data_unfixable_report(name, reason, path)
                            } else {
                                tr::repair_warning_seek_data_unfixable_replace(name, reason, path)
                            };
                            p.warn("usb.diagnostics.seek-data-unfixable", &line);
                        }
                    }
                    (format, fixable)
                })
                .collect();
        // The MP3 seek index is added by `update_app_analysis_files`; the
        // FLAC one (inexact for long tracks) stays a fix of its own, run as
        // bookkeeping: no player is known to need it.
        let (mp3_missing_seek, missing_seek_data): (Vec<_>, Vec<_>) = missing_seek_data
            .into_iter()
            .partition(|(format, _)| *format == SeekFormat::Mp3);
        let mp3_missing_seek = mp3_missing_seek
            .into_iter()
            .flat_map(|(_, missing)| missing)
            .collect::<Vec<_>>();
        for (format, missing) in &missing_seek_data {
            if missing.is_empty() {
                continue;
            }
            // Bookkeeping: proposed so every repair runs it, never an issue.
            p.fix(RepairFixProposal {
                estimated_writes: missing.len(),
                work_items: missing.len(),
                ..fix_proposal(
                    format.fix_id(),
                    format.title_text(),
                    tr::repair_fix_flac_seek_description(),
                )
            });
        }
        (mp3_missing_seek, missing_seek_data)
    }

    /// Bundles this app wrote that are out of date, each with everything it
    /// needs (`update_app_analysis_files`).
    fn detect_app_bundles(
        &self,
        usb_root: &Path,
        parsed: Option<&ParsedPdb>,
        app_master_db_id: Option<u32>,
        findings: &AppBundleFindings<'_>,
        p: &mut Proposals,
    ) -> Vec<AppBundleUpdate> {
        let updates = match parsed {
            Some(parsed) => self
                .detect_app_bundle_updates(usb_root, parsed, app_master_db_id, findings)
                .unwrap_or_else(|err| {
                    p.warn(
                        "usb.diagnostics.app-analysis-unreadable",
                        &tr::repair_warning_app_analysis_check_failed(err),
                    );
                    Vec::new()
                }),
            None => Vec::new(),
        };
        if !updates.is_empty() {
            let count = updates.len();
            p.issue(tr::repair_issue_app_analysis(count));
            p.fix(RepairFixProposal {
                estimated_writes: count * 3,
                work_items: count,
                link: Some("event-log".to_string()),
                ..fix_proposal(
                    UPDATE_APP_ANALYSIS_FIX_ID,
                    tr::repair_fix_app_analysis(),
                    tr::repair_fix_app_analysis_description(count),
                )
            });
            for update in &updates {
                let line = |r: fn(&Text) -> String| {
                    r(&tr::repair_warning_app_analysis(
                        &update.track_path,
                        update.reasons(r),
                    ))
                };
                p.warnings.push(logging::log_rendered(
                    Level::Warn,
                    "usb-diagnostics",
                    "usb.diagnostics.app-analysis",
                    line(Text::render),
                    &line(Text::render_english),
                ));
            }
        }
        updates
    }

    /// The PDB's page and row damage, all read from the same staged bytes,
    /// and the playlist tree repair's name sources.
    fn detect_pdb_pages(
        &self,
        usb_root: &Path,
        staged_pdb_path: Option<&Path>,
        parsed: Option<&ParsedPdb>,
        edb_conn: Option<&rusqlite::Connection>,
        p: &mut Proposals,
    ) -> PdbPageFindings {
        let bytes = staged_pdb_path
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let damaged_headers = detect_pdb_damaged_page_headers(&bytes);
        let stale_sentinel_btree_pages = detect_pdb_stale_sentinel_btree(&bytes);
        let inconsistent_footers = detect_pdb_inconsistent_page_footers(&bytes);
        let ec_conflicts = detect_pdb_ec_data_page_conflicts(&bytes);
        let truncated_chains = detect_pdb_truncated_table_chains(&bytes);
        let torn_growth = detect_pdb_torn_growth_pages(&bytes);
        let t19_template_state = detect_pdb_t19_template_state(
            &bytes,
            parsed.map_or(0, |p| p.tracks.len()),
            crate::service::export_helpers::edb_t19_property(usb_root).as_ref(),
        );
        let playlist_name_sources = PlaylistNameSources::read(
            usb_root,
            edb_conn,
            self.playlist_names_exported_to(usb_root),
        );
        let playlist_tree_repairs = detect_damaged_playlist_tree(&bytes, &playlist_name_sources);
        // On the tree as the playlist repair leaves it, which runs first: a
        // repaired name can make an empty playlist a duplicate.
        let empty_duplicate_playlists = parsed
            .map(|parsed| {
                if playlist_tree_repairs.is_empty() {
                    detect_pdb_empty_duplicate_playlists(parsed)
                } else {
                    empty_duplicate_playlists_in(
                        &repaired_playlist_tree(&bytes, &playlist_tree_repairs),
                        &parsed.playlist_entries,
                    )
                }
            })
            .unwrap_or_default();
        let track_row_repair = edb_conn
            .and_then(|conn| read_edb_content_fields(conn).ok())
            .map(|rows| detect_pdb_track_row_repair(&bytes, &rows))
            .unwrap_or_default();
        let misaligned = MisalignedRows::of(&detect_pdb_string_misalignment(&bytes));
        let header_compatibility_repair = detect_pdb_header_compatibility_repair(&bytes);
        // rekordbox transaction bookkeeping (no symptom line of its own): no
        // detected issue and no write of its own -- it rides along with the
        // PDB write of whatever repair runs.
        if !stale_sentinel_btree_pages.is_empty() {
            p.fix(fix_proposal(
                PDB_STALE_SENTINEL_BTREE_FIX_ID,
                tr::repair_fix_stale_btree(),
                format!(
                    "Reset the B-tree index area in {} to the empty state \
                     (num_entries=0, first_empty=0x1FFF), as fresh exports write it.",
                    counted(
                        stale_sentinel_btree_pages.len(),
                        "sentinel page",
                        "sentinel pages"
                    )
                ),
            ));
        }
        if !inconsistent_footers.is_empty() {
            p.pdb_fix(
                tr::repair_issue_inconsistent_footers(inconsistent_footers.len()),
                fix_proposal(
                    PDB_INCONSISTENT_FOOTERS_FIX_ID,
                    tr::repair_fix_footer_transaction(),
                    tr::repair_fix_footer_transaction_description(inconsistent_footers.len()),
                ),
            );
        }
        if !damaged_headers.is_empty() {
            p.pdb_fix(
                tr::repair_issue_damaged_page_headers(damaged_headers.len()),
                fix_proposal(
                    PDB_DAMAGED_PAGE_HEADERS_FIX_ID,
                    tr::repair_fix_page_headers(),
                    tr::repair_fix_page_headers_description(damaged_headers.len()),
                ),
            );
        }
        if !ec_conflicts.is_empty() {
            p.pdb_fix(
                tr::repair_issue_ec_conflict(ec_conflicts.len()),
                fix_proposal(
                    PDB_EC_CONFLICT_FIX_ID,
                    tr::repair_fix_ec_conflict(),
                    tr::repair_fix_ec_conflict_description(ec_conflicts.len()),
                ),
            );
        }
        if !playlist_tree_repairs.is_empty() {
            p.pdb_fix(
                tr::repair_issue_damaged_playlists(playlist_tree_repairs.len()),
                RepairFixProposal {
                    estimated_deletes: playlist_tree_repairs.half_written.len(),
                    link: Some("event-log".to_string()),
                    ..fix_proposal(
                        DAMAGED_PLAYLISTS_FIX_ID,
                        tr::repair_fix_damaged_playlists(),
                        tr::repair_fix_damaged_playlists_description(playlist_tree_repairs.len()),
                    )
                },
            );
            for (_, _, name) in &playlist_tree_repairs.half_written {
                p.warn(
                    "usb.diagnostics.half-written-playlist",
                    &tr::repair_warning_half_written_playlist(name),
                );
            }
            for rename in playlist_tree_repairs.renames.iter().filter(|r| !r.restored) {
                p.warn(
                    "usb.diagnostics.damaged-playlist-name",
                    &tr::repair_warning_damaged_playlist_name(&rename.new),
                );
            }
        }
        for (id, names) in &playlist_tree_repairs.undecided {
            p.warn(
                "usb.diagnostics.playlist-id-shared",
                &tr::repair_warning_playlist_id_shared(*id, names.join(", ")),
            );
        }
        if !empty_duplicate_playlists.is_empty() {
            p.pdb_fix(
                tr::repair_issue_empty_duplicate_playlists(empty_duplicate_playlists.len()),
                RepairFixProposal {
                    estimated_deletes: empty_duplicate_playlists.len(),
                    link: Some("event-log".to_string()),
                    ..fix_proposal(
                        PDB_EMPTY_DUPLICATE_PLAYLISTS_FIX_ID,
                        tr::repair_fix_empty_duplicate_playlists(),
                        tr::repair_fix_empty_duplicate_playlists_description(
                            empty_duplicate_playlists.len(),
                        ),
                    )
                },
            );
            for playlist in &empty_duplicate_playlists {
                p.warn(
                    "usb.diagnostics.empty-duplicate-playlist",
                    &tr::repair_warning_empty_duplicate_playlist(&playlist.name),
                );
            }
        }
        if !track_row_repair.is_empty() {
            p.pdb_fix(
                tr::repair_issue_pdb_track_rows(track_row_repair.affected_tracks),
                fix_proposal(
                    PDB_TRACK_ROWS_FIX_ID,
                    tr::repair_fix_pdb_track_rows(),
                    tr::repair_fix_pdb_track_rows_description(track_row_repair.affected_tracks),
                ),
            );
        }
        if !truncated_chains.is_empty() {
            p.pdb_fix(
                tr::repair_issue_truncated_tables(truncated_chains.len()),
                fix_proposal(
                    PDB_TRUNCATED_TABLE_CHAIN_FIX_ID,
                    tr::repair_fix_truncated(),
                    tr::repair_fix_truncated_description(truncated_chains.len()),
                ),
            );
        }
        if !torn_growth.is_empty() {
            let tail = torn_growth.truncate_to_pages.is_some();
            let pages = torn_growth.garbage_ec_pages.len();
            p.pdb_fix(
                if tail {
                    tr::repair_issue_torn_growth_tail(pages)
                } else {
                    tr::repair_issue_torn_growth(pages)
                },
                fix_proposal(
                    PDB_TORN_GROWTH_PAGES_FIX_ID,
                    tr::repair_fix_torn_growth(),
                    if tail {
                        tr::repair_fix_torn_growth_description_tail(pages)
                    } else {
                        tr::repair_fix_torn_growth_description(pages)
                    },
                ),
            );
        }
        if t19_template_state {
            p.pdb_fix(
                tr::repair_issue_t19(),
                fix_proposal(
                    PDB_T19_TEMPLATE_STATE_FIX_ID,
                    tr::repair_fix_t19(),
                    tr::repair_fix_t19_description(),
                ),
            );
        }
        if !misaligned.tracks.is_empty() {
            p.issue(tr::repair_issue_misaligned_tracks(misaligned.tracks.len()));
        }
        if !misaligned.albums.is_empty() {
            p.issue(tr::repair_issue_misaligned_albums(misaligned.albums.len()));
        }
        let misaligned_rows = misaligned.tracks.len() + misaligned.albums.len();
        if misaligned_rows > 0 {
            p.file_writes += 1;
            p.fix(fix_proposal(
                PDB_STRING_ALIGNMENT_FIX_ID,
                tr::repair_fix_string_alignment(),
                tr::repair_fix_string_alignment_description(misaligned_rows),
            ));
        }
        if !misaligned.artists.is_empty() {
            p.pdb_fix(
                tr::repair_issue_artist_layout(misaligned.artists.len()),
                fix_proposal(
                    PDB_ARTIST_NAME_LAYOUT_FIX_ID,
                    tr::repair_fix_artist_layout(),
                    tr::repair_fix_artist_layout_description(misaligned.artists.len()),
                ),
            );
        }
        if let Some(repair) = header_compatibility_repair.as_ref() {
            if !is_known_pdb_header_compatibility_value(repair.current_value) {
                p.issue(tr::repair_issue_header(repair.current_value));
                p.file_writes += 1;
            }
            p.fix(fix_proposal(
                PDB_HEADER_COMPATIBILITY_FIX_ID,
                tr::repair_fix_header(),
                tr::repair_fix_header_description(repair.current_value, repair.target_value),
            ));
        }
        PdbPageFindings {
            damaged_headers,
            inconsistent_footers,
            ec_conflicts,
            truncated_chains,
            torn_growth,
            t19_template_state,
            empty_duplicate_playlists,
            track_row_repair,
            misaligned,
            header_compatibility_repair,
            playlist_name_sources,
            playlist_tree_repairs,
        }
    }

    /// Applies every fix, in apply order, to what the detect phase found, in
    /// `session`, which it commits.
    fn apply_fixes(
        &self,
        mut session: staging::UsbWriteSession<'_>,
        found: DetectedRepairs,
        warnings: &mut Vec<WarningEntry>,
        estimated_file_writes: &mut usize,
        progress: &mut ApplyProgress<'_>,
    ) -> FixOutcomes {
        let mut outcomes = FixOutcomes::default();
        let usb_root = session.usb_root().to_path_buf();

        progress.open();
        let pdb = match session
            .will_write(staging::DbKind::Pdb)
            .and_then(|()| StagedPdb::load(&usb_root))
        {
            Ok(pdb) => pdb,
            Err(err) => {
                outcomes.outcomes.push(Outcome::ReadFailed(err.into_arg()));
                return outcomes;
            }
        };
        let mut apply = Apply {
            service: self,
            usb_root,
            session,
            pdb,
            outcomes,
            progress,
            warnings,
            added_playlist: None,
        };
        // The fixes run in the order below (docs/DIAGNOSTICS_REPAIRS.md,
        // "Repair Flow"): the damage repairs first, page structure before
        // anything reads rows, then damaged track and playlist rows and empty
        // duplicate playlists; every other fix after them.
        apply.damage_repairs(&found, estimated_file_writes);
        apply.strict_parity(&found);
        apply.page_repairs(&found);
        apply.audio_fixes(&found);
        apply.analysis_fixes(&found);
        apply.save()
    }
}

/// The repair's apply phase: what every fix works on.
struct Apply<'a, 's, 'p> {
    service: &'a BackendService,
    usb_root: std::path::PathBuf,
    session: staging::UsbWriteSession<'s>,
    pdb: StagedPdb,
    outcomes: FixOutcomes,
    progress: &'a mut ApplyProgress<'p>,
    warnings: &'a mut Vec<WarningEntry>,
    /// The playlist `add_unindexed_audio_playlist` wrote, to stamp on the
    /// stick once the databases are saved.
    added_playlist: Option<ExportedPlaylistStamp>,
}

impl Apply<'_, '_, '_> {
    /// The repairs of damaged pages and rows, which run before strict
    /// parity, and the empty analysis files and t19 the same way.
    fn damage_repairs(&mut self, found: &DetectedRepairs, estimated_file_writes: &mut usize) {
        let usb_root = self.usb_root.as_path();
        let service = self.service;
        // Unlike the other structural repairs (which are safe to run after
        // strict parity, since write_pdb's own additive writes establish
        // correct page structure), a truncated table chain must be fixed
        // *before* strict parity: write_pdb's additive track-append path
        // hard-fails on a table whose declared last page doesn't physically
        // exist, so every strict-parity mutation that needs a new/changed
        // track row would otherwise fail (or only succeed once enough other
        // playlists happen to have organically grown the chain past it).
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_truncated(),
            !found.pdb_truncated_chains.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| {
                        apply_pdb_truncated_table_chain_repair(bytes, &found.pdb_truncated_chains)
                    })
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_fixed_tables(n))))
            },
        );

        // Also unlike the other structural repairs, torn-growth-pages must be
        // fixed *before* strict parity, for a different reason: its
        // `truncate_to_pages` boundary was computed once, up front, against
        // the pre-repair file. Strict parity's additive writer legitimately
        // grows the file past that boundary while merging playlists/tracks
        // (`append_rows_to_chain_in_place`); if this repair ran afterward
        // using the now-stale boundary, it would truncate the file back down
        // and silently drop everything strict parity had just written.
        // The truncated-table-chain repair above doesn't grow the PDB file,
        // so running this immediately after it (and before anything that
        // appends rows) keeps the boundary accurate.
        let torn_growth = &found.pdb_torn_growth;
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_torn_growth(),
            !torn_growth.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| apply_pdb_torn_growth_pages_repair(bytes, torn_growth))
                    .map(|n| {
                        Detail::format(|r| {
                            if torn_growth.truncate_to_pages.is_some() {
                                r(&tr::repair_detail_zeroed_pages_truncated(n))
                            } else {
                                r(&tr::repair_detail_zeroed_pages(n))
                            }
                        })
                    })
            },
        );

        // Before strict parity too: the additive writer and the parser read
        // the live-row count, and a page rekordbox left half-written must be
        // whole before anything appends to it. Grows nothing, so the
        // torn-growth boundary above stays valid.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_page_headers(),
            !found.pdb_damaged_headers.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| {
                        apply_pdb_damaged_page_header_repair(bytes, &found.pdb_damaged_headers)
                    })
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_patched_pages(n))))
            },
        );

        // Before strict parity: a damaged row's entries must sit on its twin
        // before parity compares the two databases' playlists.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_damaged_tracks(),
            !found.damaged_tracks.is_empty(),
            |_| {
                self.pdb
                    .on_file(|| {
                        service.apply_fix_merge_nul_damaged_tracks(
                            usb_root,
                            &found.damaged_tracks,
                            self.session.edb_conn(),
                        )
                    })
                    .map(|m| {
                        Detail::format(|r| {
                            r(&tr::repair_detail_damaged_track_merged(
                                m.edb_moved,
                                m.edb_dropped,
                                m.edb_deleted,
                                m.pdb_moved,
                                m.pdb_dropped,
                                m.pdb_deleted,
                            ))
                        })
                    })
            },
        );

        // After the merge, which takes the rows that have a twin; before
        // strict parity, which then compares, and for a missing database
        // copies, the rebuilt rows. Appends relocated rows, so after the
        // torn-growth truncation.
        let track_rebuilds = &found.track_rebuilds;
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_rebuild_damaged_tracks(),
            !track_rebuilds.is_empty(),
            |_| {
                let mut edb_rows = 0;
                let mut edb_removed = 0;
                if !track_rebuilds.edb.is_empty() || !track_rebuilds.edb_removed.is_empty() {
                    let Some(mut handle) = EdbRw::shared_or_open(self.session.edb_conn(), usb_root)
                    else {
                        return Err(BackendError::Internal(
                            "the eDB could not be opened".to_string(),
                        ));
                    };
                    let tx = handle.conn().transaction()?;
                    edb_rows = apply_edb_track_rebuilds(&tx, &track_rebuilds.edb)?;
                    edb_removed = apply_edb_track_removals(&tx, &track_rebuilds.edb_removed)?;
                    tx.commit()?;
                }
                let pdb_rows = if track_rebuilds.pdb.is_empty() {
                    0
                } else {
                    self.pdb
                        .patch(|bytes| apply_pdb_track_rebuilds(bytes, &track_rebuilds.pdb))?
                };
                let pdb_removed = if track_rebuilds.pdb_removed.is_empty() {
                    0
                } else {
                    let ids: HashSet<u32> =
                        track_rebuilds.pdb_removed.iter().map(|r| r.id).collect();
                    self.pdb.on_file(|| {
                        let t19 = crate::service::export_helpers::edb_t19_property(usb_root);
                        Ok(remove_tracks_from_pdb(usb_root, &ids, t19.as_ref())?.track_rows)
                    })?
                };
                Ok(Detail::format(|r| {
                    r(&tr::repair_detail_damaged_track_rebuilt(
                        pdb_rows,
                        pdb_removed,
                        edb_rows,
                        edb_removed,
                    ))
                }))
            },
        );

        // Before strict parity, which refuses to write while a playlist row
        // changed under it, and before the empty duplicates, which compare
        // names. Detected again on the PDB the fixes above left.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_damaged_playlists(),
            !found.playlist_tree_repairs.is_empty(),
            |_| {
                let rows = self.pdb.patch(|bytes| {
                    let repairs = detect_damaged_playlist_tree(bytes, &found.playlist_name_sources);
                    apply_damaged_playlist_tree(bytes, &repairs)
                })?;
                Ok(Detail::format(|r| {
                    r(&tr::repair_detail_playlist_rows(rows))
                }))
            },
        );

        // Before strict parity, which matches playlists by name: an empty
        // copy left in place would stand in for the real playlist and the
        // merge would never settle. The eDB drops the same copy if it has it.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_empty_duplicate_playlists(),
            !found.pdb_empty_duplicate_playlists.is_empty(),
            |_| {
                let removed = self
                    .pdb
                    .patch(|bytes| apply_pdb_empty_duplicate_playlists_repair(bytes))?;
                if let Some(conn) = self.session.edb_conn() {
                    remove_edb_empty_duplicate_playlists(conn, &removed)?;
                }
                Ok(Detail::Text(
                    tr::repair_outcome_detail_empty_duplicate_playlists(removed.len()),
                ))
            },
        );

        self.outcomes.run(
            self.progress,
            tr::repair_fix_empty_analysis(),
            !found.empty_analysis_paths.is_empty(),
            |_| {
                let (fixed, skipped, failed, write_count) = self.pdb.on_file(|| {
                    service.apply_fix_empty_analysis_files(
                        usb_root,
                        &found.empty_analysis_paths,
                        self.session.edb_conn(),
                        found.parsed_pdb.as_deref(),
                        self.warnings,
                    )
                })?;
                *estimated_file_writes = (*estimated_file_writes).max(write_count);
                Ok(if failed > 0 {
                    FixResult::PartlyFailed(Detail::Text(
                        tr::repair_outcome_detail_fixed_skipped_failed(fixed, skipped, failed),
                    ))
                } else {
                    FixResult::applied_if(
                        fixed > 0,
                        Detail::Text(tr::repair_outcome_detail_fixed_skipped(fixed, skipped)),
                    )
                })
            },
        );

        // Before strict parity, so its additive write already finds t19
        // counting the tracks and leaves it alone (parity's own additive
        // writes keep it in sync if they add tracks). Grows nothing, so the torn-growth
        // boundary above stays valid.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_t19(),
            found.pdb_t19_template_state,
            |_| {
                let property = crate::service::export_helpers::edb_t19_property(usb_root);
                self.pdb
                    .patch(|bytes| apply_pdb_t19_template_state_repair(bytes, property.as_ref()))
                    .map(|activated| {
                        Detail::format(|r| {
                            r(&if activated {
                                tr::repair_detail_t19_rewritten()
                            } else {
                                tr::repair_detail_t19_already()
                            })
                        })
                    })
            },
        );

        // Last before strict parity: the mirror write resolves tracks by id
        // on the live t00 chain. Collapse duplicate path rows, give each
        // track a unique id, and move canonical rows left on orphaned pages
        // onto the chain so the writer can find and update them.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_pdb_track_rows(),
            !found.pdb_track_row_repair.is_empty(),
            |_| {
                let edb_rows = match self.session.edb_conn() {
                    Some(conn) => read_edb_content_fields(conn)?,
                    None => HashMap::new(),
                };
                let mut repair = self.pdb.patch(|bytes| {
                    let (normalized, repair) = apply_pdb_track_row_repair(bytes, &edb_rows)?;
                    *bytes = normalized;
                    Ok(repair)
                })?;
                repair.normalized_edb_dates =
                    normalize_edb_release_dates(usb_root, self.session.edb_conn())?;
                if repair.affected_tracks == 0 {
                    repair.affected_tracks = repair.normalized_edb_dates;
                }
                Ok(Detail::Text(tr::repair_outcome_detail_pdb_track_rows(
                    repair.affected_tracks,
                )))
            },
        );
    }

    /// Strict parity runs after the two structural prerequisites above so
    /// that write_pdb establishes correct page structure before the
    /// remaining structural repairs (especially stale B-tree) run over the
    /// final result in one clean pass.
    fn strict_parity(&mut self, found: &DetectedRepairs) {
        let usb_root = self.usb_root.as_path();
        let service = self.service;
        self.outcomes.run(
            self.progress,
            tr::repair_fix_strict_parity(),
            !found.strict_upgrade_targets.is_empty()
                || found.folders_missing
                || found.missing_database.is_some(),
            |_| {
                let result = self.pdb.on_file(|| {
                    service.apply_strict_parity_upgrade(
                        usb_root,
                        Some(&found.strict_upgrade_targets),
                        &mut self.session,
                    )
                })?;
                Ok(FixResult::applied_if(
                    result.merged_playlists > 0
                        || result.folders_added > 0
                        || result.rebuilt_database.is_some(),
                    Detail::Text(strict_parity_summary(&result)),
                ))
            },
        );
    }

    /// The page and row repairs after strict parity, on the pages as the
    /// fixes before them left them.
    fn page_repairs(&mut self, found: &DetectedRepairs) {
        // The page and row targets the preview found are stale once the
        // fixes above wrote the PDB (strict parity, the audio fixes); find
        // them again on the current bytes. A target the writers already fixed
        // is then simply gone.
        let inconsistent_footers = if found.pdb_inconsistent_footers.is_empty() {
            Vec::new()
        } else {
            detect_pdb_inconsistent_page_footers(&self.pdb.bytes)
        };
        let ec_conflicts = if found.pdb_ec_conflicts.is_empty() {
            Vec::new()
        } else {
            detect_pdb_ec_data_page_conflicts(&self.pdb.bytes)
        };
        let misaligned = if found.pdb_misaligned.is_empty() {
            MisalignedRows::default()
        } else {
            MisalignedRows::of(&detect_pdb_string_misalignment(&self.pdb.bytes))
        };
        // After every other PDB write, so it sees the pages as they end up.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_footer_transaction(),
            !inconsistent_footers.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| {
                        apply_pdb_inconsistent_page_footer_repair(bytes, &inconsistent_footers)
                    })
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_patched_pages(n))))
            },
        );

        // After the page fixes above, which can change which pages count as
        // active for the sentinel's B-tree.
        let stale_sentinel_btree_pages = detect_pdb_stale_sentinel_btree(&self.pdb.bytes);
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_stale_btree(),
            !stale_sentinel_btree_pages.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| {
                        apply_pdb_stale_sentinel_btree_repair(bytes, &stale_sentinel_btree_pages)
                    })
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_reset_sentinels(n))))
            },
        );

        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_ec_conflict(),
            !ec_conflicts.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| apply_pdb_ec_data_page_conflict_repair(bytes, &ec_conflicts))
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_fixed_tables(n))))
            },
        );

        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_string_alignment(),
            !misaligned.tracks.is_empty() || !misaligned.albums.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| {
                        apply_pdb_string_alignment_repair(
                            bytes,
                            &misaligned.tracks,
                            &misaligned.albums,
                        )
                    })
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_fixed_rows(n))))
            },
        );

        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_artist_layout(),
            !misaligned.artists.is_empty(),
            |_| {
                self.pdb
                    .patch(|bytes| apply_pdb_artist_name_layout_repair(bytes, &misaligned.artists))
                    .map(|n| Detail::format(|r| r(&tr::repair_detail_fixed_rows(n))))
            },
        );

        if let Some(repair) = found.pdb_header_compatibility_repair.as_ref() {
            self.outcomes
                .run(self.progress, tr::repair_fix_header(), true, |_| {
                    let wrote = self
                        .pdb
                        .patch(|bytes| apply_pdb_header_compatibility_repair(bytes, repair))?;
                    Ok(FixResult::applied_if(
                        wrote,
                        Detail::format(|r| {
                            r(&tr::repair_detail_header(
                                repair.current_value,
                                repair.target_value,
                            ))
                        }),
                    ))
                });
        }
    }

    /// The fixes of the stick's audio files and what lists them: relinked,
    /// newly indexed, duplicate and missing files, then the play history.
    fn audio_fixes(&mut self, found: &DetectedRepairs) {
        let usb_root = self.usb_root.as_path();
        let service = self.service;
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_relink(),
            !found.moved_audio_relinks.is_empty(),
            |_| {
                self.pdb
                    .on_file(|| {
                        service.apply_fix_relink_moved_audio(
                            usb_root,
                            &found.moved_audio_relinks,
                            self.session.edb_conn(),
                            self.warnings,
                        )
                    })
                    .map(|relinked| Detail::Text(tr::repair_outcome_detail_relinked(relinked)))
            },
        );

        let playlist = found.unindexed_playlist.as_str();
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_unindexed(),
            !found.unindexed_audio_files.is_empty(),
            |_| {
                self.pdb
                    .on_file(|| {
                        service.apply_fix_add_unindexed_audio_playlist(
                            usb_root,
                            playlist,
                            &found.unindexed_audio_files,
                            &mut self.session,
                            self.warnings,
                        )
                    })
                    .map(|(added, analysed, without_analysis)| {
                        self.added_playlist = (added > 0).then(|| ExportedPlaylistStamp {
                            folders: Vec::new(),
                            name: playlist.to_string(),
                            exported_at: chrono::Local::now().to_rfc3339(),
                            tracks: added,
                        });
                        Detail::composed(|r| {
                            let detail = r(&tr::repair_outcome_detail_unindexed(added, playlist));
                            let mut notes = Vec::new();
                            if analysed > 0 {
                                notes.push(r(&tr::repair_outcome_detail_unindexed_analysed(
                                    analysed,
                                )));
                            }
                            if without_analysis > 0 {
                                notes.push(r(
                                    &tr::repair_outcome_detail_unindexed_without_analysis(
                                        without_analysis,
                                    ),
                                ));
                            }
                            if notes.is_empty() {
                                detail
                            } else {
                                r(&tr::repair_outcome_detail_unindexed_notes(
                                    detail,
                                    notes.join(", "),
                                ))
                            }
                        })
                    })
            },
        );

        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_duplicate_copies(),
            !found.duplicate_audio_copies.is_empty(),
            |_| {
                apply_remove_duplicate_audio_copies(
                    usb_root,
                    &found.duplicate_audio_copies,
                    self.warnings,
                )
                .map(|deleted| Detail::Text(tr::repair_outcome_detail_duplicate_copies(deleted)))
            },
        );

        self.outcomes.run(
            self.progress,
            tr::repair_fix_missing_audio(),
            !found.missing_audio_paths.is_empty(),
            |_| {
                let (removed_db_content, removed_db_playlist_links, removed_pdb) =
                    self.pdb.on_file(|| {
                        service.apply_fix_remove_missing_audio_references(
                            usb_root,
                            &found.missing_audio_paths,
                            self.session.edb_conn(),
                            self.warnings,
                        )
                    })?;
                Ok(FixResult::applied_if(
                    removed_db_content > 0
                        || removed_db_playlist_links > 0
                        || removed_pdb != PdbTrackRemoval::default(),
                    Detail::format(|r| {
                        r(&tr::repair_detail_removed_missing_audio(
                            removed_db_content,
                            removed_db_playlist_links,
                            removed_pdb.playlist_entries,
                            removed_pdb.track_rows,
                        ))
                    }),
                ))
            },
        );

        // Planned again on the databases as the earlier fixes in this pass
        // left them: they may have merged or removed tracks. Before the
        // analysis fixes, which then find the played tracks it copies to the
        // PDB like its own (as the preview did).
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_history_sync(),
            found.unshared_played_tracks > 0
                || !found.history_sync.pdb.is_empty()
                || !found.history_sync.edb.is_empty(),
            |_| {
                self.pdb
                    .on_file(|| sync_play_history_in_session(usb_root, &mut self.session))
                    .map(|written| {
                        Detail::format(|r| {
                            r(&tr::repair_detail_history_sync(
                                written.tracks,
                                written.sessions,
                            ))
                        })
                    })
            },
        );

        // After strict parity and the history sync, which may give a track
        // a playlist or a history session: detected again on the databases
        // as they leave them.
        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_stray_tracks(),
            !found.stray_tracks.is_empty(),
            |_| {
                self.pdb
                    .on_file(|| apply_stray_tracks_repair(usb_root, self.session.edb_conn()))
                    .map(|(pdb_removed, edb_removed)| {
                        Detail::Text(tr::repair_outcome_detail_stray_tracks(
                            pdb_removed,
                            edb_removed,
                        ))
                    })
            },
        );
    }

    /// The analysis fixes: this app's bundles brought up to date, then the
    /// BPM/key fix (which only aligns a bundle that is one track's own) and
    /// the seek data.
    fn analysis_fixes(&mut self, found: &DetectedRepairs) {
        let usb_root = self.usb_root.as_path();
        let service = self.service;
        let seek_skips = SeekSkipMemory::open(&service.db.data_dir(), usb_root);
        self.outcomes.run(
            self.progress,
            tr::repair_fix_app_analysis(),
            found.app_bundle_updates > 0,
            |progress| {
                let outcome = self.pdb.on_file(|| {
                    service.apply_update_app_analysis_files(
                        usb_root,
                        found.app_master_db_id,
                        self.session.edb_conn(),
                        &seek_skips,
                        self.warnings,
                        &mut |event| progress.seek_event(event),
                    )
                })?;
                let detail = Detail::Text(tr::repair_outcome_detail_app_analysis(
                    outcome.updated,
                    outcome.separated,
                    outcome.skipped,
                    outcome.failed,
                ));
                Ok(if outcome.failed > 0 {
                    FixResult::PartlyFailed(detail)
                } else {
                    FixResult::applied_if(
                        outcome.updated + outcome.separated + outcome.skipped > 0,
                        detail,
                    )
                })
            },
        );

        self.outcomes.record_with_progress(
            self.progress,
            tr::repair_fix_bpm_key(),
            !found.bpm_key_mismatches.is_empty(),
            |progress| {
                self.pdb
                    .on_file(|| {
                        apply_bpm_key_mismatch_repair(
                            usb_root,
                            found.bpm_from_analysis,
                            found.app_master_db_id,
                            self.session.edb_conn(),
                            &mut |done, total| progress.item_done(done, total),
                        )
                    })
                    .map(|(pdb_fixed, edb_fixed)| {
                        Detail::Text(tr::repair_outcome_detail_bpm_key(pdb_fixed, edb_fixed))
                    })
            },
        );

        for (format, missing) in &found.missing_seek_data {
            self.outcomes.record_with_progress(
                self.progress,
                format.title_text(),
                !missing.is_empty(),
                |progress| {
                    self.pdb
                        .on_file(|| {
                            apply_missing_seek_data_repair(
                                usb_root,
                                *format,
                                &seek_skips,
                                self.warnings,
                                &mut |event| progress.seek_event(event),
                            )
                        })
                        .map(|(fixed, skipped)| {
                            Detail::Text(tr::repair_outcome_detail_fixed_skipped(fixed, skipped))
                        })
                },
            );
        }
    }

    /// All fixes above changed only the staged copies (see usb/staging.rs);
    /// saves them to the USB here, both or neither (the session checkpoints
    /// its eDB connection's WAL first).
    fn save(self) -> FixOutcomes {
        let Apply {
            service,
            usb_root,
            session,
            mut pdb,
            mut outcomes,
            progress,
            warnings,
            added_playlist,
        } = self;
        progress.save();
        let saved = pdb.save().and_then(|()| session.commit());
        if let Err(err) = &saved {
            outcomes.not_saved(err);
            warnings.push(logging::log_text(
                Level::Error,
                "usb-repair",
                "usb.repair.write-back-failed",
                &tr::repair_warning_save_failed(err),
            ));
        }

        // After the write-back, so it reads the repaired PDB; when the
        // stick's Engine DJ library setting is on.
        if saved.is_ok() {
            if let Some(playlist) = added_playlist {
                service.stamp_repaired_playlist(&usb_root, playlist);
            }
            warnings.extend(service.refresh_engine_library(&usb_root));
        }

        outcomes
    }
}

/// What the detectors report while they run: the issues, the fixes they
/// propose, what no fix covers, the Event Log lines and the files the fixes
/// write and delete.
#[derive(Default)]
struct Proposals {
    detected_issues: Vec<String>,
    fixes: Vec<RepairFixProposal>,
    unsupported: Vec<RepairUnsupportedItem>,
    warnings: Vec<WarningEntry>,
    file_writes: usize,
    file_deletes: usize,
}

impl Proposals {
    fn issue(&mut self, issue: impl crate::i18n::IntoArg) {
        self.detected_issues.push(crate::i18n::shown(issue));
    }

    fn fix(&mut self, fix: RepairFixProposal) {
        self.fixes.push(fix);
    }

    /// A fix of `issue` that rewrites the PDB: one more file written.
    fn pdb_fix(&mut self, issue: impl crate::i18n::IntoArg, fix: RepairFixProposal) {
        self.issue(issue);
        self.file_writes += 1;
        self.fix(fix);
    }

    /// Something no fix covers; the Event Log lists its items.
    fn unsupported(&mut self, issue: Text, reason: Text) {
        self.unsupported.push(RepairUnsupportedItem {
            issue: issue.render(),
            reason: reason.render(),
            link: Some("event-log".to_string()),
        });
    }

    /// An Event Log warning naming one affected item.
    fn warn(&mut self, code: &str, text: &Text) {
        self.warnings.push(logging::log_text(
            Level::Warn,
            "usb-diagnostics",
            code,
            text,
        ));
    }
}

/// The PDB rows whose strings sit where rekordbox doesn't put them, by
/// table: tracks and albums (one fix), artists (another).
#[derive(Default)]
pub(super) struct MisalignedRows {
    pub(super) tracks: Vec<u32>,
    pub(super) albums: Vec<u32>,
    pub(super) artists: Vec<u32>,
}

impl MisalignedRows {
    fn of(slots: &[MisalignedStringSlot]) -> Self {
        // The distinct row ids of `table_type` among `slots`, sorted.
        let ids = |table_type: u32| {
            let mut ids: Vec<u32> = slots
                .iter()
                .filter(|m| m.table_type == table_type)
                .map(|m| m.id)
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            ids.sort_unstable();
            ids
        };
        Self {
            tracks: ids(0),
            albums: ids(3),
            artists: ids(2),
        }
    }

    fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.albums.is_empty() && self.artists.is_empty()
    }
}

/// What [`BackendService::detect_pdb_pages`] found.
struct PdbPageFindings {
    damaged_headers: Vec<DamagedPageHeader>,
    inconsistent_footers: Vec<InconsistentFooterPage>,
    ec_conflicts: Vec<EcDataPageConflict>,
    truncated_chains: Vec<TruncatedTableChain>,
    torn_growth: PdbTornGrowthReport,
    t19_template_state: bool,
    empty_duplicate_playlists: Vec<EmptyDuplicatePlaylist>,
    track_row_repair: PdbTrackRowRepair,
    misaligned: MisalignedRows,
    header_compatibility_repair: Option<PdbHeaderCompatibilityRepair>,
    playlist_name_sources: PlaylistNameSources,
    playlist_tree_repairs: PlaylistTreeRepairs,
}

/// Empty and malformed files under the analysis folder; returns the empty
/// ones, which a fix redraws.
fn detect_analysis_folder(usb_root: &Path, p: &mut Proposals) -> Vec<std::path::PathBuf> {
    let anlz_scan = scan_anlz(usb_root);
    p.warnings.extend(anlz_scan.warnings);
    let empty_analysis_paths = anlz_scan.empty_files;
    let malformed_analysis_entries = anlz_scan.empty_malformed_entries;
    if !empty_analysis_paths.is_empty() {
        p.issue(tr::repair_issue_empty_analysis(empty_analysis_paths.len()));
        let writes = empty_analysis_paths.len() * 3;
        p.file_writes += writes;
        p.fix(RepairFixProposal {
            estimated_writes: writes,
            work_items: empty_analysis_paths.len(),
            ..fix_proposal(
                EMPTY_ANALYSIS_FILES_FIX_ID,
                tr::repair_fix_empty_analysis(),
                tr::repair_fix_empty_analysis_description(),
            )
        });
    }
    if !malformed_analysis_entries.is_empty() {
        p.issue(tr::repair_issue_malformed_analysis(
            malformed_analysis_entries.len(),
        ));
        p.unsupported(
            tr::repair_unsupported_malformed_analysis(malformed_analysis_entries.len()),
            tr::repair_unsupported_malformed_analysis_reason(),
        );
    }
    empty_analysis_paths
}

/// The app doesn't format drives: the diagnostics' layout check, listed as
/// something to do by hand. Its problems are in the Event Log.
fn detect_drive_layout(usb_root: &Path, p: &mut Proposals) {
    let drive_layout_differs = crate::service::usb::layout::read_drive_layout(usb_root)
        .is_some_and(|layout| !crate::service::usb::layout::layout_problems(&layout).is_empty());
    if drive_layout_differs {
        p.issue(tr::repair_issue_drive_layout());
        p.unsupported(
            tr::repair_unsupported_drive_layout(),
            tr::diagnostics_check_drive_layout_reformat(),
        );
    }
}

/// The stray-track fix's proposal and an Event Log line per track.
fn propose_stray_tracks(found: &StrayTracks, p: &mut Proposals) {
    if found.is_empty() {
        return;
    }
    p.issue(tr::repair_issue_stray_tracks(found.len()));
    p.fix(RepairFixProposal {
        estimated_writes: 0,
        estimated_deletes: found.len(),
        link: Some("event-log".to_string()),
        ..fix_proposal(
            STRAY_TRACKS_FIX_ID,
            tr::repair_fix_stray_tracks(),
            tr::repair_fix_stray_tracks_description(),
        )
    });
    for (_, path) in &found.pdb {
        p.warn(
            "usb.diagnostics.stray-track",
            &tr::repair_warning_stray_track_pdb(path),
        );
    }
    for (_, path) in &found.edb {
        p.warn(
            "usb.diagnostics.stray-track",
            &tr::repair_warning_stray_track_edb(path),
        );
    }
}

/// Audio files whose rows disagree on BPM or key. `scan_anlz`: take the BPM
/// from the analysis files' beat grids (see `detect_bpm_key_mismatches`).
fn detect_bpm_key(
    usb_root: &Path,
    parsed: Option<&ParsedPdb>,
    edb_conn: Option<&rusqlite::Connection>,
    scan_anlz: bool,
    app_master_db_id: Option<u32>,
    p: &mut Proposals,
) -> Vec<BpmKeyMismatch> {
    let mismatches = parsed
        .map(|parsed| {
            detect_bpm_key_mismatches(usb_root, parsed, edb_conn, scan_anlz, app_master_db_id)
        })
        .unwrap_or_default();
    if !mismatches.is_empty() {
        p.issue(tr::repair_issue_bpm_key(mismatches.len()));
        let writes = mismatches
            .iter()
            .map(|m| m.pdb_rows.len() + m.edb_rows.len())
            .sum::<usize>();
        p.fix(RepairFixProposal {
            estimated_writes: writes,
            work_items: mismatches.len(),
            link: Some("event-log".to_string()),
            ..fix_proposal(
                BPM_KEY_MISMATCH_FIX_ID,
                tr::repair_fix_bpm_key(),
                tr::repair_fix_bpm_key_description(),
            )
        });
        for m in &mismatches {
            p.warn(
                "usb.diagnostics.bpm-key-mismatch",
                &tr::repair_warning_bpm_key_mismatch(&m.track_path, &m.values),
            );
        }
    }
    mismatches
}

/// Analysis bundles that aren't one track's own (see `analysis_ownership`);
/// the app-analysis fix separates them.
fn detect_shared_analysis(
    usb_root: &Path,
    parsed: Option<&ParsedPdb>,
    app_master_db_id: Option<u32>,
    p: &mut Proposals,
) -> AnalysisOwnership {
    let ownership = parsed
        .map(|parsed| scan_analysis_ownership(usb_root, parsed, app_master_db_id, true))
        .unwrap_or_default();
    let Some(parsed) = parsed.filter(|_| !ownership.shared.is_empty()) else {
        return ownership;
    };
    let bundle_rel = |dat: &std::path::Path| {
        usb_relative_path(usb_root, dat).unwrap_or_else(|| dat.to_string_lossy().to_string())
    };
    let path_of = |id: &u32| {
        parsed
            .tracks
            .iter()
            .find(|t| t.id == *id)
            .map_or_else(String::new, |t| t.track_file_path.clone())
    };
    let movers = ownership
        .shared
        .iter()
        .map(|b| b.track_ids.len() - b.owners.len())
        .sum::<usize>();
    p.issue(tr::repair_issue_shared_analysis(
        ownership.shared.len(),
        movers,
    ));
    for bundle in &ownership.shared {
        let tracks = bundle
            .track_ids
            .iter()
            .map(path_of)
            .collect::<Vec<_>>()
            .join(", ");
        let line = match bundle.owners.first() {
            Some(owner) => {
                tr::repair_warning_shared_analysis(bundle_rel(&bundle.dat), &tracks, path_of(owner))
            }
            None => tr::repair_warning_shared_analysis_no_owner(bundle_rel(&bundle.dat), &tracks),
        };
        p.warn("usb.diagnostics.shared-analysis", &line);
    }
    ownership
}

/// What [`detect_audio`] found: the track rows and audio files the audio
/// fixes act on, each file in at most one of them.
#[derive(Default)]
struct AudioFindings {
    missing_audio_paths: Vec<String>,
    /// On-disk USB-relative paths (`/Contents/...`), not match keys: what
    /// the unindexed-audio fix indexes.
    unindexed_audio_files: Vec<String>,
    duplicate_audio_copies: Vec<DuplicateAudioCopy>,
    moved_audio_relinks: Vec<MovedAudioRelink>,
    damaged_tracks: NulDamagedTracks,
    track_rebuilds: TrackRebuilds,
}

/// Missing and unindexed audio, by the same rule Check files' "Indexed
/// audio file presence" check uses (`scan_audio_presence`), so every file it
/// lists gets one of the fixes below and one pass of them leaves nothing it
/// still lists. Damaged track rows are taken out first: they are merged or
/// rebuilt, not missing.
fn detect_audio(
    usb_root: &Path,
    parsed: Option<&ParsedPdb>,
    edb_conn: Option<&rusqlite::Connection>,
    p: &mut Proposals,
) -> AudioFindings {
    let mut found = AudioFindings::default();
    let edb_audio_paths = edb_conn.map(collect_edb_audio_paths).unwrap_or_default();
    if let Some(parsed) = parsed {
        let presence = scan_audio_presence(usb_root, parsed, &edb_audio_paths);
        if presence.indexed_on_usb.is_empty() && presence.unindexed.is_empty() {
            // No audio under Contents/ at all: a databases-only snapshot,
            // where "missing" can't be told apart from "never copied".
            p.warnings.push(logging::log_text(
                Level::Info,
                "usb-diagnostics",
                "usb.diagnostics.missing-audio-scan-skipped",
                &tr::repair_warning_missing_audio_scan_skipped(),
            ));
            if !presence.missing.is_empty() {
                p.unsupported(
                    tr::repair_unsupported_no_audio(presence.missing.len()),
                    tr::repair_unsupported_no_audio_reason(),
                );
            }
        } else {
            found = sort_out_audio(usb_root, parsed, edb_conn, &presence, p);
        }
    }

    let AudioFindings {
        missing_audio_paths,
        unindexed_audio_files,
        duplicate_audio_copies,
        moved_audio_relinks,
        ..
    } = &found;
    if !missing_audio_paths.is_empty() {
        p.issue(tr::repair_issue_missing_audio(missing_audio_paths.len()));
    }
    if !duplicate_audio_copies.is_empty() {
        p.issue(tr::repair_issue_duplicate_audio(
            duplicate_audio_copies.len(),
        ));
        p.file_deletes += duplicate_audio_copies.len();
        p.fix(RepairFixProposal {
            estimated_writes: 0,
            estimated_deletes: duplicate_audio_copies.len(),
            work_items: duplicate_audio_copies.len(),
            link: Some("event-log".to_string()),
            ..fix_proposal(
                DUPLICATE_AUDIO_COPIES_FIX_ID,
                tr::repair_fix_duplicate_copies(),
                tr::repair_fix_duplicate_copies_description(duplicate_audio_copies.len()),
            )
        });
        for copy in duplicate_audio_copies {
            p.warn(
                "usb.diagnostics.duplicate-audio",
                &tr::repair_warning_duplicate_audio(&copy.copy_path, &copy.original_path),
            );
        }
    }
    if !unindexed_audio_files.is_empty() {
        p.issue(tr::repair_issue_unindexed_audio(
            unindexed_audio_files.len(),
        ));
        p.fix(RepairFixProposal {
            estimated_writes: 2,
            work_items: unindexed_audio_files.len(),
            link: Some("event-log".to_string()),
            ..fix_proposal(
                UNINDEXED_AUDIO_PLAYLIST_FIX_ID,
                tr::repair_fix_unindexed(),
                tr::repair_fix_unindexed_description(unindexed_audio_files.len()),
            )
        });
        for path in unindexed_audio_files {
            p.warn(
                "usb.diagnostics.unindexed-audio",
                &tr::diagnostics_warning_unindexed_audio(path),
            );
        }
    }
    if !moved_audio_relinks.is_empty() {
        p.fix(RepairFixProposal {
            estimated_writes: 2,
            link: Some("event-log".to_string()),
            ..fix_proposal(
                RELINK_MOVED_AUDIO_FIX_ID,
                tr::repair_fix_relink(),
                tr::repair_fix_relink_description(moved_audio_relinks.len()),
            )
        });
        for relink in moved_audio_relinks {
            p.warn(
                "usb.diagnostics.moved-audio",
                &tr::repair_warning_moved_audio(&relink.old_path, &relink.new_path),
            );
        }
    }
    // Safe without a manual review: every missing reference that had a
    // candidate file on the USB was paired above and is relinked instead.
    if !missing_audio_paths.is_empty() {
        p.fix(RepairFixProposal {
            estimated_writes: 0,
            estimated_deletes: missing_audio_paths.len(),
            link: Some("event-log".to_string()),
            ..fix_proposal(
                REMOVE_MISSING_AUDIO_REFERENCES_FIX_ID,
                tr::repair_fix_missing_audio(),
                tr::repair_fix_missing_audio_description(missing_audio_paths.len()),
            )
        });
        for path in missing_audio_paths {
            p.warn(
                "usb.diagnostics.missing-audio",
                &tr::repair_warning_missing_audio(path),
            );
        }
    }
    found
}

/// [`detect_audio`] on a stick with audio: each missing reference and
/// unlisted file goes to the one fix that handles it, in this order --
/// damaged rows merged into a twin, else rebuilt; unlisted copies of an
/// indexed file deleted; moved files relinked; the rest removed or indexed.
/// A played track is never removed.
fn sort_out_audio(
    usb_root: &Path,
    parsed: &ParsedPdb,
    edb_conn: Option<&rusqlite::Connection>,
    presence: &crate::service::diagnostics::AudioPresence,
    p: &mut Proposals,
) -> AudioFindings {
    let mut missing_keys = presence.missing_keys();
    // Rows a crashed rekordbox write damaged, next to an intact twin, are
    // merged into the twin: none of the missing-audio fixes below sees them.
    let mut damaged_tracks = detect_nul_damaged_tracks(parsed, edb_conn, &missing_keys);
    // Damaged rows without a twin that the stick still identifies are
    // rebuilt instead: they aren't missing audio either.
    let track_rebuilds =
        detect_track_rebuilds(usb_root, parsed, edb_conn, &damaged_tracks, &missing_keys);
    let rebuilt_keys = track_rebuilds
        .old_paths()
        .map(usb_path_key)
        .collect::<HashSet<_>>();
    damaged_tracks
        .without_twin
        .retain(|p| !rebuilt_keys.contains(&usb_path_key(p)));
    let merged_keys = damaged_tracks
        .merged_paths
        .iter()
        .map(|p| usb_path_key(p))
        .chain(rebuilt_keys)
        .collect::<HashSet<_>>();
    missing_keys.retain(|key| !merged_keys.contains(key));
    if !damaged_tracks.is_empty() {
        p.issue(tr::repair_issue_damaged_tracks(damaged_tracks.len()));
        p.fix(RepairFixProposal {
            estimated_deletes: damaged_tracks.len(),
            ..fix_proposal(
                DAMAGED_TRACK_ROWS_FIX_ID,
                tr::repair_fix_damaged_tracks(),
                tr::repair_fix_damaged_tracks_description(damaged_tracks.len()),
            )
        });
    }
    // A NUL in a damaged path is shown as U+FFFD.
    let shown = |path: &str| path.replace('\0', "\u{fffd}");
    if !track_rebuilds.is_empty() {
        p.issue(tr::repair_issue_damaged_tracks_no_twin(
            track_rebuilds.len(),
        ));
        p.fix(RepairFixProposal {
            estimated_deletes: track_rebuilds.removed(),
            link: Some("event-log".to_string()),
            ..fix_proposal(
                REBUILD_DAMAGED_TRACK_ROWS_FIX_ID,
                tr::repair_fix_rebuild_damaged_tracks(),
                tr::repair_fix_rebuild_damaged_tracks_description(track_rebuilds.len()),
            )
        });
        for path in track_rebuilds.removed_paths() {
            p.warn(
                "usb.diagnostics.damaged-track-removed",
                &tr::repair_warning_damaged_track_removed(shown(path)),
            );
        }
        for path in &track_rebuilds.kept_for_history {
            p.warn(
                "usb.diagnostics.damaged-track-kept",
                &tr::repair_warning_damaged_track_kept(shown(path)),
            );
        }
    }
    for path in &damaged_tracks.without_twin {
        p.warn(
            "usb.diagnostics.damaged-track",
            &tr::repair_warning_damaged_track(shown(path)),
        );
    }
    let missing_audio_track_ids = parsed
        .tracks
        .iter()
        .filter(|t| missing_keys.contains(&usb_path_key(&t.track_file_path)))
        .map(|t| t.id)
        .collect::<HashSet<u32>>();
    let mut missing_audio_paths = presence.missing.clone();
    missing_audio_paths.retain(|p| !merged_keys.contains(&usb_path_key(p)));
    let mut unindexed_audio_files = presence.unindexed.clone();
    // The files rebuilt rows name again.
    let claimed = track_rebuilds.claimed_paths();
    unindexed_audio_files.retain(|p| !claimed.contains(&usb_path_key(p)));

    // A copy of an indexed file sitting next to it is not a new track: offer
    // to delete it rather than add the same track to a playlist a second
    // time. Unindexed files are in no playlist, history included, so nothing
    // referenced is deleted.
    let indexed_on_usb = presence.indexed_on_usb.iter().collect::<Vec<_>>();
    let duplicate_audio_copies =
        find_duplicate_audio_copies(usb_root, &unindexed_audio_files, &indexed_on_usb);
    let copies = duplicate_audio_copies
        .iter()
        .map(|c| c.copy_path.as_str())
        .collect::<HashSet<_>>();
    unindexed_audio_files.retain(|p| !copies.contains(p.as_str()));

    // A missing reference and an unindexed file are often the same track
    // under a new path (renamed file, moved folder). Pair them first so the
    // track is relinked -- keeping its playlists, cues and history -- rather
    // than removed from its playlists and re-added to the "Unindexed" one.
    // The other two fixes then only see what stayed unmatched.
    let mut moved_audio_relinks = Vec::new();
    if !missing_audio_track_ids.is_empty() && !unindexed_audio_files.is_empty() {
        let missing = parsed
            .tracks
            .iter()
            .filter(|t| missing_audio_track_ids.contains(&t.id))
            .map(|t| {
                (
                    t.id,
                    t.track_file_path.clone(),
                    pdb_track_fingerprint(parsed, t),
                )
            })
            .collect::<Vec<_>>();
        let unindexed = unindexed_audio_files
            .iter()
            .map(|rel| {
                let fingerprint = resolve_usb_side_path(usb_root, rel)
                    .and_then(|abs| scan_audio_file(&abs).ok())
                    .and_then(|t| content_fingerprint_key(t.file_size_bytes, &t.title, &t.artist));
                (rel.clone(), fingerprint)
            })
            .collect::<Vec<_>>();
        moved_audio_relinks = match_moved_audio(&missing, &unindexed);
    }
    let relinked_files = moved_audio_relinks
        .iter()
        .map(|r| r.new_path.as_str())
        .collect::<HashSet<_>>();
    unindexed_audio_files.retain(|p| !relinked_files.contains(p.as_str()));
    let relinked_keys = moved_audio_relinks
        .iter()
        .map(|r| usb_path_key(&r.old_path))
        .collect::<HashSet<_>>();
    missing_audio_paths.retain(|p| !relinked_keys.contains(&usb_path_key(p)));

    // A track in a history playlist is never removed, even when its file is
    // gone: the history is the record of what was played. Listed for the
    // user instead.
    let history_keys = crate::service::usb::history::played_track_path_keys(parsed, edb_conn);
    let (in_history, removable): (Vec<String>, Vec<String>) = missing_audio_paths
        .into_iter()
        .partition(|p| history_keys.contains(&usb_path_key(p)));
    if !in_history.is_empty() {
        p.unsupported(
            tr::repair_unsupported_history_audio(in_history.len()),
            tr::repair_unsupported_history_audio_reason(),
        );
        for path in &in_history {
            p.warn(
                "usb.diagnostics.missing-history-audio",
                &tr::repair_warning_history_audio_missing(path),
            );
        }
    }
    AudioFindings {
        missing_audio_paths: removable,
        unindexed_audio_files,
        duplicate_audio_copies,
        moved_audio_relinks,
        damaged_tracks,
        track_rebuilds,
    }
}

/// The play history the two databases don't share, and how many played
/// tracks only one of them has (`unshared_played`). Needs both databases
/// (`both`): a missing one gets the other's history when strict parity
/// rebuilds it.
fn detect_history_sync(
    both: Option<(&ParsedPdb, &rusqlite::Connection)>,
    unshared_played: usize,
    p: &mut Proposals,
) -> (HistorySyncPlan, usize) {
    let Some((parsed, conn)) = both else {
        return (HistorySyncPlan::default(), 0);
    };
    let history_sync = match plan_history_sync(parsed, conn) {
        Ok(plan) => plan,
        Err(err) => {
            p.issue(tr::repair_issue_history_uncomparable(err));
            HistorySyncPlan::default()
        }
    };
    if unshared_played > 0 {
        p.issue(tr::repair_issue_history_unshared(unshared_played));
    }
    let sessions_differ = !history_sync.pdb.is_empty() || !history_sync.edb.is_empty();
    if sessions_differ {
        p.issue(tr::repair_issue_history_differs(
            history_sync.pdb.len(),
            history_sync.edb.len(),
        ));
    }
    if unshared_played > 0 || sessions_differ {
        p.fix(RepairFixProposal {
            estimated_writes: unshared_played
                + history_sync
                    .pdb
                    .iter()
                    .chain(&history_sync.edb)
                    .map(|w| w.entries.len() + usize::from(w.new_session))
                    .sum::<usize>(),
            estimated_deletes: 0,
            ..fix_proposal(
                SYNC_HISTORY_FIX_ID,
                tr::repair_fix_history_sync(),
                tr::repair_fix_history_sync_description(
                    history_sync.pdb.len(),
                    history_sync.edb.len(),
                    unshared_played,
                ),
            )
        });
    }
    (history_sync, unshared_played)
}

/// What strict parity merges: the playlists that fail it, whether empty
/// folders are missing from one database, or a whole missing database.
#[derive(Default)]
struct ParityFindings {
    targets: HashSet<String>,
    folders_missing: bool,
    missing_database: Option<staging::DbKind>,
}

/// The playlists and folders the two databases don't share, from the
/// check's comparison. With one database missing there is nothing to
/// compare: the merge rebuilds it. With an unreadable eDB (`has_edb` false)
/// the check compared nothing.
fn detect_strict_parity(
    usb_root: &Path,
    check: &RunUsbDiagnosticsData,
    check_findings: &Findings,
    has_edb: bool,
    p: &mut Proposals,
) -> ParityFindings {
    let mut found = ParityFindings {
        missing_database: missing_database(usb_root),
        ..ParityFindings::default()
    };
    if found.missing_database.is_none() && has_edb {
        let failing = check
            .playlist_details
            .iter()
            .filter(|d| playlist_requires_strict_upgrade(d))
            .collect::<Vec<_>>();
        let strict_count = failing.len();
        found.targets = failing
            .iter()
            .map(|d| crate::usb_playlist_path::playlist_path_key(&d.name))
            .collect();
        // Empty folders only one database has: the merge writes every
        // folder into the other database.
        let folder_count =
            check_findings.count(crate::service::diagnostics::Symptom::FoldersMissing);
        found.folders_missing = folder_count > 0;
        if strict_count > 0 || folder_count > 0 {
            if strict_count > 0 {
                p.issue(tr::repair_issue_strict_parity(strict_count));
            }
            if folder_count > 0 {
                p.issue(tr::repair_issue_folder_parity(folder_count));
            }
            // A dry run of the apply: same collect, merge and writers, eDB
            // rolled back and PDB bytes dropped.
            let (estimated_writes, description) =
                match run_strict_parity_upgrade(usb_root, Some(&found.targets), None, false) {
                    Ok(dry) => (
                        dry.edb_rows_inserted
                            + dry.edb_rows_updated
                            + dry.pdb_tracks_inserted
                            + dry.pdb_tracks_changed
                            + dry.pdb_playlists_inserted
                            + dry.duplicate_entries_removed
                            + dry.folders_added,
                        tr::repair_fix_strict_parity_description(strict_parity_summary(&dry)),
                    ),
                    Err(err) => (0, tr::repair_fix_strict_parity_description_failed(err)),
                };
            p.fix(RepairFixProposal {
                estimated_writes,
                ..fix_proposal(
                    STRICT_PARITY_UPGRADE_FIX_ID,
                    tr::repair_fix_strict_parity(),
                    description,
                )
            });
        }
    }
    if let Some(kind) = found.missing_database {
        let (issue, description) = match kind {
            staging::DbKind::Pdb => ("PDB missing", tr::repair_fix_strict_parity_pdb_missing()),
            staging::DbKind::Edb => ("eDB missing", tr::repair_fix_strict_parity_edb_missing()),
        };
        p.issue(issue);
        p.fix(fix_proposal(
            STRICT_PARITY_UPGRADE_FIX_ID,
            tr::repair_fix_strict_parity(),
            description,
        ));
    }
    found
}

#[cfg(test)]
mod progress_tests {
    use super::{ApplyProgress, RepairFixProposal, fix_proposal};
    use crate::i18n::tr;

    fn proposal(title: crate::i18n::Text, work_items: usize) -> RepairFixProposal {
        RepairFixProposal {
            work_items,
            ..fix_proposal("fix", title, "")
        }
    }

    #[test]
    fn fixes_share_the_range_by_their_work_and_items_move_inside_theirs() {
        let fixes = [
            proposal(tr::repair_fix_header(), 1),
            proposal(tr::repair_fix_bpm_key(), 6),
            proposal(tr::repair_fix_t19(), 1),
        ];
        let mut events = Vec::new();
        let mut record = |value, _, label: &str| events.push((value, label.to_string()));
        let mut progress = ApplyProgress::new(&mut record, (8, 96), &fixes);
        // 8 units of fixes, the backup and the save: 10 units of 8.8%.
        progress.backup();
        progress.open();
        progress.start(&tr::repair_fix_header());
        progress.finish();
        progress.start(&tr::repair_fix_bpm_key());
        progress.item_done(3, 6);
        progress.finish();
        progress.start(&tr::repair_fix_t19());
        progress.finish();
        progress.save();
        let values = events.iter().map(|(value, _)| *value).collect::<Vec<_>>();
        assert_eq!(values, [8, 16, 16, 25, 25, 52, 78, 78, 87, 87]);
        assert_eq!(
            events[5].1,
            crate::progress::with_detail(
                tr::repair_progress_applying(tr::repair_fix_bpm_key().render()).render(),
                "3/6"
            )
        );
    }

    #[test]
    fn a_fix_proposed_twice_runs_once_and_an_unproposed_one_never_passes_the_range() {
        let fixes = [
            proposal(tr::repair_fix_strict_parity(), 1),
            proposal(tr::repair_fix_strict_parity(), 1),
        ];
        let mut events = Vec::new();
        let mut record = |value, _, _: &str| events.push(value);
        let mut progress = ApplyProgress::new(&mut record, (0, 100), &fixes);
        progress.backup();
        progress.start(&tr::repair_fix_strict_parity());
        progress.finish();
        progress.start(&tr::repair_fix_header());
        progress.finish();
        progress.save();
        // 2 units of strict parity, the backup and the save: 25% each.
        assert_eq!(events, [0, 25, 75, 75, 100, 100]);
    }
}
