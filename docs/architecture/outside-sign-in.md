---
title: Signing in with a sign-in service
status: current
last_reviewed: 2026-12-25
applies_to: [crates/fotela/src/outside.rs, crates/fotela/src/outside/, crates/fotela/src/login.rs, crates/fotela/src/session.rs, crates/fotela/src/sign_in.rs, crates/fotela/src/device_code.rs, crates/fotela-core/src/config.rs, crates/fotela-core/src/accounts.rs, crates/fotela/tests/outside.rs, web/src/shell/outside.tsx, web/walk/service.ts, web/walk/scenarios/outside.ts]
---

# Signing in with a sign-in service

An account can be tied to an id at an OpenID Connect service, and that service then signs the person in:
one sign-in for the library and for whatever else the service knows. It is off unless `config.toml` names
a service. Everybody else in the family goes on logging in with a name and a password
([accounts](accounts.md)), on the same screen.

**The server never speaks to the service.** The browser carries the question there and the signed answer
back, and what checks the answer, the service's public keys, is in `config.toml`. There is no discovery, no
token request and no fetching of keys. So it works where a server has no way out, and "zero outbound
connections by default" holds.

The service can speak to the server: one address takes a signed message that says a person's sessions end
([below](#when-the-service-ends-a-persons-sessions)). Nothing is fetched to check it either, and the server
answers it and stays silent.

## Setting it up

1. At the service, register the library as a client that may ask for an ID token by itself
   (`response_type=id_token`, often called the implicit flow), with the redirect address
   `https://photos.example/sign-in/back`: the address people open the library at, and `/sign-in/back`.
   Where the service can end sessions ("back-channel logout"), register
   `https://photos.example/sign-in/ended` as its back-channel logout address as well
   ([below](#when-the-service-ends-a-persons-sessions)).
2. In the data directory's `config.toml`:

   ```toml
   [sign_in]
   name = "Example sign-in"                         # on the button
   issuer = "https://id.example"                    # exactly what its tokens say (iss)
   authorize = "https://id.example/authorize"       # where a browser is sent
   client_id = "photos"                             # optional: without it, the address of the library, https://photos.example
   jwks = '''{"keys":[{"kty":"EC","crv":"P-256","kid":"…","x":"…","y":"…"}]}'''
   ```

   `jwks` is the service's set of public keys, as it publishes it (its `jwks_uri`), pasted whole.
3. While no `serve` runs, tie an account to the person's id at the service, its `sub`:

   ```sh
   fotela account create anna --admin --outside-id 248289761001   # a new account, without a password
   fotela account tie anna 248289761001                           # an account there is; its password goes
   fotela account password anna                                   # back to a password: this unties it
   ```

`serve` reads the table when it starts and stops with a sentence when it cannot be used: a key it does not
know, an address that is not `https` (`http` only for `localhost`), a private or a shared key in `jwks`, an
RSA key of fewer than 2048 bits, or no key it can use. Keys for something else (encryption, another
algorithm) are passed over. The sentence never repeats what is in `jwks`.

**When the service changes its keys**, put the new set in and start `serve` again, before the service signs
with the new key. A set may hold the old and the new one together. Until then nobody tied can sign in, and
the log says "no key in jwks is for the algorithm (alg) and key id (kid) its token names".

An id is 1 to 255 visible ASCII characters, compared exactly, and belongs to one account. Only the command
line ties and unties: whoever can stop the server and write its data directory holds everything in it
already. Nothing on the page or in the API changes a tie or anything in `[sign_in]`.

## What the service has to do

| | |
| --- | --- |
| The question | It is a `GET` of `authorize` with `response_type=id_token`, `response_mode=form_post`, `scope=openid`, `client_id`, `redirect_uri=<origin>/sign-in/back`, `state` and `nonce` (64 characters each) in the query. A query `authorize` has already stays |
| Asked again | The same with `prompt=login` and `max_age=0`: the person must prove who they are there and then, also when they are signed in at the service, and the token must say when they did (`auth_time`) |
| Where it answers | Only at a redirect address registered for that `client_id`, compared exactly |
| The answer | The browser sends a form (`POST`, `application/x-www-form-urlencoded`, under 16 KiB) with `state`, unchanged, and `id_token`; or with `state` and `error` when the person did not sign in. Each field once; others are passed over. The page that sends it must be allowed to: a `form-action` in its Content-Security-Policy has to name the library's origin |
| The token | A signed JWT under 8 KiB, by a key of `jwks`: `RS256` (2048 to 8192 bits), `ES256` or `EdDSA` with Ed25519. `kid` when the set has several keys. No `crit` |
| Its claims | `iss`: exactly `issuer`. `aud`: the `client_id` and nothing else, as text or a list of one; `azp` the same if it is there. `nonce`: the one asked with. `iat` and `exp`: numbers. `sub`: the id. `nbf` counts if it is there. No claim twice. Other claims, a name or an address, are not read |
| Its ids | A `sub` never changes for a person and is never given to another one |
| Its clock | Within 60 seconds of the server's |

## There and back

**`GET /sign-in/start`** needs nothing, so another site may link straight to it. It makes a `state`, a
`nonce` and a value for a cookie, 32 random bytes each, keeps the BLAKE3 hash of each in a table in memory,
sets the cookie and sends the browser to the service. The table holds a question for 10 minutes, 200 in all
and 5 of one address, and drops the oldest when it is full. A restart empties it.

The cookie is `__Host-fotela_sign_in_<port>` (`HttpOnly; Secure; SameSite=None; Path=/; Max-Age=600`):
`SameSite=None` because the answer is a form from another site, and `__Host-` so that no other name under
the same domain can set one. On this computer, over plain http, the prefix is left out. At any other plain
http address the browser would drop the cookie, so the page says that instead of sending the person away.

**`POST /sign-in/back`** looks at the answer in this order, and stops at the first thing that is wrong:

1. The `state` names a question that waits, the browser has that question's cookie, and it is not older
   than 10 minutes. The question is used up now, also when the cookie is wrong. Nothing is counted, logged or
   computed for one that fails here.
2. The address has not been refused too often (below); the service did not answer with an `error`.
3. The token has three parts and is shorter than 8 KiB. Its `alg` and `kid` choose among the keys that are
   there. **The key says which algorithm it is for**: `none`, and `HS256` with the public key as the secret,
   find no key.
4. The signature, with `ring`. Only now is anything else in the token read.
5. `iss`, `aud` and `azp`, `nonce`, `exp` and `nbf`, and `iat` not older than 10 minutes; 60 seconds of
   leeway on each.
6. `sub` belongs to one account that can be used. Unknown, turned off, ended, removed and untied are one
   answer.

Then a session is made as by every login (the same cookie, `SameSite=Strict`; [accounts](accounts.md) §27.4)
and the browser goes on to `/` with a 303. When it does not work, it goes to `/login#sign-in=<word>`: `stale`,
`cancelled`, `refused`, `wait` or `insecure`. The page takes the word out of the address and says it in its
own language. Nothing the service or a request said is ever shown.

Refused answers are counted like wrong passwords, by address, under a name no login has. Only an answer to a
question that this browser asked counts. Otherwise any page could lock its visitors out by having their
browsers send forms here. The log gets one line for each, with the reason ("it is for another client than
this server", "it has expired") and nothing of the answer. That is the place to look while setting it up.

### Why one route may take another site's form

Every other change is taken only from the server's own page, or with a device's token. `/sign-in/back` is
the only one with `from` = `sign-in service` in the route table (`auth::From::SignInService`), and three
things stand in for that check:

- **The `state`** is a secret that this browser and the service were given. A form with a made-up one does
  nothing at all.
- **The cookie** is this browser's alone. Without it somebody could put their own good answer into another
  person's browser, and that person would add photos to a library that is not theirs.
- **The signature**, for this server (`aud`) and this question (`nonce`).

And what the form can do is only to sign in the person the service names. The session's cookie does not
come with it (`SameSite=Strict`), and it needs none.

## When the service ends a person's sessions

A person who changes their password at the service, or signs out everywhere there, is signed out of this
library too when the service sends this message: every later request of theirs is refused at once, while a
page that is already open learns of it at its next request, which may be as late as their next action. It is
OpenID Connect Back-Channel Logout 1.0; a service that does not send it changes nothing here, and nothing
waits for it.

**`POST /sign-in/ended`** takes a form (`application/x-www-form-urlencoded`, under 16 KiB) with one field,
`logout_token`: a JWT the service signed. Other fields are passed over. The service's own server sends it,
so it carries no cookie, no `Origin` and no device token; it is the one route with `from` =
`sign-in service's message` in the route table (`auth::From::SignInMessage`,
[listening and devices](listening-and-devices.md)). A request with an `Origin` is refused there, whoever
sends it, as no page has any business with it; a cookie or a device token on it is not refused and decides
nothing, since the signature does.

The token goes through the same code as an answer as far as the signature (`crit`, `alg`, `kid`, the key:
`Service::signed`) and `iss` and `aud` (`Service::for_us`), where `aud` is the `client_id` for the origin the
request came to, as a question's is. Then:

| | |
| --- | --- |
| What it must say | `sub` (the id), `iat`, `exp`, `jti`, and `events` with the member `http://schemas.openid.net/event/backchannel-logout` and an object for its value. No claim twice |
| What it must not say | `nonce`, of any value at all: the standard forbids it so that a message cannot pass for an answer, and an answer cannot pass for a message |
| Its times | `iat` not more than 10 minutes old and `exp` not passed, with the 60 seconds of leeway, as an answer's are |
| When it happened | `toe` (RFC 8417 §2.2) when it is there, else `iat`. A `toe` later than `iat` and the leeway is refused; an old one is fine, since a service may try again for days, each time with a new token |
| Phones too | Only with the member `https://fotela.app/events/end-devices`, and an object for its value. That member is ours; the standard has none, so a service that does not know it ends sessions alone. Any other member is passed over |

The answers carry `Cache-Control: no-store` and nothing in the body: 200 when it is done, and the same 200
when no account that can be used is tied to that `sub`, which is what the standard asks for a person who is
signed out already; 400, with no reason in it, when the token does not hold; 404 when `config.toml` names no
service. The log gets one line for a refusal, with the reason in our own words and nothing of the token or of
an id. **A refusal is not counted by the login throttle**: a stranger who sends bad messages must not be able
to lock an address out of logging in.

A `sid` is a claim this version does not know. The server keeps no session id of the service, so a message
names a person and ends every session of theirs; that is what the standard asks of a message without a `sid`.

### What it ends

- **Sessions, by the service's clock alone.** A session an answer opened remembers that answer's `iat`
  (`Session::made`, in milliseconds). The message ends the account's sessions whose `iat` is not later than
  the event, and every session that no answer opened (one from a password, a code or a phone's approval). So
  a message that comes late, or twice, never ends a sign-in at the service from after the event. It does end a
  session a phone approved since, as nothing says when that was; the person signs in again. **No list of used
  `jti` is needed, for the same reason**: a message sent again by somebody else can take nothing more. A token says the second and no more, so a sign-in in the same second as the event is ended too, and
  the person signs in once again.
- **An answer from before the event that arrives after it opens nothing.** The account's latest event time
  is kept under the same lock as the sessions (`Table::ended` in `session.rs`), and making a session checks
  it there, so there is no moment in between. In memory only is enough: an answer is bound to a question,
  and the questions are in memory only too.
- **`auth_time` is not compared with the event.** Somebody who changes their password stays signed in at the
  service, and must get in to the library again at once.
- **A live code for a phone, and an approval that waits**, with the phones event and without it. Both hang
  on the account's `proof_key`, which a password changed at the service does not change, so each remembers
  the account's latest event as well (`device_code::Live::ended_at`, `sign_in::Approved::ended_at`) and is
  dead once that has changed. A code taken an instant before the message therefore adds no phone after it:
  the comparison is inside the writer closure of `devices::issue`, where the message's own removal of phones
  is ordered too. An approval is read in `sign_in::wait` after the session is made and before the token is
  given out, beside the account document it is read against there, which leaves no moment for a message to
  arrive in.
- **A request that was let in before the message and finished after it makes no code and approves nothing.** The
  guard judges the head of a request, and its body may come an hour later. So both handlers ask once more whether
  the session or the phone is still there (`Auth::still`), after they have read the account's latest event. Where
  the phones go too, sessions, codes and approvals are ended once more after the phones are gone.
- **Phones**, only with the phones event: the account's devices made no later than the event and 60 seconds
  (`Instance::devices_until`, beside `device_remove`, through the writer thread). The event is on the
  service's clock and a device's `created` on this server's, and the two are within a minute of each other. A
  phone added after that minute stays, so a message that comes again days later takes nothing new away; one
  added inside that minute goes with a message that comes again, which is the price of the leeway.
- **An open stream or a running upload** of a session that has ended goes on to its end: the guard decides
  once per request, as it does when an account is turned off, and every later request is a 401. Nothing new
  was built for it.
- **Look only** ([the operator's channel](operator-channel.md)): all of it goes on. Sessions, codes and
  approvals are not the data directory's, and a phone is removed there as `DELETE /api/v1/devices/{id}`
  removes one. With no phone to remove nothing is written at all, and where a write fails the answer is the
  usual one for a change that could not be recorded, after the sessions have ended.

## A tied account has no password

Its `password` in `accounts.json` is the word `outside`, which no password verifies, and the id is in
`outside_id` ([on-disk format](../reference/on-disk-format.md) §5.5). Logging in with its name and any
password is the same 401 `wrong_login` as a wrong one, after the same work.

**Nothing gives it a password while `serve` runs.** 409 `outside_account` is the answer to the
change-password form, from the page and from a phone; to an administrator who sets one or makes a reset link;
and to a reset link made before the account was tied. `fotela operator first-link` gets the error
`outside_account`.

**A phone is added with a code** from Account settings, Phones and programs ([listening and devices](listening-and-devices.md)
§28.11), since a tied person has no password to log in to an app with. The phone is then logged in until it is
revoked, the account is turned off, or the tie changes. **A password changed at the service does not log it
out** by itself, as it ends no phone here; a service that says so when somebody signs out everywhere there
does end it ([above](#what-it-ends)). Phones and programs says both. A phone never counts as confirmed (below): it gets
`sign_in_again` whatever the browser did.

Tying signs the account's sessions and devices out, and so do another id and untying: a session remembers a
fingerprint of the id where that of another account's is of its password.

## Where the password is asked again

Nine requests ask an administrator for their password once more (`login::password_again`):
`POST /api/admin/listen`, `/api/admin/libraries` with `external_root`, `/api/admin/migrate`,
`/api/admin/watch`, `/api/admin/watch/change` when it turns deletion on, `/api/admin/search/helper`,
`/api/admin/trash/empty`, `/api/backup/folder` and `/api/backup/copy`. Four changes that give power over the
server away ask for it too ([accounts](accounts.md) §27.4, `login::current_again`): setting an account's
password, making an administrator, inviting one and making a reset link.

A tied person signs in again at the service instead: `GET /sign-in/start?again=1&to=<screen>`. The answer
must also have an `auth_time` not older than 5 minutes, and be about the account of the session that asked.
**It opens no session**: the one that asked counts as confirmed for 5 minutes (`confirmed_s` in
`GET /api/v1/session` says for how long yet), and all of these take that in place of the password, whatever
`password` or `current` says. Without it they answer 403 `sign_in_again`. It is for a tied account only. It is kept in
memory only, so a restart asks once more, and it is that session's alone.

**So a tied administrator does none of these from a phone.** The other everyday changes to accounts, such as
inviting a member or turning an account off, ask for nothing and go on from there.

`to` is one of nine names of the page's screens, and the server has the address of each. Anything else leads
to `/`.

The page shows the way to sign in again where the password field would be. It leaves the page, so what was
typed in that dialog is gone when the person comes back; the text says so.

## What is never said

No log, answer or error holds a token, a `state`, a `nonce`, a cookie or an id. The session and the account
views say `outside: true` and not which id. The id is only in `accounts.json`, and so in a backup.

## Elsewhere

- **Look only** ([the operator's channel](operator-channel.md)): signing in goes on, and so does adding a phone.
- **A restore** sets `[sign_in]` aside in `config.toml.restored`, as it does `[serve]` and `[fixed]`: the
  service answers to the original's address. `serve` then starts with a warning that a tied account cannot be
  signed in to; `fotela account password` gives it a password.
- **An older fotela** reads the document. It takes the word for a password nobody has: it lets nobody in to
  the account and makes no first link. But it does not know what the word means, so an administrator can give
  the account a password there. This version takes the password from then on, and the old id no longer counts.

## Not done, not verified

- One real service was tried (RS256, 3072 bits, `client_id` left out), with requests and not in a browser. In a
  browser only stand-ins made for the tests were tried. The phone that logs in with a code was a stand-in too,
  in the tests and in the walk's `outside`.
- Tried in Chrome alone, over https on two registrable names. Safari and Firefox were not tried. The one
  thing asked of a browser that others have been stricter about is a `SameSite=None` cookie on a form sent
  from another site.
- Signing out here does not sign out at the service. The other way about, the service ends the sessions here
  when it sends the message ([above](#when-the-service-ends-a-persons-sessions)); turning the account off
  here ends them too.
- No real service has sent that message: only stand-ins made for the tests. Whether a service sends it at a
  password change as well as at a sign-out everywhere is the service's own to say, and the services differ.
  A browser that is open learns at its next request, which may be as late as the person's next action.
- Only one service; no accounts made by signing in; no groups or roles from a token.
- A real phone.
