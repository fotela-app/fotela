export const zones = {
  title: "Time zones",
  intro: "Their times were recorded in UTC because the zone was unknown. Choose the zone they were taken in.",
  without: { one: "1 photo has no time zone", other: "{count} photos have no time zone" },
  byMonth: "By month",
  choose: "Choose the zone",
  month: { one: "{month}, {count} photo", other: "{month}, {count} photos" },
  other: {
    one: "{count} flagged photo has no usable time and cannot be converted here.",
    other: "{count} flagged photos have no usable time and cannot be converted here.",
  },
  zone: "Zone", zonePlaceholder: "Europe/Berlin", from: "From", to: "To", preview: "Preview", apply: "Apply",
  wouldConvert: { one: "{count} photo would be converted to {zone}.", other: "{count} photos would be converted to {zone}." },
  outside: { one: "{count} is outside these dates.", other: "{count} are outside these dates." },
  byHand: { one: "{count} was changed by hand and is left alone.", other: "{count} were changed by hand and are left alone." },
  converted: { one: "{count} photo converted to {zone}.", other: "{count} photos converted to {zone}." },
  allSet: "Every photo in this library has its time zone",
  readOnly: "You can look at this library but not change it.",
} as const;
