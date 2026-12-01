# Tasks

Tiers are in brackets. Briefs 01 to 04 are the sonnet tasks as handed out; the shapes of D13 came after them and replace what 03 and 04 say about answers. The groups are in order. `docs/design.md` gains section 31 piece by piece, each group writing its own part (Chinese).

## 1. The feed in the index

- [x] 1.1 [leader] Before any change, run `bench rebuild 100000 100000` and `bench rebuild 100000 1000000` on this machine and record the times in design.md (this change) as the baseline
- [x] 1.2 [leader] `feed_head`, `feed_change`, `feed_open` in `schema.sql`, `SCHEMA_VERSION` 5, stamping in `put_sidecar` and `apply_record` (D6), not in the dump; verify with unit tests `every_operation_stamps_what_it_changes`, `an_import_stamps_its_asset`, `deleting_an_album_stamps_the_assets_that_were_in_it`, `a_purge_leaves_a_gone_entry`, `a_rolled_back_transaction_leaves_no_stamp`, `stamps_of_one_library_do_not_move_another`
- [x] 1.3 [leader] A `feed_open` row per library at each writable open, after open or rebuild and before replay, and in `library create` (D7); verify with `a_restart_keeps_positions`, `a_rebuild_refuses_old_positions`, `a_merge_refuses_old_positions`, `an_index_put_back_from_an_older_copy_refuses_newer_positions` (the index file alone is put back, with the epoch files matching, so the open does not simply rebuild; the test asserts that it did not), `a_reader_opens_no_feed`
- [x] 1.4 [leader] Re-run 1.1 and record the times; if over one minute, stamp once at the end of a bulk build and measure again; still over, ask the user. `cargo test -p fotela-core --test equivalence` passes, and the `--ignored` long run once
- [x] 1.5 [leader] `docs/design.md` section 31 (tables, stamping, positions, measured times), 7.2 (schema) and 8.2 (what is not in the dump), and `SCHEMA_VERSION` in `CLAUDE.md` and `HANDOFF.md`; verify the table names and numbers against the code

## 2. Reading it

- [x] 2.1 [sonnet, brief 01] Asset detail query and `Viewer::asset` (D11); verify with `an_asset_answers_everything_the_index_holds`, `a_trashed_asset_says_when`, `a_merged_id_answers_the_kept_asset`, `an_asset_without_a_primary_file_is_not_found`, `no_answer_names_a_locator`
- [x] 2.2 [sonnet, brief 02] Feed query and `Viewer::changes` in one read transaction, positions parsed and checked, `view` hash (D7 to D10); verify with `a_first_read_lists_the_whole_library_and_skips_what_is_gone`, `pages_join_without_a_gap_while_things_change`, `a_position_of_another_view_is_refused`, `text_that_is_not_a_position_is_rejected`
- [x] 2.3 [leader] Property test `a_client_that_follows_the_feed_has_the_view_of_one_that_reads_everything`: random imports, operations, purges, album changes, restarts and rebuilds, following in pages of random size; checked to fail with one stamp removed
- [x] 2.4 [leader] Section 31: the asset entry and the feed's answers; verify every field named is in a real answer

## 3. Routes

- [x] 3.1 [sonnet, brief 03] `GET /api/v1` and the version 1 addresses of the existing handlers (D1, D4, D12) in `table()`; lines in `what_each_route_needs_is_exactly_this`; verify that test, the every-route-as-every-person walk, and `both_addresses_list_the_same_things` (D13)
- [x] 3.2 [sonnet, brief 04] `GET /api/v1/assets/{asset_id}` and `GET /api/v1/libraries/{slug}/changes`, `no-store`, 410 and 400 (D9, D10); verify in `crates/fotela/tests/app_interface.rs` with `a_member_without_a_grant_gets_404_whatever_the_position`, `a_device_token_follows_a_library`, `an_upload_and_a_watched_file_appear_among_the_changes`, `a_position_survives_a_killed_server`, `a_position_from_before_a_rebuild_is_410`
- [x] 3.3 [leader] A test that pins the version 1 answers field by field against real answers, so that removing or renaming a field fails: `version_1_answers_have_exactly_these_fields`
- [x] 3.4 [leader] Security review of the new entries: CSRF on both addresses, the device login's second address, what `GET /api/v1` reveals, 404 against 410 for an ungranted library; verify by writing each finding and its test into design.md of this change, none left open
- [x] 3.5 [leader] Section 31's route table, `HANDOFF.md`, the plan's P1 line, `CLAUDE.md` (routes and the device-login rule); verify against `fotela debug routes`

## 4. Whole-workspace checks

- [x] 4.1 [leader] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate app-interface --strict`
