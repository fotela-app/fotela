//! Deciding which Takeout sidecar belongs to which media file. Google's naming
//! has several generations (`.json`, `.supplemental-metadata.json`, a counter
//! moved in front of the extension, `-edited` copies, names cut short), so the
//! rules are tried in a fixed order and the first hit wins.

use std::collections::{BTreeMap, BTreeSet};

/// Shortened sidecar names are only trusted from this many characters.
const MIN_SHORT_PREFIX: usize = 30;

/// For the file names of one directory, which sidecar (a file name in the
/// same directory) belongs to each media file. `title_of` reads the `title`
/// field of a sidecar by its file name (the caller opens and parses it); it is
/// only called for rule 5.
///
/// Media files are all names that do not end in `.json` (case-insensitive)
/// and do not start with `.`. A media file with no sidecar is absent from the
/// result.
pub fn pair(names: &[String], title_of: impl Fn(&str) -> Option<String>) -> BTreeMap<String, String> {
    let present: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let mut out = BTreeMap::new();
    for name in names {
        if name.starts_with('.') || name.to_ascii_lowercase().ends_with(".json") {
            continue;
        }
        let found = rules_1_to_3(name, &present)
            .or_else(|| rule_4(name, &present))
            .or_else(|| rule_5(name, names, &title_of));
        if let Some(sidecar) = found {
            out.insert(name.clone(), sidecar);
        }
    }
    out
}

/// Split a name at its last `.` into stem and extension.
fn split_ext(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('.')
}

fn rules_1_to_3(name: &str, present: &BTreeSet<&str>) -> Option<String> {
    let has = |candidate: &String| present.contains(candidate.as_str());
    let plain = format!("{name}.json");
    if has(&plain) {
        return Some(plain);
    }
    let supplemental = format!("{name}.supplemental-metadata.json");
    if has(&supplemental) {
        return Some(supplemental);
    }
    let (stem, ext) = split_ext(name)?;
    let (base, k) = stem.strip_suffix(')')?.rsplit_once('(')?;
    if k.is_empty() || !k.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let counted = format!("{base}.{ext}({k}).json");
    if has(&counted) {
        return Some(counted);
    }
    let counted_supplemental = format!("{base}.{ext}.supplemental-metadata({k}).json");
    has(&counted_supplemental).then_some(counted_supplemental)
}

fn rule_4(name: &str, present: &BTreeSet<&str>) -> Option<String> {
    let (stem, ext) = split_ext(name)?;
    let orig = format!("{}.{ext}", stem.strip_suffix("-edited")?);
    rules_1_to_3(&orig, present)
}

fn rule_5(name: &str, names: &[String], title_of: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let long = format!("{name}.supplemental-metadata");
    let mut found = None;
    for candidate in names {
        if candidate == "metadata.json" {
            continue;
        }
        let Some(p) = candidate.strip_suffix(".json") else {
            continue;
        };
        if p.chars().count() < MIN_SHORT_PREFIX || !(name.starts_with(p) || long.starts_with(p)) {
            continue;
        }
        if title_of(candidate).as_deref() != Some(name) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(candidate.clone());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    type Row<'a> = (Vec<&'a str>, Vec<(&'a str, &'a str)>, Vec<(&'a str, &'a str)>);

    fn run(listing: &[&str], titles: &[(&str, &str)]) -> BTreeMap<String, String> {
        let names: Vec<String> = listing.iter().map(|s| s.to_string()).collect();
        let titles: BTreeMap<String, String> = titles.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        pair(&names, |n| titles.get(n).cloned())
    }

    fn expect(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn each_file_finds_the_sidecar_google_gave_it() {
        let long = "Screenshot_20190612-083100_Some Long App Name.jpg";
        assert_eq!(long.chars().count(), 49);
        let long_side = "Screenshot_20190612-083100_Some Long App Name.j.json";
        let other_long = "Screenshot_20190612-083100_Some Long App Name2.jpg";
        let short_side = "Screenshot_2019061.json";
        let table: Vec<Row> = vec![
            (
                vec!["IMG_0001.jpg", "IMG_0001.jpg.json"],
                vec![],
                vec![("IMG_0001.jpg", "IMG_0001.jpg.json")],
            ),
            (
                vec!["IMG_0001.jpg", "IMG_0001.jpg.supplemental-metadata.json"],
                vec![],
                vec![("IMG_0001.jpg", "IMG_0001.jpg.supplemental-metadata.json")],
            ),
            (
                vec!["IMG_0001.jpg", "IMG_0001.jpg.json", "IMG_0001.jpg.supplemental-metadata.json"],
                vec![],
                vec![("IMG_0001.jpg", "IMG_0001.jpg.json")],
            ),
            (
                vec!["IMG_0001(1).jpg", "IMG_0001.jpg(1).json", "IMG_0001.jpg", "IMG_0001.jpg.json"],
                vec![],
                vec![
                    ("IMG_0001(1).jpg", "IMG_0001.jpg(1).json"),
                    ("IMG_0001.jpg", "IMG_0001.jpg.json"),
                ],
            ),
            (
                vec!["IMG_0001(2).jpg", "IMG_0001.jpg.supplemental-metadata(2).json"],
                vec![],
                vec![("IMG_0001(2).jpg", "IMG_0001.jpg.supplemental-metadata(2).json")],
            ),
            (
                vec!["IMG_0001-edited.jpg", "IMG_0001.jpg", "IMG_0001.jpg.json"],
                vec![],
                vec![
                    ("IMG_0001-edited.jpg", "IMG_0001.jpg.json"),
                    ("IMG_0001.jpg", "IMG_0001.jpg.json"),
                ],
            ),
            (
                vec!["IMG_0001-edited.jpg", "IMG_0001.jpg.json"],
                vec![],
                vec![("IMG_0001-edited.jpg", "IMG_0001.jpg.json")],
            ),
            (vec![long, long_side], vec![(long_side, long)], vec![(long, long_side)]),
            (vec![long, long_side], vec![(long_side, "Other.jpg")], vec![]),
            (
                vec![long, other_long, long_side],
                vec![(long_side, long)],
                vec![(long, long_side)],
            ),
            (vec![long, short_side], vec![(short_side, long)], vec![]),
            (
                vec!["metadata.json", "photo.jpg"],
                vec![("metadata.json", "photo.jpg")],
                vec![],
            ),
            (vec![".hidden.jpg", ".hidden.jpg.json"], vec![], vec![]),
            (vec!["README", "README.json"], vec![], vec![("README", "README.json")]),
            (
                vec!["clip.MOV", "clip.MOV.json", "clip.mov.json"],
                vec![],
                vec![("clip.MOV", "clip.MOV.json")],
            ),
            (vec!["photo.JSON"], vec![], vec![]),
        ];
        for (listing, titles, expected) in table {
            assert_eq!(run(&listing, &titles), expect(&expected), "{listing:?}");
        }
    }

    #[test]
    fn a_shortened_sidecar_needs_thirty_characters_and_one_titled_candidate() {
        let name = "abcdefghijklmnopqrstuvwxyz0123456789.jpg";
        let p30 = &name[..30];
        let p29 = &name[..29];
        let (s30, s29) = (format!("{p30}.json"), format!("{p29}.json"));
        let titles = [(s30.as_str(), name), (s29.as_str(), name)];
        assert_eq!(run(&[name, &s30], &titles), expect(&[(name, &s30)]));
        assert_eq!(run(&[name, &s29], &titles), expect(&[]));
        // Two sidecars both claiming the file: ambiguous, so neither.
        let s31 = format!("{}.json", &name[..31]);
        let titles = [(s30.as_str(), name), (s31.as_str(), name)];
        assert_eq!(run(&[name, &s30, &s31], &titles), expect(&[]));
        // A prefix of `<name>.supplemental-metadata` also counts.
        let side = format!("{name}.supplemental-meta.json");
        assert_eq!(run(&[name, &side], &[(side.as_str(), name)]), expect(&[(name, &side)]));
    }

    #[test]
    fn titles_are_read_only_when_rules_one_to_four_find_nothing() {
        let names: Vec<String> = [
            "a.jpg",
            "a.jpg.json",
            "b(1).jpg",
            "b.jpg(1).json",
            "c-edited.jpg",
            "c.jpg.json",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let result = pair(&names, |_| panic!("title_of must not be called"));
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn pairing_never_panics_on_odd_names() {
        let odd = ["", ".", "(1)", "a(1)", "a.(1)", "x-edited", "-edited.jpg", "全家福(1).jpg"];
        let mut listing: Vec<&str> = odd.to_vec();
        listing.push("全家福.jpg(1).json");
        let result = run(&listing, &[]);
        assert_eq!(result.get("全家福(1).jpg").map(String::as_str), Some("全家福.jpg(1).json"));
    }
}
