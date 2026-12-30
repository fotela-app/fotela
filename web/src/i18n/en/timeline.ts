export const timeline = {
  scrubber: "Date",
  // The slider above the photos that makes them larger or smaller.
  size: "Photo size",
  unknownMonth: "Unknown",
  tile: "{type}, {when}",
  select: "Select {name}",
  selectingRange: "Selecting…",
  favourite: "Favourite",
  favouriteSuffix: ", favourite",
  more: "More actions",
  // The heart and the `···` of one tile, named with the photo as its check is, apart from the selection's Favourite.
  favouriteOf: "Favourite {name}",
  moreOf: "More actions for {name}",
  open: "Open",
  downloadJpeg: "Download a JPEG copy",
  video: "Video",
  live: "Live photo",
  noPreview: "no preview yet",
  empty: "Nothing here yet.",
  emptyUpload: "Nothing here yet. Upload photos, or drop them on this page.",
  // What an administrator sees in an empty library.
  noPhotosTitle: "No photos yet",
  noPhotos: "Bring them in from your phone or another service.",
  noPhotosDrop: "Bring them in from your phone or another service, or drop them on this page.",
  bringIn: "Bring photos in",
  emptyUndated: "Every photo in this library has a date.",
  // How many the library has, after its name under the dates in view.
  photos: { one: "1 photo", other: "{count} photos" },
  shown: { one: "{count} shown: that is all of them.", other: "{count} shown: that is all of them." },
} as const;
