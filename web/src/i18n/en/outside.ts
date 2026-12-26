// The sign-in service this server names ({name}): signing in with it, and signing in there again where others type their password.
export const outside = {
  signIn: "Sign in with {name}",
  someService: "a sign-in service",
  forgot: "Do you sign in with {name}? Then your password is there, not here.",
  passwordIsThere: "Your password is with {name}. Change it there.",
  devicesIntro:
    "Phones and programs stay logged in, also after you change your password with {name}, though signing out everywhere with {name} may log them out. Revoking one logs it out.",
  noReset: "Signs in with {name}, so there is no password here to reset.",
  noPassword: "This account signs in with {name}, and gets no password here. Go to the login page and choose Sign in with {name}.",
  loginPage: "Go to the login page",
  again: "Sign in again",
  againHint: "You have no password here: you sign in with {name}. Do it once more, and you come back to this screen with 5 minutes to go on. What you typed here is not kept.",
  againLink: "Sign in again with {name}",
  againDone: "You have just signed in again with {name}. Go on.",
  againFirst: "Sign in again with {name} first.",
  againEnded: "It is more than 5 minutes since you signed in again. Do it once more.",
  stale: "That sign-in had ended: it took too long, was used already, or began in another browser. Try again.",
  cancelled: "You did not sign in with {name}.",
  refused: "{name} could not sign you in here. If it happens again, tell whoever runs this server.",
  againRefused: "{name} did not say that it was you just now. Sign in there as the person who is logged in here.",
  wait: "Too many tries. Wait a few minutes and try again.",
  insecure: "{name} can sign you in only at an https address of this server. Open the page there.",
} as const;
