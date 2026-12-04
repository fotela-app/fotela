---
title: How to write and file docs
status: current
last_reviewed: 2026-12-03
applies_to: [docs/, CLAUDE.md]
---

# How to write and file docs

fotela's docs live in `docs/`, in English. People read them, and agents read them before they
write or review code, so write for both. `CLAUDE.md` holds only what every session needs; the
detail belongs here.

## 1. Where a doc goes

Put each doc in the folder for its purpose.

| The doc answers... | Folder | Example |
| --- | --- | --- |
| "How does this part of the system work?" | `architecture/` | Locking, uploads, HEIC decoding, the trash |
| "What is the exact format, value or shape?" | `reference/` | The on-disk format, identifiers, what must never change |
| "How do I do this task?" | `guides/` | Testing |
| "Why did we choose this?" | `decisions/` | Questions settled before P0 |
| "What will we build, and in which steps?" | `plans/` (on the maintainer's machine, not published) | A feature's plan, a survey, a review of a plan |
| Images and diagrams | `assets/` | |

Three files sit at the top of `docs/`: `README.md` (the index), this file and `design.md` (the map
from the old "design §N" numbers to the files that now hold them). A fourth, `plan.md` (why fotela
exists, the decision table D1–D…, the phases and risks), is on the maintainer's machine only and
in `.gitignore`, like `plans/`; the decision and phase numbers the docs cite refer to it.

If two folders fit, pick the one for the reader's first question. Do not add a top-level folder
or file without changing this file in the same change.

### What does not go in `docs/`

- **The contract of one module.** Put it in a `README.md` next to the code, as
  `crates/fotela-raw/README.md` does. `docs/` is for topics that cross modules.
- **What one change will do.** That is its OpenSpec change (`openspec/changes/<name>/`): the
  proposal, the design, the specs and the tasks. It is on the maintainer's machine, like `plans/`,
  and not published. The docs describe the system once the change is built; the specs describe
  behaviour change by change.
- **Private things.** The repository is public. Never write a password, key or token, a host
  name, address or share name of a real network, or anything taken from the acceptance library
  except counts and measurements. Write the name of a secret and where it is kept, not its value.
- **Working notes.** `HANDOFF.md` is the maintainer's local notes and is not in the repository.
  No doc may depend on it.
- **Plans, surveys and reviews.** `docs/plans/` is in `.gitignore` and never published: the
  repository is public, and these are notes on the way to a decision, not the decision. What ships
  is the outcome, in the docs, the specs and the code. Cite a plan by path only where the reader
  needs the paper trail, and say it is not published.
- **Generated output.** Link to the generator instead.

## 2. File names

- Use lowercase kebab-case: `watched-folders.md`.
- **Durable docs** (architecture, reference, guides) get a stable name with no date, because
  links to them must not break.
- **Time-bound docs** (decisions, plans) start with the date they were written:
  `2026-11-29-lockless-filesystems.md`. Use a date, not a sequence number, because two branches
  can take the same number at the same time.
- A doc with sub-parts becomes a folder with a `README.md` in it.

## 3. Header block

Every doc starts with this block. Agents use it to decide whether they can trust the doc and
whether it is about the code they are changing.

```yaml
---
title: Watched folders
status: current
last_reviewed: 2026-11-28
applies_to: [crates/fotela-core/src/watch/]
superseded_by:
---
```

| Field | Meaning |
| --- | --- |
| `title` | The same text as the `#` heading. |
| `status` | `draft`: not yet true, or not yet agreed. `current`: true now. `superseded`: replaced, see `superseded_by`. `archived`: history only, for example a plan that shipped. |
| `last_reviewed` | The date somebody last confirmed the doc is true. Older than six months means "check before you trust it". |
| `applies_to` | The code paths the doc describes. Every path must exist. Leave it empty only for a doc about no code. |
| `superseded_by` | The path of the doc that replaces this one. Only with `status: superseded`; leave the line out otherwise. |

## 4. How to write

- **One topic per file.** Agents read the whole file, and a long file costs tokens and hides
  the important part. Split a doc when it grows past about 300 lines.
- **Start with the answer.** The first paragraph says what the reader needs. Background and
  history come after.
- **Give the reason with the rule.** Write "X, because Y". A reader who knows the reason can
  apply the rule to a new case.
- **Point to code; do not copy it.** Name the file and the symbol, for example
  `fotela_index::put_sidecar`. Do not cite line numbers, because they change. Copy code only to
  show a short pattern.
- **Present tense for facts** ("The writer thread runs one job at a time"). Past tense only for
  history ("This made `tests/view.rs` fail most runs until 2026-11-25").
- **Relative links** between docs: `[the trash](../architecture/trash.md)`.
- **Simple English.** Short sentences, active voice, one instruction per sentence. Many readers
  do not have English as a first language, and agents follow plain instructions more reliably.
- **Name what is not verified.** A claim that has only been tested on one platform, or never
  with a real device, says so.

## 5. Section numbers

Code comments, OpenSpec changes and older docs cite "design §N" (for example `design §29.9`).
Those numbers stay: each file that holds an old design section keeps the number in its headings
(`## 29. …`, `### 29.9 …`), and `design.md` maps each number to its file. Do not renumber them.
A new topic gets a file of its own and no section number; cite it by path.

## 6. Which doc wins

- The code and its tests are the truth about behaviour. A doc that disagrees with them is wrong
  and is fixed in the same change that finds it.
- On formats and interfaces, `reference/` and `architecture/` win over the plan.
- `reference/what-must-never-change.md` lists what no change may alter. A change that needs to
  alter it is the user's decision.

## 7. Lifecycle

- **Change the doc in the same change as the code.** If a change touches a path in a doc's
  `applies_to`, update the doc, or set a new `last_reviewed` date if it is still true. Reviewers,
  human or agent, check this.
- **Decisions do not change once accepted.** To change one, write a new decision and set the
  old one to `superseded` with `superseded_by`.
- **A plan is not updated to match the code.** After the work ships, the code and the durable
  docs are the truth; the plan stays as the record of what was decided at the time.
- **Delete a doc only when it was never true or was a mistake.** Otherwise archive it.

## 8. The index

`docs/README.md` is the index: one line per doc, with the link and one sentence saying what the
doc answers. Agents read the index first and open only the docs they need. **Add the line in the
same change as the doc**, because a doc that is not in the index is hard to find.

## 9. Templates

### Decision (`decisions/YYYY-MM-DD-<slug>.md`)

```markdown
---
title: <Decision>
status: current
last_reviewed: <date>
applies_to: []
---

# <Decision>

## Context
The problem, and the facts that make it a problem now.

## Decision
What we will do. One paragraph.

## Options we did not choose
Each option, and why we did not choose it.

## Consequences
What becomes easier, what becomes harder, and what we must now do.
```

### Plan (`plans/YYYY-MM-DD-<slug>.md`, not published)

```markdown
---
title: <Short title>
status: draft
last_reviewed: <date>
applies_to: []
---

# <Short title>

## Goal
What is true when this work is done.

## Current state
What the code does now, with file and symbol names.

## Steps
1. ...

## Tests
How we know each step works.

## Out of scope
What this plan does not do, and why.
```
