# CLAUDE.md

## Project
A personal used-car deal-finder written in Rust. It collects listings from Canadian dealer sites,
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
- Test platform readers against saved pages in `tests/fixtures/`, never live sites.
- Every bug fix in testable code gets a regression test named for the bug it guards against.

## Fixing bugs
When asked to fix a bug, locate it and describe the proposed fix, then wait for approval before
editing.

## Scraping constraints
Follow the plan's constraints: dealers' own sites only, respect `robots.txt`, a few seconds between
requests, at most one run per day. No Autotrader, CarGurus or automated Carfax access.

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
