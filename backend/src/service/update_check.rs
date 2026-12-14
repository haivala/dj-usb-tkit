//! In-app update check against the GitHub Releases list.
//!
//! Pure logic only -- version comparison and how urgently a release is flagged.
//! The HTTP fetch lives in `tauri_commands::check_for_update` (it needs the
//! `tauri` feature's `reqwest`); this module takes an already-parsed release
//! list so it stays unit-testable without a network.
//!
//! Severity convention: a release's notes body may carry a line like
//! `**Severity:** critical` (a must-have fix) or `**Severity:** feature`
//! (notable new features); markdown bold is stripped before matching. Either
//! one gets the frontend's prominent banner instead of the quiet settings
//! note. The release workflow copies the matching `## <version>` section of
//! CHANGELOG.md verbatim into the GitHub Release body, so a maintainer flags a
//! release by adding that line under the version heading.
//!
//! The verdict also says how the running build was installed
//! ([`InstallKind`]): that decides whether the frontend offers the in-app
//! updater (`tauri-plugin-updater`, only for formats that own their own files)
//! or a direct download link to the matching release asset (package-manager
//! formats like deb/rpm, which must never be overwritten behind the package
//! manager's back).

use serde::{Deserialize, Serialize};

use crate::i18n::tr;

pub const RELEASES_PAGE_URL: &str = "https://github.com/haivala/dj-usb-tkit/releases";

/// One entry from the GitHub Releases API response (only the fields we use).
#[derive(Debug, Clone, Deserialize)]
pub struct GithubRelease {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub assets: Vec<GithubAsset>,
}

/// One downloadable file attached to a GitHub release.
#[derive(Debug, Clone, Deserialize)]
pub struct GithubAsset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
}

/// How the running build was installed, i.e. which release asset it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallKind {
    AppImage,
    Deb,
    Rpm,
    Nsis,
    /// Older Windows releases shipped an MSI too. It is no longer published,
    /// so MSI installs are pointed at the NSIS setup instead of self-updating
    /// (the updater would run the NSIS installer next to the MSI install).
    Msi,
    Dmg,
    /// Installed by pacman (the AUR package, which repackages the deb). Arch
    /// users update through pacman / their AUR helper, so the app offers
    /// neither the in-app updater nor a download.
    Pacman,
    /// A dev build (`cargo run`) or a bundle type we don't know.
    Unknown,
}

impl InstallKind {
    /// Whether the in-app updater may replace this install. True only for
    /// formats whose files the app owns; deb/rpm belong to the package manager.
    pub fn can_self_update(self) -> bool {
        matches!(self, Self::AppImage | Self::Nsis | Self::Dmg)
    }

    /// File-name suffix of the release asset a user of this install kind
    /// should download. MSI installs are steered to the NSIS setup.
    fn asset_suffix(self) -> Option<&'static str> {
        match self {
            Self::AppImage => Some(".AppImage"),
            Self::Deb => Some(".deb"),
            Self::Rpm => Some(".rpm"),
            Self::Nsis | Self::Msi => Some("-setup.exe"),
            Self::Dmg => Some(".dmg"),
            Self::Pacman | Self::Unknown => None,
        }
    }
}

/// Where pacman keeps one folder per installed package (`<name>-<ver>-<rel>`),
/// each with a `files` list.
pub const PACMAN_LOCAL_DB: &str = "/var/lib/pacman/local";

/// Whether a package in pacman's local database owns `exe`. Only this app's
/// packages (`dj-usb-tkit`, `dj-usb-tkit-bin`, ...) are looked at; their
/// `files` list holds paths without the leading `/`.
pub fn pacman_owns(local_db: &std::path::Path, exe: &std::path::Path) -> bool {
    let Some(exe) = exe.to_str().and_then(|p| p.strip_prefix('/')) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(local_db) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .starts_with("dj-usb-tkit")
            && std::fs::read_to_string(entry.path().join("files"))
                .is_ok_and(|files| files.lines().any(|line| line == exe))
    })
}

/// The one thing the update UI offers for an available update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateAction {
    /// "Update & restart": the in-app updater replaces this install.
    Install,
    /// A direct link to the release asset for this install kind.
    Download,
    /// Nothing to offer beyond the release page (up to date, or no matching
    /// asset).
    None,
}

/// How urgently an available update is flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSeverity {
    /// Up to date, or the check couldn't run.
    None,
    Normal,
    /// A newer release flags notable new features.
    Feature,
    /// A newer release flags a must-have fix; wins over `Feature`.
    Critical,
}

/// What a critical fix is for, named in the changelog entry that carries it
/// (`**Fix (CRITICAL: usb-database, analysis-files):**`). The areas follow
/// the app's modules; the banner lists them so the user sees why the update
/// matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UpdateArea {
    /// The PDB and the eDB: what players and rekordbox read.
    UsbDatabase,
    /// The ANLZ files: waveforms, beat grids, cues.
    AnalysisFiles,
    EngineLibrary,
    /// Decoding, playback and conversion.
    Audio,
    /// BPM and key detection.
    Detection,
    App,
}

impl UpdateArea {
    /// The area a changelog tag names; `None` for a tag the app doesn't know.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Some(match tag.trim() {
            "usb-database" => Self::UsbDatabase,
            "analysis-files" => Self::AnalysisFiles,
            "engine-library" => Self::EngineLibrary,
            "audio" => Self::Audio,
            "detection" => Self::Detection,
            "app" => Self::App,
            _ => return None,
        })
    }

    fn label(self) -> crate::i18n::Text {
        match self {
            Self::UsbDatabase => tr::update_area_usb_database(),
            Self::AnalysisFiles => tr::update_area_analysis_files(),
            Self::EngineLibrary => tr::update_area_engine_library(),
            Self::Audio => tr::update_area_audio(),
            Self::Detection => tr::update_area_detection(),
            Self::App => tr::update_area_app(),
        }
    }
}

/// The verdict handed to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub update_available: bool,
    pub severity: UpdateSeverity,
    /// What the newer releases' critical fixes are for, in [`UpdateArea`]
    /// order; empty when they don't say (or nothing is critical). Shown
    /// through `banner_text`.
    #[serde(skip)]
    pub critical_areas: Vec<UpdateArea>,
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub install_kind: InstallKind,
    /// Direct link to the latest release's asset for `install_kind`, when
    /// that release carries one.
    pub download_url: Option<String>,
    /// An update is available and the in-app updater may install it.
    pub can_self_update: bool,
    /// What the update UI offers: the in-app install when it can run,
    /// otherwise the direct download. `download_url` stays set either way so
    /// a failed in-app install can still fall back to it.
    pub action: UpdateAction,
    /// The releases couldn't be fetched, so "no update" means "unknown".
    pub check_failed: bool,
    /// The settings update line: "Version 1.2.3 is available.", "Couldn't
    /// check for updates." or "Up to date." (the UI shows the last only after
    /// a manual check).
    pub status_text: String,
    /// The banner's text for a `"critical"` or `"feature"` release; empty for
    /// any other severity (no banner).
    pub banner_text: String,
}

impl UpdateInfo {
    pub fn none(current_version: &str, install_kind: InstallKind) -> Self {
        Self {
            update_available: false,
            severity: UpdateSeverity::None,
            critical_areas: Vec::new(),
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            release_url: RELEASES_PAGE_URL.to_string(),
            install_kind,
            download_url: None,
            can_self_update: false,
            action: UpdateAction::None,
            check_failed: false,
            status_text: String::new(),
            banner_text: String::new(),
        }
        .with_texts()
    }

    /// The check couldn't reach the releases list.
    pub fn failed(current_version: &str, install_kind: InstallKind) -> Self {
        Self {
            check_failed: true,
            ..Self::none(current_version, install_kind)
        }
        .with_texts()
    }

    /// Fills `status_text` and `banner_text` from the verdict.
    fn with_texts(mut self) -> Self {
        let version = &self.latest_version;
        self.status_text = if self.update_available && self.install_kind == InstallKind::Pacman {
            tr::update_available_package_manager(version)
        } else if self.update_available {
            tr::update_available(version)
        } else if self.check_failed {
            tr::update_check_failed()
        } else {
            tr::update_up_to_date()
        }
        .render();
        self.banner_text = match self.severity {
            UpdateSeverity::Critical if !self.critical_areas.is_empty() => {
                let areas = self
                    .critical_areas
                    .iter()
                    .map(|area| area.label().render())
                    .collect::<Vec<_>>()
                    .join("; ");
                tr::update_banner_critical_areas(version, areas).render()
            }
            UpdateSeverity::Critical => tr::update_banner_critical(version).render(),
            UpdateSeverity::Feature => tr::update_banner_feature(version).render(),
            UpdateSeverity::None | UpdateSeverity::Normal => String::new(),
        };
        self
    }
}

/// `"v1.2.3"` / `"1.2.3-beta"` -> `[1, 2, 3]`; anything without three leading
/// numeric components is `None`.
pub fn parse_semver(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some([major, minor, patch])
}

/// `"0.3.7-rc.1"` is a prerelease of `0.3.7`; build metadata (`+...`) isn't.
pub(crate) fn is_prerelease(version: &str) -> bool {
    version.split('+').next().unwrap_or_default().contains('-')
}

/// Whether the body carries `Severity: <severity>`, ignoring markdown bold,
/// extra whitespace and case.
fn release_flags(body: &str, severity: &str) -> bool {
    body.replace('*', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .contains(&format!("severity: {severity}"))
}

/// Whether the release is flagged critical: a `**Severity:** critical`
/// line, or an entry marked `(CRITICAL)` / `(CRITICAL: <areas>)`.
pub fn release_is_critical(body: &str) -> bool {
    release_flags(body, "critical") || critical_markers(body).next().is_some()
}

/// The text inside each `(CRITICAL…)` marker of `body`, lowercased, after
/// `critical`: `""` for a bare marker, `": usb-database, audio"` for one
/// naming areas. Markdown bold is ignored.
fn critical_markers(body: &str) -> impl Iterator<Item = String> + '_ {
    body.lines().filter_map(|line| {
        let line = line.replace('*', "").to_lowercase();
        let at = line.find("(critical")? + "(critical".len();
        let marker = line[at..].split(')').next().unwrap_or_default();
        // `(critical)` or `(critical: …)`; prose like "(critical path)" isn't one.
        (marker.is_empty() || marker.starts_with(':')).then(|| marker.to_string())
    })
}

/// The areas the `(CRITICAL: …)` markers of `body` name; tags the app
/// doesn't know are left out.
pub fn release_critical_areas(body: &str) -> Vec<UpdateArea> {
    critical_markers(body)
        .flat_map(|marker| {
            marker
                .trim_start_matches(':')
                .split(',')
                .filter_map(UpdateArea::from_tag)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// `**Severity:** feature` (or `features`).
pub fn release_has_feature_flag(body: &str) -> bool {
    release_flags(body, "feature")
}

/// The manifest `tauri-plugin-updater` reads; only releases that carry it can
/// be installed in-app.
const UPDATER_MANIFEST_ASSET: &str = "latest.json";

/// The asset on `release` matching `install_kind`, if any.
fn download_url_for(release: &GithubRelease, install_kind: InstallKind) -> Option<String> {
    let suffix = install_kind.asset_suffix()?;
    release
        .assets
        .iter()
        .find(|a| a.name.ends_with(suffix) && !a.browser_download_url.is_empty())
        .map(|a| a.browser_download_url.clone())
}

/// Given the running version, how it was installed, and the fetched releases,
/// decide whether a newer stable release exists, how urgent it is, and how the
/// user can get it.
pub fn evaluate(
    current_version: &str,
    install_kind: InstallKind,
    releases: &[GithubRelease],
) -> UpdateInfo {
    let Some(current) = parse_semver(current_version) else {
        return UpdateInfo::none(current_version, install_kind);
    };

    let mut newer: Vec<(&GithubRelease, [u32; 3])> = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| parse_semver(&r.tag_name).map(|v| (r, v)))
        // A release candidate is older than its own final release.
        .filter(|(_, v)| *v > current || (*v == current && is_prerelease(current_version)))
        .collect();
    newer.sort_by_key(|(_, v)| *v);

    let Some(&(latest, latest_version)) = newer.last() else {
        return UpdateInfo::none(current_version, install_kind);
    };

    let any_flagged = |flag: fn(&str) -> bool| {
        newer
            .iter()
            .any(|(r, _)| r.body.as_deref().is_some_and(flag))
    };
    let severity = if any_flagged(release_is_critical) {
        UpdateSeverity::Critical
    } else if any_flagged(release_has_feature_flag) {
        UpdateSeverity::Feature
    } else {
        UpdateSeverity::Normal
    };

    let mut critical_areas: Vec<UpdateArea> = newer
        .iter()
        .filter_map(|(r, _)| r.body.as_deref())
        .flat_map(release_critical_areas)
        .collect();
    critical_areas.sort();
    critical_areas.dedup();

    let download_url = download_url_for(latest, install_kind);
    // A release built without the updater signing key has no manifest, and
    // the in-app updater would only fail on it.
    let can_self_update = install_kind.can_self_update()
        && latest
            .assets
            .iter()
            .any(|a| a.name == UPDATER_MANIFEST_ASSET);
    let action = if can_self_update {
        UpdateAction::Install
    } else if download_url.is_some() {
        UpdateAction::Download
    } else {
        UpdateAction::None
    };

    UpdateInfo {
        update_available: true,
        severity,
        critical_areas,
        current_version: current_version.to_string(),
        latest_version: format!(
            "{}.{}.{}",
            latest_version[0], latest_version[1], latest_version[2]
        ),
        release_url: latest
            .html_url
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| RELEASES_PAGE_URL.to_string()),
        install_kind,
        download_url,
        can_self_update,
        action,
        check_failed: false,
        status_text: String::new(),
        banner_text: String::new(),
    }
    .with_texts()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, body: Option<&str>) -> GithubRelease {
        GithubRelease {
            tag_name: tag.to_string(),
            body: body.map(str::to_string),
            draft: false,
            prerelease: false,
            html_url: Some(format!("https://example.test/{tag}")),
            assets: Vec::new(),
        }
    }

    fn with_assets(mut release: GithubRelease, names: &[&str]) -> GithubRelease {
        release.assets = names
            .iter()
            .map(|name| GithubAsset {
                name: name.to_string(),
                browser_download_url: format!("https://example.test/dl/{name}"),
            })
            .collect();
        release
    }

    const ALL_ASSETS: &[&str] = &[
        "DJ_USB_Tkit_0.3.2_amd64.AppImage",
        "DJ_USB_Tkit_0.3.2_amd64.AppImage.sig",
        "DJ_USB_Tkit_0.3.2_amd64.deb",
        "DJ_USB_Tkit-0.3.2-1.x86_64.rpm",
        "DJ_USB_Tkit_0.3.2_aarch64.dmg",
        "DJ_USB_Tkit_0.3.2_x64-setup.exe",
        "latest.json",
    ];

    #[test]
    fn parse_semver_handles_v_prefix_and_suffixes() {
        assert_eq!(parse_semver("v1.2.3"), Some([1, 2, 3]));
        assert_eq!(parse_semver("1.2.3"), Some([1, 2, 3]));
        assert_eq!(parse_semver("1.2.3-beta.1"), Some([1, 2, 3]));
        assert_eq!(parse_semver("1.2"), None);
        assert_eq!(parse_semver("nightly"), None);
    }

    #[test]
    fn release_candidate_is_offered_its_final_release() {
        let releases = [rel("v0.3.7", None), rel("v0.3.6", None)];
        let info = evaluate("0.3.7-rc.1", InstallKind::Unknown, &releases);
        assert!(info.update_available);
        assert_eq!(info.latest_version, "0.3.7");

        let info = evaluate("0.3.7", InstallKind::Unknown, &releases);
        assert!(!info.update_available);
        let info = evaluate("0.3.7+build.5", InstallKind::Unknown, &releases);
        assert!(!info.update_available);
    }

    #[test]
    fn stable_users_are_never_offered_a_release_candidate() {
        let mut rc = rel("v0.3.7-rc.1", None);
        rc.prerelease = true;
        let info = evaluate("0.3.6", InstallKind::Unknown, &[rc]);
        assert!(!info.update_available);
    }

    #[test]
    fn no_newer_release_reports_none() {
        let info = evaluate(
            "0.1.35",
            InstallKind::Unknown,
            &[rel("v0.1.35", None), rel("v0.1.34", None)],
        );
        assert!(!info.update_available);
        assert_eq!(info.severity, UpdateSeverity::None);
    }

    #[test]
    fn picks_the_highest_newer_stable_release() {
        let releases = [
            rel("v0.1.36", None),
            rel("v0.2.0", None),
            rel("v0.1.35", None),
        ];
        let info = evaluate("0.1.35", InstallKind::Unknown, &releases);
        assert!(info.update_available);
        assert_eq!(info.latest_version, "0.2.0");
        assert_eq!(info.severity, UpdateSeverity::Normal);
        assert_eq!(info.release_url, "https://example.test/v0.2.0");
    }

    #[test]
    fn drafts_and_prereleases_are_ignored() {
        let mut draft = rel("v9.9.9", None);
        draft.draft = true;
        let mut pre = rel("v8.8.8", None);
        pre.prerelease = true;
        let info = evaluate(
            "0.1.35",
            InstallKind::Unknown,
            &[draft, pre, rel("v0.1.36", None)],
        );
        assert_eq!(info.latest_version, "0.1.36");
    }

    #[test]
    fn any_newer_release_flagged_critical_makes_the_whole_check_critical() {
        let releases = [
            rel("v0.1.36", Some("Routine fixes.")),
            rel(
                "v0.1.37",
                Some("Heads up.\n\n**Severity:** critical\n\nUpgrade now."),
            ),
        ];
        let info = evaluate("0.1.35", InstallKind::Unknown, &releases);
        assert_eq!(info.severity, UpdateSeverity::Critical);
        // ...but the link still points at the newest release.
        assert_eq!(info.latest_version, "0.1.37");
        assert_eq!(info.status_text, "Version 0.1.37 is available.");
        assert_eq!(info.banner_text, "Critical update available: 0.1.37");
    }

    #[test]
    fn release_is_critical_strips_markdown_and_is_case_insensitive() {
        assert!(release_is_critical("**Severity:**  CRITICAL"));
        assert!(release_is_critical("intro\n*Severity:* critical\noutro"));
        assert!(!release_is_critical("Severity: normal"));
        assert!(!release_is_critical("nothing here"));
    }

    #[test]
    fn a_newer_release_flagged_feature_makes_the_check_feature() {
        let releases = [
            rel("v0.3.0", Some("**Severity:** feature\n\n- New cue editor.")),
            rel("v0.3.1", Some("Routine fixes.")),
        ];
        let info = evaluate("0.2.4", InstallKind::Unknown, &releases);
        assert_eq!(info.severity, UpdateSeverity::Feature);
        assert_eq!(info.latest_version, "0.3.1");
    }

    #[test]
    fn the_banner_lists_what_the_critical_fixes_are_for() {
        let releases = [
            rel(
                "v1.0.1",
                Some("- **Fix (CRITICAL: analysis-files):** Waveforms …\n- **Fix:** Minor."),
            ),
            rel(
                "v1.0.2",
                Some("- **Fix (CRITICAL: usb-database, analysis-files, warp-drive):** Players …"),
            ),
        ];
        let info = evaluate("1.0.0", InstallKind::Unknown, &releases);
        assert_eq!(info.severity, UpdateSeverity::Critical);
        assert_eq!(
            info.critical_areas,
            [UpdateArea::UsbDatabase, UpdateArea::AnalysisFiles]
        );
        assert_eq!(
            info.banner_text,
            tr::update_banner_critical_areas(
                "1.0.2",
                format!(
                    "{}; {}",
                    tr::update_area_usb_database().render(),
                    tr::update_area_analysis_files().render()
                )
            )
            .render()
        );

        // Prose isn't a marker.
        let prose = rel(
            "v1.0.1",
            Some("- **Fix:** The critical path (critical path) …"),
        );
        assert_eq!(
            evaluate("1.0.0", InstallKind::Unknown, &[prose]).severity,
            UpdateSeverity::Normal
        );

        // A bare marker or the old Severity line: critical, no areas.
        for body in ["- **Fix (CRITICAL):** …", "**Severity:** critical"] {
            let info = evaluate("1.0.0", InstallKind::Unknown, &[rel("v1.0.1", Some(body))]);
            assert_eq!(info.severity, UpdateSeverity::Critical, "{body}");
            assert!(info.critical_areas.is_empty(), "{body}");
            assert_eq!(
                info.banner_text,
                tr::update_banner_critical("1.0.1").render()
            );
        }
    }

    #[test]
    fn critical_wins_over_feature() {
        let releases = [
            rel("v0.3.0", Some("**Severity:** feature")),
            rel("v0.3.1", Some("**Severity:** critical")),
        ];
        assert_eq!(
            evaluate("0.2.4", InstallKind::Unknown, &releases).severity,
            UpdateSeverity::Critical
        );
    }

    #[test]
    fn flags_on_already_installed_releases_are_ignored() {
        let releases = [
            rel("v0.2.4", Some("**Severity:** feature")),
            rel("v0.2.3", Some("**Severity:** critical")),
            rel("v0.2.5", Some("Routine fixes.")),
        ];
        assert_eq!(
            evaluate("0.2.4", InstallKind::Unknown, &releases).severity,
            UpdateSeverity::Normal
        );
    }

    #[test]
    fn release_has_feature_flag_strips_markdown_and_accepts_plural() {
        assert!(release_has_feature_flag("**Severity:** feature"));
        assert!(release_has_feature_flag("*Severity:*  Features"));
        assert!(!release_has_feature_flag("**Severity:** critical"));
        assert!(!release_has_feature_flag("New feature: something"));
    }

    #[test]
    fn unparseable_current_version_reports_none() {
        let info = evaluate("dev", InstallKind::Unknown, &[rel("v2.0.0", None)]);
        assert!(!info.update_available);
    }

    #[test]
    fn download_url_matches_the_install_kind() {
        let releases = [
            with_assets(rel("v0.3.1", None), &["DJ_USB_Tkit_0.3.1_amd64.deb"]),
            with_assets(rel("v0.3.2", None), ALL_ASSETS),
        ];
        let url = |kind| evaluate("0.3.0", kind, &releases).download_url;
        let dl = |name: &str| Some(format!("https://example.test/dl/{name}"));
        assert_eq!(
            url(InstallKind::AppImage),
            dl("DJ_USB_Tkit_0.3.2_amd64.AppImage")
        );
        assert_eq!(url(InstallKind::Deb), dl("DJ_USB_Tkit_0.3.2_amd64.deb"));
        assert_eq!(url(InstallKind::Rpm), dl("DJ_USB_Tkit-0.3.2-1.x86_64.rpm"));
        assert_eq!(url(InstallKind::Dmg), dl("DJ_USB_Tkit_0.3.2_aarch64.dmg"));
        assert_eq!(
            url(InstallKind::Nsis),
            dl("DJ_USB_Tkit_0.3.2_x64-setup.exe")
        );
        // MSI is no longer published; MSI installs are pointed at the NSIS setup.
        assert_eq!(url(InstallKind::Msi), dl("DJ_USB_Tkit_0.3.2_x64-setup.exe"));
        assert_eq!(url(InstallKind::Unknown), None);
    }

    #[test]
    fn download_url_is_none_when_the_latest_release_lacks_that_asset() {
        let releases = [with_assets(
            rel("v0.3.2", None),
            &["DJ_USB_Tkit_0.3.2_amd64.deb"],
        )];
        let info = evaluate("0.3.0", InstallKind::Rpm, &releases);
        assert!(info.update_available);
        assert_eq!(info.download_url, None);
    }

    #[test]
    fn only_formats_the_app_owns_can_self_update() {
        let releases = [with_assets(rel("v0.3.2", None), ALL_ASSETS)];
        let can = |kind| evaluate("0.3.0", kind, &releases).can_self_update;
        assert!(can(InstallKind::AppImage));
        assert!(can(InstallKind::Nsis));
        assert!(can(InstallKind::Dmg));
        assert!(!can(InstallKind::Deb));
        assert!(!can(InstallKind::Rpm));
        assert!(!can(InstallKind::Msi));
        assert!(!can(InstallKind::Unknown));
        // Nothing to install when already up to date.
        assert!(!evaluate("0.3.2", InstallKind::AppImage, &releases).can_self_update);
    }

    #[test]
    fn no_self_update_without_an_updater_manifest() {
        let without_manifest: Vec<&str> = ALL_ASSETS
            .iter()
            .copied()
            .filter(|name| *name != "latest.json")
            .collect();
        let releases = [with_assets(rel("v0.3.2", None), &without_manifest)];
        let info = evaluate("0.3.0", InstallKind::AppImage, &releases);
        assert!(info.update_available);
        assert!(!info.can_self_update);
        // The direct download still works, and is what the UI offers.
        assert!(info.download_url.is_some());
        assert_eq!(info.action, UpdateAction::Download);
    }

    #[test]
    fn action_offers_one_way_to_update_per_install_kind() {
        let releases = [with_assets(rel("v0.3.2", None), ALL_ASSETS)];
        let action = |kind| evaluate("0.3.0", kind, &releases).action;
        assert_eq!(action(InstallKind::AppImage), UpdateAction::Install);
        assert_eq!(action(InstallKind::Nsis), UpdateAction::Install);
        assert_eq!(action(InstallKind::Dmg), UpdateAction::Install);
        assert_eq!(action(InstallKind::Deb), UpdateAction::Download);
        assert_eq!(action(InstallKind::Rpm), UpdateAction::Download);
        assert_eq!(action(InstallKind::Msi), UpdateAction::Download);
        assert_eq!(action(InstallKind::Pacman), UpdateAction::None);
        assert_eq!(action(InstallKind::Unknown), UpdateAction::None);
        assert_eq!(
            evaluate("0.3.2", InstallKind::AppImage, &releases).action,
            UpdateAction::None
        );
    }

    #[test]
    fn a_failed_check_is_flagged_not_reported_as_up_to_date() {
        let info = UpdateInfo::failed("0.3.0", InstallKind::AppImage);
        assert!(info.check_failed);
        assert!(!info.update_available);
        assert_eq!(info.action, UpdateAction::None);
        assert!(!UpdateInfo::none("0.3.0", InstallKind::AppImage).check_failed);
        assert_eq!(info.status_text, "Couldn't check for updates.");
        assert_eq!(
            UpdateInfo::none("0.3.0", InstallKind::AppImage).status_text,
            "Up to date."
        );
    }

    #[test]
    fn pacman_installs_are_told_to_update_through_the_package_manager() {
        let releases = [with_assets(rel("v0.3.2", None), ALL_ASSETS)];
        let info = evaluate("0.3.0", InstallKind::Pacman, &releases);
        assert!(info.update_available);
        assert!(!info.can_self_update);
        assert_eq!(info.download_url, None);
        assert_eq!(
            info.status_text,
            "Version 0.3.2 is available. Update it with your package manager."
        );
    }

    #[test]
    fn pacman_owns_only_files_listed_by_this_apps_package() {
        let db = tempfile::tempdir().unwrap();
        let add = |dir: &str, files: &str| {
            let path = db.path().join(dir);
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("files"), files).unwrap();
        };
        add(
            "dj-usb-tkit-bin-0.6.2-1",
            "%FILES%\nusr/\nusr/bin/\nusr/bin/dj_usb_tkit_desktop\n",
        );
        add("other-app-1.0-1", "%FILES%\nusr/bin/other_app\n");

        let owns = |exe: &str| pacman_owns(db.path(), std::path::Path::new(exe));
        assert!(owns("/usr/bin/dj_usb_tkit_desktop"));
        assert!(!owns("/home/user/Apps/dj_usb_tkit_desktop"));
        // Another package's files don't count.
        assert!(!owns("/usr/bin/other_app"));
        // No pacman database at all (not Arch).
        assert!(!pacman_owns(
            &db.path().join("missing"),
            std::path::Path::new("/usr/bin/dj_usb_tkit_desktop")
        ));
    }

    #[test]
    fn install_kind_serializes_lowercase() {
        assert_eq!(
            serde_json::to_string(&UpdateSeverity::Critical).unwrap(),
            "\"critical\""
        );
        assert_eq!(
            serde_json::to_string(&InstallKind::AppImage).unwrap(),
            "\"appimage\""
        );
        assert_eq!(
            serde_json::to_string(&InstallKind::Nsis).unwrap(),
            "\"nsis\""
        );
    }
}
