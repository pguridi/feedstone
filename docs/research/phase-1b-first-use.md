# First use of the app: results

Tried on 2026-12-27, on an Apple Silicon Mac, with a new data folder and the real network.

**Result: nothing found that breaks normal use.** One message was hard to read in the dark theme and is fixed. The screen of the Mac was locked, so a script pressed the keys and buttons, and nobody has used the app by hand yet.

## What was tried

- The feeds of `https://simonwillison.net/`, `https://blog.cloudflare.com/`, `https://www.xataka.com/`, `https://diolinux.com.br/` and `https://jvns.ca/`, added by the address of the site.
- 13 articles, at least two from each site: one in each layout. Five in English, five with the app in Spanish and three in Portuguese.
- First start, Home, reader, Saved, Feeds and Settings, in light and dark, at 1200x800 and 900x640. Not every screen in every combination.

The window was that of a small test program around the same library and UI as the app, in a release build. The packaged app itself was only started and measured.

## What works

- All five feeds were found and added. A site without a feed gets a clear message.
- Every picture that the stored articles have was shown. Nothing was wider than the window.
- J, E, Z, Escape and Cmd+K; saving; "Show more"; the reading settings; removing a feed and undoing it.
- Language, theme and layout change at once and are still there after a restart.
- No console message, script error or CSP violation in the three reading rounds, watched from before the page loads.
- The window refused five calls that are not allowed: an unknown command, and the event, opener, file and window plugins. This was asked by a script in the page, not from the web inspector.

## Fixed

The second line of a message, such as the name of the article marked as done, was dark grey on dark. It now takes the colour of the theme.

## What is left

Worth doing first:

- **Articles from Cloudflare have no pictures.** Their feed has the whole text but no images, while the pages have them. The app trusts a feed with the whole text and does not say that something is missing.
- **Look at it on an unlocked screen.** Check scrolling, animations, that messages leave after Undo with Z (they wait for a drawn frame, and a hidden window has none), and that the chosen option in Settings is clear: in a window that is not in front it is only a small dot.
- Compare with the mockup at 1440 pixels wide.

Smaller:

- Link posts from Simon Willison repeat the title as a link, and the tags as a last line.
- Articles from Xataka keep links to related articles and a closing line about where they were published.
- A Diolinux article shows two equal "YouTube video" boxes. They have no title, and open the original page until 1d.
- In three panes at 900 pixels, most titles under "Everything else" are cut.

Known from before, and listed in the plan of 1b: original pages are not kept, a locked database blocks the start for about 5 seconds, two copies of the app can run at once, and the idle app uses about 0.5% of the processor.

## Measurements

| | Empty | Five feeds |
|---|---|---|
| Start until the first content is in the page | 238 to 258 ms | 233 to 237 ms |
| Memory of the app process | 95 MB | 101 MB |
| Memory of the three WebKit processes | 112 MB | 118 MB |
| Processor time after 25 seconds | 0.20 s | 0.17 s |

- Start: four starts each of the test program, with files already in the system's cache. The first start after a restart of the Mac will be slower. It was not measured in the packaged app.
- Memory: the packaged app, one start each, 25 seconds after it, with no article open. This is resident memory, which counts shared system libraries. The footprint that macOS gives for the app process alone is 25 MB in both cases.
- The packaged app is 24 MB.
