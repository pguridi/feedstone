# Tags that publishers already provide

Measured on 2026-12-27, on the 50 saved pages from phase 0 and 14 live feeds.

| Where | Found in | Quality |
|---|---|---|
| Feed categories | 9 of 14 feeds | Mostly specific to the article. Some are sections, such as "Notícias" on 70 of 100 Diolinux items |
| `article:tag` in the page | 7 of 50 pages | Good |
| `keywords` in the page's article data (JSON-LD) | 11 of 50 pages | Good, with some sections and names of people |
| Links marked `rel="tag"` | 9 of 50 pages | Good. Some include a counter, such as "ai 2,369" |
| `keywords` in the page header | 5 of 50 pages | Mixed. Two of the five describe the whole site: 22 on Bleeping Computer, 14 on fly.io |

20 of the 50 pages had at least one. Many personal blogs had none, so tags add to AI labels and embeddings but cannot replace them.

**Means:** use the first four and skip header `keywords`. A tag on more than half of a feed's recent items describes the site, not the article. That limit is a starting guess, and it catches only one tag in these 14 feeds.

## Other metadata

On the same 50 pages, counting JSON-LD, `meta` tags and visible markup:

| Field | Pages | Field | Pages |
|---|---|---|---|
| Title | 50 | Main image | 36 |
| Language | 44 | Canonical link | 35 |
| Description | 40 | Site name | 34 |
| Kind | 39 | Author | 32 |
| Published | 32 | Updated | 26 |
| Section | 17 | | |

Problems found: four pages gave a link as the author, two of which had the real name in JSON-LD, and two had an updated date before the published date.
