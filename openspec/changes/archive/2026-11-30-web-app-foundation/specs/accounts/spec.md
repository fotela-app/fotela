# Spec Delta

## MODIFIED Requirements

### Requirement: Nothing is served without a session once accounts exist
Once an account exists, every route except the page's static files, the session routes, setup, the device login, the upload preflight and the statement of supported interface versions SHALL answer 401 to a request without a valid session or device token, unless the server was started with `--no-login`.

#### Scenario: A thumbnail without logging in
- **WHEN** a thumbnail URL is requested with no session
- **THEN** the answer is 401 and no decoder runs

#### Scenario: Every route is declared
- **WHEN** each route of the server is requested with no session
- **THEN** only the page's static files, `GET` and `POST` of `/api/v1/session`, `POST /api/setup`, `POST /api/v1/devices`, the upload preflight and `GET /api/v1` answer anything but 401

#### Scenario: Started with --no-login
- **WHEN** the server runs with `--no-login` and a request has no session
- **THEN** it is answered as the administrator would be, and its operations are recorded with actor `web`

### Requirement: A session ends when it should
A session SHALL stop being valid on logout, when the server restarts, after 30 days without a request, when its account is disabled, and when its account's password is reset by an administrator; when a person changes their own password every other session of that account SHALL end.

#### Scenario: A disabled account
- **WHEN** an administrator disables an account that has a session
- **THEN** the next request with that session is answered 401

#### Scenario: Logging out
- **WHEN** `DELETE /api/v1/session` is sent and the old cookie is used again
- **THEN** the answer is 401
