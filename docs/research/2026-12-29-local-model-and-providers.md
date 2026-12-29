# The local model, and the providers for AI labels

Looked up on 2026-12-29 for the parts of phase 2 after 2a. Nothing here was built, and no provider was called. Prices and versions change: look again before planning.

## The model: multilingual MiniLM

Apache-2.0. 50 languages, among them English, Spanish and Portuguese. It reads at most 128 tokens and gives 384 numbers ([model card](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2)).

| | File of phase 0 | Smaller file |
|---|---|---|
| From | [Qdrant's copy](https://huggingface.co/Qdrant/paraphrase-multilingual-MiniLM-L12-v2-onnx-Q) | [The makers](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2) |
| Revision | `faf4aa4225822f3bc6376869cb1164e8e3feedd0` | `e8f8c211226b894fcb81acc59f3b34ba3efd5f42` |
| Model | `model_optimized.onnx`, 235,052,644 bytes | `onnx/model_qint8_arm64.onnx`, 118,412,398 bytes |
| SHA-256 | `634d0f66c29dc934c8fa72b8a4fe91dd4d420a22f1d82a241058d4316e659a99` | `783fea82d71a58179b830a4dbd2d58447e640609e98eedf9ffa12622d375a672` |
| `tokenizer.json` | 17,083,009 bytes | 9,081,518 bytes |
| SHA-256 | `fa685fc160bbdbab64058d4fc91b60e62d207e8dc60b9af5c002c5ab946ded00` | `2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8` |
| Together | 252 MB | 128 MB |
| Quality and speed | 214 short texts a second, 0.4 s to load, 796 MB at the peak, on an M4 (phase 0) | Not measured. For x86 there is another file |

## The code that would run it

- `fastembed` 8.1.2 (Apache-2.0) can load a model from bytes. Without its default features it has no downloader of its own, but also no ONNX Runtime: `ort-download-binaries-rustls-tls` has to be chosen. It needs exactly `ort` 2.0.0-rc.15 (MIT or Apache-2.0), a release candidate. `tokenizers` is Apache-2.0.
- ONNX Runtime is C++ and [MIT](https://github.com/microsoft/onnxruntime/blob/main/LICENSE). `ort` loads it finished from `cdn.pyke.io` **while building**, and checks it against a SHA-256 in its crate. For Apple Silicon it is 9.7 MB packed; for Intel Macs there is none. `cargo deny` does not see it.
- `tract-onnx` 0.23 (MIT or Apache-2.0) runs such models in Rust alone. Whether it can run this one, and how fast, is open.

**The download.** GitHub allows [files under 2 GiB in a release, without a limit on traffic](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases). It serves them in parts: a public release answered 206 with `content-range`. The address after its redirect is signed and expires, so each part has to begin at the GitHub address. The release must be a prerelease, or the updater takes it for a version, and needs the text of Apache-2.0 beside the file.

**Open:** how large ONNX Runtime makes the app, and which macOS it needs; the licences of everything that `fastembed` brings.

## Providers

Dollars for a million tokens.

| | Cheapest current model | Input / cached / output | Structured output | The text |
|---|---|---|---|---|
| Anthropic | `claude-haiku-5-5` | [0.10 / 0.01 / 0.50](https://platform.claude.com/docs/en/about-claude/pricing) | [`output_config.format`](https://platform.claude.com/docs/en/build-with-claude/structured-outputs). Lengths and most counts are not enforced | [Not kept by default, not for training](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention) |
| OpenAI | `gpt-6-luna` | [0.10 / 0.01 / 0.50](https://developers.openai.com/api/docs/models/gpt-6-luna) | [`text.format`, strict](https://developers.openai.com/api/docs/guides/structured-outputs), up to 1,000 enum values | [Logs up to 30 days, not for training](https://developers.openai.com/api/docs/guides/your-data). Needs `store: false` |
| OpenRouter | many | [The provider's price, plus 5.5% when buying credit](https://openrouter.ai/docs/faq) | [`response_format`](https://openrouter.ai/docs/guides/features/structured-outputs), with `require_parameters` | [`data_collection: deny`](https://openrouter.ai/docs/guides/routing/provider-selection) leaves out providers that may store it |
| Ollama, LM Studio | the user's | 0 | `response_format` with a schema ([Ollama](https://github.com/ollama/ollama/blob/main/docs/capabilities/structured-outputs.mdx), [LM Studio](https://lmstudio.ai/docs/developer/openai-compat/structured-output)) | Stays where the server is |

Both cheap models think before they answer unless told not to, and that is billed as output: `thinking: {type: "disabled"}` and reasoning effort `none`. OpenRouter puts the [cost into each answer](https://openrouter.ai/docs/guides/administration/usage-accounting).

**Labels for 1,000 new entries a day,** 30,000 a month, one call each:

| Model | The shared part is cached | Nothing is cached |
|---|---|---|
| Haiku 5.5 or GPT-6 Luna | $3 to 5 a month | $10 to 16 |
| Sonnet 5.6 ($2 / 0.10 / 10) | $49 to 94, plus thinking, which cannot be turned off | $198 to 318 |
| Local | $0 | $0 |

Estimated with 3,000 to 4,500 tokens of rules and topics, the same in every call; 100 to 300 for the article; 40 to 100 for the answer; the cache written 96 times a day. OpenRouter's fee comes on top.

**Open:** whether each provider takes our 129 topics as a schema; how well small local models follow one; the quality of any provider's labels.
