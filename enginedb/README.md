# enginedb

Reads and writes the Engine DJ library (`Engine Library/Database2/*.db`) that
Engine OS players (Denon Prime, Numark Mixstream) read from a USB drive.

- Writes `m.db`, the library, from tracks (with beat grid, overview waveform,
  hot cues and main cue), playlists and album art.
- Creates `hm.db`, `sm.db` and `stm.db` and the `OverviewData` folders the
  players expect, and keeps the play history in `hm.db`.
- Writes schema **2.21.0** (Engine DJ 3.1 to 4.0) or **3.0.2** (Engine DJ 4.5
  and 5.0), each with the DDL a player of that version writes. The version is
  a number: `SchemaVersion::new(3, 0, 2)`.
- Converts the companion databases when the version changes, keeping their
  rows.
- Reads what a rebuild keeps from an existing library: its uuid, track ids and
  play state.

```rust
use enginedb::{EngineLibrary, SchemaVersion, engine_db_dir, ensure_aux_dbs, write_engine_m_db};

fn main() -> Result<(), enginedb::EngineError> {
    let dir = engine_db_dir(std::path::Path::new("/media/USB"));
    let library = EngineLibrary {
        schema: SchemaVersion::new(2, 21, 0).expect("a version this crate writes"),
        db_uuid: "00000000-0000-0000-0000-000000000000".into(),
        ..EngineLibrary::default()
    };
    write_engine_m_db(&dir, &library)?;
    ensure_aux_dbs(&dir, &library.db_uuid, library.schema)
}
```

SQLite comes through `rusqlite`; turn on the `bundled` feature to build it
from source.

Format notes: `docs/ENGINE_DJ.md` in the repository.

## License

MIT
