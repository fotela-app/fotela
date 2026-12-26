//! The model packs this helper knows, and their folders in a models folder.
//!
//! The list is the helper's, not fotela's: a helper on another computer
//! downloads and checks a pack on its own, so it has to know each file's
//! SHA-256. A pack is installed into `<models>/<id>/` only once every file
//! matches, and `installed.json` is written there last; a folder without it,
//! or with another identity in it, is not a pack.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Names how the helper turns pixels and text into a vector beyond what a
/// pack's entry says: change it when that changes, so that every vector made
/// before is known to be stale.
pub const PIPELINE: &str = "fotela-search pipeline 1";

/// The pipelines before [`PIPELINE`] this helper still runs, newest first. After a new pipeline,
/// the one before is kept for one release: `load` answers a pack's identity under it, so that
/// fotela searches with the old vectors while it makes the new ones in the background. Each
/// family's code runs every pipeline listed here (`Pack::pipeline`).
pub const PREVIOUS: &[&str] = &[];

/// Written last into an installed pack's folder: `{"files": "<hash>"}`, the
/// hash of its files' names, SHA-256s and sizes ([`Known::files_hash`]). Not
/// the identity: a new pipeline or new parameters for the same files change
/// the identity, and must not make anyone download the files again.
pub const MARK: &str = "installed.json";

/// A pack: its files and what its family needs. Everything but its name, its
/// licence and the addresses of its files goes into its identity.
#[derive(Debug, Serialize)]
pub struct Known {
    /// Short, `a-z0-9`, the start of the identity and the folder's name.
    pub id: &'static str,
    /// For people.
    #[serde(skip)]
    pub name: &'static str,
    /// Which code runs it.
    pub family: &'static str,
    /// The length of the vectors it gives.
    pub dim: usize,
    /// For people: the licence, and any policy that goes with it.
    #[serde(skip)]
    pub licence: &'static str,
    pub files: &'static [KnownFile],
    pub eg2: Option<Eg2Params>,
    /// The pack that took its place: not offered any more where it is not installed.
    #[serde(skip)]
    pub replaced_by: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct KnownFile {
    pub name: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    /// Where it is downloaded from.
    #[serde(skip)]
    pub url: &'static str,
}

/// EmbeddingGemma 2: a photo encoder, and a backbone that photos and queries
/// share (`scripts/search-pack/export_eg2.py`).
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Eg2Params {
    pub vision_encoder: &'static str,
    pub backbone: &'static str,
    /// The token table, `vocabulary` rows of `width` little-endian f32.
    pub words: &'static str,
    pub tokenizer: &'static str,
    /// Put before a query's text.
    pub query_prompt: &'static str,
    /// The length of a token's embedding and of a photo's soft token.
    pub width: usize,
    pub vocabulary: u32,
    /// The length of the backbone's output, cut to `dim` and made unit again.
    pub output: usize,
    /// Pixels a side of a patch.
    pub patch: usize,
    /// Patches a side pooled into one soft token.
    pub pool: usize,
    /// Soft tokens a photo gets at most.
    pub soft_tokens: usize,
    /// A query is cut to this many tokens.
    pub max_text_tokens: usize,
    pub bos: u32,
    pub eos: u32,
    pub image_start: u32,
    pub image_end: u32,
}

/// One file of an EmbeddingGemma 2 pack, published in a release of fotela (`PACK_RELEASE` and
/// `Q8_PACK_RELEASE` in `scripts/search-pack/pins.sh`).
macro_rules! eg2_file {
    ($release:literal, $name:literal, $sha256:literal, $size:literal) => {
        KnownFile {
            name: $name,
            sha256: $sha256,
            size: $size,
            url: concat!(
                "https://github.com/fotela-app/fotela/releases/download/",
                $release,
                "/",
                $name
            ),
        }
    };
}

/// The token table, the tokenizer and the licence: the same files in both packs.
const EG2_WORDS: KnownFile = eg2_file!(
    "search-eg2-1",
    "words.f32",
    "8939336f0b95ffdb32aac7076458f94833a82e2cd951efc82a1d9536c8c98631",
    536870912
);
const EG2_TOKENIZER: KnownFile = eg2_file!(
    "search-eg2-1",
    "tokenizer.json",
    "4d777ef5bdc1aa36227abdfb77c3e49e7b9c892d16e1b6bda41c393504828be4",
    32170510
);
const EG2_LICENCE: KnownFile = eg2_file!(
    "search-eg2-1",
    "LICENSE-EmbeddingGemma2",
    "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
    11358
);

const EG2: Eg2Params = Eg2Params {
    vision_encoder: "vision_encoder.onnx",
    backbone: "backbone.onnx",
    words: "words.f32",
    tokenizer: "tokenizer.json",
    query_prompt: "task: search result | query: ",
    width: 512,
    vocabulary: 262144,
    output: 768,
    patch: 16,
    pool: 3,
    soft_tokens: 70,
    max_text_tokens: 256,
    bos: 2,
    eos: 1,
    image_start: 255999,
    image_end: 258882,
};

const EG2_POLICY: &str = "Apache-2.0, with the Gemma Prohibited Use Policy";

/// Every pack this helper knows; the hashes are `scripts/search-pack/pins.sh`'s.
pub const KNOWN: &[Known] = &[
    // EmbeddingGemma 2 with its weights in 8 bits.
    Known {
        id: "eg2q8",
        name: "EmbeddingGemma 2 (8-bit)",
        family: "eg2",
        dim: 512,
        licence: EG2_POLICY,
        files: &[
            eg2_file!(
                "search-eg2q8-1",
                "vision.q8.nnef.tar",
                "e73d3ce8908ac22d68976b690312c7156638eeb127a18e565122fb6689731b67",
                226876928
            ),
            eg2_file!(
                "search-eg2q8-1",
                "backbone.q8.nnef.tar",
                "2c534abe1bf31faccfd1f8487d17f4703626e2c000fbac6baa8a70fca7ea935e",
                146164736
            ),
            EG2_WORDS,
            EG2_TOKENIZER,
            EG2_LICENCE,
            eg2_file!(
                "search-eg2q8-1",
                "NOTICE-EmbeddingGemma2-8bit",
                "5477c90fe2fc9b382dac806eff29b390a7bc6624ceed2f51c9700471eddecba9",
                862
            ),
        ],
        eg2: Some(Eg2Params {
            vision_encoder: "vision.q8.nnef.tar",
            backbone: "backbone.q8.nnef.tar",
            ..EG2
        }),
        replaced_by: None,
    },
    Known {
        id: "eg2",
        name: "EmbeddingGemma 2",
        family: "eg2",
        dim: 512,
        licence: EG2_POLICY,
        files: &[
            eg2_file!(
                "search-eg2-1",
                "vision_encoder.onnx",
                "a3fb44f8b5b152cfee6afe16e2cd69e774b7e1d3b822d1db1190ddf7b08b575e",
                121253
            ),
            eg2_file!(
                "search-eg2-1",
                "vision_encoder.onnx_data",
                "ca8d28c99feb8129618f141978a27adae25090e0dadb68a30c235e191c01e37e",
                671026176
            ),
            eg2_file!(
                "search-eg2-1",
                "backbone.onnx",
                "d2e320325621cfd72d3bb5d36fa2d6789541eaf1b1b3a8bd25cd43b17fabef14",
                547347360
            ),
            EG2_WORDS,
            EG2_TOKENIZER,
            EG2_LICENCE,
            eg2_file!(
                "search-eg2-1",
                "NOTICE-EmbeddingGemma2",
                "7f6b0dacdc7c118113e44d869db06d60bbfdd1c54a7c8b3c1b207613bbf5d722",
                653
            ),
        ],
        eg2: Some(EG2),
        replaced_by: Some("eg2q8"),
    },
];

impl Known {
    pub fn find(id: &str) -> Result<&'static Known, String> {
        KNOWN
            .iter()
            .find(|k| k.id == id)
            .ok_or_else(|| format!("this helper knows no pack {id:?}"))
    }

    /// `<id>-<8 hex>`: [`PIPELINE`] and the entry, hashed. Vectors of two
    /// identities are never compared.
    pub fn identity(&self) -> String {
        identity_of(self, PIPELINE)
    }

    /// Its identities under the pipelines kept from before ([`PREVIOUS`]).
    pub fn previous(&self) -> Vec<String> {
        PREVIOUS.iter().map(|p| identity_of(self, p)).collect()
    }

    /// The pipeline that gives `identity`: [`PIPELINE`] or one kept from before.
    pub fn pipeline_of(&self, identity: &str) -> Option<&'static str> {
        std::iter::once(PIPELINE)
            .chain(PREVIOUS.iter().copied())
            .find(|p| identity_of(self, p) == identity)
    }

    /// The bytes of every file.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The hash of the files' names, SHA-256s and sizes: what an
    /// installed pack's mark names.
    pub fn files_hash(&self) -> String {
        let hash = blake3::hash(&serde_json::to_vec(self.files).unwrap_or_default());
        hash.to_hex()[..16].to_owned()
    }

    /// Whether `<models>/<id>/` holds this pack's files, as installed: by its
    /// mark only.
    pub fn installed(&self, models: &Path) -> bool {
        read_mark(&models.join(self.id)).is_some_and(|m| m == self.files_hash())
    }
}

fn identity_of(entry: &Known, pipeline: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(pipeline.as_bytes());
    hasher.update(b"\n");
    // Serialising a struct of fixed fields gives the same bytes every time.
    hasher.update(&serde_json::to_vec(entry).unwrap_or_default());
    format!("{}-{}", entry.id, &hasher.finalize().to_hex()[..8])
}

fn read_mark(dir: &Path) -> Option<String> {
    let bytes = fs::read(dir.join(MARK)).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("files")?.as_str().map(str::to_owned)
}

/// An installed pack, ready to load.
#[derive(Debug)]
pub struct Pack {
    pub dir: PathBuf,
    pub known: &'static Known,
    pub identity: String,
    /// [`PIPELINE`], or one kept from before when that identity was asked for.
    pub pipeline: &'static str,
}

impl Pack {
    /// `<models>/<id>/`, when it holds the pack `id` as this helper knows it, under `identity` (one of [`Known::identity`] and [`Known::previous`]).
    pub fn open_as(models: &Path, id: &str, identity: &str) -> Result<Pack, String> {
        let known = Known::find(id)?;
        let pipeline = known.pipeline_of(identity).ok_or_else(|| {
            format!(
                "this helper cannot load {identity}: it runs {} under {}",
                known.id,
                std::iter::once(known.identity())
                    .chain(known.previous())
                    .collect::<Vec<_>>()
                    .join(" or ")
            )
        })?;
        Ok(Pack {
            identity: identity.to_owned(),
            pipeline,
            ..Pack::open_known(models, known)?
        })
    }

    /// `<models>/<id>/`, when its mark names `known`'s files and every file
    /// has its size.
    pub fn open_known(models: &Path, known: &'static Known) -> Result<Pack, String> {
        let dir = models.join(known.id);
        let identity = known.identity();
        match read_mark(&dir) {
            Some(mark) if mark == known.files_hash() => {}
            Some(_) => {
                return Err(format!(
                    "{} holds another version of {}: install it again",
                    dir.display(),
                    known.name
                ));
            }
            None => return Err(format!("{} is not installed in {}", known.name, models.display())),
        }
        for file in known.files {
            let path = dir.join(file.name);
            let size = fs::metadata(&path)
                .map_err(|e| format!("{} is missing: {e}", path.display()))?
                .len();
            if size != file.size {
                return Err(format!("{} is {size} bytes, not {}", path.display(), file.size));
            }
        }
        Ok(Pack {
            dir,
            known,
            identity,
            pipeline: PIPELINE,
        })
    }

    /// The path of the pack's file `name`, which its entry must list.
    pub fn file(&self, name: &str) -> Result<PathBuf, String> {
        if self.known.files.iter().any(|f| f.name == name) {
            Ok(self.dir.join(name))
        } else {
            Err(format!("the pack does not list {name}"))
        }
    }
}

/// Installs the pack whose files are among `files` (found by their names)
/// into `<models>/<id>/`. Returns the pack.
pub fn install_from(models: &Path, files: &[PathBuf]) -> Result<&'static Known, String> {
    let named = |name: &str| files.iter().find(|f| f.file_name().is_some_and(|n| n == name));
    let known = KNOWN
        .iter()
        .find(|k| k.files.iter().all(|f| named(f.name).is_some()))
        .ok_or("the files given are not every file of a pack this helper knows")?;
    install(models, known, |file, into| {
        let from = named(file.name).ok_or("a file went missing")?;
        let source = fs::File::open(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
        copy_checked(source, into, file)
    })?;
    Ok(known)
}

/// Installs `known` into `<models>/<id>/`: `fetch` writes each file into the
/// staging folder and checks it ([`copy_checked`]); then the mark is written
/// and the folder renamed into place, replacing what was there. On an error
/// the staging folder is removed and what was installed stays.
pub fn install(
    models: &Path,
    known: &'static Known,
    mut fetch: impl FnMut(&KnownFile, &mut fs::File) -> Result<(), String>,
) -> Result<(), String> {
    fs::create_dir_all(models).map_err(|e| format!("cannot make {}: {e}", models.display()))?;
    let staging = models.join(format!(".install-{}", known.id));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir(&staging).map_err(|e| format!("cannot make {}: {e}", staging.display()))?;
    let made = (|| {
        for file in known.files {
            let path = staging.join(file.name);
            let mut into = fs::File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            fetch(file, &mut into)?;
            into.sync_all().map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        let mark = serde_json::json!({ "files": known.files_hash() });
        fs::write(staging.join(MARK), serde_json::to_vec(&mark).map_err(|e| e.to_string())?)
            .map_err(|e| format!("cannot write the mark: {e}"))?;
        let dir = models.join(known.id);
        let old = models.join(format!(".old-{}", known.id));
        let _ = fs::remove_dir_all(&old);
        if dir.exists() {
            fs::rename(&dir, &old).map_err(|e| format!("cannot move {} aside: {e}", dir.display()))?;
        }
        fs::rename(&staging, &dir).map_err(|e| format!("cannot move the pack into {}: {e}", dir.display()))?;
        let _ = fs::remove_dir_all(&old);
        Ok(())
    })();
    if made.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    made
}

/// Removes the folder of `known` from `models`: moved aside first, so that an
/// interrupted removal leaves no half pack where a whole one is looked for.
/// Says whether there was one.
pub fn remove(models: &Path, known: &Known) -> Result<bool, String> {
    let dir = models.join(known.id);
    let old = models.join(format!(".old-{}", known.id));
    let _ = fs::remove_dir_all(&old);
    if !dir.exists() {
        return Ok(false);
    }
    fs::rename(&dir, &old).map_err(|e| format!("cannot move {} aside: {e}", dir.display()))?;
    fs::remove_dir_all(&old).map_err(|e| format!("cannot remove {}: {e}", old.display()))?;
    Ok(true)
}

/// Copies `from` into `into`, refusing it unless its size and SHA-256 are
/// `file`'s.
pub fn copy_checked(mut from: impl Read, into: &mut fs::File, file: &KnownFile) -> Result<(), String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = from
            .read(&mut buffer)
            .map_err(|e| format!("cannot read {}: {e}", file.name))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > file.size {
            return Err(format!("{} is longer than {} bytes", file.name, file.size));
        }
        hasher.update(&buffer[..n]);
        into.write_all(&buffer[..n])
            .map_err(|e| format!("cannot write {}: {e}", file.name))?;
    }
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if size != file.size || got != file.sha256 {
        return Err(format!(
            "{} is not the published file: {size} bytes with SHA-256 {got}, not {} bytes with {}",
            file.name, file.size, file.sha256
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    static SMALL: Known = SMALL_FIELDS;
    const SMALL_FIELDS: Known = Known {
        id: "small",
        name: "Small",
        family: "none",
        dim: 2,
        licence: "",
        files: &[KnownFile {
            name: "a.bin",
            // SHA-256 of "abc".
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            size: 3,
            url: "",
        }],
        eg2: None,
        replaced_by: None,
    };

    #[test]
    fn the_identity_changes_with_the_files_and_the_pipeline_but_not_the_name_or_the_address() {
        let a = SMALL.identity();
        assert!(a.starts_with("small-") && a.len() == "small-".len() + 8, "{a}");
        let renamed = Known {
            name: "Other",
            licence: "x",
            files: SMALL.files,
            ..SMALL
        };
        assert_eq!(renamed.identity(), a);
        static MOVED: [KnownFile; 1] = [KnownFile {
            name: "a.bin",
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            size: 3,
            url: "https://elsewhere/a.bin",
        }];
        assert_eq!(Known { files: &MOVED, ..SMALL }.identity(), a);
        static CHANGED: [KnownFile; 1] = [KnownFile {
            name: "a.bin",
            sha256: "00",
            size: 3,
            url: "",
        }];
        assert_ne!(
            Known {
                files: &CHANGED,
                ..SMALL
            }
            .identity(),
            a
        );
        assert_ne!(identity_of(&SMALL, "fotela-search pipeline 2"), a);
        assert_eq!(SMALL.pipeline_of(&a), Some(PIPELINE));
        assert_eq!(SMALL.pipeline_of(&identity_of(&SMALL, "fotela-search pipeline 0")), None);
        for (pipeline, identity) in PREVIOUS.iter().zip(SMALL.previous()) {
            assert_eq!(SMALL.pipeline_of(&identity), Some(*pipeline));
        }
    }

    #[test]
    fn eg2s_identity_is_fixed() {
        // A change here makes every library index its photos again: make it
        // only with the pack or the pipeline.
        for (id, fixed) in [("eg2", "eg2-6fdcc303"), ("eg2q8", "eg2q8-86e5e51a")] {
            let identity = Known::find(id).unwrap().identity();
            assert_eq!(identity, fixed);
            // fotela uses a pack only with the vectors its known photos must give
            // under this identity.
            let known = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../fotela-media/assets/search/{identity}.json"));
            assert!(known.is_file(), "{} is missing", known.display());
        }
        assert!(KNOWN.iter().all(|k| k.files.iter().all(|f| f.url.ends_with(f.name))));
        for replaced in KNOWN.iter().filter_map(|k| k.replaced_by) {
            assert!(Known::find(replaced).unwrap().replaced_by.is_none());
        }
    }

    #[test]
    fn a_file_is_installed_only_with_its_hash_and_size() {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("x");
        let mut f = fs::File::create(&into).unwrap();
        assert!(copy_checked(&b"abc"[..], &mut f, &SMALL.files[0]).is_ok());
        let mut f = fs::File::create(&into).unwrap();
        assert!(copy_checked(&b"abd"[..], &mut f, &SMALL.files[0]).is_err());
        let mut f = fs::File::create(&into).unwrap();
        assert!(copy_checked(&b"abcd"[..], &mut f, &SMALL.files[0]).is_err());
    }

    #[test]
    fn an_install_that_fails_leaves_what_was_installed() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path();
        install(models, &SMALL, |file, into| copy_checked(&b"abc"[..], into, file)).unwrap();
        assert!(SMALL.installed(models));
        assert!(Pack::open_known(models, &SMALL).is_ok());
        assert!(install(models, &SMALL, |file, into| copy_checked(&b"xyz"[..], into, file)).is_err());
        assert!(SMALL.installed(models));
        assert_eq!(fs::read(models.join("small").join("a.bin")).unwrap(), b"abc");
        assert!(!models.join(".install-small").exists());
        // Installed files stay installed when only the pipeline or the
        // parameters change.
        static RETUNED: Known = Known { dim: 3, ..SMALL_FIELDS };
        assert!(RETUNED.installed(models));
        assert_ne!(RETUNED.identity(), SMALL.identity());
        // A file of another size is found at open.
        fs::write(models.join("small").join("a.bin"), b"ab").unwrap();
        assert!(Pack::open_known(models, &SMALL).is_err());
    }

    #[test]
    fn a_removed_pack_is_gone_whole_and_another_stays() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path();
        assert!(!remove(models, &SMALL).unwrap(), "nothing to remove");
        install(models, &SMALL, |file, into| copy_checked(&b"abc"[..], into, file)).unwrap();
        fs::create_dir_all(models.join("other")).unwrap();
        assert!(remove(models, &SMALL).unwrap());
        assert!(!SMALL.installed(models));
        assert!(!models.join("small").exists() && !models.join(".old-small").exists());
        assert!(models.join("other").exists());
    }
}
