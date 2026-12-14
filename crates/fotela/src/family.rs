//! The family: members with or without an account, and the facts that relate them (OpenSpec
//! change `family-and-friends`).
//!
//! The guard has already decided who may call each route (`Session`); what a session may change
//! of the family is the argument rule of these handlers, taken from `fotela_core::family`, and it
//! is checked inside the writer closure against the document as it is then. Every write goes
//! through `Instance` in one `Writer::run` closure, which replaces the copy the server holds
//! before it returns. A rule broken is a refusal, never an `Err`. No answer carries a login.

use crate::admin::{parse_object, string_of};
use crate::auth::Identity;
use crate::login::bad_request;
use crate::serve::{App, Failure, Path, fail_stop};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::family::{Actor, FamilyRefusal, MemberChange, may_change_fact, may_change_member, member_views, readable};
use fotela_core::{Error, Instance};
use fotela_protocol::family::{FamilyDoc, KINDS, Picture};
use fotela_protocol::{AccountId, MemberId};
use std::collections::BTreeSet;
use std::sync::Arc;

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn answer(body: serde_json::Value) -> Response {
    (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// The status a refusal is answered with.
fn refused(r: &FamilyRefusal) -> Failure {
    let status = match r {
        FamilyRefusal::NotYours => StatusCode::FORBIDDEN,
        FamilyRefusal::NoSuchMember => StatusCode::NOT_FOUND,
        FamilyRefusal::HasAccount => StatusCode::CONFLICT,
        FamilyRefusal::BadName
        | FamilyRefusal::SelfRelation
        | FamilyRefusal::OwnAncestor
        | FamilyRefusal::BadKind
        | FamilyRefusal::BadGender
        | FamilyRefusal::BadPicture => StatusCode::BAD_REQUEST,
    };
    Failure(status, r.to_string().into())
}

/// Who asks, as the family sees it.
struct Asker {
    actor: Actor,
    /// The account that asks and its name; none for `Identity::Open`.
    account: Option<(AccountId, String)>,
    /// The members linked to persons of the libraries the identity has a level on.
    also: Vec<MemberId>,
}

impl Asker {
    /// The member the account has, in `doc`.
    fn member(&self, doc: &FamilyDoc) -> Option<MemberId> {
        let (id, _) = self.account.as_ref()?;
        doc.member_of(id).map(|m| m.member_id.clone())
    }

    /// `actor` is `Administrator`, or the member the account has in `doc` (if any yet).
    fn actor_in(&self, doc: &FamilyDoc) -> Actor {
        match self.actor {
            Actor::Administrator => Actor::Administrator,
            Actor::Member(_) => Actor::Member(self.member(doc)),
        }
    }

    fn readable(&self, doc: &FamilyDoc) -> BTreeSet<MemberId> {
        readable(doc, &self.actor_in(doc), &self.also)
    }
}

async fn asker(app: &Arc<App>, identity: &Identity) -> Result<Asker, Failure> {
    let account = match identity {
        Identity::Open => None,
        Identity::Account(a) => Some((a.account_id.clone(), a.name.clone())),
    };
    if identity.is_administrator() {
        return Ok(Asker {
            actor: Actor::Administrator,
            account,
            also: Vec::new(),
        });
    }
    let libraries: Vec<_> = app
        .auth
        .libraries()
        .iter()
        .filter(|l| identity.level(&l.library_id).is_some())
        .map(|l| l.library_id.clone())
        .collect();
    let linked = crate::serve::blocking(app, move |v| {
        let mut found = Vec::new();
        for library in &libraries {
            found.extend(v.members_of_library(library)?);
        }
        Ok(found)
    })
    .await?;
    let doc = app.family();
    let also = linked.iter().filter_map(|id| MemberId::parse(id).ok()).collect();
    let me = account
        .as_ref()
        .and_then(|(id, _)| doc.member_of(id))
        .map(|m| m.member_id.clone());
    Ok(Asker {
        actor: Actor::Member(me),
        account,
        also,
    })
}

/// What `GET /api/v1/family` answers, for `asker` and the family as it is now.
fn family_answer(app: &App, asker: &Asker) -> serde_json::Value {
    let doc = app.family();
    let accounts = app.auth.accounts();
    let shown = asker.readable(&doc);
    let me = asker.member(&doc);
    let members = member_views(&doc, &accounts, me.as_ref(), &shown);
    let relations: Vec<_> = doc
        .relations
        .iter()
        .filter(|r| shown.contains(&r.a) && shown.contains(&r.b))
        .map(|r| serde_json::json!({ "kind": r.kind, "a": r.a, "b": r.b }))
        .collect();
    // Without a member of its own the asker has no `me`: an answer never says `null`.
    let mut answer = serde_json::json!({ "members": members, "relations": relations });
    if let Some(me) = me {
        answer["me"] = serde_json::json!(me);
    }
    answer
}

/// One member as the asker sees it.
fn member_answer(app: &App, asker: &Asker, id: &MemberId) -> Response {
    let doc = app.family();
    let accounts = app.auth.accounts();
    let me = asker.member(&doc);
    let one = BTreeSet::from([id.clone()]);
    match member_views(&doc, &accounts, me.as_ref(), &one).into_iter().next() {
        Some(view) => answer(serde_json::json!({ "member": view })),
        None => abandoned().into_response(),
    }
}

/// Run `job` on the writer thread. The job replaces the copy the server holds (`App::replace_family`)
/// as soon as it has written; answers what it gave back, or the response to send instead.
async fn write<T: Send + 'static>(
    app: &Arc<App>,
    job: impl FnOnce(&Instance, &App) -> fotela_core::Result<Result<T, FamilyRefusal>> + Send + 'static,
) -> Result<T, Failure> {
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || writer.run(move |inst| job(inst, &shared))).await;
    match result {
        Ok(Ok(Ok(given))) => Ok(given),
        Ok(Ok(Err(r))) => Err(refused(&r)),
        Ok(Err(Error::Rejected(message))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(_) => Err(abandoned()),
    }
}

/// `GET /api/v1/family`: the members the account may read, what each is to its own member, and
/// the facts between them.
pub(crate) async fn read(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>) -> Response {
    match asker(&app, &identity).await {
        Ok(asker) => answer(family_answer(&app, &asker)),
        Err(failure) => failure.into_response(),
    }
}

/// A gender in a body: a string, or `null` for none.
fn gender_of(value: &serde_json::Value) -> Result<Option<String>, String> {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Ok(Some(s.clone())),
        _ => Err("\"gender\" is not a string or null".to_owned()),
    }
}

fn flag_of(value: &serde_json::Value, name: &str) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| format!("\"{name}\" is not true or false"))
}

/// A member id of the path or the body; one that is none names no member.
fn member_id_of(text: &str) -> Result<MemberId, Failure> {
    MemberId::parse(text).map_err(|_| refused(&FamilyRefusal::NoSuchMember))
}

/// `POST /api/v1/family/members` `{"name", "gender"?}`: a member without an account.
pub(crate) async fn member_create(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    body: Bytes,
) -> Response {
    let parsed = (|| {
        let object = parse_object(&body, &["name", "gender"])?;
        let name = match object.get("name") {
            Some(v) => string_of(v, "name")?,
            None => return Err("\"name\" is missing".to_owned()),
        };
        let gender = object.get("gender").map(gender_of).transpose()?.flatten();
        Ok::<_, String>((name, gender))
    })();
    let (name, gender) = match parsed {
        Ok(parsed) => parsed,
        Err(message) => return bad_request(message),
    };
    let asker = match asker(&app, &identity).await {
        Ok(asker) => asker,
        Err(failure) => return failure.into_response(),
    };
    match write(&app, move |inst, app| {
        Ok(inst.family_member_create(name, gender)?.map(|(doc, id)| {
            app.replace_family(doc);
            id
        }))
    })
    .await
    {
        Ok(id) => member_answer(&app, &asker, &id),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/v1/family/members/{member_id}` `{"name"?, "gender"?, "memorial"?, "rename_self"?, "picture"?}`.
pub(crate) async fn member_change(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(member_id): Path<String>,
    body: Bytes,
) -> Response {
    let parsed = (|| {
        let object = parse_object(&body, &["name", "gender", "memorial", "rename_self", "picture"])?;
        let picture = match object.get("picture") {
            None => None,
            Some(serde_json::Value::Null) => Some(None),
            Some(v) => {
                let mut picture: Picture =
                    serde_json::from_value(v.clone()).map_err(|e| format!("\"picture\" is not a face: {e}"))?;
                picture.extra.clear();
                Some(Some(picture))
            }
        };
        let change = MemberChange {
            name: object.get("name").map(|v| string_of(v, "name")).transpose()?,
            gender: object.get("gender").map(gender_of).transpose()?,
            memorial: object.get("memorial").map(|v| flag_of(v, "memorial")).transpose()?,
            rename_self: object.get("rename_self").map(|v| flag_of(v, "rename_self")).transpose()?,
            picture,
        };
        Ok::<_, String>(change)
    })();
    let change = match parsed {
        Ok(change) => change,
        Err(message) => return bad_request(message),
    };
    let id = match member_id_of(&member_id) {
        Ok(id) => id,
        Err(failure) => return failure.into_response(),
    };
    let asker = match asker(&app, &identity).await {
        Ok(asker) => asker,
        Err(failure) => return failure.into_response(),
    };
    let (at, who) = (id.clone(), Arc::new(asker));
    let by = who.clone();
    match write(&app, move |inst, app| {
        let doc = inst.family()?;
        if doc.member(&at).is_none() || !by.readable(&doc).contains(&at) {
            return Ok(Err(FamilyRefusal::NoSuchMember));
        }
        if !may_change_member(&doc, &by.actor_in(&doc), &at) {
            return Ok(Err(FamilyRefusal::NotYours));
        }
        Ok(inst.family_member_change(&at, change)?.map(|doc| app.replace_family(doc)))
    })
    .await
    {
        Ok(()) => member_answer(&app, &who, &id),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/v1/family/members/{member_id}/remove` `{}`: a member without an account, and the facts that name it.
pub(crate) async fn member_remove(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(member_id): Path<String>,
    body: Bytes,
) -> Response {
    if let Err(message) = parse_object(&body, &[]) {
        return bad_request(message);
    }
    let id = match member_id_of(&member_id) {
        Ok(id) => id,
        Err(failure) => return failure.into_response(),
    };
    let asker = match asker(&app, &identity).await {
        Ok(asker) => asker,
        Err(failure) => return failure.into_response(),
    };
    match write(&app, move |inst, app| {
        let doc = inst.family()?;
        if doc.member(&id).is_none() || !asker.readable(&doc).contains(&id) {
            return Ok(Err(FamilyRefusal::NoSuchMember));
        }
        if !may_change_member(&doc, &asker.actor_in(&doc), &id) {
            return Ok(Err(FamilyRefusal::NotYours));
        }
        Ok(inst.family_member_remove(&id)?.map(|doc| app.replace_family(doc)))
    })
    .await
    {
        Ok(()) => answer(serde_json::json!({})),
        Err(failure) => failure.into_response(),
    }
}

/// One end of a fact: a member id, or `"me"`.
enum End {
    Me,
    Member(MemberId),
}

fn end_of(value: &serde_json::Value, name: &str) -> Result<End, String> {
    let text = string_of(value, name)?;
    if text == "me" {
        return Ok(End::Me);
    }
    // An id that is none is a member that does not exist: answered when the fact is checked.
    Ok(End::Member(MemberId::parse(&text).unwrap_or_else(|_| MemberId::from_u128(0))))
}

/// `POST /api/v1/family/relations` `{"kind", "a", "b", "remove"?}`: say a fact, or take it back.
/// `"a"` or `"b"` may be `"me"`: the account's own member, made first when it has none.
pub(crate) async fn relation(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>, body: Bytes) -> Response {
    let parsed = (|| {
        let object = parse_object(&body, &["kind", "a", "b", "remove"])?;
        let kind = match object.get("kind") {
            Some(v) => string_of(v, "kind")?,
            None => return Err("\"kind\" is missing".to_owned()),
        };
        let end = |name: &str| match object.get(name) {
            Some(v) => end_of(v, name),
            None => Err(format!("\"{name}\" is missing")),
        };
        let (a, b) = (end("a")?, end("b")?);
        let remove = object
            .get("remove")
            .map(|v| flag_of(v, "remove"))
            .transpose()?
            .unwrap_or(false);
        Ok::<_, String>((kind, a, b, remove))
    })();
    let (kind, a, b, remove) = match parsed {
        Ok(parsed) => parsed,
        Err(message) => return bad_request(message),
    };
    if !KINDS.contains(&kind.as_str()) {
        return refused(&FamilyRefusal::BadKind).into_response();
    }
    let asker = match asker(&app, &identity).await {
        Ok(asker) => asker,
        Err(failure) => return failure.into_response(),
    };
    if matches!((&a, &b), (End::Me, _) | (_, End::Me)) && asker.account.is_none() {
        return bad_request("log in to name your own member".into());
    }
    let who = Arc::new(asker);
    let by = who.clone();
    match write(&app, move |inst, app| {
        let mut doc = inst.family()?;
        let mut me = by.member(&doc);
        if matches!((&a, &b), (End::Me, _) | (_, End::Me))
            && me.is_none()
            && let Some((account, name)) = &by.account
        {
            let (made, id) = inst.family_own_member(account, name)?;
            doc = made.clone();
            app.replace_family(made);
            me = Some(id);
        }
        let resolve = |end: End| match end {
            End::Me => me.clone().unwrap_or_else(|| MemberId::from_u128(0)),
            End::Member(id) => id,
        };
        let (a, b) = (resolve(a), resolve(b));
        if doc.member(&a).is_none() || doc.member(&b).is_none() {
            return Ok(Err(FamilyRefusal::NoSuchMember));
        }
        if !may_change_fact(&doc, &by.actor_in(&doc), &a, &b) {
            return Ok(Err(FamilyRefusal::NotYours));
        }
        let changed = if remove {
            inst.family_fact_remove(&kind, &a, &b)?
        } else {
            inst.family_fact_add(&kind, &a, &b)?
        };
        Ok(changed.map(|doc| app.replace_family(doc)))
    })
    .await
    {
        Ok(()) => answer(family_answer(&app, &who)),
        Err(failure) => failure.into_response(),
    }
}

/// `POST /api/v1/family/me` `{}`: the account's own member, made when it has none; nothing is
/// written when it has one.
pub(crate) async fn own(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>, body: Bytes) -> Response {
    if let Err(message) = parse_object(&body, &[]) {
        return bad_request(message);
    }
    let asker = match asker(&app, &identity).await {
        Ok(asker) => asker,
        Err(failure) => return failure.into_response(),
    };
    let Some((account, name)) = asker.account.clone() else {
        return bad_request("log in to name your own member".into());
    };
    let who = Arc::new(asker);
    match write(&app, move |inst, app| {
        let (doc, _) = inst.family_own_member(&account, &name)?;
        app.replace_family(doc);
        Ok(Ok(()))
    })
    .await
    {
        Ok(()) => answer(family_answer(&app, &who)),
        Err(failure) => failure.into_response(),
    }
}
