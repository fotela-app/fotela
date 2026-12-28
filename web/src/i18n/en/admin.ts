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
  // The Overview: how the server stands, and what it leads to. {ago} is such as "2 hours ago".
  well: "All is well", notRead: "Some of this could not be read", reading: "Reading how the server stands…",
  backedUpRest: "Backed up {ago}. The rest is running.", restRunning: "The rest is running.",
  backedUpNothing: "Backed up {ago}. Nothing needs a look.", nothing: "Nothing needs a look.",
  anyone: "Anyone who reaches this server can see and change everything.",
  couldAlso: "You could also",
  setUpSearch: "Set up search", setUpSearchHint: "Find photos by describing them. A download of {size}",
  bring: "Bring photos from Google Photos", bringHint: "Albums, descriptions and places come along",
  invite: "Invite your family", inviteHint: "Each person gets an account of their own",
  // What runs.
  happening: "Happening now", backupTo: "Backup to {dir}", shareOf: "{percent} · {done} of {total}",
  scanning: "Scanning {library}", verifying: "Checking the photos", emptying: "Emptying the trash",
  downloading: "Downloading the search model",
  working: "A job is running",
  // The disk, and what the server is.
  keptHere: "What fotela keeps here", freeOf: "{free} free of {total}", almostFull: "Almost full: {free} free of {total}",
  notMoved: "Originals not moved yet", derived: "Thumbnails, faces and index", notFotelas: "Not fotela’s",
  thisServer: "This server", loginOffHint: "Start the server without --no-login to use accounts",
  familyHint: "Accounts, invitations and what each person can see",
} as const;
