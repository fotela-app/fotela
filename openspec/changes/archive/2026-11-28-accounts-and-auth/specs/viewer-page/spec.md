# Spec Delta

## ADDED Requirements

### Requirement: The page asks who is there before showing anything
While no account exists the page SHALL show the timeline as before and offer to set up accounts; when accounts exist and there is no session it SHALL show the login form and request no library; an answer of 401 to any of its requests SHALL return it to the login form.

#### Scenario: Opening the page without a session
- **WHEN** the page is opened on a server with accounts and no session
- **THEN** the login form is shown and no library is requested

#### Scenario: A server without accounts
- **WHEN** the page is opened on a server with no account
- **THEN** the timeline is shown, with a control that opens the first-administrator form

#### Scenario: The session ends while the page is open
- **WHEN** a request of the page is answered 401
- **THEN** the login form is shown

### Requirement: A person can change their password and log out
The page SHALL show who is logged in and offer to change that account's password and to log out.

#### Scenario: Logging out
- **WHEN** "Log out" is chosen
- **THEN** the session is ended on the server and the login form is shown

### Requirement: Administrators manage accounts on the page
For an administrator the page SHALL offer an "Accounts" view listing every account with its role and state, a form to add an account, and for each account its level on each library; a member SHALL NOT be offered it.

#### Scenario: A grant given on the page
- **WHEN** an administrator sets a member's level on a library to reader and that member logs in
- **THEN** the member sees that library and cannot change it
