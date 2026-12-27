# Security

The living threat model. A change to a defence here needs the owner's approval. **[call]** marks choices made by the author of the design, not the owner.

## Threats and defences

**Protect:** API keys, reading history and interests, the Mac and its home network, and the user's AI budget.

**Assume hostile:** every feed, page, image, OPML file, and AI response. Assume any single defence can fail.

| Threat | Defence |
|---|---|
| Script in an article | No HTML reaches the UI. `dangerouslySetInnerHTML` and similar are banned by lint. Strict CSP: no remote scripts, no inline scripts, `frame-src` limited to the player |
| UI compromised anyway | Commands are few, narrow and typed. An explicit app manifest and capability list. No filesystem, shell or HTTP plugins exposed to the UI. Tauri's isolation pattern is not used, see `decisions.md` **[call]**. Security-relevant changes need a native dialog outside the webview |
| Malicious links | Only http, https and mailto. The UI opens a link by article and link ID, not by arbitrary URL. The real domain is visible |
| SQL injection | Parameters only, SQL only in `store`, checked in CI. Search input is escaped for FTS5 syntax. Extension loading off, SQLite defensive mode on. Neither UI nor AI can send SQL |
| LLM injection | The AI worker has no tools, keys in context, or side effects. One article per labelling call, so articles cannot influence each other. Output must match a schema: topics from the list, tags and summaries limited in length and shown as plain text. AI output cannot load images or create links |
| Data leaking through AI | Article calls never include keys, ratings, history or written interests. A digest reveals only which topics the user follows. Digest links come from article IDs checked by our code |
| Requests to the home network | Private, loopback and link-local addresses blocked after DNS resolution and on every redirect, connecting to the checked address. Allowed per feed after a native confirmation. User-configured AI endpoints are separate and exempt |
| Resource exhaustion | Limits on response size, decompressed size, time, redirects, nesting and items per feed. XML external entities disabled |
| Tracking and hostile images | Rust fetches images without cookies or referrer, checks the real type, and serves them through a custom protocol. SVG blocked. Likely tracking pixels dropped. Audio and video stream through Rust under the same address rules |
| Key theft | System credential store only (Keychain on macOS). The UI can set or delete a key, never read it. **Each key is locked to its provider address:** changing the address erases the key and needs a native confirmation. Keys are redacted from logs and errors |
| Article hijacking | A feed or page cannot claim another site's article when duplicates merge |
| Private feed URLs | Handled as secrets: redacted from logs, excluded from shareable data and default exports |
| Malicious or careless plugin (after v1) | Runs in a WebAssembly sandbox with no direct network, files, database or keys. Core fetches only from sites the user approved. Its output is treated as hostile. It cannot add code to the UI |
| Supply chain | Lockfiles, few dependencies, `cargo deny` and npm audit in CI, pinned CI actions. Signed updates later |

## Accepted risks

- A script that already runs in the UI can change its look with injected CSS, because styles need `'unsafe-inline'`. It could show a false message, but not load anything from outside.
- A malicious article can still cause a wrong label or misleading summary. The damage is bad text, not actions or stolen data. A digest covers several articles, so one could distort it.
- Article text goes to whichever AI provider the user configures.
- YouTube's code runs in a frame in the main window after a click, on macOS only.
- Sites can see the user's IP address, and roughly when an article was opened, when its images load.
- A compromised UI could see a key while it is being typed, or leak what is on screen by adding a feed with a crafted URL.

## Rules for later features

Loading outside plugins needs its own security review before release.

Any AI with tools or side effects needs a new security review, and must ask the user before acting on content-derived instructions.

## Privacy

No telemetry. Hacker News points are looked up only for items that came from Hacker News, so reading history is not sent there. **[call]**
