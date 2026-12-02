# fotela.app

The product page for fotela. It is a separate artefact from `web/`: static files, no build
step, no framework, no runtime dependency. The program's own page has a strict content
security policy (no network fonts, no inline script); this page has none of those limits,
so it is written by hand and served by a static host.

```
site/
  index.html      the page
  styles.css      one sheet, tokens at the top
  script.js       the copy-the-commands button, and nothing else
  fonts/          three subset WOFF2 files, served from here rather than a font CDN
  img/            four screenshots, the social card, the icon
  _headers        cache and security headers, applied by Cloudflare Pages
  404.html        what a wrong address gets
  robots.txt
  sitemap.xml
```

Open `index.html` through a web server rather than `file://`, or the fonts will not load:

```sh
python3 -m http.server 8000
```

## Where the pictures come from

Every screenshot on the page is the real program, not a mockup. They were taken from one
scratch library of 102 photographs: the timeline at `/photos/family` (the top of it, cropped
below the app's own sidebar), the accounts screen at `/settings/accounts`, and the viewer at
`/photos/family/<asset_id>`. All at 1440 px wide and 2× device pixels.

The five accounts in the accounts screenshot are real accounts in that scratch library, with
real grants: one administrator, two people who can change the library, two who can only look.

The photographs are from Unsplash: free to use, and not from anybody's real library.

The fourth picture (`garden.webp`) is a single photograph from the same Unsplash set, cropped
to 4:5, and stands beside the list of what the library does.

To take new screenshots, run the program against a scratch library, log in as an account that can
see it, and screenshot the content pane only — the app's own sidebar carries its green
selected row, which fights this page's palette:

```js
await page.setViewportSize({ width: 1440, height: 1800 });
await page.screenshot({ path: "shot.png" });
// then crop the sidebar off, and the app's top bar with it
```

Taking the picture before the images decode leaves blank boxes, so wait for them first:
`await page.evaluate(() => Promise.all([...document.images].map(i => i.decode().catch(() => {}))))`.

## Changing copy

Anything factual on the page — the commands, the counts, the format names, the licence —
should match the repository. If a claim cannot be pointed at in `docs/` or in the code,
it does not belong on the page.

## Deploying

Cloudflare Pages serves the folder as it is. No build command, no output directory to
change: the root of this folder is the site. `_headers` gives the fonts and the pictures a
long cache and the page a short one.

```sh
npx wrangler pages deploy site --project-name fotela-app
```

`_headers` sends a content security policy that allows no inline style, no inline script and
no third party. Keep it that way: every style belongs in `styles.css` and the one script in
`script.js`.

Then point `fotela.app` at the Pages project: in the Cloudflare dashboard a custom domain on
the project creates the `CNAME` (`fotela.pages.dev`) or, for an apex domain, the flattened
record. Nothing else on the zone needs to change; there are no other records yet.
