# The AI framework: design

How feedstone connects to an AI, asks it, and limits what that costs. It has no feature of its own: labels, summaries and the digest get their own plans and use this. It fills in section 10 of the [v1 design](2026-12-27-feedstone-v1-design.md).

**Approved by the owner on 2026-12-29,** with the text for `docs/security.md` in section 10, which goes in together with the code.

**Decided by the owner on 2026-12-29:** our own small client; OpenAI with a ChatGPT sign-in or a key, Anthropic with a key, OpenRouter with a sign-in or a key, and any OpenAI-compatible address; background work may use the ChatGPT plan, behind a switch of its own that is off by default, with a low daily limit. **[call]** marks what the author chose.

## 1. Why, and what not

The owner already pays for AI and wants to use that here, without another subscription. Which provider is theirs to choose, and to change.

**Goals**
- A feature says what it needs in one place and never deals with providers, keys or money.
- A new provider with a known format is a few lines and its recorded answers.
- Nobody is surprised by a bill, or by where their articles went.

**Not here:** the features; chat; tools for the AI; pictures and sound; embeddings, which stay local; Gemini, GitHub Copilot and Apple's own model, which can come later; our own server as a middleman.

**It has failed if** a key reaches another address, an article makes the app spend or send more than the user agreed to, or feedstone stops being useful without AI.

## 2. Approaches

| | For | Against |
|---|---|---|
| **A. Our own small client: chosen** | Keys, redirects, limits and what is sent stay in our hands. Three formats cover all four providers | We follow the changes of three formats ourselves |
| B. The library `genai` | Dozens of providers at once | It has its own way with keys and connections, which we would have to check and hold in place at every update |
| C. OpenAI's Codex app-server | OpenAI maintains it | It is an agent that can run commands on the Mac. Our AI has no tools. OpenAI only |

## 3. Facts

Read on 2026-12-29 in the documents of the providers. Nothing was tried yet.

**ChatGPT plan** ([overview](https://developers.openai.com/siwc/token-sharing-open-source), [sign-in](https://developers.openai.com/siwc/token-sharing-open-source/sign-in), [limits](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations), [errors](https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery))
- Meant for open-source and locally hosted apps. No application to OpenAI, no secret in the app: the first sign-in registers the app for that user. It is a preview, for eligible Plus and Pro users.
- The system browser opens, and the answer comes back to `http://127.0.0.1:<port>/…`. Only the port may vary later. PKCE, `state` and `nonce` are required.
- The access token lasts one hour. The refresh token lasts 30 days and is replaced at each use, so two refreshes must never run at once. After 30 days without use the user signs in again.
- Requests go to `https://api.openai.com/v1/responses` with `store: false` and `stream: true`. `max_output_tokens` and `temperature` are refused.
- On Plus, though not on Pro, all apps share one five-hour limit. In ChatGPT's settings the user can limit each app per week, and choose whether it may use paid credits when the plan is used up.
- Whether `text.format` with a schema works on this way is not written. **Task 1 finds out.**

**Others**
- [Anthropic](https://code.claude.com/docs/en/legal-and-compliance) does not let other apps offer a Claude sign-in, or use a Claude plan for their users. API keys are fine.
- [OpenRouter](https://openrouter.ai/docs/guides/overview/auth/oauth) has a sign-in with PKCE and an answer to `localhost` on any port. It gives the app a key that stays valid until the user deletes it there, or until a date that the user chose. The page names `localhost`, not `127.0.0.1`: to be tried.
- Prices, structured output and what each provider keeps: `docs/research/2026-12-29-local-model-and-providers.md`.

## 4. The parts

```
feature -> Job -> gate -> client (one of 3 formats) -> fetcher with a key -> provider
                   |                                          |
                 ledger                                    Secrets (Keychain)
```

| Part | Where | What it does |
|---|---|---|
| Job | `core/ai/job.rs` | What a feature asks: its instructions, the articles, the schema of the answer, its limits, where results are, and whether the user asked or it runs by itself |
| Gate | `core/ai/gate.rs` | The only way to the AI. Checks, reserves money, asks, checks the answer, settles |
| Formats | `core/ai/format/{responses,messages,chat}.rs` | Pure functions: a job to a request, bytes to an answer or an error. No network |
| Fetcher | `core/fetch/` | Knows the key. Asks one confirmed address and follows no redirect |
| Ledger | `core/store/ai.rs` | Connections, the choice for each job, and use |
| Secrets, sign-in | `desktop` | Keychain behind the trait `Secrets` of core, the browser, and the listener for its answer |

The fetcher shares with the one for sync servers the check of the address, the settings of the client, and how a login stays out of errors and logs. Streams and several requests at once are its own. The trait `Secrets` and its Keychain version are the ones that sync brings; whichever is built first makes them. **[call]**

## 5. Connections

A connection is a provider, an address, the way it is paid (key, ChatGPT plan, or nothing), and a secret in the Keychain. Those three together identify it, so an OpenAI key and the ChatGPT plan are two connections. **[call]**

| Provider | Format | Address | Always sent |
|---|---|---|---|
| OpenAI, key | Responses | fixed | `store: false` |
| OpenAI, ChatGPT plan | Responses, streamed | fixed | `store: false`, the rules in `instructions` |
| Anthropic | Messages | fixed | |
| OpenRouter | Chat | fixed | `data_collection: deny`, `require_parameters: true` |
| Own address | Chat | the user's | |

- **An own address** may be `http` only on this computer or the home network, by the rule for sync servers. A key is optional there.
- **Connecting asks a native question** with the whole address and what will be sent there. Changing an address erases the key.
- **After connecting, a test** sends one fixed sentence and a small schema, never an article. It passes the gate like any request and shows whether the model keeps to the schema.
- **Models** come from the provider's own list, as plain text with limits on number and length. One is suggested where we know the provider; otherwise the user picks. Asking for the list costs nothing and does not pass the gate.
- **Each job has one connection and one model, or "Auto", which picks a model inside that connection.** Nothing switches by itself: another connection means that somebody else reads the articles and somebody else is paid. When one fails, its jobs wait, and Settings says why. The user changes it, for an automatic job after a native question.
- **Disconnecting** stops the work, waits for a renewal that is under way, takes the token into memory, deletes the Keychain entry, and then asks OpenAI to end the session. It says so when that did not work. For OpenRouter it says that the key can be deleted on their site.

### Signing in

1. Rust makes `state`, the PKCE secret and, for OpenAI, `nonce`. It opens a listener on this computer only, with a free port and one fixed path, then the system browser. The UI says only which provider.
2. The listener takes one answer with the right path and `state`, shows a plain page, "You can close this window", and closes. Anything else gets an empty 404 and changes nothing. It also ends on Cancel and after 10 minutes. OpenRouter does not document what it sends when the user says no, so the screen always offers Cancel.
3. Rust exchanges the code. **OpenAI:** the first sign-in uses `dynamic_agent_client` and gets the client ID of this user from the answer; a later answer with another one is refused. The ID token is checked: signature, issuer, audience, time, `nonce`, and that it is the same person as before. Without `chatgpt.tokens.use.direct` the user is told that the plan was not allowed, and can allow it with a new sign-in. **OpenRouter:** the app asks for a key with a spending limit of its own, if their page allows it.
4. The tokens go into one Keychain entry, so that they are always replaced together. The client ID and the ID of this installation stay in a second one after disconnecting, because OpenAI wants them used again. The e-mail address is shown in Settings and kept only there. The ID token is not kept. **[call]**

**Two addresses, fixed in the code:** the refresh token goes only to `auth.openai.com`, the access token only to `api.openai.com`.

One task renews tokens, one at a time. New tokens are stored before they are used. After a 401 it renews once. A network error or a 5xx keeps the tokens; `invalid_grant` asks for a new sign-in with the same client ID.

The buttons and words follow OpenAI's rules: "Continue with ChatGPT", "Using ChatGPT plan", and "Manage usage" with a link to their page.

## 6. One gate for every request

A job names the articles that it is about, its largest input and answer, and the feed that pays for it. **The gate loads the text itself.** In this order; the first "no" ends it before anything is sent:

1. **Allowed?** Automatic work needs the switch for that job. On the ChatGPT plan it also needs "Use my ChatGPT plan in the background".
2. **May this text leave?** An article of a private feed or one at home goes only to an AI on this computer, which means a loopback address, checked at the connection. The user can allow more for a single feed, see below.
3. **Known already?** The feature gives two functions: one looks up a result, one stores it. Text, model, instructions, schema, language and settings make its key. One request at a time for each key, so two equal jobs pay once. "Did not fit" is stored too, so a restart does not pay again.
4. **Room?** The ledger reserves the most that this request can cost, see section 7.
5. **Ask,** at most 2 at a time for each connection, with limits on time and bytes. **[call]** After waiting for a free place, steps 1 and 2 run again. The HTTP client repeats nothing by itself.
6. **Settle,** whatever the answer is worth.
7. **Check** the answer against the schema in our code, also when the provider promises to keep to it. What does not fit is thrown away and asked once more, **from step 1, with a reservation of its own**. **[call]**

The result and the settlement are stored in one transaction. After a crash in between, the reservation stays counted, and this one article may be paid twice.

**Private feeds are the user's choice.** The owner decided that they can be sent, and that this is off at the start. Each private feed and each feed at home has a switch in its own settings, "Allow AI services for this feed". **[call]** for one feed at a time: a private feed that is added later is never included unnoticed.
- Turning it on asks a native question, which names the feed and the services that are in use now.
- When a job moves to another connection, its native question names the private feeds that go along.
- A story that several feeds have counts as private when the text that would be sent comes from a private feed that is not allowed.
- What is sent is the visible text alone, never the address of a feed or an article, because that can hold the user's token. This holds for every feed.
- Turning it off stops what waits. What was sent cannot be taken back, and the switch says so.

**The text is always data.** Instructions are fixed words of the app. The article stands apart from them, as a JSON string in the message of the user. There are no tools, and a feature has no way to add one. It gets a checked Rust value, never raw text or an address.

**A hostile feed** cannot use up the budget: a job says how often one article may be paid for, and how much one feed may use in a day. For labels, 2b plans two for each article.

The gate keeps no queue. A feature finds its open work in its own tables, as elsewhere in the app, and the gate answers "wait until then, for this reason".

## 7. Money and limits

| Connection | Limit | At the start |
|---|---|---|
| All with a key at a known provider, together | Dollars for each month | 5, from the first connection on **[call]** |
| ChatGPT plan | Tokens for each day | 500,000 **[call]** |
| Own address on the internet | Tokens for each month | The user must set one |
| Own address on this computer or at home | None | Use is counted for information |

- **At the limit** automatic work stops until the next period. A request by the user needs a native question each time. Months and days are those of the calendar where the user is, and a request counts when it starts.
- **What is reserved:** the input with one token for each byte, the full price without cache, and the largest answer, thinking included. The ChatGPT plan takes no maximum, so a fixed amount for the answer and thinking is reserved there. When no use is reported, the larger of the reservation and what we counted stays. Only a refusal before the work began gives it back.
- **Prices** of the models that we suggest ship with the app, with their date. For OpenRouter they come from its list of models, and the cost from its answer. Such numbers are shown as "about". A model at a known provider without a price needs a limit in tokens first.
- **An own server can lie** about use, so the app counts too, and the larger number holds.
- **ChatGPT plan: it can cost money.** It uses the plan, and also credits if the user allows that app to use them in ChatGPT. feedstone cannot see which. The question for the background switch says so, and that Plus shares one five-hour limit between all apps. OpenAI also has a limit for each app and week in its settings.
- **500,000 tokens a day are about 100 to 160 labels,** with 3,000 to 4,500 tokens for each. For more, the user raises it, or uses a key or a local model.
- When ChatGPT says that a limit is reached, automatic work waits an hour, then twice as long each time, at most a day. The app never says when the limit ends, because OpenAI does not tell.
- **An answer that does not end** is cut when the visible part is too long, or after 2 minutes. Thinking that is not shown cannot be seen while it runs; the model is asked for as little of it as it allows.
- **Use is visible** in Settings: this month and today, for each connection and job, and what is waiting.

## 8. When something fails

| What | What happens |
|---|---|
| Key refused, or sign-in ended | The connection stops, and nothing is asked until the user acts, also after a restart |
| Not eligible, or not allowed in this region | Said once, with the way out: another connection |
| Too many requests | Waits as long as the provider says, at most a day |
| Provider or network down | Automatic work waits longer each time. A request by the user fails at once with "Try again" |
| Model gone | Its jobs wait, and Settings asks for another model |
| Answer does not fit twice | This article is left out for this job. 20 in a row from at least 5 feeds pause the job, so one feed cannot stop it. **[call]** |

An error can also come inside a stream that began well. Only the provider's own sign of a complete answer counts as success.

Reading never waits for AI. Rust returns codes; the UI has the words, in three languages. Nothing of a provider's message is shown or logged, because it can repeat what was sent; its status and known codes are.

## 9. What is stored

- In the Keychain: the secret of each connection, locked to provider, address and way of paying.
- In the database, in one migration with the next free number: `ai_connection` (provider, address, way of paying, state, pause), `ai_choice` (job, connection, model, automatic or not, failures), and `ai_usage` (time, connection, job, model, tokens, cost, reserved or settled). `ai_usage` has no article and no text.
- For a private feed, whether AI services are allowed. It is a fact about the user and stands with the subscription.
- Results belong to the features and record model, version of the instructions and time, as the v1 design says.
- None of this is synced, and no export contains it.

**Until Apple signs the app,** macOS may ask for the Keychain again after each update, as with sync. The stable app hides AI until then, by the same rule. **[call]**

## 10. Security

`docs/security.md` changes only with the owner's approval. Proposed rows:

> | Key theft | *(replaces the row)* System credential store only (Keychain on macOS). The UI can set or delete a key, never read it. **Each key is locked to its provider address:** one fetcher knows it, asks only there and follows no redirect. A sign-in has two fixed addresses, one for each of its tokens. Changing an address erases the key and needs a native confirmation. Tokens of a sign-in never reach the UI. All are redacted from logs and errors |
> | Somebody else answers our sign-in | It runs in the system browser, with PKCE, a random `state` and, for OpenAI, a checked ID token. The listener is only on this computer, takes one matching answer and closes after 10 minutes |
> | AI spends more than agreed | Every request, also a repeated one, passes one gate in Rust. The most it is expected to cost is reserved before it is sent. A native confirmation is needed to connect, to turn on automatic work, to change its connection or model, to allow it for a private feed, to raise a limit, and for each request above it |

For "Data leaking through AI", one more sentence:

> Articles of private feeds and of feeds at home go only to an AI at a loopback address of this computer, unless the user allows AI services for that feed in a native dialog. The address of a feed or article is never sent.

For "Requests to the home network", instead of "User-configured AI endpoints are separate and exempt":

> An AI address that the user confirmed may be at home, and `http` only there or on this computer. It follows no redirect.

**New accepted risks**

> - A program on this computer that offers an AI can pass on what it gets, also articles of private feeds, to anybody.
> - A program of the same user can take the port of the sign-in, or read what the user's Keychain allows it. PKCE keeps it from using an answer that it catches.
> - A script that already runs in the UI can ask for work by hand up to the limits, and so use them up.
> - The ChatGPT plan has no maximum for one answer, so one request can use more than was reserved, and OpenAI may not tell how much. It can use credits when the user allowed that in ChatGPT.
> - When the app ends, or the answer is lost, just while a sign-in is renewed, the user has to sign in again.

## 11. Testing

- Formats: recorded answers of each provider, also cut, huge, with a wrong type, with two answers, and with an error inside a stream that began well. No live calls in CI.
- Gate: one test for each step of section 6 that shows that nothing was sent. A crash after sending keeps the reservation. Two requests at once do not pass a limit. A repeat without room is not sent. A feed made private while its article waits is not sent. A private feed is sent only with its switch on, and never its address or a link. A private feed that is added later, and one whose switch was turned off while its article waited, are not sent. A server that reports no use is counted.
- Key: it never appears in an error, a log at the most detailed level, `Debug`, or a request to another address. Redirects of every kind. Each token of OpenAI only at its own address.
- Sign-in, against a server on this computer: a wrong or missing `state`, a second answer, a foreign path, another client ID, another person, a denied permission, a wrong signature, two renewals at once, disconnecting during one, a Keychain that refuses to store.
- Hostile article: words that give orders, close the JSON string or imitate our instructions stay inside the string.
- By hand, by the owner: each sign-in and one request, with their own accounts.

## 12. Order of work

1. **A throwaway trial of the ChatGPT way,** with the owner's own sign-in and at most 30 requests with made-up articles. Does the answer keep to a schema, how much is counted, is use reported when we close early, and does renewing work? If the schema is not taken, the instructions ask for JSON and the check of the gate decides; that is measured too.
2. Formats and their recorded answers.
3. The fetcher with a key, and `Secrets`.
4. Ledger and gate.
5. Connections and the two sign-ins.
6. Settings: connections, models, limits and use.
7. The whole: documents, numbers, trial by hand.

Then 2b, the labels, is the first feature on it. Until a feature exists, the settings are visible only in local builds. **[call]**

## 13. Left to the builder

Names of types, the look of the settings within the style of the app, exact time limits, the fixed amount that is reserved for an answer of the ChatGPT plan (from the trial), and which library checks the signature of the ID token, if possible one that is in the app already.
