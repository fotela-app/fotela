# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Shares

- [ ] 1.1 Format decision with the user; create, list, revoke; token hashing [leader for formats]
- [ ] 1.2 A link for one photo or a chosen set as well as for an album; an end time 30 days out by default, adjustable when the link is made and afterwards while it is live; the list of live links with last use (plan D23 S5)

## 2. Serving

- [ ] 2.1 Share listener and allow-listed router; page; cache headers; password and limits; a test that probes every management route on the share port; no write route on the share port at all (plan D23 S5)
- [ ] 2.2 Download through a link hands back the original byte for byte, with any limit stated on the page rather than applied silently, and a labelled JPEG copy offered beside it, never as the default (plan D23 S2), and an album can be taken whole with every contributor's assets (plan D23 S3)

## 3. Audit and review

- [ ] 3.1 Audit records and a query; security review [leader]

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate share-links --strict` [leader]
