# Plugins

Plugins add to what a TruckBed server does without changing the server: they can react to what happens on the server (a title was added, someone finished watching something), look up metadata from other sources, run scheduled tasks, answer HTTP requests from people signed in to the server, and name what they add to the app (sections in search, pages, scripts). They're installed and turned on from the dashboard, with no restart.

A plugin is a WebAssembly component that runs in a sandbox inside the server. It can't read files, open sockets or see the environment. It can only use what its manifest asks for and an admin approved: network access to named hosts, a private key-value store, the server events it subscribed to, answering requests at the routes it lists, and adding to the app.

Writing one: see [`plugin-api/`](../plugin-api/README.md) for the interface (`plugin-api/wit/plugin.wit`) and the Rust SDK. The interface and SDK are MIT OR Apache-2.0, so a plugin can use any license.

## Example plugins

Four plugins come with the source, in [`plugin-api/examples`](../plugin-api/examples); build them with `dev/scripts/plugins.sh` (or `dev/truckbed dev/scripts/plugins.sh` in the dev container).

| Plugin | What it does | Asks for |
|---|---|---|
| **Webhook notifier** (`webhook`) | Sends a message when a movie or show is added, someone finishes a title, a scan finishes or an account is created: JSON for scripts and Home Assistant, or a Discord or Slack-style chat message. Task: "Send a test message". | any host (the URL is yours), those four events |
| **Wikidata** (`wikidata`) | Finds movies and shows on Wikidata by IMDb/TMDB/TVDB id or by title and year, and fills in ids on other sites, genres, studios or network, release date, running time, and posters and logos from Wikimedia Commons. No account needed. | `www.wikidata.org`, `query.wikidata.org`, Commons image hosts |
| **TheTVDB** (`tvdb`) | Show, season and episode details from TheTVDB: titles and descriptions in your metadata language, air dates, running times, genres, network, age ratings (country of your choice), posters and episode stills. Needs your own API key (and PIN for user-supported keys) from thetvdb.com. | `api4.thetvdb.com`, `artworks.thetvdb.com`, storage (its sign-in token) |
| **Seerr** (`seerr`) | Seerr's movies and shows in search, with a Request button, and a Requests page with your own requests and their status. A request is filed as the Seerr account with the same name (or email address) as your TruckBed username, so that account's approval rules and limits apply; with no such account, or several, it's refused. Needs Seerr's address and its API key. Test it against `dev/seerr-test`. | any host (the address is yours), answering requests (`/search`, `/page`, `/requests`), a search section and a page |

## Installing

- **Upload:** Server → Plugins → Install, then pick the `.wasm` file.
- **Folder:** copy the `.wasm` file into the plugins folder (`<data>/plugins` unless `plugins.directory` says otherwise) and choose Rescan, or restart the server.

A new plugin starts **off**. Turning it on shows what it asks for (which hosts it may contact, whether it stores data, which events it sees, whether it answers requests and at which addresses, what it adds to the app, and whether it brings scripts, with a warning), and enabling it approves exactly that list. When an update asks for anything beyond what was approved, the plugin stops until an admin approves the new list; an update that asks for nothing new keeps running. An update that starts to answer requests counts as asking for more. Changing the list of routes of a plugin already approved to answer requests doesn't. In the same way, an update that starts to add slots or pages, or starts to bring scripts, waits for approval; one that changes the slots or pages of a plugin already approved to add to the app doesn't.

Installing, updating or removing a plugin leaves the others running, with their state in memory and the events waiting for them. So does Rescan for every plugin whose file is the same.

Removing a plugin deletes its file, its stored data and its approval. Its settings stay in `truckbed.toml` until removed there.

A plugin that crashes (a panic, running out of time or memory) is restarted on its next call. After three crashes in a row it's turned off, and the dashboard shows the last error.

Turning a plugin off, changing its settings, updating it and removing it stop the call it's in the middle of; nothing waits for a task to finish. That isn't counted as a crash. An event it was in the middle of isn't sent again.

### States

| State | Meaning |
|---|---|
| Off | Installed, not running. |
| On | Running. |
| Needs approval | On, but this version asks for capabilities that weren't approved. |
| Needs settings | On, but its settings are invalid; the error says which one. |
| Stopped after crashing | Turned off after three crashes in a row; the error shows the last one. Turn it on again to retry. |

## Settings

A plugin's settings are part of the server's settings: they appear on its page under Server → Plugins, are stored in `truckbed.toml` under `[plugin.<id>]`, and can be set from the environment like every other setting:

```toml
[plugin.webhook]
url = "https://example.com/hooks/truckbed"
events = ["item_added"]
```

```sh
TRUCKBED__PLUGIN__WEBHOOK__URL=https://example.com/hooks/truckbed
```

Changing them restarts the plugin with the new values.

A saved key stays when another setting changes, the address it is sent to included, and a plugin installed under the same id is given the settings saved for it. Whoever may manage plugins can therefore reach every key a plugin was given: grant `manage_plugins` with that in mind.

## The manifest

The plugin returns its manifest from the `manifest` export, as JSON (with the Rust SDK, usually `include_str!("../plugin.json")`):

```json
{
  "id": "webhook",
  "name": "Webhook notifier",
  "version": "1.0.0",
  "description": "Posts server events to a URL.",
  "author": "TruckBed",
  "homepage": "https://github.com/ForeverFreed/truckbed",
  "minServerVersion": "0.0.1",
  "provides": ["events", "tasks"],
  "capabilities": {
    "network": ["*"],
    "storage": false,
    "events": ["item_added", "item_played"]
  },
  "tasks": [
    { "name": "test", "title": "Send a test message" }
  ],
  "settings": {
    "type": "object",
    "properties": {
      "url": { "type": "string", "title": "Webhook URL", "description": "Where events are posted." }
    }
  }
}
```

| Field | |
|---|---|
| `id` | `snake_case`: lowercase letters, digits and `_`, starting with a letter, at most 48 characters. Unique on a server; also the settings table name. |
| `name`, `version` | Shown in the dashboard. `version` is free-form (no spaces). |
| `description`, `author`, `homepage` | Optional. |
| `minServerVersion` | Optional. The oldest TruckBed version the plugin works with, as `major.minor.patch`. An older server refuses to load the plugin and says which version it needs. |
| `provides` | Extension points: `events` (needs `capabilities.events`), `metadata`, `routes` (needs `routes`), `tasks` (needs `tasks`), `ui` (needs `ui`, and `routes` to serve it). |
| `capabilities.network` | Host names or IP addresses it may send requests to, any port. `*` means any host (a webhook to an address the admin types in, for example). Redirects must stay within the list. |
| `capabilities.storage` | A private key-value store. |
| `capabilities.events` | Events it receives (below). |
| `tasks` | `name` (`snake_case`), `title`, and `intervalMinutes` to run it on a schedule. Without an interval a task only runs when an admin starts it. |
| `routes` | HTTP routes it answers ([below](#routes)): `path`, `methods`, and an optional `permission`. Listing routes is a capability of its own: approving the plugin approves answering them. |
| `ui` | What it adds to the app ([below](#ui-extensions)): `slots`, `pages` and `scripts`, each served by one of its routes. Slots and pages are one capability, scripts another. |
| `settings` | A JSON Schema for its settings (below). |

### Settings schema

An object with flat `properties`. Each property has a `type` of `string`, `integer`, `number`, `boolean`, or `array` (of strings: `"items": { "type": "string" }`), and optionally:

- `title` (the label) and `description` (one sentence under the field);
- `default` (otherwise empty text, `false`, an empty list, the first choice, or no value for numbers);
- `enum` (a list of choices, strings only);
- `minimum` and `maximum` (numbers);
- `x-secret: true` for passwords and API keys: never shown again or exported, but passed to the plugin;
- `x-advanced: true` to put it under the collapsed Advanced section.

Property names are `snake_case`. Anything else in the schema is refused when the plugin is loaded, so a plugin can't ask for a field the dashboard can't render.

## Events

Subscribing to an event means it's delivered to `on-event` with its kind and a JSON payload. Kinds are `snake_case`; the payload's keys are `camelCase`, like the HTTP API's. Each plugin gets its events one at a time, in order; if a plugin falls more than 256 events behind, newer ones are dropped for it (and logged). An update takes over the events still waiting; the ones waiting when a plugin is turned off or removed are dropped (and logged).

| Kind | Fields |
|---|---|
| `user_created`, `user_updated`, `user_deleted` | `userId` |
| `role_created`, `role_updated`, `role_deleted` | `roleId` |
| `appearance_changed` (the server's theme or logo, or a custom theme, changed) | none |
| `library_created` | `libraryId`, `kind` |
| `library_updated`, `library_deleted`, `library_scan_started` | `libraryId` |
| `library_scan_finished` | `libraryId`, `added`, `updated`, `removed`, `failed` |
| `item_added` | `itemId`, `libraryId`, `kind` |
| `item_updated`, `metadata_refreshed` | `itemId` |
| `item_removed` | `itemId`, `libraryId` |
| `playback_progress` | `userId`, `itemId`, `positionMs` |
| `item_played` | `userId`, `itemId`, `played` |
| `playback_started` | `sessionId`, `userId`, `itemId`, `mode` (`direct`, `remux`, `transcode`), `device`, `client`, `address` |
| `playback_paused`, `playback_resumed` | `sessionId`, `userId`, `itemId`, `positionMs` |
| `playback_stopped` | `sessionId`, `userId`, `itemId`, `positionMs`, `startedAt` |
| `watch_history_cleared` (the user's watch history, watched marks and resume positions were cleared) | `userId` |
| `playback_message` (someone who manages users sent the viewer of a playback a message; the text isn't in the event) | `sessionId`, `userId` |
| `user_signed_up` (someone created their own account; `inviteId` is `null` for open sign-up) | `userId`, `inviteId` |
| `sign_in_locked_out` (too many failed sign-ins paused signing in; sent once, when the lock starts) | `name` (as typed), `address`, `userId` (the account the name belongs to, or `null`) |
| `library_scan_failed` (a scan stopped on an error, or some of the library's folders were unavailable) | `libraryId`, `unavailableFolders`, `error` |
| `transcode_failed` (a playback's conversion failed for good) | `sessionId`, `userId`, `itemId`, `error` |
| `plugin_stopped` (a plugin was turned off after crashing 3 times in a row) | `pluginId`, `error` |

A change of quality, audio track or burned-in subtitles carries the same playback on under a new `sessionId`, without a `playback_stopped` and a `playback_started`. `address` is the viewer's network address.

When the item, user or library still exists, the payload also carries it:

- `item`: `id`, `kind`, `title`, `year`, `libraryId`, `parentId`, `indexNumber` (season or episode number) and `ids` (`{"tmdb": "603", "imdb": "tt0133093"}`);
- `user`: `id`, `username`, `displayName`;
- `library`: `id`, `name`, `kind`.

New events and new fields can appear in later versions; ignore what you don't know.

## Metadata

A plugin that provides `metadata` is asked after the server's own sources (local NFO files, then TMDB) whenever an item's metadata is refreshed. It gets the item's kind, title, year, the ids already known, and for seasons and episodes the series' ids and numbers. What it returns fills fields the other sources left empty, adds ids (stored with the item), and suggests artwork, which the server downloads only from the plugin's approved hosts. With several metadata plugins, they're asked in id order and the first answer for a field wins.

## Routes

A plugin that provides `routes` answers HTTP requests at `/api/v1/plugins/<id>/http/<path>`, through its `routes` export (`handle` in the SDK). The manifest lists them:

```json
"provides": ["routes"],
"routes": [
  { "path": "/search", "methods": ["GET"] },
  { "path": "/requests/*", "methods": ["GET", "POST", "DELETE"], "permission": "manage_users" }
]
```

| Field | |
|---|---|
| `path` | Starts with `/`; segments of letters, digits, `-`, `_`, `.` and `~` (no `.` or `..` segment), at most 200 characters. Exact, or ending in `/*`: `/requests/*` matches `/requests` and every path below it, and `/*` matches every path. A path is listed once; when several match, the first listed wins. |
| `methods` | `GET`, `POST`, `PUT`, `PATCH`, `DELETE`. |
| `permission` | Optional: `manage_users`, `manage_libraries` or `manage_plugins`. Without it, every signed-in account may call the route. |

At most 64 routes.

**Who may call:** signed-in accounts only, with the same sign-in as the rest of the API (the session cookie, with its same-origin rule for anything but `GET`, or `Authorization: Bearer`). The server checks before the plugin is asked:

| Answer | When |
|---|---|
| 401 `unauthorized` | Not signed in. |
| 404 `not_found` | No such plugin, or a method and path its manifest doesn't list. The plugin isn't asked. |
| 403 `forbidden` | The route's permission isn't one the caller's role holds. |
| 503 `plugin_unavailable` | The plugin is off, waits for approval of an update, or needs settings, or it was turned off or restarted before it answered. |
| 413 `payload_too_large` | The body is over 1 MiB. |
| 503 `plugin_busy` | The plugin was busy with other calls for 10 s. |
| 502 `plugin_failed` | The plugin returned an error, crashed or ran out of time (a crash counts towards turning it off; an error doesn't), or answered what it may not: a redirect, a status outside 200-599, more than 16 MiB. |

**What the plugin gets:** the method; the path below `/http`, as sent (still percent-encoded; a `.` or `..` segment or an encoded `/` is refused with 404 first); the raw query, without stream tokens (`st=`); only the `Content-Type`, `Accept` and `Accept-Language` headers; the body; and who is calling: account id, username, display name and the permissions their role holds. Never cookies, `Authorization` or tokens.

**What the caller gets:** the plugin's status and body, and of its headers only `Content-Type`, `Cache-Control`, `ETag`, `Last-Modified`, `Content-Language` and `Content-Disposition`. Every answer also carries `Content-Security-Policy: sandbox` (plus the server's usual `frame-ancestors`) and `X-Content-Type-Options: nosniff`, so an HTML page a plugin returns, even opened in its own tab, runs no scripts and has no access to the viewer's session.

Each plugin handles one call at a time (routes, events, tasks and lookups alike); a route call waits behind the others for at most 10 s.

## UI extensions

A plugin that provides `ui` names what it adds to the app in its manifest. Each entry is served by one of its [routes](#routes); the plugin interface has nothing else for it.

```json
"provides": ["routes", "ui"],
"routes": [
  { "path": "/search", "methods": ["GET", "POST"] },
  { "path": "/page", "methods": ["GET"] },
  { "path": "/ui.js", "methods": ["GET"] }
],
"ui": {
  "slots":   [ { "slot": "search_results", "title": "Seerr", "route": "/search" } ],
  "pages":   [ { "id": "requests", "title": "Requests", "route": "/page" } ],
  "scripts": [ { "route": "/ui.js" } ]
}
```

| Field | |
|---|---|
| `slots` | `slot`: where (`search_results`); `title`: 1-60 characters; `route`. At most one entry per slot. |
| `pages` | `id`: 1-32 lowercase letters, digits or `_`, unique in the plugin; `title`: 1-40 characters; `route`. At most 8. |
| `scripts` | `route`, listed once. At most 4. |

Each `route` is the exact path of a route the manifest lists (not one ending in `/*`). A slot's route lists `GET` and `POST`; a page's and a script's list `GET`. Titles have no control characters. A manifest that breaks any of this, has a `ui` section without providing `ui`, or provides `ui` with nothing in it isn't loaded.

The server checks the manifest, the admin approves what it adds, and [`GET /ui/extensions`](#who-sees-what) lists it. The app draws [slots](#slots), shows [pages](#pages) with their bridge and loads [scripts](#scripts).

Text from a plugin (titles, labels, messages) is shown as text, never as markup, and isn't translated by the app. The plugin gets the viewer's `Accept-Language` with every call.

### Slots

The plugin names a slot and a route, and TruckBed's own components draw what the route answers. No plugin code runs in the browser. `search_results` is a section of results in search, under the slot's `title`, with actions on each result.

`GET <route>?q=<what was typed>` answers the results:

```json
{
  "items": [
    {
      "id": "tmdb-438631",
      "title": "Dune",
      "subtitle": "2021 · Movie",
      "image": "https://image.tmdb.org/t/p/w342/abc.jpg",
      "status": "Available",
      "actions": [ { "id": "request", "label": "Request" } ],
      "match": { "kind": "movie", "ids": { "tmdb": "438631", "imdb": "tt1160419" } }
    }
  ]
}
```

| Field | |
|---|---|
| `id` | Required, at most 200 characters. Sent back with an action. |
| `title` | Required. |
| `subtitle`, `status` | Optional. |
| `image` | Optional: a path of the plugin's own routes starting with `/` (`/files/poster.png`), or an `https` URL on one of its approved hosts. Anything else isn't shown. |
| `actions` | Optional, at most 3, each an `id` and a `label`. |
| `match` | Optional: which title the item is, so the app can leave it out when the viewer's libraries have it. `kind`: `movie` or `series`; `ids`: provider (1-32 of `a-z`, `0-9` and `_`, such as `tmdb`, `imdb` or `tvdb`) to the title's id there (a string of 1-64 characters). A library title of that kind with any of them counts. |

At most 50 items are shown; fields the app doesn't know are ignored. An answer other than 2xx shows its `message` (`{ "message": "..." }`) when it has one.

`POST <route>` (with the same `?q=`) runs an action. The body is `{ "action": "<action id>", "item": "<item id>" }` as JSON. A 2xx answer is `{ "message": "Requested Dune", "item": { ... } }`: the message is shown, and `item`, when present, replaces the item acted on (a new `status`, other actions or none). Any other status shows its `message` as an error (`409 { "message": "Already requested" }`).

**What the app does with the answer.** It treats it as untrusted:

- **When it asks:** once the viewer stops typing (the search page's own pause), and only for a query of at least 2 characters (not counting spaces at the ends). A newer query cancels the request for the older one. The same query's results are reused for a minute before the plugin is asked again.
- **Answers:** one larger than 512 KiB, one that isn't JSON, or one without an `items` list is an error: the section says it couldn't load the results, with **Try again**. So is any status other than 2xx, with the plugin's `message` instead when it gave one. The server's own errors (the plugin is off, crashed or too slow) show the plain line.
- **Items:** one without an `id` of 1-200 characters or a `title` is left out, and the rest still show. When two have the same `id`, the first counts. After that, the first 50 are shown.
- **Actions:** ones without an `id` of 1-200 characters or a `label` are left out, then the first 3 are shown.
- **Texts are cut** with "…" at 200 characters (`title`, `subtitle`), 40 (`status`, `label`) and 300 (`message`). Control characters become spaces.
- **Pictures:** a path must start with one `/`, with no `//`, no `\`, no `.` or `..` segment and no encoded `/` or `\`. It's loaded from `/api/v1/plugins/<id>/http<path>`. A URL must be `https`, with no user name or password, on one of the plugin's approved hosts (the host, ignoring case; `*` allows any). Anything else, or a picture that fails to load, shows the placeholder. Pictures are loaded lazily and without a `Referer`.
- **A replacement `item`** is read the same way, and only taken when its `id` is the acted-on item's.
- **Titles the libraries have are left out.** When items carry a `match`, the app asks the server once for the whole answer (`POST /api/v1/items/match`) which of them are in a library the viewer can see, and leaves those out. Until the server answers, the section keeps loading. If the lookup fails, every item is shown. A replacement `item` stays shown.
- **`match` is read leniently:** of the first 8 entries of `ids`, ones with another provider or id shape are left out. A `match` without a `movie` or `series` `kind` or any usable id is ignored, and its item is shown.
- **A section with no results isn't shown.** The search page says “No results” only when the libraries and every plugin have none.

### Pages

A page is one HTML document its route answers (`text/html`, UTF-8, at most 2 MiB), shown inside the app at `/plugin/<plugin id>/<page id>` under its own entry (`title`) in the navigation: in the sidebar after the app's own entries, on phones in the Libraries tab's list, and in the command palette. A page the account can't use (unknown, plugin off, a route permission it lacks) is the app's "nothing here" page.

**How the app frames it.** The app fetches the document itself, with the viewer's session, and shows it in `<iframe srcdoc>`. It never points the frame at the route: every route answer carries `Content-Security-Policy: sandbox`, and the page would need a looser one.

- The frame: `sandbox="allow-scripts allow-forms"` and nothing else (no `allow-same-origin`, no navigating the app, no pop-ups, dialogs or downloads), `referrerpolicy="no-referrer"`, no `allow` features. Its origin is opaque: no cookies, no storage, nothing of the app's.
- Before any of the page's markup the app puts a policy and the bridge's script. A document that starts with a doctype keeps it first; one without (a bare fragment, or `<html>` with none) gets `<!doctype html>`, so a page always renders in standards mode. The page's own `<html>`, `<head>` and their attributes follow as usual.
- The policy, in a `<meta http-equiv="Content-Security-Policy">`:

  ```text
  default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob: https://<each approved host>; media-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'
  ```

  Inline scripts and styles only; no `fetch`, XHR, WebSocket, external script, style sheet, font or frame. Pictures can come over `https` from the plugin's approved hosts (a plugin approved for any host, `*`, gets none here) or from its own routes through `imageUrl`. A policy the page adds itself can only narrow this one.
- The app's fonts aren't in the frame: `--font-ui` names them, and the device's own fonts stand in.
- A page that navigates its frame elsewhere (a link without `target`, `location.href`) has left the policy and the bridge behind: the app replaces it with an error and **Try again**.
- A route answer other than 2xx, over 2 MiB, not `text/html` or not UTF-8 shows the app's error state with **Try again**, and for a 502 or 503 the server's message. The app doesn't retry by itself: a crash counts towards turning the plugin off.

**The bridge** is the page's only way to the server and the app: `window.truckbed`, put in place before the page's own scripts run. Version 1:

| | |
|---|---|
| `truckbed.version` | `1`. |
| `truckbed.ready` | A promise, resolved (with `truckbed`) once the app has answered with the theme. |
| `truckbed.fetch(path, options?)` | Calls one of the plugin's own routes, with the viewer's session: `path` is the route's path (`/requests?page=2`, percent-encoded as in a URL); options: `method` (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`), `query` (a string, an object or `URLSearchParams`, added to one in `path`), `headers` (only `content-type` is used), `body` (a string, an `ArrayBuffer` or a typed array, at most 1 MiB; a `DELETE` sends none). Resolves with `{ ok, status, contentType, text(), json(), arrayBuffer() }` for any status the route answers (answers up to 16 MiB); rejects when the app refuses or can't reach the server. |
| `truckbed.imageUrl(path)` | Fetches a picture from one of the plugin's routes and resolves with a `blob:` URL for `<img src>`. Once per path. |
| `<img data-truckbed-src="/path">` | The same, without code: such pictures get their `src` when the page loads and when they're added later. |
| `truckbed.navigate(to)` | Opens a place in the app: a path starting with a single `/` (`/search?q=dune`). Anything else is refused. |
| `truckbed.toast(message, kind?)` | Shows a short message (`kind`: `"info"`, or `"error"`), 1-200 characters, as text. At most 5 in 10 seconds; more are refused. |
| `truckbed.back()` | Does what the remote's Back does: closes an open menu or dialog, else goes back. |
| `truckbed.theme` | `{ colorScheme, tokens }`: `"dark"` or `"light"`, and the app's design tokens with the values it wears now (colors, type, spacing, radii: `--bg`, `--text-1`, `--accent`, `--text-body`, `--space-4`, `--radius-md`, …). `--accent` is a fill; text, icons and focus rings in the accent use `--accent-text`. |
| `truckbed.onTheme(listener)` | Calls `listener(theme)` whenever the app's theme, its 10-foot mode or its language changes. Returns a function that stops it. |
| `truckbed.locale`, `truckbed.tv` | The app's language (`en`) and whether its 10-foot mode is on. |

The script also puts the tokens on the page's `<html>` as custom properties, with `color-scheme`, at the start and after every change, and in 10-foot mode makes the root font size 150% (the type tokens are in `rem`). A page styled with `var(--bg)`, `var(--text-1)`, `var(--text-body)` follows the app.

Every method that asks the app returns a promise; a refusal rejects it with an `Error` saying why (`path: …`, `to: …`, `toast: …`).

**Keys and focus.** Escape and a remote's Back pressed inside the page, when the page's own handlers didn't `preventDefault()` it, go back like Back anywhere in the app. The frame takes part in keyboard and remote navigation as one place: Tab goes from the app into the page's own controls and on out of them; on a TV the D-pad moves into the frame like into any other control. Once inside, every key belongs to the page, so arrows move only within it (the app's spatial navigation doesn't reach into a frame, and there's no way to hand focus back to the app from its edge): **Back leaves the page**. A page for TVs should make its own controls reachable with the arrows.

**What goes over the wire.** The page and the app talk with `postMessage`; `window.truckbed` is the supported way, and the messages are what it sends. Each is an object `{ truckbed: 1, id?, type, … }`; the app takes only messages from its own frame of the page that match exactly, and answers a request that has an `id` with `{ truckbed: 1, id, type: "reply", … }` (`error: "<why>"` for a refusal):

| Page to app | Fields | Reply |
|---|---|---|
| `ready` | | `init` (below) |
| `fetch` | `method`, `path`, `query?` (without `?`), `contentType?`, `body?` (string or `ArrayBuffer`) | `ok`, `status`, `contentType`, `body` (`ArrayBuffer`) |
| `navigate` | `to` | nothing more |
| `toast` | `message`, `kind?` | nothing more |
| `back` | | nothing more |

The app sends `init` in answer to `ready` and `theme` whenever the theme changes, both with `tokens`, `colorScheme`, `locale`, `tv`, `plugin: { id }` and `page: { id }`. At most 6 of a page's requests run at once; the rest wait. When the viewer leaves the page, its frame and anything it still waits for are dropped.

A small page:

```html
<!doctype html>
<html lang="en">
<style>
  body { font: var(--text-body); background: var(--bg); color: var(--text-1); margin: var(--space-4); }
  button { font: inherit; background: var(--accent); color: var(--on-accent); border: 0; border-radius: var(--radius-md); padding: var(--space-2) var(--space-4); }
</style>
<h1>Requests</h1>
<ul id="list"></ul>
<button id="refresh" type="button">Refresh</button>
<img data-truckbed-src="/files/logo.png" alt="" width="64" height="64">
<script>
  async function load() {
    const r = await truckbed.fetch("/requests");
    if (!r.ok) return truckbed.toast("Couldn't load the requests", "error");
    const list = document.getElementById("list");
    list.textContent = "";
    for (const req of await r.json()) list.append(Object.assign(document.createElement("li"), { textContent: req.title }));
  }
  truckbed.ready.then(load);
  document.getElementById("refresh").addEventListener("click", load);
</script>
</html>
```

### Scripts

A script is JavaScript its route answers. The app loads it for every signed-in account that may call the route.

> **A script runs inside the app with the full access of whoever is signed in, and nothing sandboxes it.** It can do anything that person can: read their data, act as them, and change the server if they're an admin. Approve a plugin's scripts only if you trust the plugin's author completely.

Scripts are off twice over. Without both of these, nothing is loaded:

- **The server setting** `plugins.allow_scripts` (Server → Plugins, under Plugin settings; off by default). It applies when saved.
- **The plugin's approval.** Scripts are a capability of their own, shown with that warning when the plugin is turned on. A plugin that starts to bring scripts waits for approval again.

How the app loads them:

- Only once someone is signed in, and only what `GET /ui/extensions` lists for them; with nothing listed nothing is asked for.
- Each script once per page load, in the list's order (plugins by id, their scripts as the manifest lists them), as a classic `<script>` with `data-truckbed-plugin="<plugin id>"`. The route must answer 2xx, a JavaScript content type (`text/javascript`, `application/javascript`), UTF-8, at most 2 MiB.
- A script whose route fails (another status, a wrong type, too large) is skipped with a warning in the browser's console, and the app and the other scripts go on. An error a script throws while it runs is its own: the app doesn't catch it.
- A script can't be unloaded. When one that ran is no longer listed (the setting turned off, the plugin turned off, removed or no longer approved, the viewer signed out or someone else signed in), the app reloads the page at once, and only once: it doesn't reload again within 30 seconds.

**No script API.** A script gets the page and the HTTP API (`/api/v1/…`, with the viewer's session), and that's all. The app's DOM, its class names, its components and anything else inside it are not a stable interface and can change in any release.

### Who sees what

Whoever may call an entry's route sees the entry: a route with a `permission` hides its slot, page or script from accounts without that permission. The app asks `GET /api/v1/ui/extensions` (any signed-in account), which lists what the caller's running plugins add, already filtered to what the caller may use:

```json
{
  "plugins": [
    {
      "id": "seerr",
      "name": "Seerr",
      "slots": [ { "slot": "search_results", "title": "Seerr", "route": "/search" } ],
      "pages": [ { "id": "requests", "title": "Requests", "route": "/page" } ],
      "scripts": [ { "route": "/ui.js" } ],
      "imageHosts": [ "image.tmdb.org" ]
    }
  ]
}
```

- Only running plugins are listed: one that's off, waits for approval or needs settings isn't.
- A slot is listed when the caller may call both its `GET` and its `POST`; a page or a script when the caller may call its `GET`.
- `scripts` is empty unless `plugins.allow_scripts` is on and the plugin's scripts were approved.
- `imageHosts` are the hosts the plugin may contact (`*`: any host).
- A plugin with nothing the caller may use is left out. Plugins come in id order, their entries in the manifest's order.
- With plugins turned off on the server (`plugins.enabled`), the list is empty.

Other open clients see a plugin's new extensions at their next load or when they come back to the app.

## Limits

| | |
|---|---|
| Plugin file | 64 MiB |
| Memory per plugin | 128 MiB |
| Time per call | manifest 5 s, event 60 s, metadata lookup 60 s, task 10 min, route 45 s (after waiting at most 10 s for the plugin to be free). Waiting counts: a plugin that sleeps past its time is stopped like one that computes, which counts as a crash |
| Routes | 64 per plugin; requests up to 1 MiB, answers up to 16 MiB |
| UI | one entry per slot, 8 pages and 4 scripts per plugin; titles of 60 (slots) and 40 (pages) characters; slot answers up to 512 KiB, with 50 items and 3 actions per item shown ([what the app does](#slots)); a page's document and a script up to 2 MiB; a page's requests through the bridge up to 1 MiB, answers up to 16 MiB, 6 at once; 5 toasts in 10 seconds |
| HTTP | 30 s per request, and none runs into the last 5 s of its call: the plugin gets an error and can still finish; 16 MiB per response, 5 redirects; `http`/`https` only. An error about a request names its host and the cause, never the rest of the URL: a plugin's errors are shown on the dashboard and to its routes' callers, and logged |
| Storage | keys up to 256 bytes, values up to 1 MiB, 10 000 keys |
| Log lines | 4 KiB; `stdout` and `stderr` go to the server log too |

## Compatibility

The interface has one version, `truckbed:plugin@1.0.0`: the `host` functions a plugin may call, and the exports `plugin`, `metadata` and `routes`. Every plugin has all three exports, whatever its manifest provides; the SDK fills in the ones it doesn't use. A file that lacks one is refused as not a plugin. UI extensions need no interface of their own: the manifest names them and `routes` serves them.

Until the first release the interface can still change. From then on nothing in version 1 is changed or removed: later 1.x versions may only add interfaces and functions, and a server keeps loading plugins built for an earlier 1.x. Events are JSON with a kind name, so new events and new fields need no new version.
