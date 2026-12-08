//! Player counter snapshot: the table/page signals players read first.

use super::*;
use crate::i18n::{Text, tr};
use crate::pdb;

pub(super) fn first_data_page_signal(
    bytes: &[u8],
    page_size: usize,
    chain: &[u32],
) -> Option<PlayerPageSignal> {
    let page = *chain.get(1)?;
    let off = page_offset(page, page_size)?;
    // Fields past the file's end read as 0.
    let bytes_of_page = bytes
        .get(off..off.saturating_add(page_size))
        .unwrap_or_default();
    let slot_byte = |at: usize| {
        bytes_of_page
            .get(pdb::page::SLOT_COUNTS_AT + at)
            .copied()
            .unwrap_or(0)
    };
    // The footer group at the page's end (slots 0-15).
    let group0 = pdb::page::footer_groups(bytes_of_page.len(), pdb::page::GROUP_SLOTS).next();
    Some(PlayerPageSignal {
        page,
        seq: pdb::page::seqpage(bytes_of_page).unwrap_or(0),
        nrs: slot_byte(0),
        u3: slot_byte(1),
        num_rl: pdb::page::read_transaction_header(bytes_of_page).1,
        rowpf0: group0.map_or(0, |group| group.rowpf(bytes_of_page)),
        tranrf0: group0.map_or(0, |group| group.tranrf(bytes_of_page)),
    })
}

pub(super) fn table_signal(
    bytes: &[u8],
    page_size: usize,
    table_type: u32,
) -> Option<PlayerTableSignal> {
    let (ec, first, last) = table_ptr_fields(bytes, table_type)?;
    let chain = collect_chain(bytes, page_size, first, last);
    let data_page = first_data_page_signal(bytes, page_size, &chain);
    Some(PlayerTableSignal {
        table_type,
        ec,
        first,
        last,
        chain_len: chain.len(),
        data_page,
    })
}

pub(super) fn compute_player_counter_snapshot(
    pdb_path: &std::path::Path,
    parsed: &crate::pdb::reader::ParsedPdb,
    property: Option<&crate::pdb::t19::T19Property>,
) -> Option<PlayerCounterSnapshot> {
    let bytes = std::fs::read(pdb_path).ok()?;
    let page_size = crate::pdb::file::pdb_page_size(&bytes).ok()?;

    let t00_tracks = parsed.tracks.len();
    let t08_entries = parsed.playlist_entries.len();
    let playlist_count_candidate = parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder)
        .count();

    let t11 = table_signal(&bytes, page_size, pdb::table::HISTORY_PLAYLISTS)?;
    let t12 = table_signal(&bytes, page_size, pdb::table::HISTORY_ENTRIES)?;
    let t17 = table_signal(&bytes, page_size, pdb::table::CATEGORY_MENU)?;
    let t18 = table_signal(&bytes, page_size, pdb::table::SORT_MENU)?;
    let t19 = table_signal(&bytes, page_size, pdb::table::HISTORY)?;

    let t19_shape_suggests_runtime = t19.chain_len >= 3
        || t19
            .data_page
            .as_ref()
            .map(|p| p.nrs > 1 || p.num_rl > 0 || p.rowpf0 != 0x0001)
            .unwrap_or(false);
    let song_count_candidate = if t19_shape_suggests_runtime {
        t00_tracks
    } else {
        0
    };

    let t19_template_state =
        crate::pdb::t19::t19_sync_target(&bytes, page_size, t00_tracks, property).is_some();

    let baseline_init_like = t11.ec == 24
        && t11.first == 23
        && t11.last == 23
        && t12.ec == 26
        && t12.first == 25
        && t12.last == 25
        && t17.ec == 44
        && t17.first == 35
        && t17.last == 36
        && t18.ec == 45
        && t18.first == 37
        && t18.last == 38
        && t19.ec == 41
        && t19.first == 39
        && t19.last == 40;

    let shape_mode = if t19_shape_suggests_runtime {
        "runtime".to_string()
    } else if baseline_init_like {
        "baseline-init".to_string()
    } else {
        "unknown".to_string()
    };

    let confidence = if t19_shape_suggests_runtime {
        "high".to_string()
    } else if t00_tracks > 0 {
        "medium".to_string()
    } else {
        "low".to_string()
    };

    Some(PlayerCounterSnapshot {
        playlist_count_candidate,
        song_count_candidate,
        confidence,
        shape_mode,
        baseline_init_like,
        t19_template_state,
        t00_tracks,
        t08_entries,
        t11,
        t12,
        t17,
        t18,
        t19,
    })
}

/// Label of the template-state t19 check. Listed under the PDB display
/// section, so it drives the "Older Pioneer players" overview line.
pub(super) const T19_TEMPLATE_STATE_LABEL: fn() -> Text = tr::diagnostics_check_history_page;

/// Renders a `PlayerCounterSnapshot` as the "Player Counter Snapshot"
/// `DiagSection` (previously assembled in `vanilla-ui/components/usb/actions.mjs`
/// `renderDiagnosticsReport`). Every check is informational (`PASS`) except a
/// a t19 that doesn't match the USB, which is a `WARN` (players show a wrong track count but
/// still work); the section status is `PASS` only
/// at high confidence.
pub(super) fn player_counter_snapshot_section(cdj: &PlayerCounterSnapshot) -> DiagSection {
    let t19_line = match cdj.t19.data_page.as_ref() {
        Some(page) => format!(
            "t19 ec={} chain={} p{} nrs={} num_rl={} rowpf0=0x{:04x} tranrf0=0x{:04x}",
            cdj.t19.ec,
            cdj.t19.chain_len,
            page.page,
            page.nrs,
            page.num_rl,
            page.rowpf0,
            page.tranrf0,
        ),
        None => format!("t19 ec={} chain={}", cdj.t19.ec, cdj.t19.chain_len),
    };
    let history_pointers = format!(
        "t11 {}-{} ec={} | t12 {}-{} ec={} | t17 {}-{} ec={} | t18 {}-{} ec={}",
        cdj.t11.first,
        cdj.t11.last,
        cdj.t11.ec,
        cdj.t12.first,
        cdj.t12.last,
        cdj.t12.ec,
        cdj.t17.first,
        cdj.t17.last,
        cdj.t17.ec,
        cdj.t18.first,
        cdj.t18.last,
        cdj.t18.ec,
    );
    let info = |label: Text, detail: String| DiagCheck::new(label, DiagStatus::Pass, detail);
    let mut checks = Vec::new();
    if cdj.t19_template_state {
        checks.push(DiagCheck::new(
            T19_TEMPLATE_STATE_LABEL(),
            DiagStatus::Warn,
            tr::diagnostics_check_history_page_mismatch(),
        ));
    }
    checks.extend([
        info(
            tr::diagnostics_check_predicted_counter(),
            tr::diagnostics_check_predicted_counter_detail(
                cdj.playlist_count_candidate,
                cdj.song_count_candidate,
                &cdj.confidence,
            )
            .render(),
        ),
        info(
            tr::diagnostics_check_shape_mode(),
            tr::diagnostics_check_shape_mode_detail(
                &cdj.shape_mode,
                if cdj.baseline_init_like {
                    tr::diagnostics_check_yes()
                } else {
                    tr::diagnostics_check_no()
                },
            )
            .render(),
        ),
        info(
            tr::diagnostics_check_cross_check(),
            tr::diagnostics_check_cross_check_detail(cdj.t00_tracks, cdj.t08_entries).render(),
        ),
        info(tr::diagnostics_check_history_pointers(), history_pointers),
        info(tr::diagnostics_check_primitive_signal(), t19_line),
    ]);
    DiagSection {
        key: "",
        title: "Player Counter Snapshot".to_string(),
        status: if cdj.confidence.eq_ignore_ascii_case("high") {
            DiagStatus::Pass
        } else {
            DiagStatus::Warn
        },
        checks,
        counts: None,
    }
}
