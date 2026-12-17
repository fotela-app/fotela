"""Make the parts of the EmbeddingGemma 2 search pack that are not used as published.

Run by scripts/build-search-pack.sh in its own virtual environment, with -I:

    python -I export_eg2.py --model <snapshot of google/embeddinggemma-2> --out <dir>

Writes into <dir>:

- backbone.onnx (+ backbone.onnx_data): plain ONNX for tract (eager attention, no
  ONNX Runtime fused operators), the sequence length symbolic.
      inputs:  embeds [1, S, 512] f32, attention_mask [1, S] i64
      output:  embedding [1, 768] f32, unit length
  The language model over `embeds`, mean pooling over `attention_mask` and L2
  normalisation, as sentence-transformers does.
- words.f32: the token table, 262144 rows of 512 little-endian f32, each row what
  the model's own `embed_tokens` gives that token id (its scale included). The
  helper reads the rows of the tokens it needs from this file, so the table is
  not held in memory; a photo's soft tokens (the published vision encoder's
  output) take the place of its image tokens.
- tokenizer.json, copied.

Checks the graph against sentence-transformers on a query before writing it.
"""
import argparse
import os
import shutil

import torch
from sentence_transformers import SentenceTransformer

QUERY = "海滩上的狗"
CHUNK = 8192


class Backbone(torch.nn.Module):
    def __init__(self, lm):
        super().__init__()
        self.lm = lm

    def forward(self, embeds, attention_mask):
        h = self.lm(inputs_embeds=embeds, attention_mask=attention_mask).last_hidden_state
        w = attention_mask.unsqueeze(-1).to(h.dtype)
        v = (h * w).sum(1) / w.sum(1)
        return v / v.norm(dim=-1, keepdim=True)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--model", required=True)
    a.add_argument("--out", required=True)
    o = a.parse_args()
    torch.manual_seed(0)
    st = SentenceTransformer(
        o.model,
        device="cpu",
        model_kwargs={"torch_dtype": torch.float32, "attn_implementation": "eager"},
        config_kwargs={"audio_config": None},
        local_files_only=True,
    )
    lm = st[0].model.language_model.eval()
    table = lm.embed_tokens
    backbone = Backbone(lm).eval()

    features = st.preprocess([st.prompts["SearchQuery"] + QUERY])
    ids = features["input_ids"]
    mask = torch.ones_like(ids)
    with torch.no_grad():
        embeds = table(ids)
        got = backbone(embeds, mask)[0]
        want = torch.tensor(st.encode([QUERY], prompt_name="SearchQuery", normalize_embeddings=True)[0])
    cosine = float(got @ want)
    print(f"a query through the backbone against sentence-transformers: cosine {cosine:.7f}", flush=True)
    if cosine < 0.99999:
        raise SystemExit("the backbone does not give sentence-transformers' vector")

    os.makedirs(o.out, exist_ok=True)
    torch.onnx.export(
        backbone,
        (embeds, mask),
        os.path.join(o.out, "backbone.onnx"),
        input_names=["embeds", "attention_mask"],
        output_names=["embedding"],
        dynamic_axes={"embeds": {1: "S"}, "attention_mask": {1: "S"}},
        opset_version=18,
        dynamo=False,
        external_data=True,
    )
    vocabulary = table.weight.shape[0]
    with open(os.path.join(o.out, "words.f32"), "wb") as f, torch.no_grad():
        for start in range(0, vocabulary, CHUNK):
            rows = table(torch.arange(start, min(start + CHUNK, vocabulary)).unsqueeze(0))[0]
            f.write(rows.numpy().astype("<f4", copy=False).tobytes())
    shutil.copyfile(os.path.join(o.model, "tokenizer.json"), os.path.join(o.out, "tokenizer.json"))
    print(f"written: backbone.onnx, words.f32 ({vocabulary} x {table.weight.shape[1]}), tokenizer.json", flush=True)


if __name__ == "__main__":
    main()
