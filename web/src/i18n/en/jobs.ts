// What the console's sections share: a job that runs or has ended, what it found, the password asked again.
export const jobs = {
  progressOf: "{done} of {total}",
  finished: "Finished",
  completed: "Completed",
  notCompleted: "Did not complete cleanly",
  findingsCount: { one: "What it found: 1", other: "What it found: {count}" },
  findingsShown: "The first {shown} are shown; the summary counts them all.",
  levelError: "Error",
  levelWarning: "Warning",
  busyBackup: "A backup is running. Another job can start once it ends.",
  busyScan: "A scan of {library} is running. Another job can start once it ends.",
  busyVerify: "A verify is running. Another job can start once it ends.",
  busyTrash: "The trash is being emptied. Another job can start once it ends.",
  busyDownload: "The search model is being downloaded. Another job can start once it ends.",
  yourPassword: "Your password",
  yourPasswordEmpty: "Type your own password.",
  needsLogin: "This asks for your password, and login is off (--no-login). Start the server without --no-login and log in as an administrator to do it here.",
} as const;
