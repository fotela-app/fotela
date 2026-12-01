# Spec Delta

## Purpose

What a downloaded fotela contains, and that it works with nothing else installed.

## ADDED Requirements

### Requirement: A package works on a clean machine
On a machine with no decoder installed, an unpacked package SHALL thumbnail HEIC, DNG and video with its own programs.

#### Scenario: A clean runner
- **WHEN** the archive is unpacked on a clean CI runner and the decoder tests run with `included=works`
- **THEN** they pass, reporting the bundled decoders

### Requirement: Every supported target has a package
A release SHALL produce a package for each target of the support matrix, built on that target and not cross-compiled.

#### Scenario: A release
- **WHEN** the release workflow runs
- **THEN** five archives are produced, each tested on its own platform

### Requirement: Bundled programs depend on nothing outside the package
No bundled executable or library SHALL link to a library that is neither in the package nor part of the base system.

#### Scenario: A stray Homebrew library
- **WHEN** a bundle links a library from a package manager's prefix
- **THEN** the build fails naming it

### Requirement: Licences ship with what they cover
Each package SHALL contain the licence texts of every bundled component and a list of all third-party code.

#### Scenario: The LGPL helpers
- **WHEN** the archive is listed
- **THEN** `LICENSE-LGPL-2.1` and `NOTICE` are next to the LGPL programs

### Requirement: A macOS download runs without overriding Gatekeeper
The macOS packages SHALL be signed and notarised.

#### Scenario: A fresh download
- **WHEN** the archive is downloaded with a browser and `fotela` run
- **THEN** it starts without a Gatekeeper refusal
