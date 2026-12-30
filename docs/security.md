# Security

The living threat model. A change to a defence here needs the owner's approval. **[call]** marks choices made by the author of the design, not the owner.

## Threats and defences

**Protect:** API keys, reading history and interests, the Mac and its home network, and the user's AI budget.

**Assume hostile:** every feed, page, image, OPML file, and AI response. Assume any single defence can fail.

| Threat | Defence |
|---|---|
| Script in an article | No HTML reaches the UI. `dangerouslySetInnerHTML` and similar are banned by lint. Strict CSP: no remote scripts, no inline scripts, no frames, and sound and video only from the app's own scheme (`media-src feedstone-media:`) |
| UI compromised anyway | Commands are few, narrow and typed. An explicit app manifest and capability list. No filesystem, shell or HTTP plugins exposed to the UI. Tauri's isolation pattern is not used, see `decisions.md` **[call]**. Security-relevant changes need a native dialog outside the webview |
| A script in the UI tries to send data out | The CSP stops requests and sockets. The window opens only the app's own address: navigation, forms and new windows to any other are refused in Rust. WebRTC and WebTransport are removed before the page's scripts run. On macOS the web view has a proxy that does not exist, so `<link rel="preconnect">` and similar reach nothing outside the computer |
| Malicious links | Only http, https and mailto. The UI opens a link by article and link ID, not by arbitrary URL. The real domain is visible |
| SQL injection | Parameters only, SQL only in `store`, checked in CI. Search input is escaped for FTS5 syntax. Extension loading off, SQLite defensive mode on. Neither UI nor AI can send SQL |
| LLM injection | The AI worker has no tools, keys in context, or side effects. One article per labelling call, so articles cannot influence each other. Output must match a schema: topics from the list, tags and summaries limited in length and shown as plain text. AI output cannot load images or create links |
| Data leaking through AI | Article calls never include keys, ratings, history or written interests. A digest reveals only which topics the user follows. Digest links come from article IDs checked by our code. Articles of private feeds and of feeds at home go only to an AI at a loopback address of this computer, unless the user allows AI services for that feed in a native dialog. The address of a feed or article is never sent. Web addresses in a text are shortened before it is sent. For private feeds and feeds at home only the host stays; for all others the path stays too, without login, query and fragment. A secret in the name of a host, or a code that stands alone in the text, is not found and is sent. So is a secret in the path of an address, when the feed is not marked private |
| Requests to the home network | Private, loopback and link-local addresses blocked after DNS resolution and on every redirect, connecting to the checked address. Allowed per feed after a native confirmation, also for the sound of that feed, but not for what a loaded page or another feed names. An AI address that the user confirmed may be at home, and `http` only there or on this computer. It follows no redirect |
| Resource exhaustion | Limits on response size, decompressed size, time, redirects, nesting and items per feed. Pages that would grow or slow down when parsed are refused. One article has at most 50,000 blocks, and one shared limit on searches and link lengths while it is converted. XML external entities disabled |
| Tracking and hostile images | Rust fetches images without cookies or referrer, checks the real type, and serves them through a custom protocol. SVG blocked. Likely tracking pixels dropped. |
| Hostile audio and video | Nothing of a file is loaded before the user presses Play. Rust fetches it in parts of 512 KB, under the same address rules, with up to 10 redirects, because podcasts go through counters. A server that does not send parts is refused. **Limits:** a file of 4 GB, an answer of 8 MB to the player, 30 seconds for a part, 2 requests at a time, 32 parts in memory, and in an hour about three times the size of the file plus 64 MB. The type comes from the first bytes, whatever the server says. Playlists, and movies that name other files, are refused, because the player of macOS could fetch those by itself, past our address rules. A part that is loaded again must be the same as before. feedstone writes nothing of it to the disk |
| The address of an episode leaks, which can hold the token of somebody who pays | The UI gets a number made from the address, and never the address: it asks for the sound by article, place and that number. Errors do not contain it. When a feed also gives it as the page of the episode, there is no "Open original". What the feed writes into its own text stays visible, such as a "Download" link |
| A media file attacks the decoder | WebKit and macOS decode sound and video, outside our code. The defences are that nothing is loaded before Play, and the updates of macOS |
| A feed plays its sound under the name of a newspaper | The sound of a feed and the text of a page on another site are never shown together. Which of the two is shown is in `decisions.md` |
| A script in the UI keeps itself alive | A closed window goes on running, so that sound and feeds go on. It has no more rights than an open one. A script cannot hide the icon in the menu bar, and can end the app only to restart it into an update that is ready. It can start a refresh of all feeds at most every 10 seconds, or every 2 without a network. The menu of the icon shows only our own words, never a title from a feed |
| "Open at login" starts something else | The UI says only yes or no. Rust writes the file, with the path of the app itself and `--hidden`. The path comes from the system, never from the UI or a feed. A link in the place of the file is replaced and not followed. A start corrects the file only when it is exactly as the app wrote it and its program is gone. Local builds cannot do it |
| Key theft | System credential store only (Keychain on macOS). The UI can set or delete a key, never read it. **Each key is locked to its provider address:** one fetcher knows it, asks only there and follows no redirect. A sign-in has two fixed addresses, one for each of its tokens. Changing an address erases the key and needs a native confirmation. Tokens of a sign-in never reach the UI. All are redacted from logs and errors |
| Somebody else answers our sign-in | It runs in the system browser, with PKCE, a random `state` and, for OpenAI, a checked ID token. The listener is only on this computer, takes one matching answer and closes after 10 minutes |
| AI spends more than agreed | Every request, also a repeated one, passes one gate in Rust. The most it is expected to cost is reserved before it is sent. A native confirmation is needed to connect, to turn on automatic work, to change its connection or model, to allow it for a private feed, to raise a limit, and for each request above it |
| Article hijacking | A feed or page cannot claim another site's article when duplicates merge |
| A feed talks its way into Priority | Our code chooses. A feed has topics only from the catalogue, by its address, or from the user, and loses them when the address may have another owner. Text and tags of articles give none. Feeds take turns, and posting more gives no more turns while others have articles. A reason holds a topic's ID, never words of an article |
| Private feed URLs | Handled as secrets: redacted from logs, excluded from shareable data and default exports |
| Malicious or careless plugin (after v1) | Runs in a WebAssembly sandbox with no direct network, files, database or keys. Core fetches only from sites the user approved. Its output is treated as hostile. It cannot add code to the UI |
| Supply chain | Lockfiles, few dependencies, `cargo deny` and npm audit in CI, pinned CI actions. The app installs only updates that are signed with the key of its channel |

## Accepted risks

- A script that already runs in the UI can change its look with injected CSS, because styles need `'unsafe-inline'`. It could show a false message, but not load anything from outside.
- A script that already runs in the UI can still send data out through WebRTC. It can make a frame and take `RTCPeerConnection` from it before our code runs there, and WebRTC ignores the web view's proxy. WebKit offers no public setting that turns it off. The defence is that no foreign script gets to run.
- `<link rel="preconnect">` can still open an empty connection to a program on the same Mac, because WebKit does not use a proxy for the computer's own addresses. During development there is no proxy at all.
- A malicious article can still cause a wrong label or misleading summary. The damage is bad text, not actions or stolen data. A digest covers several articles, so one could distort it.
- Article text goes to whichever AI provider the user configures.
- YouTube is paused, and none of its code is in the app. When it returns, its code will run in a frame in the main window after a click, on macOS only, and the CSP and the rule on navigation need an exception.
- Sites can see the user's IP address, and roughly when an article was opened, when its images load.
- The host of a podcast, and each counter before it, sees the IP address, when an episode plays, and which parts of it. A server that is slow to begin can be asked twice, so a counter can count twice.
- An episode whose address is `http` is fetched without encryption, as images are. Whoever is on the way can hear along or change the sound. Of ten podcasts tried on 2026-12-28 this was so for that of the BBC.
- The media keys and Control Centre may show the title of an episode, perhaps also on the locked screen.
- A script that already runs in the UI can play sound, turn "Open at login" on or off, and learn from an error whether a name at home exists. The last one needs an article with sound at that name.
- Another program of the same user can keep feedstone from starting, by holding its lock, and can write a file that starts something at login under our name. It could also delete the data or start programs without us.
- The search for movies that name other files does not find every broken one. macOS followed none of those that are known to pass.
- A compromised UI could see a key while it is being typed, or leak what is on screen by adding a feed with a crafted URL.
- With thumbnails, a script in the UI can choose which articles are asked for, and when. With a feed of its own it could send out small amounts of data that way: which of its articles are asked for is the message, within the limits under "Privacy". This is close to risks that are accepted already, but it is a new way.
- A program on this computer that offers an AI can pass on what it gets, also articles of private feeds, to anybody.
- A program of the same user can take the port of the sign-in, or read what the user's Keychain allows it. PKCE keeps it from using an answer that it catches.
- A script that already runs in the UI can ask for work by hand up to the limits, and so use them up.
- The ChatGPT plan has no maximum for one answer, so one request can use more than was reserved, and OpenAI may not tell how much. It can use credits when the user allowed that in ChatGPT.
- When the app ends, or the answer is lost, just while a sign-in is renewed, the user has to sign in again.

## Rules for later features

Loading outside plugins needs its own security review before release.

Sound and video on Linux need another way, perhaps a server on the computer itself. That needs its own security review.

Any AI with tools or side effects needs a new security review, and must ask the user before acting on content-derived instructions.

## Privacy

No telemetry. Hacker News points are looked up only for items that came from Hacker News, so reading history is not sent there. **[call]**

**Thumbnails of other articles are loaded when the user scrolls to them.** For the 20 newest articles of each feed and for saved ones a site learns nothing of that kind: theirs are loaded only in the background, and wait for it also when it is late. For any other article the host of its picture can learn that somebody at this address scrolled to it, and when. So can the site of the article, when its page is asked for a picture. A card can show an old article of one feed whose story is new in another. Then the site of the old one can learn of it. A feed chooses the dates of its articles, and so which of them count as its newest. "Pictures in lists" off stops both, also between a page and its picture.

The UI only names cards, at most 50 for each call. Rust loads only for cards of followed feeds, by the same rules as in the background. For what is in view it asks at most 200 times in a minute, and in 24 hours 3,000 times or 400 MB, 600 times or 100 MB for one feed, and 1,000 times for one host. Pages of articles count like pictures. **These limits come on top of those of the background.** They are in the database, so they hold after a restart. A request that is redirected counts once, for the host that was named and the one that answered; the hosts in between are not counted.
