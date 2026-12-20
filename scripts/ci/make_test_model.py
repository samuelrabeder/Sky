"""Writes a tiny llama-architecture GGUF with random weights.

The model produces meaningless text. It exists so integration tests can run
a real Ollama server without downloading a multi-gigabyte model.

Usage: python make_test_model.py OUTPUT.gguf [--context 512]
Requires: pip install gguf numpy
"""

import argparse

import gguf
import numpy as np

EMBED = 64
LAYERS = 2
HEADS = 4
FFN = 128


def build_vocab():
    tokens = ["<unk>", "<s>", "</s>"] + [f"<0x{b:02X}>" for b in range(256)]
    types = [2, 3, 3] + [6] * 256  # unknown, control, control, byte
    extra = [chr(c) for c in range(33, 127)] + ["\u2581"]
    extra += ["\u2581" + w for w in "hello sky the a is and to of in it you this that ok yes no".split()]
    for tok in extra:
        if tok not in tokens:
            tokens.append(tok)
            types.append(1)  # normal
    return tokens, types


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("output")
    parser.add_argument("--context", type=int, default=512)
    args = parser.parse_args()

    rng = np.random.default_rng(0)
    tokens, types = build_vocab()
    vocab = len(tokens)

    w = gguf.GGUFWriter(args.output, "llama")
    w.add_name("sky-test-model")
    w.add_context_length(args.context)
    w.add_embedding_length(EMBED)
    w.add_block_count(LAYERS)
    w.add_feed_forward_length(FFN)
    w.add_head_count(HEADS)
    w.add_head_count_kv(HEADS)
    w.add_layer_norm_rms_eps(1e-5)
    w.add_rope_dimension_count(EMBED // HEADS)
    w.add_file_type(0)  # all F32
    w.add_tokenizer_model("llama")
    w.add_tokenizer_pre("default")
    w.add_token_list(tokens)
    w.add_token_scores([0.0] * 3 + [-1000.0] * 256 + [-float(i) for i in range(vocab - 259)])
    w.add_token_types(types)
    w.add_bos_token_id(1)
    w.add_eos_token_id(2)
    w.add_unk_token_id(0)
    w.add_add_bos_token(True)
    w.add_add_eos_token(False)

    def rand(name, shape):
        w.add_tensor(name, (rng.standard_normal(shape) * 0.2).astype(np.float32))

    def ones(name):
        w.add_tensor(name, np.ones(EMBED, dtype=np.float32))

    rand("token_embd.weight", (vocab, EMBED))
    ones("output_norm.weight")
    rand("output.weight", (vocab, EMBED))
    for i in range(LAYERS):
        p = f"blk.{i}."
        ones(p + "attn_norm.weight")
        ones(p + "ffn_norm.weight")
        for name in ("attn_q", "attn_k", "attn_v", "attn_output"):
            rand(p + name + ".weight", (EMBED, EMBED))
        rand(p + "ffn_gate.weight", (FFN, EMBED))
        rand(p + "ffn_up.weight", (FFN, EMBED))
        rand(p + "ffn_down.weight", (EMBED, FFN))

    w.write_header_to_file()
    w.write_kv_data_to_file()
    w.write_tensors_to_file()
    w.close()


if __name__ == "__main__":
    main()
