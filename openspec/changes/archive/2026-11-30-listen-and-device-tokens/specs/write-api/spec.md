# Spec Delta

## MODIFIED Requirements

### Requirement: Another site cannot write
A request that is not GET or HEAD and carries no device token SHALL be refused with 403 and nothing recorded when its `Origin` is not one of the server's own or it lacks the `X-Fotela-Request` header. A request carrying a valid device token and no session cookie SHALL NOT need either.

#### Scenario: A form on another page
- **WHEN** a page on another origin posts to the write route
- **THEN** the answer is 403 and the journal is unchanged

#### Scenario: No custom header
- **WHEN** a request with the server's own `Origin` but without `X-Fotela-Request` posts to the write route
- **THEN** the answer is 403 and the journal is unchanged

#### Scenario: A device
- **WHEN** a request with a writer's device token, no cookie, no `Origin` and no `X-Fotela-Request` posts to the write route
- **THEN** the operation is recorded
