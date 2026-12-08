//! Whole-file writer: encodes a `PdbData` into pages and assembles a
//! complete `export.pdb` with no template dependency.

use super::*;
use crate::pdb::file::TablePointer;

// ── Row Encoding ─────────────────────────────────────────────────────────────
//
// The rows themselves are built by `pdb::encoding`.

fn push_rows<T>(dst: &mut Vec<Vec<u8>>, src: &[T], mut encode: impl FnMut(&T) -> Vec<u8>) {
    dst.extend(src.iter().map(&mut encode));
}

fn push_try_rows<T>(
    dst: &mut Vec<Vec<u8>>,
    src: &[T],
    mut encode: impl FnMut(&T) -> BackendResult<Vec<u8>>,
) -> BackendResult<()> {
    for row in src {
        dst.push(encode(row)?);
    }
    Ok(())
}

/// Encode all tables in PdbData into raw row bytes, indexed by table type.
fn encode_all_tables(data: &PdbData) -> BackendResult<[Vec<Vec<u8>>; 20]> {
    let mut tables: [Vec<Vec<u8>>; 20] = Default::default();

    // t00: tracks
    push_try_rows(&mut tables[0], &data.tracks, |track| {
        encode_track_row(track)
    })?;
    // t01: genres
    push_rows(&mut tables[1], &data.genres, |g| {
        encode_genre_row(g.id, &g.name)
    });
    // t02: artists
    push_rows(&mut tables[2], &data.artists, |a| {
        encode_artist_row(a.id, &a.name)
    });
    // t03: albums
    push_rows(&mut tables[3], &data.albums, |a| {
        encode_album_row(a.id, &a.name, a.artist_id)
    });
    // t04: labels
    push_rows(&mut tables[4], &data.labels, |l| {
        encode_label_row(l.id, &l.name)
    });
    // t05: keys
    push_rows(&mut tables[5], &data.keys, |k| {
        encode_key_row(k.id, &k.name)
    });
    // t06: colors
    push_rows(&mut tables[6], &data.colors, encode_color_row);
    // t07: playlist tree
    push_rows(&mut tables[7], &data.playlist_tree, |p| {
        encode_playlist_tree_row(p.id, p.parent_id, p.sort_order, p.is_folder, &p.name)
    });
    // t08: playlist entries
    push_rows(&mut tables[8], &data.playlist_entries, |e| {
        encode_playlist_entry_row(e.entry_index, e.track_id, e.playlist_id)
    });
    // t09-t12: always empty (tables 9, 10, 11, 12)
    // t13: artwork
    push_rows(&mut tables[13], &data.artwork, |a| {
        encode_artwork_row(a.id, &a.path)
    });
    // t14-t15: always empty
    // t16: columns (raw pass-through)
    tables[16] = data.columns_raw_rows.clone();
    // t17: history playlists
    push_rows(&mut tables[17], &data.history_playlists, |h| {
        encode_genre_row(h.id, &h.name)
    }); // same format as genre
    // t18: history entries
    push_rows(
        &mut tables[18],
        &data.history_entries,
        encode_history_entry_row,
    );
    // t19: history. A library with tracks never keeps the empty-device
    // template's single row: it gets the ring rekordbox keeps for that many
    // tracks and the eDB's `property` row (or, without one, what the
    // template row carries), the same as the additive writer's sync. Real
    // history (more than one row) passes through.
    let track_count = u32::try_from(data.tracks.len()).unwrap_or(u32::MAX);
    let template_property = |row0: &[u8]| {
        data.t19_property
            .clone()
            .or_else(|| T19Property::from_template_row(row0))
    };
    tables[19] = match data.history_raw_rows.as_slice() {
        [] if track_count > 0 => match template_property(&T19_TEMPLATE_ROW) {
            Some(prop) => t19_ring_rows(&prop, track_count),
            None => Vec::new(),
        },
        [row0] if track_count > 0 => match template_property(row0) {
            Some(prop) => t19_ring_rows(&prop, track_count),
            None => data.history_raw_rows.clone(),
        },
        _ => data.history_raw_rows.clone(),
    };

    Ok(tables)
}

// ── Page Building ────────────────────────────────────────────────────────────

/// Pack encoded rows into one or more data pages.
/// Returns a list of complete 4096-byte pages plus any warnings produced
/// while packing (e.g. rows skipped because they were too large to fit on a
/// single page). page_index and next_page fields are NOT set here (set by
/// assembler).
///
/// Rows that cannot fit on any page on their own (e.g. a track row with
/// pathological field lengths) are skipped with a structured warning rather
/// than panicking — they would not load on a real player either.
pub(super) fn pack_rows_into_pages(
    table_type: u32,
    rows: &[Vec<u8>],
    seq_counter: &mut u32,
) -> (Vec<Vec<u8>>, Vec<String>) {
    let mut warnings = Vec::<String>::new();
    if rows.is_empty() {
        return (Vec::new(), warnings);
    }

    // Active (last) page uses 0x34 for tables that track current-transaction state.
    // All full preceding pages are sealed (0x24) with settled-transaction footer.
    // Reference format: DJ software rejects tables where multiple pages
    // have flags=0x34 simultaneously.
    let active_pf = page_flags_for_table(table_type);
    let mut pages: Vec<Vec<u8>> = Vec::new();
    let mut current_rows: Vec<&[u8]> = Vec::new();
    let mut current_heap_used = 0usize;

    let solo_capacity = PAGE_SIZE.saturating_sub(HEAP_START + footer_size(1));

    let mut next_seq = || {
        let s = *seq_counter;
        *seq_counter += 1;
        s
    };

    for (idx, row) in rows.iter().enumerate() {
        let aligned_len = align4(row.len());
        if row.len() > solo_capacity {
            let msg = format!(
                "pdb-writer: skipping oversized row {idx} in table {table_type} ({} bytes; max {} per page)",
                row.len(),
                solo_capacity
            );
            crate::logging::debug("pdb-writer", &msg);
            warnings.push(msg);
            continue;
        }
        let new_footer = footer_size(current_rows.len() + 1);
        let needed = HEAP_START + current_heap_used + aligned_len + new_footer;

        if (needed > PAGE_SIZE || current_rows.len() >= MAX_ROWS_PER_PAGE)
            && !current_rows.is_empty()
        {
            // First flushed page keeps the active flag (reference exporter convention:
            // the baseline/template page stays ACTV). All subsequent overflow flushes
            // are sealed (0x24, committed-transaction footer).
            let pf = if pages.is_empty() {
                active_pf
            } else {
                pdb::page::SEALED_PAGE_FLAGS
            };
            pages.push(build_data_page(
                table_type,
                pf,
                next_seq(),
                &current_rows,
                true,
            ));
            current_rows.clear();
            current_heap_used = 0;
        }

        current_rows.push(row);
        current_heap_used += aligned_len;
    }

    if !current_rows.is_empty() {
        // Only/first page: ACTV. Any overflow tail page: SEAL (0x24).
        // Reference exporter convention: the initial (baseline) page
        // is active, while overflow additions are sealed/committed.
        let last_pf = if pages.is_empty() {
            active_pf
        } else {
            pdb::page::SEALED_PAGE_FLAGS
        };
        pages.push(build_data_page(
            table_type,
            last_pf,
            next_seq(),
            &current_rows,
            false,
        ));
    }
    (pages, warnings)
}

/// Build a single data page from rows.
///
/// `seq` is the per-page transaction-commit sequence number written at
/// offset 0x10. Callers should pass an incrementing counter so data pages
/// don't all collapse to `seq=1` (which player firmware appears to validate).
///
/// `sealed`: when `true` the page uses the settled-transaction footer
/// `(u5=1, num_rl=nrs-1)` regardless of table type. Use `true` for every
/// full page except the last in a table chain. The last (active) page uses
/// `false` so `data_page_footer_fields` supplies the per-table convention.
pub(super) fn build_data_page(
    table_type: u32,
    pf: u8,
    seq: u32,
    rows: &[&[u8]],
    sealed: bool,
) -> Vec<u8> {
    let mut page = vec![0u8; PAGE_SIZE];

    // Common header — page_index and next_page set by assembler
    pdb::page::set_table_type(&mut page, table_type);
    pdb::page::set_seqpage(&mut page, seq);
    if table_type == pdb::table::HISTORY {
        write_t19_slot_counts(&mut page, rows.len());
    } else {
        pdb::page::write_slot_counts(&mut page, rows.len(), rows.len());
    }
    pdb::page::set_page_flags(&mut page, pf);

    // Data page extended header (0x20-0x27)
    let trc = rows.len() as u16;
    let (u5, num_rl) = if sealed {
        // Settled-transaction format: all rows treated as pre-existing.
        // Reference exports use (1, nrs-1) for full non-last pages of every table type.
        (1u16, trc.saturating_sub(1))
    } else {
        data_page_footer_fields(table_type, trc)
    };
    pdb::page::write_transaction_header(&mut page, u5, num_rl);

    // Write rows into heap with 4-byte alignment. `pack_rows_into_pages` is
    // responsible for never handing us a set of rows that exceeds page size;
    // this loop defensively checks bounds so a sizing miscalculation surfaces
    // as a dropped row + log line instead of a panic.
    let mut heap_offset = 0usize;
    let mut row_offsets: Vec<u16> = Vec::with_capacity(rows.len());
    for row in rows {
        let row_slot = row_offsets.len();
        let mut row_bytes = row.to_vec();
        apply_page_local_index_shift(table_type, &mut row_bytes, row_slot);
        let start = HEAP_START + heap_offset;
        if start.saturating_add(row_bytes.len()) > PAGE_SIZE {
            crate::logging::debug(
                "pdb-writer",
                format!(
                    "dropping row in table {table_type} that does not fit on page ({} bytes at offset {})",
                    row_bytes.len(),
                    start
                ),
            );
            continue;
        }
        row_offsets.push(heap_offset as u16);
        page[start..start + row_bytes.len()].copy_from_slice(&row_bytes);
        heap_offset += align4(row_bytes.len());
    }

    // Used: the heap with its alignment padding; free: up to the footer.
    let ft_size = footer_size(rows.len());
    let free = PAGE_SIZE.saturating_sub(HEAP_START + heap_offset + ft_size);
    pdb::page::set_heap_sizes(&mut page, heap_offset as u16, free as u16);

    // Row index footer: grows backward from page end (see `pdb::page`).
    pdb::page::write_footer_all_present(&mut page, &row_offsets);

    // Re-stamp u5/num_rl/tranrf to the per-table convention.
    // `write_footer_all_present` above left every group's rowpf/tranrf at
    // "all rows active", which is only correct for `(trc, 0)`-family tables.
    // A sealed page already forced `(u5, num_rl) = (1, trc-1)` above
    // regardless of table type, so pass table 0's convention (also `(1,
    // trc-1)`) here to get the matching single-bit tranrf shape for it too.
    if !row_offsets.is_empty() {
        let conv_table = if sealed { 0 } else { table_type };
        apply_page_footer_convention(&mut page, conv_table, row_offsets.len());
    }

    page
}

// ── File Assembly ────────────────────────────────────────────────────────────

fn baseline_sentinel_page(table_type: u32) -> u32 {
    1 + table_type * 2
}

fn baseline_payload_page(table_type: u32) -> u32 {
    baseline_sentinel_page(table_type) + 1
}

fn set_page_indices(page: &mut [u8], page_index: u32, next_page: u32) {
    pdb::page::set_page_index(page, page_index);
    pdb::page::set_next_page(page, next_page);
}

/// The page `index` of the file being assembled.
fn page_mut(file: &mut [u8], index: u32) -> &mut [u8] {
    let offset = index as usize * PAGE_SIZE;
    &mut file[offset..offset + PAGE_SIZE]
}

fn write_page_to_baseline_slot(file: &mut [u8], page_index: u32, page: &[u8]) {
    let offset = page_index as usize * PAGE_SIZE;
    file[offset..offset + PAGE_SIZE].copy_from_slice(page);
}

/// Write a complete PDB file from a PdbData model.
///
/// Backwards-compatible entry point. Any warnings produced while packing
/// rows are emitted to stderr and otherwise dropped; callers that need
/// structured warnings (e.g. surfaced in the export response so they reach
/// the Event Log in the UI) should use [`write_pdb_with_warnings`] instead.
pub fn write_pdb(data: &PdbData) -> BackendResult<Vec<u8>> {
    let (bytes, _warnings) = write_pdb_with_warnings(data)?;
    Ok(bytes)
}

/// Write a complete PDB file from a PdbData model and return any warnings
/// produced while packing rows (e.g. tracks dropped because their encoded
/// row exceeded a single PDB page).
pub(crate) fn write_pdb_with_warnings(data: &PdbData) -> BackendResult<(Vec<u8>, Vec<String>)> {
    let encoded = encode_all_tables(data)?;
    let mut warnings = Vec::<String>::new();

    let mut file: Vec<u8> = Vec::new();
    let mut table_pointers: Vec<TablePointer> = Vec::with_capacity(20);

    // Page 0: file header, plus canonical baseline pages 1..40.
    // Keep the baseline table layout stable and append growth afterward so
    // late legacy tables (notably t16..t19) never get shifted by earlier growth.
    let baseline_page_count = 1 + pdb::table::COUNT as usize * 2;
    file.resize(baseline_page_count * PAGE_SIZE, 0);
    let mut page_idx: u32 = baseline_page_count as u32;

    // Per-page transaction sequence counter. Starts well above 1 (the value
    // sentinel/index pages keep) so that every data page across every table
    // gets a distinct, non-default seq. player firmware appears to validate that
    // an export's data pages are not all collapsed to seq=1.
    let mut seq_counter: u32 = 100;

    for table_type in 0..pdb::table::COUNT {
        let rows = &encoded[table_type as usize];
        let (data_pages, table_warnings) = pack_rows_into_pages(table_type, rows, &mut seq_counter);
        warnings.extend(table_warnings);

        let sentinel_idx = baseline_sentinel_page(table_type);
        let baseline_idx = baseline_payload_page(table_type);
        let sentinel = build_sentinel_page(
            sentinel_idx,
            table_type,
            baseline_idx,
            !data_pages.is_empty(),
        );
        write_page_to_baseline_slot(&mut file, sentinel_idx, &sentinel);

        if data_pages.is_empty() {
            // Empty table: keep the canonical blank payload page zeroed.
            table_pointers.push(TablePointer {
                table_type,
                empty_candidate: 0, // set later
                first_page: sentinel_idx,
                last_page: sentinel_idx, // reference exports: last = sentinel for empty tables
            });
        } else {
            // Table with data: first data page always occupies the canonical
            // baseline payload slot. Overflow pages, if any, are appended later.
            let mut first_page = data_pages[0].clone();
            let baseline_next = if data_pages.len() > 1 { page_idx } else { 0 };
            set_page_indices(&mut first_page, baseline_idx, baseline_next);
            // Multi-page tt=0 chains: ALL pages must be SEAL (0x24). The baseline
            // page was built as ACTV (0x34) by build_data_pages_from_rows (because
            // it was the first page flushed). Seal it now if overflow pages follow.
            if data_pages.len() > 1 && table_type == pdb::table::TRACKS {
                pdb::page::set_page_flags(&mut first_page, pdb::page::SEALED_PAGE_FLAGS);
            }
            write_page_to_baseline_slot(&mut file, baseline_idx, &first_page);

            let mut last_data_idx = baseline_idx;
            let overflow_pages = data_pages.len().saturating_sub(1);
            for (overflow_idx, dp) in data_pages.iter().skip(1).enumerate() {
                let my_idx = page_idx;
                page_idx += 1;
                let next = if overflow_idx + 1 < overflow_pages {
                    page_idx
                } else {
                    0
                };

                let mut page = dp.clone();
                set_page_indices(&mut page, my_idx, next);
                file.extend_from_slice(&page);
                last_data_idx = my_idx;
            }

            table_pointers.push(TablePointer {
                table_type,
                empty_candidate: 0,
                first_page: sentinel_idx,
                last_page: last_data_idx,
            });
        }
    }

    let total_pages = file.len() / PAGE_SIZE;
    let mut virtual_page = total_pages as u32;

    // Assign empty_candidate values and fix tail-page next_page pointers.
    // Reference-export pattern: empty_candidate ALWAYS equals last_page.next_page.
    for tp in &mut table_pointers {
        if tp.first_page == tp.last_page {
            // Empty table: sentinel's next_page already points to the zeroed
            // blank page. empty_candidate = that blank page index (matches reference exports).
            let sentinel = page_mut(&mut file, tp.first_page);
            let blank_page = pdb::page::next_page(sentinel).unwrap_or(0);
            tp.empty_candidate = blank_page;

            // Observed behavior: selected empty tables keep the redundant next pointer
            // synchronized to the blank-page index instead of 0x03FFFFFF.
            if matches!(tp.table_type, 17..=19) {
                write_u32_le_at(sentinel, pdb::sentinel::NEXT_PAGE_COPY_AT, blank_page);
            }
        } else {
            // Table with data: assign ONE virtual page. Set it as both
            // empty_candidate AND last_data_page.next_page (matches reference exports).
            if tp.table_type == pdb::table::HISTORY {
                // Keep runtime history table empty-candidate aligned to the page
                // right after the data tail (reference behavior).
                let candidate = tp.last_page + 1;
                // If last_page+1 is within the physical file it may be occupied by
                // an overflow page for another table; use a fresh virtual page instead.
                let ec = if (candidate as usize * PAGE_SIZE) < file.len() {
                    let vp = virtual_page;
                    virtual_page += 1;
                    vp
                } else {
                    candidate
                };
                tp.empty_candidate = ec;
                pdb::page::set_next_page(page_mut(&mut file, tp.last_page), ec);
            } else {
                let vp = virtual_page;
                virtual_page += 1;
                tp.empty_candidate = vp;
                pdb::page::set_next_page(page_mut(&mut file, tp.last_page), vp);
            }
        }
    }

    // Sync sentinel redundant next_page fields for tables with data
    for tp in &table_pointers {
        if tp.first_page != tp.last_page {
            let sentinel = page_mut(&mut file, tp.first_page);
            let next = pdb::page::next_page(sentinel).unwrap_or(0);
            write_u32_le_at(sentinel, pdb::sentinel::NEXT_PAGE_COPY_AT, next);
        }
    }

    // Populate sentinel B-tree entries.
    //
    // Entry format: entry = page_index * 8 (sector address, 512-byte sectors).
    // B-tree contains ONLY pages with flags=0x34 (active/current-transaction pages).
    // Sealed pages (0x24) are not indexed — DJ software navigates them via next_page
    // chain pointers. Reference format: a single entry pointing to
    // the last (active) page in each track-type table chain.
    // Tables whose pages are all 0x24 (artists, albums, etc.) get ne=0.
    {
        let total_physical = file.len() / PAGE_SIZE;
        for tp in &table_pointers {
            if tp.first_page == tp.last_page {
                continue; // empty table — no entries needed
            }
            let sentinel_off = tp.first_page as usize * PAGE_SIZE;
            // Collect pages with flags=0x34 by walking the chain.
            let first_data = pdb::page::next_page(page_mut(&mut file, tp.first_page)).unwrap_or(0);
            let mut active_pages: Vec<u32> = Vec::new();
            let mut current = first_data;
            for _ in 0..=total_physical {
                if current as usize >= total_physical {
                    break;
                }
                let page = page_mut(&mut file, current);
                if pdb::page::page_flags(page) == pdb::page::ACTIVE_PAGE_FLAGS {
                    active_pages.push(current);
                }
                let next = pdb::page::next_page(page).unwrap_or(0);
                if next as usize >= total_physical || next == current {
                    break;
                }
                current = next;
            }
            if active_pages.is_empty() {
                continue; // no active pages — leave sentinel with ne=0
            }
            fill_sentinel_btree(&mut file, sentinel_off, PAGE_SIZE, &active_pages);
        }
    }

    // Write file header (page 0)
    pdb::file::set_page_size(&mut file, PAGE_SIZE as u32);
    pdb::file::set_table_count(&mut file, pdb::table::COUNT);
    pdb::file::set_next_unused_page(&mut file, virtual_page);
    pdb::file::set_compatibility(&mut file, 5); // matches working reference exports
    // seqdb must be > max(seqpage) across all data pages. t19 history pages
    // use seqpage=29 to match reference exports, so we cannot hardcode a low
    // constant here — compute the actual maximum and add 1.
    let max_seqpage = max_seqpage_in_file(&file, PAGE_SIZE);
    pdb::file::set_seqdb(&mut file, max_seqpage.saturating_add(1).max(6));
    for (position, pointer) in table_pointers.iter().enumerate() {
        pdb::file::set_table_pointer(&mut file, position, pointer);
    }

    // Do NOT pad to virtual_page here. The fresh writer is only used for the
    // initialize_usb template (colors + columns + history shape), never for
    // the actual export payload. The file size is determined by what was written.

    Ok((file, warnings))
}

#[cfg(test)]
pub(crate) fn write_pdb_to_file(path: &Path, data: &PdbData) -> BackendResult<()> {
    let bytes = write_pdb(data)?;
    std::fs::write(path, &bytes)?;
    Ok(())
}
