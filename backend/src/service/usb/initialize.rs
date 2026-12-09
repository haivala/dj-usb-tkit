//! Initializing a USB stick: the player folders and an empty PDB and eDB
//! shaped like the ones rekordbox writes to a freshly prepared stick.

use super::root::can_write_file_at;
use super::staging::{DbKind, SessionBackup, UsbDatabases, UsbWriteSession, vendor_path};
use super::vendor_compat::{USB_CONTENTS_DIR, VendorDir, vendor_db_dir};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::pdb;
use std::path::Path;

#[cfg(test)]
pub(crate) fn initialize_usb(root: &Path) -> BackendResult<crate::models::InitializeUsbData> {
    initialize_usb_for(None, root)
}

/// Initializes the USB at `root`, with `service`'s parse caches dropped once
/// the databases are written.
pub(crate) fn initialize_usb_for(
    service: Option<&crate::service::BackendService>,
    root: &Path,
) -> BackendResult<crate::models::InitializeUsbData> {
    let write_guard = service.map(crate::service::BackendService::lock_usb_writes);
    if !root.is_dir() {
        return Err(BackendError::Internal(format!(
            "USB root does not exist: {}",
            root.display()
        )));
    }
    if !can_write_file_at(root) {
        return Err(BackendError::Validation(tr::usb_error_read_only_init()));
    }

    // A stick keeps its vendor folder; one without gets the folder its
    // filesystem calls for (see `VendorDir`).
    VendorDir::refresh(root);
    let dirs_to_create = [vendor_db_dir(root), root.join(USB_CONTENTS_DIR)];

    // The day the USB is initialized: the eDB's `property.createdDate` and
    // the t19 template row carry it, as on a USB rekordbox initializes.
    let created_date = chrono::Local::now().format("%Y-%m-%d").to_string();

    let mut created = Vec::new();
    for dir in &dirs_to_create {
        if !dir.exists() {
            std::fs::create_dir_all(dir)?;
            created.push(dir.to_string_lossy().to_string());
        }
    }

    // Create each full-shape database the stick lacks (the PDB baseline, the
    // encrypted eDB), through a write session like every other write: built
    // in the staged copy, then written back to the USB.
    // Staged afresh, as on connect: a local copy left from an earlier
    // session isn't this stick's database.
    let mut session = match (service, write_guard.as_ref()) {
        (Some(service), Some(guard)) => {
            service.usb_write_session(guard, root, SessionBackup::None, &mut Vec::new())
        }
        _ => UsbWriteSession::without_service(root),
    };
    let present = UsbDatabases::on_connect(root);
    let mut created_files = Vec::new();
    for kind in [DbKind::Pdb, DbKind::Edb] {
        if present.as_ref().is_some_and(|dbs| dbs.has(kind)) {
            continue;
        }
        session.create_database(kind, &created_date)?;
        created_files.push(vendor_path(root, kind));
    }
    session.commit()?;
    created.extend(
        created_files
            .iter()
            .map(|file| file.to_string_lossy().to_string()),
    );

    Ok(crate::models::InitializeUsbData {
        path: root.to_string_lossy().into_owned(),
        created_dirs: created,
        status_text: tr::usb_initialized().render(),
    })
}

pub(crate) fn build_fullshape_pdb_bytes(created_date: &str) -> Vec<u8> {
    use crate::pdb::writer::{PdbData, standard_colors, standard_columns_raw, write_pdb};
    let data = PdbData {
        colors: standard_colors(),
        columns_raw_rows: standard_columns_raw(),
        ..PdbData::empty()
    };
    let mut bytes = write_pdb(&data).expect("build empty PDB");
    seed_rb_initialized_history_shape(&mut bytes, created_date);
    // The fresh writer starts seq_counter at 100, leaving seqdb=102 in the template.
    // Reset seqdb to 34 — template max_seqpage is now 31 (from tt=19 seq=31, matching
    // reference exporter template), so seqdb=34 satisfies seqdb > max_seqpage. The additive writer
    // will assign new pages seq=32+ on first export, matching reference export range.
    pdb::file::set_seqdb(&mut bytes, 34);
    bytes
}

fn seed_rb_initialized_history_shape(bytes: &mut [u8], created_date: &str) {
    use crate::pdb::convention::PAGE_SIZE;
    use crate::pdb::file::set_table_ptr_fields;

    if bytes.len() < PAGE_SIZE * 40 {
        return;
    }

    struct PageHeaderFields {
        page_idx: u32,
        table_type: u32,
        next_page: u32,
        seq: u32,
    }

    fn write_data_page(
        bytes: &mut [u8],
        header: PageHeaderFields,
        rows: &[&[u8]],
        rowpf_words: &[u16],
        tranrf_words: &[u16],
    ) {
        let PageHeaderFields {
            page_idx,
            table_type,
            next_page,
            seq,
        } = header;
        let Some(page) = pdb::file::page_mut(bytes, PAGE_SIZE, page_idx) else {
            return;
        };
        page.fill(0);
        pdb::page::set_page_index(page, page_idx);
        pdb::page::set_table_type(page, table_type);
        pdb::page::set_next_page(page, next_page);
        pdb::page::set_seqpage(page, seq);
        pdb::page::set_page_flags(page, pdb::page::SEALED_PAGE_FLAGS);
        let rows: Vec<Vec<u8>> = rows.iter().map(|row| row.to_vec()).collect();
        if !crate::pdb::writer::rewrite_variable_page_rows_in_place(
            bytes, page_idx, &rows, PAGE_SIZE,
        ) {
            return;
        }
        // rekordbox's own rowpf/tranrf bits for the template rows.
        let Some(page) = pdb::file::page_mut(bytes, PAGE_SIZE, page_idx) else {
            return;
        };
        for group in pdb::page::footer_groups(PAGE_SIZE, rows.len()) {
            group.set_rowpf(page, rowpf_words.get(group.index).copied().unwrap_or(0));
            group.set_tranrf(page, tranrf_words.get(group.index).copied().unwrap_or(0));
        }
    }

    // Row order and u4 values match reference exporter history_playlist_rows constants.
    let t17_rows: [[u8; 8]; 22] = [
        [0x0f, 0x00, 0x14, 0x00, 0x06, 0x01, 0x00, 0x00], // u1=15
        [0x10, 0x00, 0x15, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=16
        [0x12, 0x00, 0x17, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=18
        [0x08, 0x00, 0x09, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=8
        [0x09, 0x00, 0x0a, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=9
        [0x0a, 0x00, 0x0b, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=10
        [0x0d, 0x00, 0x0f, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=13
        [0x0e, 0x00, 0x13, 0x00, 0x04, 0x01, 0x00, 0x00], // u1=14
        [0x01, 0x00, 0x01, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=1
        [0x05, 0x00, 0x06, 0x00, 0x05, 0x01, 0x00, 0x00], // u1=5
        [0x06, 0x00, 0x07, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=6
        [0x07, 0x00, 0x08, 0x00, 0x63, 0x01, 0x00, 0x00], // u1=7
        [0x02, 0x00, 0x02, 0x00, 0x02, 0x00, 0x01, 0x00], // u1=2,  u5=1
        [0x03, 0x00, 0x03, 0x00, 0x03, 0x00, 0x02, 0x00], // u1=3,  u5=2
        [0x04, 0x00, 0x04, 0x00, 0x01, 0x00, 0x03, 0x00], // u1=4,  u5=3
        [0x0b, 0x00, 0x0c, 0x00, 0x63, 0x00, 0x04, 0x00], // u1=11, u5=4
        [0x11, 0x00, 0x05, 0x00, 0x63, 0x00, 0x05, 0x00], // u1=17, u5=5
        [0x13, 0x00, 0x16, 0x00, 0x63, 0x00, 0x06, 0x00], // u1=19, u5=6
        [0x14, 0x00, 0x12, 0x00, 0x63, 0x00, 0x07, 0x00], // u1=20, u5=7
        [0x1b, 0x00, 0x1a, 0x00, 0x63, 0x02, 0x08, 0x00], // u1=27, u5=8, u4=2
        [0x18, 0x00, 0x11, 0x00, 0x63, 0x00, 0x09, 0x00], // u1=24, u5=9
        [0x16, 0x00, 0x1b, 0x00, 0x63, 0x05, 0x0a, 0x00], // u1=22, u5=10, u4=5
    ];
    let t18_rows: [[u8; 8]; 17] = [
        [0x01, 0x00, 0x06, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x15, 0x00, 0x07, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x0e, 0x00, 0x08, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x08, 0x00, 0x09, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x09, 0x00, 0x0a, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x0a, 0x00, 0x0b, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x0f, 0x00, 0x0d, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x0d, 0x00, 0x0f, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x17, 0x00, 0x10, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x16, 0x00, 0x11, 0x00, 0x01, 0x00, 0x00, 0x00],
        [0x19, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
        [0x1a, 0x00, 0x01, 0x00, 0x00, 0x02, 0x00, 0x00],
        [0x02, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0x00],
        [0x03, 0x00, 0x03, 0x00, 0x00, 0x04, 0x00, 0x00],
        [0x05, 0x00, 0x04, 0x00, 0x00, 0x05, 0x00, 0x00],
        [0x06, 0x00, 0x05, 0x00, 0x00, 0x06, 0x00, 0x00],
        [0x0b, 0x00, 0x0c, 0x00, 0x00, 0x07, 0x00, 0x00],
    ];

    let t17_refs = t17_rows.iter().map(|r| r.as_slice()).collect::<Vec<_>>();
    let t18_refs = t18_rows.iter().map(|r| r.as_slice()).collect::<Vec<_>>();
    write_data_page(
        bytes,
        PageHeaderFields {
            page_idx: 36,
            table_type: pdb::table::CATEGORY_MENU,
            next_page: 44,
            seq: 4,
        },
        &t17_refs,
        &[0xffff, 0x003f],
        &[0xffff, 0x003f],
    );
    write_data_page(
        bytes,
        PageHeaderFields {
            page_idx: 38,
            table_type: pdb::table::SORT_MENU,
            next_page: 45,
            seq: 5,
        },
        &t18_refs,
        &[0xffff, 0x0001],
        &[0xffff, 0x0001],
    );
    write_data_page(
        bytes,
        PageHeaderFields {
            page_idx: 40,
            table_type: pdb::table::HISTORY,
            next_page: 41,
            seq: 31,
        },
        &[&crate::pdb::t19::t19_template_row(created_date)],
        &[0x0001],
        &[0x0001],
    );

    // Repoint empty-candidate chains to reference export shape.
    set_table_ptr_fields(bytes, pdb::table::COLORS, 42, 13, 14);
    set_table_ptr_fields(bytes, pdb::table::COLUMNS, 43, 33, 34);
    set_table_ptr_fields(bytes, pdb::table::CATEGORY_MENU, 44, 35, 36);
    set_table_ptr_fields(bytes, pdb::table::SORT_MENU, 45, 37, 38);
    set_table_ptr_fields(bytes, pdb::table::HISTORY, 41, 39, 40);

    // Reference baseline increments seq/next on populated colors/columns pages.
    for (page_idx, next, seq) in [(14, 42, 2), (34, 43, 3)] {
        let Some(page) = pdb::file::page_mut(bytes, PAGE_SIZE, page_idx) else {
            continue;
        };
        pdb::page::set_next_page(page, next);
        pdb::page::set_seqpage(page, seq);
    }

    // Keep file-level next-unallocated-page pointer consistent with highest virtual EC.
    pdb::file::set_next_unused_page(bytes, 46);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::BackendError;
    use crate::pdb::reader::parse_pdb;
    use crate::service::usb::root::can_write_file_at;
    use crate::service::usb::root::tests::with_read_only_folder;
    use crate::service::usb::vendor_compat::{
        USB_CONTENTS_DIR, USB_VENDOR_DB_DIR, USB_VENDOR_ROOT_DIR, vendor_pdb_path,
    };

    #[test]
    fn initialize_usb_refuses_a_usb_it_cannot_write() {
        with_read_only_folder(|path| {
            // Root writes anyway, so there's nothing to refuse.
            if can_write_file_at(path) {
                return;
            }
            match initialize_usb(path).unwrap_err() {
                BackendError::Validation(message) => {
                    assert_eq!(
                        message.render_english(),
                        "The USB is read-only, so it can't be initialized."
                    );
                }
                other => panic!("unexpected error: {other:?}"),
            }
            assert_eq!(std::fs::read_dir(path).unwrap().count(), 0);
        });
    }

    #[test]
    fn initialize_usb_creates_structure() {
        let tmp = std::env::temp_dir().join("__test_init_usb__");
        if tmp.exists() {
            std::fs::remove_dir_all(&tmp).ok();
        }
        std::fs::create_dir_all(&tmp).unwrap();

        let result = initialize_usb(&tmp).unwrap();
        assert_eq!(result.path, tmp.to_str().unwrap());
        assert!(!result.created_dirs.is_empty());

        // Verify structure
        assert!(
            tmp.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .is_dir()
        );
        assert!(tmp.join(USB_CONTENTS_DIR).is_dir());
        assert!(
            tmp.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("export.pdb")
                .is_file()
        );
        let parsed = parse_pdb(
            &tmp.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("export.pdb"),
        )
        .expect("parse initialized PDB");
        assert!(
            parsed.tracks.is_empty()
                && parsed.playlist_tree.is_empty()
                && parsed.playlist_entries.is_empty(),
            "initialized PDB should be valid and empty"
        );

        // The t19 template row and the eDB's createdDate both carry today.
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let pdb = std::fs::read(vendor_pdb_path(&tmp)).unwrap();
        let row0 = 40 * 4096 + crate::pdb::page::HEAP_START;
        assert_eq!(&pdb[row0 + 13..row0 + 23], today.as_bytes());
        let property = crate::service::export_helpers::edb_t19_property(&tmp).expect("eDB");
        assert_eq!(property.created_date, today);
        // Both databases start purple.
        assert_eq!(pdb[row0 + 9], crate::pdb::t19::INIT_BACKGROUND_COLOR);
        assert_eq!(
            property.background_color,
            crate::pdb::t19::INIT_BACKGROUND_COLOR
        );

        // Running initialize again should be idempotent (no error)
        let result2 = initialize_usb(&tmp).unwrap();
        assert!(
            result2.created_dirs.is_empty(),
            "second run creates nothing"
        );

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn initialize_usb_writes_pdb_and_edb_through_staging_when_enabled() {
        let usb = tempfile::tempdir().expect("usb tempdir");
        let cache_dir = tempfile::tempdir().expect("cache dir").keep();
        let _guard = crate::service::usb::staging::set_cache_root_for_test(Some(cache_dir));

        let result = initialize_usb(usb.path()).unwrap();
        assert!(!result.created_dirs.is_empty());

        let db_dir = usb.path().join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
        let pdb_usb_path = db_dir.join("export.pdb");
        let edb_usb_path = db_dir.join("exportLibrary.db");
        assert!(pdb_usb_path.is_file(), "PDB must be committed to the USB");
        assert!(edb_usb_path.is_file(), "eDB must be committed to the USB");
        parse_pdb(&pdb_usb_path).expect("committed PDB must parse");
        rusqlite::Connection::open(&edb_usb_path).expect("committed eDB must open");

        // No leftover atomic-commit temp files beside either database.
        let leftover_tmp = std::fs::read_dir(&db_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains("tmp-"));
        assert!(
            !leftover_tmp,
            "atomic commit must not leave a temp file behind"
        );

        // Both files must actually have gone through the local cache, not
        // just been written straight to the USB.
        let staged_pdb =
            crate::service::usb::staging::stage_pdb(usb.path()).expect("stage pdb after init");
        let staged_edb =
            crate::service::usb::staging::stage_edb(usb.path()).expect("stage edb after init");
        assert_ne!(
            staged_pdb, pdb_usb_path,
            "PDB should be staged to a local cache path"
        );
        assert_ne!(
            staged_edb, edb_usb_path,
            "eDB should be staged to a local cache path"
        );
        assert_eq!(
            std::fs::read(&staged_pdb).unwrap(),
            std::fs::read(&pdb_usb_path).unwrap()
        );
        assert_eq!(
            std::fs::read(&staged_edb).unwrap(),
            std::fs::read(&edb_usb_path).unwrap()
        );

        // Re-staging must not need to re-copy: the write-back already
        // recorded the synced state, so the cached copy is trusted as-is.
        let mtime_before = std::fs::metadata(&staged_edb).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let staged_edb_again =
            crate::service::usb::staging::stage_edb(usb.path()).expect("stage edb again");
        let mtime_after = std::fs::metadata(&staged_edb_again)
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(
            mtime_before, mtime_after,
            "unchanged USB source after init should not trigger a re-copy"
        );
    }

    #[test]
    fn initialize_usb_recovers_when_usb_wiped_but_local_cache_is_stale() {
        let usb = tempfile::tempdir().expect("usb tempdir");
        let cache_dir = tempfile::tempdir().expect("cache dir").keep();
        let _guard = crate::service::usb::staging::set_cache_root_for_test(Some(cache_dir));

        // First init: populates both the USB and the local cache with a
        // full PDB/eDB.
        initialize_usb(usb.path()).unwrap();

        // Simulate the user manually deleting PIONEER and Contents directly
        // on the USB, then reconnecting -- the local cache directory (same
        // identity, since it's the same mount path) is left untouched and
        // now holds a stale, fully-populated eDB.
        std::fs::remove_dir_all(usb.path().join(USB_VENDOR_ROOT_DIR)).unwrap();
        std::fs::remove_dir_all(usb.path().join(USB_CONTENTS_DIR)).unwrap();

        // Re-initializing must succeed, not fail with a stale-schema DB error.
        let result =
            initialize_usb(usb.path()).expect("re-initialize after manual wipe should succeed");
        assert!(!result.created_dirs.is_empty());

        let edb_usb_path = usb
            .path()
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db");
        let conn = crate::edb::open_edb_rw_at(&edb_usb_path).expect("re-created eDB must open");
        let content_count: i64 = conn
            .query_row("SELECT count(*) FROM content", [], |row| row.get(0))
            .expect("content table must exist and be queryable");
        assert_eq!(content_count, 0, "re-created eDB should be freshly empty");
    }

    #[test]
    fn t19_property_keeps_the_app_version_whatever_the_edb_says() {
        // rekordbox 7 says `10000` in `dbVersion` while its t19 rows keep
        // `"1000"`; t19 never takes the eDB's.
        let tmp = tempfile::tempdir().expect("tempdir");
        initialize_usb(tmp.path()).expect("initialize usb");
        let db_path = tmp
            .path()
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db");
        let conn = crate::edb::open_edb_rw_at(&db_path).expect("open exportLibrary.db");
        conn.execute(
            "UPDATE property SET dbVersion = '10000', deviceName = 'Stick'",
            [],
        )
        .expect("update property");
        drop(conn);
        let property = crate::service::export_helpers::edb_t19_property(tmp.path()).expect("eDB");
        assert_eq!(property.db_version, crate::pdb::t19::T19_DB_VERSION);
        assert_eq!(property.device_name.as_deref(), Some("Stick"));
    }

    #[test]
    fn initialize_usb_seeds_reference_menu_defaults() {
        let tmp = tempfile::tempdir().expect("tempdir");
        initialize_usb(tmp.path()).expect("initialize usb");

        let db_path = tmp
            .path()
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db");
        let conn = crate::edb::open_edb_rw_at(&db_path).expect("open exportLibrary.db");

        let db_version: String = conn
            .query_row("SELECT dbVersion FROM property LIMIT 1", [], |row| {
                row.get(0)
            })
            .expect("property row");
        assert_eq!(db_version, "10000");

        let menu_rows = conn
            .prepare("SELECT menuItem_id, kind, name FROM menuItem ORDER BY menuItem_id")
            .expect("prepare menuItem")
            .query_map([], |row| {
                Ok((
                    row.get::<_, i32>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .expect("query menuItem")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect menuItem");
        assert_eq!(
            menu_rows.iter().find(|(id, _, _)| *id == 17),
            Some(&(17, 132, "\u{FFFA}PLAYLIST\u{FFFB}".to_string()))
        );
        assert_eq!(
            menu_rows.iter().find(|(id, _, _)| *id == 5),
            Some(&(5, 133, "\u{FFFA}BPM\u{FFFB}".to_string()))
        );

        let category_rows = conn
            .prepare("SELECT category_id, menuItem_id, sequenceNo, isVisible FROM category ORDER BY category_id")
            .expect("prepare category")
            .query_map([], |row| {
                Ok((
                    row.get::<_, i32>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, i32>(2)?,
                    row.get::<_, i32>(3)?,
                ))
            })
            .expect("query category")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect category");
        // Init must produce the default visible set: 10 visible
        // (ARTIST/ALBUM/TRACK/KEY/PLAYLIST/HISTORY/SEARCH/MATCHING/FOLDER/
        // DATE ADDED) and 12 hidden, mirrored on the PDB side so older and
        // newer players see the same menu out of the box.
        assert_eq!(
            category_rows.len(),
            22,
            "expected 22 category rows in default layout"
        );
        let visible = category_rows
            .iter()
            .filter(|(_, _, _, vis)| *vis == 1)
            .count();
        assert_eq!(visible, 10, "default has 10 visible category rows");
        // Spot-check key rows.
        assert_eq!(
            category_rows.iter().find(|(id, _, _, _)| *id == 5),
            Some(&(5, 17, 5, 1)),
            "PLAYLIST visible at seq 5"
        );
        assert_eq!(
            category_rows.iter().find(|(id, _, _, _)| *id == 27),
            Some(&(27, 22, 10, 1)),
            "DATE ADDED visible at seq 10"
        );
        assert_eq!(
            category_rows.iter().find(|(id, _, _, _)| *id == 1),
            Some(&(1, 1, 0, 0)),
            "GENRE hidden by default"
        );

        let sort_rows = conn
            .prepare("SELECT sort_id, menuItem_id, sequenceNo, isVisible, isSelectedAsSubColumn FROM sort ORDER BY sort_id")
            .expect("prepare sort")
            .query_map([], |row| {
                Ok((
                    row.get::<_, i32>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, i32>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, i32>(4)?,
                ))
            })
            .expect("query sort")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect sort");
        assert_eq!(
            sort_rows.iter().find(|(id, _, _, _, _)| *id == 0),
            Some(&(0, 25, 1, 1, 0))
        );
        assert_eq!(
            sort_rows.iter().find(|(id, _, _, _, _)| *id == 12),
            Some(&(12, 11, 7, 1, 0))
        );
        assert_eq!(
            sort_rows.iter().find(|(id, _, _, _, _)| *id == 17),
            Some(&(17, 22, 0, 0, 0))
        );
    }
}
