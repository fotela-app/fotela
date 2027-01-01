# Fixtures

## `plain-v1/`

The truth files of a small synthetic data directory: `instance.json`, `originals/` and `meta/`
(13 assets, one of them a Live Photo pair, and 6 journal records in three segments). No `db/` and no
`derived/`: those are caches, and the test rebuilds them.

Made once, on 2026-11-28 (UTC, as in the journal; 2026-11-27 local), on macOS (arm64, APFS) by the release binary built from `e2794bb`:

```sh
FOTELA_MAKE_FIXTURE=<an empty folder> cargo test --release -p fotela --test integration fixture:: -- --ignored
```

`make_the_fixture` in `../fixture.rs` is the record of how. The asset ids and the journal's times
are those of that run.

**It is never made again.** Its point is that other systems, and later versions, read bytes that
this system and this version wrote. If a later change cannot read it, the change is wrong, not the
fixture. A new format feature gets a new folder beside this one.

`plain-v1.dump` is the canonical dump (`fotela debug dump`) of the index that run had. The index is a cache whose schema may change, so this file follows it: a schema change adds its columns here and changes nothing else (schema 7 added the asset's `rotation`, null for every asset, since no video here has one; schema 9 added the album's `shared`, `changed_at` and `changed_by`, which the journal's album records give, and the empty `album_grant` table; schema 10 added the library's `faces`, 0 since no record here switches faces on, and the empty `person`, `person_alias`, `face_decision` and `face_ignored` tables; schema 11 added the library's `face_model`, null since no record here names a model; schema 12 added the empty `face_skipped` table; schema 13 added the asset's `rating`, null for every asset, since no record here rates one; schema 14 added the asset's `lens_model`, `focal_length_mm`, `focal_length_35mm`, `f_number`, `exposure_time`, `iso` and `exposure_bias_ev`, null for every asset, since these sidecars were written by extractor 1; schema 15 added the album's `shared_at`, null since no record here turns sharing on, a grantee kind and time on `album_grant` rows (the table is empty), and the empty `album_left` table; schema 16 added the person's `member_id`, in a table that is empty here; schema 17 added the asset's `waiting`, 0, and `guest_link`, `guest_id` and `guest_name`, null, since no file here came through a collect link, and the empty `album_collect` table; schema 18 added the empty `brought_asset` and `brought_album` tables, since no importer recorded anything here; schema 21 added the empty `distinct_set` and `distinct_asset` tables, since no record here keeps photos together). The folder itself is never touched.

`.gitattributes` at the repository root marks everything here `-text`, so no checkout converts line
endings. The pictures are synthetic; nothing here comes from a real photo.

## `sign-in/`

`test-only-rsa-2048.pk8` is an RSA key (PKCS#8, DER) for the sign-in service that `../outside.rs`
plays. It was made for these tests with `openssl genpkey` and signs nothing else anywhere: ring signs
with an RSA key and makes none. The other keys of those tests are made in each run.
