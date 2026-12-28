export const admin = {
  title: "Administration", overview: "Overview",
  // Its pages: the groups of the sidebar, and the names no other part of the page has.
  care: "Care",
  imports: "Imports", checks: "Checks and trash", address: "Address", system: "System",
  // How the server stands, under "Administration"; "Backed up" is followed by a time such as "2 hours ago".
  things: { one: "1 thing needs a look", other: "{count} things need a look" },
  backingUp: "Backing up", backingUpShare: "Backing up, {percent}", backedUp: "Backed up",
  // What is wrong: what it is, and in a few words for that line.
  backupFailed: "The last backup failed", backupFailedShort: "Last backup failed",
  backupIncomplete: "The last backup is not complete", backupIncompleteShort: "Last backup not complete",
  noBackup: "Nothing is backed up", noBackupShort: "Not backed up", chooseFolder: "Choose a folder on another drive",
  noBackupYet: "No backup has been made yet", noBackupYetShort: "Not backed up yet",
  damagedShort: "Some originals are damaged",
  storageAway: "The storage of the originals is not available", storageAwayShort: "Storage not available",
  storageTrouble: "The storage of the originals has a problem", storageTroubleShort: "Storage has a problem",
  storageLate: "Originals are waiting to be moved to their storage", storageLateShort: "Storage is behind",
  notFollowed: "The watched folders are not followed", notFollowedShort: "Watched folders not followed",
  folders: { one: "A watched folder needs a look", other: "{count} watched folders need a look" },
  searchUnusable: "Search cannot be used",
} as const;
