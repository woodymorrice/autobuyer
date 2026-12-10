# CLAUDE.md

## Project
A personal used-car deal-finder written in Rust. It collects listings from Saskatoon dealerships,
enriches and scores them, and uses Claude only to judge the finalists. The full plan is in
`Used Car Deal-Finder Build Plan.md`. Where the plan names Python libraries, use Rust equivalents.

Claude does most of the development, often under remote control. The code must stay easy for the
user to read, understand and change. The user is learning Rust as the project goes.

## Explaining
- Before each change, say in one or two lines what you are about to do and why, so the user can
  redirect. Do the same for exploratory or verification commands: say what the command is for.
- After a change, briefly state what changed, why that approach, and any tradeoffs.
- When Rust concepts come up (ownership, borrowing, lifetimes, traits, `Result`/`?`, async),
  explain them in plain language. The goal is the user's understanding, not just working code.

## Communication style
- Blunt and direct. No emojis, filler, praise, softened wording or closing summaries.
- Answer what was asked. Do not volunteer unrequested suggestions or offers.

## Documentation
- No reference docs, terminology lists, architecture trees or task tables.
- `README.md`: short and written for the user. What the tool does, how to set it up and run it,
  and how to edit the config and criteria files.
- Implementation details live in the code, or briefly in this file if they span many modules.
- Every change updates whatever docs it affects (this file, `README.md`, code comments) before the
  task is done. Stale docs are worse than none.

## Code style
- Code should document itself through clear names and structure. Comment sparingly.
- Use `///` doc comments only where an item's purpose or behaviour is not obvious from its name and
  signature. Use `//!` module comments where a module's role needs a sentence. Everything must
  render correctly with `cargo doc`.
- Inline `//` comments only where the code's intent or reason is not obvious.
- No section-marker comments.
- Maximum line length 100 (`max_width = 100` in `rustfmt.toml`). Run `cargo fmt`.
- All settings (dealer list, rate limits, price/km limits, warranty rules, red flags) live in
  config and criteria files, never as literals scattered through the code.

## Never invent facts
Warranty terms and transferability, red-flag rules, dealer platform details and API field meanings
are facts. Do not make them up. Leave a clearly marked placeholder and add a `TODO.md` item for the
user to fill in.

## Testing
- `cargo test`, `cargo clippy` and `cargo fmt --check` must all pass before every commit.
- Keep logic in pure functions (no network, no database) wherever possible so it can be unit
  tested: parsing, scoring, km per year, filters.
- Test platform readers against saved pages in `tests/fixtures/`, never live sites. The repo is
  public: replace API keys and tokens that sites embed in their pages (e.g. Google Maps keys) with
  `REDACTED_...` before saving a fixture. `tests/fixtures_have_no_keys.rs` checks for Google keys.
- Every bug fix in testable code gets a regression test named for the bug it guards against.

## Fixing bugs
When asked to fix a bug, locate it and describe the proposed fix, then wait for approval before
editing.

## Code layout
The core is a library (`src/lib.rs`); the CLI (`src/main.rs`) and the GUI (`src/gui.rs`, egui) are
thin layers over it and must keep the same features: collect and save (`collect::collect_and_save`),
read scored current listings (`scoring::load_scored`), filter and sort (`filter`), star
(`db::Database::set_starred`), export (`export`). Add a feature to the library first, then expose it
in both.

Each website platform has a reader in `src/readers/`: pure parsing functions (page text in,
listings out, tested against `tests/fixtures/<platform>/`) and a `collect` function that fetches
through `fetch::Fetcher`. Every reader produces the shared `listing::Listing`.

Autotrader search results have no VIN: `collect::collect_all` reads each new Autotrader listing's
own page once (`readers::autotrader::parse_detail`: VIN, median price, Carfax link) before removing
duplicates, and the pages are kept by URL in the `autotrader_details` table. `Database::save` moves
a vehicle stored under its URL to its VIN, with its price history and star, when the VIN arrives.

After each save, `collect::collect_and_save` decodes new VINs through `vpic` into the database's
`vin_decodes` table; `db::Record` carries the decode, and `Record::drive` falls back to it. Both
interfaces read listings through `scoring::load_scored`, which fills in `Record::score` from
`criteria.toml`. The criteria's `[exclude]` rules (`criteria::Exclusions`) apply twice:
`collect::collect_all` drops excluded listings before any vehicle page is read, and `load_scored`
hides stored ones. Favourites live in the `favorites` table (`Database::set_starred`). `judge::judge`
sends finalists to the Claude Messages API over raw HTTP (no official Rust SDK) and saves a Markdown
report; both interfaces call it.

## Scraping constraints
Only listings from Saskatoon dealerships. Any source is in scope: dealer sites, Autotrader,
CarGurus, Carfax. At most 0.5 s between requests to the same site; no limit on runs per day.
`robots.txt` is not checked.

## TODO tracking
- `TODO.md` holds open issues and decisions for the user: missing facts, design choices, anything
  flagged during development.
- When an item is resolved, tick it (`- [x]`) and move it to `DONE.md` with a note of where it came
  from. `TODO.md` holds only open items.

## Commits
- Commit only when the user asks, or when the user has granted standing permission for the current
  piece of work. Permission for one piece of work does not carry over to the next.
- Before committing: run all checks, stage changed files (ask first about anything that looks like
  it should not be committed: the SQLite database, API keys, saved pages outside `tests/fixtures/`),
  review the full diff, and confirm the docs are current.
- Message format: a one-line summary, then a brief bulleted list of the changes in each file.
  List bug fixes separately under a `Fixes:` heading.
