# Changelog

## 0.6.7

### Internal

- **Cargo dependencies updated.** `tokio`.

## 0.6.6

### Internal

- **Renovate alone updates dependencies.** Dependabot opened the same updates beside it.

## 0.6.5

### Internal

- **Shared release tasks.** `changelog`, `release` and a new `unreleased` (what is waiting to be released; exit 1 when nothing is) come from radiosilence/repo-tools at a pinned commit, in place of copies that had drifted.
- **Shared tasks from repo-tools' main.** `changelog`, `unreleased`, `release`, `fmt`, `audit` and `setup:hooks` come from radiosilence/repo-tools as a whole directory, so new shared tasks arrive without a change here; a task of the same name here still wins.
- **Pull requests run the checks on Linux and build nothing.** A PR no longer builds the binaries or the image, and never takes a macOS runner. Main builds them whenever the code changes rather than only with the lockfile or the recipe, so a break shows before a release depends on it.
- **Dependencies are updated.** Every crate moves to its newest compatible release that is at least three days old. `cargo audit` runs directly rather than through an action that failed scheduled runs.
- **Pull requests skip the security audit.** Pull requests run formatting, lint and tests; the security audit runs on `main`.
- **Git hooks shared from repo-tools.** `hk.pkl` replaces `lefthook.yml` and amends the hooks every Rust repository uses, so a fix to them reaches this one without a pull request. Commits now set unstaged changes aside while formatting, and check staged workflows and scripts with actionlint and shellcheck. Run `mise run setup:hooks` to install them.

## 0.6.4

### Internal

- **Cargo dependencies updated.** `cargo update` moves 9 crate(s) to their newest releases: `block-buffer`, `getrandom`, `hyper`, `memchr`, `r-efi`, `serde_json`, `signal-hook-registry`, `simd_cesu8`, `sync_wrapper`.

## 0.6.3

### Security

- **TLS prefers post-quantum key exchange.** rustls moves to 0.23.48, which always offers the hybrid X25519MLKEM768 group first, so a TLS session with a server that supports it cannot be decrypted later by a quantum computer.

### Internal

- **Cargo dependencies updated.** `cargo update` moves 63 crate(s) to their newest releases: `allocator-api2`, `anstream`, `anstyle`, `anstyle-parse`, `anstyle-query`, `anstyle-wincon`, `async-compression`, `bumpalo`, `bytes`, `cc`, `clap`, `clap_builder`, `clap_lex`, `colorchoice`, `compression-codecs`, `crc32fast`, `errno`, `find-msvc-tools`, `futures-lite`, `h2`, `hashbrown`, `http`, `hyper`, `ipnet`, `itoa`, `jiff`, `jiff-core`, `jiff-static`, `litrs`, `mime`, `mio`, `pest`, `pest_derive`, `pest_generator`, `pest_meta`, `pin-project-lite`, `polling`, `rand`, `rand_pcg`, `rmcp`, `rmcp-macros`, `rustc-hash`, `rustls`, `rustls-pki-types`, `rustls-webpki`, `sha2`, `smallvec`, `toml_edit`, `toml_parser`, `walkdir`, `webpki-root-certs`, `windows-link`, `windows-sys`, `zeroize`, `zlib-rs`.

## 0.6.2

### Changed

- **mimalloc is the global allocator.** It is faster than musl's allocator under concurrent load and returns freed memory to the system.

## 0.6.1

### Fixed

- **The model shows the quote, and keeps it current.** It wasn't putting the app up at all: hosts load tools on demand, so `spoons_app` went unseen, and a gentle "you could call `spoons_app`" was easy to pass over. The server instructions now open with the flow: work the order out with `spoons`, show it with `spoons_app` QUOTE and point to its Confirm payment button, re-`quote` after every change so the card on screen shows the new order, pay on a tap or a yes, and a new card for the next order. The `spoons` description says the same in brief, a result with no app on screen says to show a quote, an order or a choice of pubs now, and a basket change handed to the card says to quote again.

## 0.6.0

### Changed

- **`spoons` does the work; `spoons_app` shows the app.** Hosts draw a frame for every call to a tool linked to an app, so each search, add and quote popped up a frame that then folded away. Now only the new `spoons_app` tool is linked to the app: `spoons` draws nothing, and each of its results says in `extensions.app` whether the card on screen now shows it, so the model puts up a card only when there's something to see and none is showing. A card belongs to one round, from the first thing chosen until it's paid for, and follows that round in place; the next order gets a new card. And `spoons` results no longer carry structured content, which Claude Code had been showing the model in place of the response.

## 0.5.9

### Fixed

- **The app is one card that moves on with the order.** The basket, the pub and table, and the app's cards are now kept per person rather than per MCP session, since a gateway can open a session per call: that had every call start from an empty basket, cards showing "Empty basket" and never folding, and the pub forgotten between calls. And a card on screen now takes the model's next result over and shows it in place, the pub list becoming the menu, the basket, the quote and the order, while that call's own frame draws nothing; a new card appears only when the last one has scrolled away or is a paid round's receipt. An empty basket reads £0.00, not £-0.00.

## 0.5.8

### Fixed

- **A round shows one card, not a stack of them.** Calls with nothing to show (the schema, a search, the time) no longer leave an empty gap or flash a "Pouring…" placeholder: the app draws nothing until its result and asks the host to remove it when there's nothing to show. And when the model's next result puts up a card (the quote after the basket, the order after the quote), the older one folds away, so the conversation keeps one card that moves on; a paid round's card stays as its receipt.

## 0.5.7

### Changed

- **Made for a loud pub.** The server instructions tell Claude that voice messages carry other people's talk and the dictation's guesses: work out the order and ignore the rest, say its reading back with the quote rather than asking a string of questions, keep replies short, and pay only on a yes that plainly answers the quote.

## 0.5.6

### Changed

- **Tidier on a phone.** The quote card drops the ruled-paper lines and the payment preview written for Claude, and its button reads "Confirm payment · £x" on one line; Claude is asked to show one card per request (the menu, the quote, the order) rather than one for every step.

## 0.5.5

### Fixed

- **Every card for a round agrees once it's paid.** A quote card keeps checking its quote while on screen, so a card drawn before paying, or again afterwards, turns into the order and loses its Confirm payment button; and Claude is told not to quote a paid round again.

## 0.5.4

### Fixed

- **Claude pays on your yes again.** The instructions had grown so cautious that Claude read paying as something it wasn't allowed to do or had to leave to the app; they now say plainly that a yes means PREVIEW then CONFIRM, and that the server enters the saved card itself.

## 0.5.3

### Fixed

- **Taps in the app go to the pub and table you're at.** Adding from the app's menu sends the table it shows, and a menu Claude opens without naming a table takes the one set in the chat, so a tap no longer lands in a basket with no table.

## 0.5.2

### Fixed

- **The order summary sits above Confirm payment on a phone too.** The compact quote card shows its lines, the first five of a long round, rather than only the total and table.

## 0.5.1

### Fixed

- **Smoother on a phone.** The quote's button is now the acceptance: "Confirm payment" with the total and table, and one tap pays, instead of asking in the chat. `ui` hints are read whether they come as an object or, as models often send them, a JSON string, instead of failing the call; and the `spoons` tool is no longer marked destructive, so hosts stop asking permission before every menu lookup. Paying in the chat still goes through PREVIEW and CONFIRM on the user's say-so.

### Internal

- **The Mac build no longer holds anything up.** It builds in its own job that neither Checks, the image nor the GitHub release waits on, and is attached to the release once built.

## 0.5.0

### Added

- **Product options and meal deals.** `menu` lists each product's option groups (sides, peas, mixers) with ids, labels and prices, and the meal deals it belongs to; `quote` and `basketAdd` take options by id or by what was said ("chips", "mushy peas", "neat"), refuse a missing or unknown choice with the valid ones listed, and add a meal's included drink, with the deal's saving on the quote. The app asks with a sheet of choices and a drink picker.
- **The menu as Markdown.** `pub { menu { markdown } }` gives the whole menu, or the part `kinds` and `search` pick, as Markdown with sizes, prices, guest ales, options and deals; with no `ref` or `table` it's the conversation's pub and table, so "a markdown menu of the pub I'm in" is one query.

### Changed

- **Search finds what was said, not just what's printed.** Pubs and products match misheard words, brand styling ("sumo" finds Mad Squirrel $umo) and what a drink is ("mocktail" finds the 0% cocktails), across name, the pub's own category, description and notes, ranked best first with close matches when nothing fits exactly; the menu lists the pub's own categories and filters by them.
- **The table sticks.** Once a table is given it serves every later order in the conversation: a quote remembers its pub and table, a quote with no table uses them, and the model asks again only when the user says they've moved, orders at another pub, or comes back hours later. "And pay" with an order quotes and pays in one go. Every quote line now carries the till's price; a guest ale's line was coming back without one.

### Internal

- **jiff 1.0.** The cargo group moves to jiff 1.0, whose `to_zoned` is now `to_zoned_datetime`.

## 0.4.0

### Added

- **An MCP App shows pubs, the menu, the basket, quotes and orders beside the chat in hosts that support MCP Apps.** The menu has kind tabs, an instant filter, the guest ales picked out with their colour, strength and notes, and sizes to tap; the basket keeps the table big and editable; it all goes through the same `spoons` GraphQL, keeps in step with the model both ways, and never pays: paying stays in the conversation.

### Changed

- **The MCP server is a GraphQL API behind two tools, `spoons_schema` and `spoons`, replacing the seven.** Menus are whole, sorted into kinds (guest ales, which never say "ale", included) with ABV, units, calories, colour and taste notes; each conversation keeps a basket on the server; and `pay`, `cancelOrder` and `sendDuplicate` are PREVIEW then CONFIRM with a token bound to what was previewed.

## 0.3.3

### Changed

- **Card entry gets through Axepta's 3-D Secure 2 page.** The bank's device check is skipped as the page's script skips it on a timeout, and Axepta's answer is followed: a redirect when no challenge is needed, or a clear error when the bank wants the card holder to approve.

## 0.3.2

### Changed

- **Card entry logs the page it stops on.** When 3-D Secure reaches a page that doesn't submit itself, the server logs an outline of it (forms and field names, frames, scripts) for working out the next step.

## 0.3.1

### Changed

- **The MCP server's instructions cover repeat orders.** The assistant takes the pub, table and last order from the conversation for "same again", and asks for a table rather than guessing one.

## 0.3.0

### Added

- **`pay` can enter a saved card.** Over HTTP, a card in the `X-Spoons-Card-*` headers is entered on the Axepta payment page by the server, once per payment, with 3-D Secure followed as far as it goes without a person; the payment page is handed out when the card never got there.

### Changed

- **The MCP server reads each pub's menu once a day.** Menus are cached in memory per sales area until midnight in London; quotes are still priced live at the till, and a basket the till refuses refreshes the menu.

## 0.2.0

### Added

- **Ordering API in the client.** Tables, basket validation and the payment API (prepare a card payment, read its status, cancel it), with basket lines built from menu products. Payment requests that could place an order are never retried.
- **`spoons mcp`.** An MCP server for ordering to a table: find a pub, read its menu, quote a basket, pay through the card payment page and follow the order. Payments are never prepared twice for a quote or retried, and nothing cancels while a card may be being authorised.
- **`spoons mcp --http` and a container image.** The MCP server runs over streamable HTTP behind a gateway, taking each user's receipt address from the `X-Spoons-Email` header, and releases publish `ghcr.io/radiosilence/spoons-mcp`.

### Fixed

- **Payments at version 2.0 of the payment API.** The web app moved to it, and preparing a payment at the old routes answered 404. The client now reads the version from the app's bundle as the app does.

### Internal

- **Builds use the latest stable Rust.** mise installs `rust` at `latest`.

## 0.1.1

### Added

- **Releases with binaries.** `just release` opens a release pull request; merging it publishes a GitHub release with the `spoons` binary for Linux (x86_64, arm64) and Apple silicon macOS. Both crates now share the workspace version.

### Security

- **Dependencies updated for RustSec advisories.** Fixes rustls (RUSTSEC-2026-0346/0347/0348/0349), rustls-webpki (RUSTSEC-2026-0382) and webpki-root-certs (RUSTSEC-2026-0383).
- Update tokio and other packages for security

### Internal

- **CI and changelog fragments.** Pull requests are checked for formatting, clippy warnings, tests and changelog fragments, and `CHANGELOG.md` is generated from `changelog.d/` so concurrent pull requests never conflict on it.
- **One CI pipeline gated by `Checks`.** The workflow is now `ci-cd.yml`; its Rust jobs run only when a change touches Rust sources, and `Checks` is the single status the ruleset requires.
- **Workflow lint, dependency audit and dependabot.** CI runs actionlint on every change and a blocking `cargo audit` on dependency changes (every push to main), dependabot raises weekly grouped updates for actions and crates, and a pre-push hook runs `just fast`.
