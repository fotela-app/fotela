// The browser keeps downloading a video until its source is removed and the
// element reloaded, so emptying the stage is not enough to stop one.

const controllers = new WeakMap<HTMLVideoElement, AbortController>();

/** Listens once; `letGo` removes the listener. Native, not a React prop, so that it can be removed first. */
export function listen(video: HTMLVideoElement, type: "error" | "ended", handler: () => void): void {
  let controller = controllers.get(video);
  if (!controller) {
    controller = new AbortController();
    controllers.set(video, controller);
  }
  video.addEventListener(type, handler, { once: true, signal: controller.signal });
}

/**
 * Stops a video and its download. The listeners go first: removing the source
 * can raise an `error` event, which must not show the fallback.
 */
export function letGo(video: HTMLVideoElement): void {
  controllers.get(video)?.abort();
  controllers.delete(video);
  video.pause();
  video.removeAttribute("src");
  video.load();
}
