# Spec Delta

## Purpose

Running fotela in the background from boot, installed in minutes.

## ADDED Requirements

### Requirement: The service starts at login or boot and survives a restart of the machine
After `fotela service install` the server SHALL be running after the machine restarts, with no command typed.

#### Scenario: Reboot
- **WHEN** the machine is restarted
- **THEN** the timeline page answers

### Requirement: Uninstalling removes the service and nothing else
`fotela service uninstall` SHALL remove what install created and SHALL NOT touch the data directory.

#### Scenario: Uninstall
- **WHEN** the service is uninstalled
- **THEN** the data directory is unchanged

### Requirement: From download to running in ten minutes
On a clean supported machine the documented steps SHALL take a new user from download to a running service in under ten minutes.

#### Scenario: Three clean machines
- **WHEN** the quick-start is followed on clean macOS, Ubuntu and Windows
- **THEN** each is serving within ten minutes

### Requirement: The container needs only a volume
The Docker image SHALL run with a data volume and a port mapping and nothing else installed.

#### Scenario: `docker run`
- **WHEN** the image is started with a volume
- **THEN** the page answers and HEIC, DNG and video thumbnails are made
