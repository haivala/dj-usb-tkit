//! The schema versions this crate writes, and the Engine DJ versions that
//! read them.

/// A library schema version, by its number (`Information.schemaVersionMajor`,
/// `...Minor`, `...Patch`). A player reads its own version and older ones,
/// and converts an older library to its own the first time it sees it (for
/// good: older players can't read it after that). A newer library it refuses:
/// it shows the files only, without playlists or performance data.
///
/// Only the versions in [`SchemaVersion::SUPPORTED`] can be made
/// ([`SchemaVersion::new`]); each has its DDL as the players write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SchemaVersion {
    major: i64,
    minor: i64,
    patch: i64,
}

/// What differs between the versions, besides the number.
struct Spec {
    major: i64,
    minor: i64,
    patch: i64,
    /// `PRAGMA user_version`, as the players set it.
    user_version: i64,
    m: &'static str,
    hm: &'static str,
    /// `sm.db` and `stm.db` (the same in both).
    stm: &'static str,
}

const SPECS: &[Spec] = &[
    Spec {
        major: 2,
        minor: 21,
        patch: 0,
        user_version: 0,
        m: include_str!("schema/2.21.0/m.sql"),
        hm: include_str!("schema/2.21.0/hm.sql"),
        stm: include_str!("schema/2.21.0/stm.sql"),
    },
    Spec {
        major: 3,
        minor: 0,
        patch: 2,
        user_version: 4_194_305,
        m: include_str!("schema/3.0.2/m.sql"),
        hm: include_str!("schema/3.0.2/hm.sql"),
        stm: include_str!("schema/3.0.2/stm.sql"),
    },
];

impl SchemaVersion {
    /// 2.21.0, Engine DJ 3.1 to 3.4; Engine 4.0 reads it too. The track
    /// blobs are `Track` columns; `PerformanceData` is a view over them.
    pub const V2_21_0: Self = Self::known(2, 21, 0);
    /// 3.0.2, Engine DJ 4.5 and 5.0 (4.1 to 4.3 write 3.0.0 and 3.0.1).
    /// `PerformanceData` is a table of its own.
    pub const V3_0_2: Self = Self::known(3, 0, 2);
    /// Every version this crate writes, oldest first.
    pub const SUPPORTED: [Self; 2] = [Self::V2_21_0, Self::V3_0_2];
    /// The newest version this crate writes.
    pub const LATEST: Self = Self::V3_0_2;

    const fn known(major: i64, minor: i64, patch: i64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// The version numbered `major.minor.patch`; `None` when this crate
    /// can't write it.
    pub fn new(major: i64, minor: i64, patch: i64) -> Option<Self> {
        let version = Self::known(major, minor, patch);
        Self::SUPPORTED.contains(&version).then_some(version)
    }

    /// The version to write for a library already numbered `major.minor.patch`
    /// (from [`crate::read_schema_version`]): the newest one this crate writes
    /// that isn't newer, so the players that read the library still do (a
    /// player converts an older one to its own). The oldest one for a library
    /// older than all of them, which its players can't read either way.
    pub fn for_existing(major: i64, minor: i64, patch: i64) -> Self {
        let existing = Self::known(major, minor, patch);
        Self::SUPPORTED
            .into_iter()
            .filter(|version| *version <= existing)
            .max()
            .unwrap_or(Self::SUPPORTED[0])
    }

    pub fn major(self) -> i64 {
        self.major
    }

    pub fn minor(self) -> i64 {
        self.minor
    }

    pub fn patch(self) -> i64 {
        self.patch
    }

    /// `(major, minor, patch)`.
    pub fn number(self) -> (i64, i64, i64) {
        (self.major, self.minor, self.patch)
    }

    fn spec(self) -> &'static Spec {
        SPECS
            .iter()
            .find(|spec| (spec.major, spec.minor, spec.patch) == self.number())
            .expect("a SchemaVersion is always one in SPECS")
    }

    pub(crate) fn user_version(self) -> i64 {
        self.spec().user_version
    }

    /// The DDL of `m.db`.
    pub(crate) fn m_schema(self) -> &'static str {
        self.spec().m
    }

    /// The DDL of `hm.db`, the play history.
    pub(crate) fn hm_schema(self) -> &'static str {
        self.spec().hm
    }

    /// The DDL of `sm.db` and `stm.db`.
    pub(crate) fn stm_schema(self) -> &'static str {
        self.spec().stm
    }

    /// 2.x: the track blobs are `Track` columns (`PerformanceData` a view),
    /// the overview carries its entry count twice and the beat data 9 more
    /// zero bytes. 3.x: `trackData` carries 24 more zero bytes.
    pub(crate) fn is_v2(self) -> bool {
        self.major == 2
    }
}

impl Default for SchemaVersion {
    fn default() -> Self {
        Self::LATEST
    }
}

impl std::fmt::Display for SchemaVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}
