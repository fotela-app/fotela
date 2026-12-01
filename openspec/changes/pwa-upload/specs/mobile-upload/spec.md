# Spec Delta

## Purpose

Sending photos from a phone's browser to the library, and using the page like an app.

## ADDED Requirements

### Requirement: An interrupted upload continues
Uploads SHALL resume after the screen locks, the page is reloaded or the connection drops, without sending completed files again.

#### Scenario: 300 HEIC, screen locked half way
- **WHEN** 300 HEIC files are queued on an iPhone, the screen is locked mid-way and unlocked
- **THEN** the queue continues and all 300 become assets exactly once

### Requirement: Nothing uploaded depends on the app staying installed
Removing the installed app SHALL NOT affect any asset already uploaded.

#### Scenario: Uninstall
- **WHEN** the app is removed after an upload
- **THEN** the assets are in the library

### Requirement: The app opens without a network
An installed app SHALL open offline and say that it is offline.

#### Scenario: Airplane mode
- **WHEN** the app is opened in airplane mode
- **THEN** its shell appears with an offline notice

### Requirement: The limit is stated
The upload screen SHALL say that uploading stops when the browser is closed.

#### Scenario: Opening upload
- **WHEN** the upload screen is opened
- **THEN** the notice is visible

### Requirement: The service worker caches nothing private beyond the session's rights
Cached responses SHALL not be served to a different account or after logout.

#### Scenario: Logout
- **WHEN** a person logs out and another logs in on the same device
- **THEN** the second sees nothing cached for the first
