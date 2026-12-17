//! A model pack: the folder `fotela` installs a model into, and the
//! `pack.json` it writes there from the list of packs it knows. The helper
//! reads only what the manifest says, so another pack of a family it knows
//! needs no new helper.

use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Names how the helper turns pixels and text into a vector beyond what the
/// manifest says: change it when that changes, so that every vector made
/// before is known to be stale.
pub const PIPELINE: &str = "fotela-search pipeline 1";

/// The manifest's file name in a pack's folder.
pub const MANIFEST: &str = "pack.json";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The manifest's own format: 1.
    pub pack: u32,
    /// Short, `a-z0-9`, the start of the identity: `eg2`.
    pub id: String,
    /// For people: `EmbeddingGemma 2`.
    pub name: String,
    /// Which code runs it.
    pub family: String,
    /// The length of the vectors the pack gives.
    pub dim: usize,
    /// Every file of the pack.
    pub files: Vec<PackFile>,
    /// What the `eg2` family needs, when it is that family.
    #[serde(default)]
    pub eg2: Option<Eg2Params>,
}

/// A file of the pack. Its SHA-256 and address are fotela's, which checks
/// them when it installs the pack; the helper checks the size.
#[derive(Debug, Clone, Deserialize)]
pub struct PackFile {
    pub name: String,
    pub size: u64,
}

/// EmbeddingGemma 2: a photo encoder, and a backbone that photos and queries
/// share (`scripts/search-pack/export_eg2.py`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Eg2Params {
    pub vision_encoder: String,
    pub backbone: String,
    /// The token table, `vocabulary` rows of `width` little-endian f32.
    pub words: String,
    pub tokenizer: String,
    /// Put before a query's text.
    pub query_prompt: String,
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

/// A pack's folder and its manifest, as read.
#[derive(Debug, Clone)]
pub struct Pack {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// `<id>-<8 hex>`: the manifest's bytes and [`PIPELINE`], hashed. Vectors
    /// of two identities are never compared.
    pub identity: String,
}

impl Pack {
    /// Reads `dir/pack.json` and checks that every file it names is there,
    /// with its size.
    pub fn open(dir: &Path) -> Result<Pack, String> {
        let path = dir.join(MANIFEST);
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let manifest: Manifest =
            serde_json::from_slice(&bytes).map_err(|e| format!("{} is not a pack manifest: {e}", path.display()))?;
        if manifest.pack != 1 {
            return Err(format!("{} is a pack of format {}, not 1", path.display(), manifest.pack));
        }
        let short =
            (1..=16).contains(&manifest.id.len()) && manifest.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !short || manifest.dim == 0 {
            return Err(format!("{} names no usable id or length", path.display()));
        }
        for file in &manifest.files {
            let simple = !file.name.is_empty()
                && file
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
                && !file.name.starts_with('.');
            if !simple {
                return Err(format!("{} names a file {:?}", path.display(), file.name));
            }
            let on_disk = dir.join(&file.name);
            let size = std::fs::metadata(&on_disk)
                .map_err(|e| format!("{} is missing: {e}", on_disk.display()))?
                .len();
            if size != file.size {
                return Err(format!("{} is {size} bytes, not {}", on_disk.display(), file.size));
            }
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(PIPELINE.as_bytes());
        hasher.update(b"\n");
        hasher.update(&bytes);
        let hash = hasher.finalize().to_hex();
        Ok(Pack {
            dir: dir.to_path_buf(),
            identity: format!("{}-{}", manifest.id, &hash[..8]),
            manifest,
        })
    }

    /// The path of the pack's file `name`, which the manifest must list.
    pub fn file(&self, name: &str) -> Result<PathBuf, String> {
        if self.manifest.files.iter().any(|f| f.name == name) {
            Ok(self.dir.join(name))
        } else {
            Err(format!("the pack does not list {name}"))
        }
    }
}
