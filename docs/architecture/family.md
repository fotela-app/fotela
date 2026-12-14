---
title: The family
status: current
last_reviewed: 2026-12-14
applies_to: [crates/fotela-protocol/src/family.rs, crates/fotela-core/src/family.rs, crates/fotela/src/family.rs, crates/fotela/tests/family.rs, crates/fotela-core/tests/family.rs]
superseded_by:
---

# The family

OpenSpec change `family-and-friends`. The family is the people the library is about and how they are related: a mother, a child who has no account, a friend. It is truth in its own document, `meta/system/family.json`, and it is a different thing from an account: an account is a login, a member is a person, and a member may have no account. The routes are listed in [the app contract](../reference/app-contract.md) ("Family"); this doc says how they work.

## The document

`fotela-protocol/src/family.rs` (golden test) holds the format and [the on-disk format](../reference/on-disk-format.md) 5.5 its byte rules. `{"v": 1, "members": […], "relations": […]}`, written whole through `DocScope::System` on every change, never in the index. A data directory without the file has `FamilyDoc::empty()`; a file that exists and does not parse, or that has a `v` newer than this build knows, is never taken as an empty family: `Instance::family` answers `Error::Damaged("meta/system/family.json cannot be read: …")`, and `serve` reads it at start and does not start (exit 1), as for the account document. The file is left as it is.

- **A member** is `{member_id, name, account_id?, gender?, memorial?, rename?, picture?}`. `member_id` is a ULID (`MemberId`). `account_id` joins a member to an account; at most one member has a given account. `gender` is `female` or `male` and only chooses words (mother, father). `memorial` says the person is no longer living. `rename` is `self` or absent: with `self`, only that member's own account and an administrator may rename the people in photos who are linked to the member. `picture` is a face, `{library_id, asset_id, box}`, named as the journal names a face.
- **A fact** is `{kind, a, b}`: `a` is `kind` to `b`. The kinds are `parent` (`a` is `b`'s parent), and the symmetric `partner`, `sibling`, `friend` and `relative`, stored with the smaller member id as `a`. `kind` is free text on disk, so that a kind a later build adds is kept; this build writes only the five.
- What one member is to another is never stored. `relation_to` (`fotela-core/src/family.rs`) works it out from the facts: `parent`, `child`, `partner`, `sibling` (by a fact, or two members who share a parent), `grandparent`, `grandchild`, `parent_in_law`, `child_in_law`, `sibling_in_law`, `aunt_uncle`, `niece_nephew`, `cousin`, then `relative` (a `relative` fact, or joined at any distance through `parent`, `partner`, `sibling` and `relative` facts) and `friend`. The first that holds, in that order, wins; none gives no key. The words are the client's, chosen with the other member's gender.

## Who may read and change what

The guard lets every session reach the family routes; what a session may do is the argument rule of the handlers, taken from `fotela-core/src/family.rs` (`readable`, `may_change_member`, `may_change_fact`) and checked again inside the writer closure against the document as it is then.

- **Reading** (`readable`). An administrator reads every member. Anyone else reads their own member, everyone joined to it by `parent`, `partner`, `sibling` and `relative` facts at any distance, its direct friends (not followed further), and the members linked to persons of the libraries the account has a level on (`person.link`; [faces](faces.md)). A fact is shown only when both its ends are read. With no accounts set up (the open state) the asker is an administrator with no member of its own.
- **Changing a member** (`may_change_member`). An administrator; the account's own member (but a member with an account keeps the account's name: a `name` for it is 409); or a member without an account that has a fact with the account's own member.
- **Changing a fact** (`may_change_fact`). An administrator; or a fact with the account's own member at one end; or a fact between two other members when neither has an account and each is joined to the account's member by a family path or a friend fact.
- **A member without an account is removed** with the facts that name it. A member with an account is never removed (409): removing the account keeps its member, with its name and facts, and `has_account` is then false.
- **A member with an account shows the account's name.** `name` in the document is the account's name when the member was written; the answer uses the account's current name.

## How a change is made

Every change is `Instance::family_member_create|family_member_change|family_member_remove|family_fact_add|family_fact_remove|family_own_member` (`fotela-core/src/family.rs`) inside one `Writer::run` closure (`crates/fotela/src/family.rs`): read the document, check, write it whole. A rule broken is a `FamilyRefusal` inside `Ok`, never an `Err`, because an `Err` from the closure stops the writer for good. The refusals, in the order each change checks them: `BadName` (the account name rule), `BadGender`, `NoSuchMember`, `HasAccount`, `BadKind`, `SelfRelation`, `OwnAncestor` (`a` cannot be `b`'s parent when `b` is already `a`'s ancestor) and `BadPicture` (a picture in a library this instance does not have), with `NotYours` from the rules above. A fact said twice is one fact, and taking back one that is not there is `Ok`; neither writes. `serve` keeps the document in memory (`App::family`) and the same closure replaces it (`App::replace_family`) before it returns.

`"me"` as an end of a fact is the account's own member. An account has none until it asks: the first fact naming `"me"` makes its member, with the account's name, in the same closure (`family_own_member`), and so does `POST /api/v1/family/me` (handler `own`), which a person sends to link a face to themselves before anyone has related them; it writes nothing when the member exists and is 400 without a login. Making an account does not make a member.

**What a member answer says beyond the document** (`MemberView`): `has_account`; `rename_self`, whether only the member's own account may rename the persons linked to it (the document's `rename`); and `has_picture`, whether a picture is chosen. `has_picture` does not promise the picture route answers: it is 404 once the face is no longer assigned to a person linked to the member, and the page then shows the initials.

## Joining with a relation

An invitation may carry `relation: {kind, of}`: the person who joins is `kind` of the member `of`. It is checked when the invitation is made (a known kind, a member that exists). Joining (`Instance::join`, [accounts](accounts.md) 27.9) then writes, after the account and before the invitation is marked used, the person's member (`family_own_member`) and the fact (`family_fact_add`), and `serve` replaces its copy with the document written. A fact the checks refuse by then (the member it names was removed meanwhile) is left out and the join goes on. A crash after the account and before the fact leaves an account without its relation; the invitation counts as used and an administrator adds the fact by hand. The failpoint `join.family_written` (after the family is written, before the invitation is marked used) is killed in `crates/fotela/tests/crash.rs`.

## People in photos

A person of a library (`person.create`) may be linked to a member with `person.link` and unlinked with `person.unlink` ([faces](faces.md)); the index holds the link as `person.member_id` ([index](index.md)). The link is the journal's and the family document is the other half, so a link may name a member no longer in `family.json`; the people list then has no `member` for it. A member's picture (`picture`) is read at `GET /api/v1/members/{member_id}/picture`, cut as `/t/{asset_id}/face` cuts a face, and answers only while the face is still assigned to a person linked to the member and the account may read the member.

## What is not done

An older build keeps `members`, `relations` and the keys it does not know in the document when it writes it back, but does not read them. `verify` does not check `family.json` yet.
