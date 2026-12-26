# What the EmbeddingGemma 2 search pack is made from and what it is, pinned.
# Read by scripts/build-search-pack.sh. A checksum pins what is fetched or
# made; it does not vouch for it. Measured 2026-12-17 on macOS 27 (arm64).

# The model (Apache-2.0, with the Gemma Prohibited Use Policy), at a fixed
# revision of its Hugging Face repository.
EG2_REPO=google/embeddinggemma-2
EG2_REVISION=f9972ac22e696a105c482202646979e33e4b5a1e

# Google's published photo encoder, used as published.
EG2_ONNX_REPO=onnx-community/embeddinggemma-2-ONNX
EG2_ONNX_REVISION=daa72c51243991dfcaf9f9137d2c573d8f7790c0
VISION_ENCODER_SHA256=a3fb44f8b5b152cfee6afe16e2cd69e774b7e1d3b822d1db1190ddf7b08b575e
VISION_ENCODER_SIZE=121253
VISION_ENCODER_DATA_SHA256=ca8d28c99feb8129618f141978a27adae25090e0dadb68a30c235e191c01e37e
VISION_ENCODER_DATA_SIZE=671026176

# What scripts/search-pack/export_eg2.py makes: the same bytes on every run
# (canonical graph; eight runs in two environments, 2026-12-17).
BACKBONE_SHA256=d2e320325621cfd72d3bb5d36fa2d6789541eaf1b1b3a8bd25cd43b17fabef14
BACKBONE_SIZE=547347360
WORDS_SHA256=8939336f0b95ffdb32aac7076458f94833a82e2cd951efc82a1d9536c8c98631
WORDS_SIZE=536870912
TOKENIZER_SHA256=4d777ef5bdc1aa36227abdfb77c3e49e7b9c892d16e1b6bda41c393504828be4
TOKENIZER_SIZE=32170510

# The licence text that goes with the pack.
APACHE_URL=https://www.apache.org/licenses/LICENSE-2.0.txt
APACHE_SHA256=cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30

# Where the maintainer publishes the pack's files (approved 2026-12-17).
# Publishing them is the maintainer's step; until then these answer 404.
PACK_RELEASE=https://github.com/fotela-app/fotela/releases/download/search-eg2-1

# The pack eg2q8: the same model with its weights in 8 bits, made from the files above by
# crates/fotela-search/examples/quantise_pack.rs with tract 0.23.12 (the same bytes in ten runs in
# three folders, 2026-12-26, macOS 27 on arm64). Its token table, tokenizer and licence are eg2's.
VISION_Q8_SHA256=e73d3ce8908ac22d68976b690312c7156638eeb127a18e565122fb6689731b67
VISION_Q8_SIZE=226876928
BACKBONE_Q8_SHA256=2c534abe1bf31faccfd1f8487d17f4703626e2c000fbac6baa8a70fca7ea935e
BACKBONE_Q8_SIZE=146164736
# Where the files that are its own are published; the others stay in PACK_RELEASE.
Q8_PACK_RELEASE=https://github.com/fotela-app/fotela/releases/download/search-eg2q8-1
