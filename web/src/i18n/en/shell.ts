export const shell = {
  photos: "Photos", favourites: "Favourites", albums: "Albums", tags: "Tags", noDate: "No date", trash: "Trash", more: "More", shared: "Shared with me", libraries: "Libraries", showing: "Showing",
  library: "Library", sharedNew: "Something new", shareLibrary: "Share this library", leaveLibrary: "Leave this library",
  // The sidebar's sections.
  photosSection: "Photos", collections: "Collections", sharing: "Sharing",
  showSidebar: "Show sidebar", hideSidebar: "Hide sidebar",
  // The sidebar's albums: the page of all of them, and the menu beside the heading.
  allAlbums: "All albums", albumsMore: "Albums: more actions", newAlbum: "New album…", sortChanged: "Recently changed", sortName: "By name",
  // The line at the foot of the sidebar, for administrators; "Backed up" is followed by a time such as "2 hours ago".
  thisServer: "This server", backedUp: "Backed up", backupIncomplete: "Last backup not complete", noBackupYet: "Not backed up yet", noBackup: "No backup set up",
  changeLibrary: "Library: {name}. Change library", libraryMenu: "Library: {name}. Share or leave",
  settings: "Settings", yourAccount: "Your account", devices: "Devices", timeZones: "Time zones",
  familyAndFriends: "Family & friends", backup: "Backup", logOut: "Log out",
  you: "You", searchReady: "Search is ready", searchOff: "Search is not set up",
  server: "Server", watchedFolders: "Watched folders", fromService: "From another service", maintenance: "Maintenance", search: "Search",
  loggedInAs: "Logged in as {name}", accountOf: "Account: {name}", setUp: "Set up accounts", loginOff: "Login is off",
  unreachableMore: "You can look at photos that are already loaded.",
  // While whoever runs the server lets nothing be changed; downloads and backups go on.
  lookOnly: "This library can be looked at and downloaded. Nothing can be changed for now.",
  // While the storage that has the originals does not answer: for everybody, and more for an administrator.
  storageAway: "Some videos and full-size photos can’t be opened or downloaded right now, because the storage they are in is not available. Smaller versions of photos still show.",
  storageAwayWhy: "See what is wrong",
  storageFails: "The storage of the originals has a problem",
  skip: "Skip to the content", views: "Views", notices: "Licences of the software in this page",
  noLibrary: "There is no library yet.", setUpLibrary: "Set up a library", noLibraryAsk: "An administrator can give you one.",
  errorTitle: "This page could not be shown.",
} as const;
