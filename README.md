# autobuyer

A personal tool that collects used-car listings from Saskatoon dealerships, scores them against
your criteria, and has Claude review the best few. See `Used Car Deal-Finder Build Plan.md` for the
plan.

It reads the dealers' own sites and Autotrader, removes vehicles listed more than once, saves
everything to a local database (with when each vehicle was first seen and how its price has
changed), decodes each new VIN with NHTSA's free vPIC service (trim, drivetrain, engine, body,
fuel, assembly country), scores each listing (km per year, and its price against similar vehicles
in the database), lets you filter, sort, star and export the current listings, and has Claude
review a handful of finalists. A full collection takes about four minutes, most of it Autotrader,
plus about two-thirds of a second per new Autotrader vehicle page read (see below); the first run
also spends about a minute decoding VINs, later runs a few seconds.

Every listing links to the page it was read from: the dealer's own site where the dealer is read
directly, otherwise Autotrader's listing page (Autotrader's data has no link to the dealer's
site). Go there for anything the tool doesn't collect, such as the Carfax report.

Autotrader covers dealers whose own sites can't be read. Its search results carry no VIN, so the
tool reads each new Autotrader listing's own page once, unless a dealer site already has the
vehicle. About half of those pages give the VIN (the rest offer a free Carfax report instead,
whose link is kept); two-thirds give Autotrader's median price for comparable vehicles. The first
runs read up to 600 pages each (about 7 minutes) until the backlog of about 1,500 is done; after
that only new listings are read. Body type and drivetrain come from Autotrader's own filters (about
1 in 10 has no drivetrain listed there and is left out by a drivetrain filter).
Listings Autotrader files under the model "Unspecified" (classic cars, hot rods, box trucks,
powersports) are dropped unless they are SUVs; see `[listings]` below. $1 placeholder prices are
recorded as no price.

## Setup

Requires Rust (install via [rustup](https://rustup.rs)). Run everything from the project folder,
where `config.toml` is.

```bash
cargo build --release
```

`cargo run --release -- <command>` builds if needed and runs. The examples below use the shorter
`cargo run --`.

## Command line

```bash
cargo run -- dealers                 # list the dealers in config.toml
cargo run -- collect [options]       # collect now and save, then print the matching listings
cargo run -- list [options]          # print the matching listings from the database
cargo run -- star VIN_OR_URL ...     # mark vehicles as favourites
cargo run -- unstar VIN_OR_URL ...   # remove them from the favourites
cargo run -- judge [options]         # have Claude review the first listings shown
cargo run -- gui                     # open the window
cargo run -- help list               # every option, with descriptions
```

`collect` prints progress per dealer and a summary (new vehicles, price changes, VINs decoded),
then a table. If VIN decoding fails, the listings are still saved and the VINs are tried again
next time. `list` shows the same table straight from the database. "Current" listings are those
seen in each dealer's latest successful collection; a dealer that fails keeps showing its last
known listings.

Options for `collect` and `list` (`--only` is for `collect` only). Text matches part of a word,
case ignored. A listing missing a value you limit on (e.g. no price with `--max-price`) is left
out.

| Option | Keeps |
| --- | --- |
| `--only NAME` | collects only from config dealers whose name contains NAME (repeatable) |
| `--search "WORDS"` | listings where every word appears somewhere (make, model, trim, dealer, VIN, drivetrain, body, fuel) |
| `--make`, `--model`, `--trim`, `--dealer TEXT` | that field containing TEXT |
| `--source TEXT` | listings collected from that config entry, e.g. `autotrader` |
| `--body TEXT` | body type, as the source or the VIN decode names it (`suv`, `truck`, `sedan`, `minivan`) |
| `--fuel TEXT` | VIN-decoded fuel (`diesel`, `gasoline`) |
| `--min-year`, `--max-year YEAR` | model years in range |
| `--min-price`, `--max-price DOLLARS` | prices in range |
| `--min-km`, `--max-km KM` | km in range |
| `--max-km-per-year KM` | km per year at most KM |
| `--min-days-on-lot DAYS` | on the lot at least DAYS (dealer sites that report it) |
| `--max-market PERCENT` | price vs market at most PERCENT: `-10` keeps listings 10% or more below |
| `--first-seen-since YYYY-MM-DD` | vehicles this tool first found on or after the date |
| `--drive awd` (also `4wd`, `fwd`, `rwd`; repeatable) | that drivetrain |
| `--price-dropped`, `--has-vin`, `--starred` | price dropped since first seen / has a VIN / favourites |
| `--sort KEY` | order: `price`, `km`, `year`, `km-per-year`, `market`, `price-drop`, `days-on-lot`, `first-seen`, `make`, `dealer` |
| `--reverse` | reverses the order (missing values stay last) |
| `--csv FILE` | also saves the shown listings to FILE |
| `--config FILE`, `--criteria FILE` | reads these instead of `config.toml`, `criteria.toml` |

Example: AWD or 4x4 SUVs from 2016 on, under $25,000, best deals first, saved to a spreadsheet:

```bash
cargo run -- list --body suv --drive awd --drive 4wd --min-year 2016 --max-price 25000 \
  --sort market --csv suvs.csv
```

Table columns: `*` marks favourites. Change is the price change since the vehicle was first seen.
Km/yr is km divided by age (this year minus the model year, at least 1), with `!` when above the
criteria's limit. Market is the price compared with the expected price for similar vehicles, e.g.
`-12%` is 12% below; blank when there are too few similar vehicles. Rating is Autotrader's own
price rating (Great, Good, Fair, Above average), for listings read from Autotrader. First seen is
the date this tool first found the vehicle. To star one, pass its URL (last column) or VIN to `star`.

The CSV also has the first price, the last time seen, the expected price and how many vehicles it
was based on, Autotrader's price rating, median price and Carfax link (for listings read from
Autotrader),
and the VIN decode in columns starting `vin_` (`vin_error_code` is `0` when vPIC
decoded the VIN cleanly).

How the market estimate works: it takes every vehicle in the database (sold ones too) of the same
make and model within `year_range` model years, fits price against km and model year, and reads
off the expected price at this listing's km and year. Trim is not compared, so models with a wide
trim spread (pickups especially) get rough estimates: a base work truck can look far below market.
Estimates improve as the database collects more history.

## Claude review

`judge` takes the same filter and sort options as `list` and sends the first listings shown
(`--finalists N`, default 8 from `config.toml`) to Claude. For each one Claude gets the stored
details, VIN decode, scores, Autotrader's median price and Carfax link where known, price
history, up to 10 comparable vehicles from the database, the text of the listing page (fetched at that moment) and your whole `criteria.toml`. It reports, per
listing: a verdict (shortlist, maybe or skip), contradictions within the listing, the price against
the market estimate and comparables, warranty as the listing states it (it is told not to supply
manufacturer terms itself), red flags from your criteria with the evidence, and questions for the
dealer; then which to pursue first. The report prints and is saved in `reports/` (not committed).

```bash
cargo run -- judge --starred                                   # review your favourites
cargo run -- judge --body suv --drive awd --sort market --finalists 5
```

It needs an Anthropic API key (from console.anthropic.com): `export ANTHROPIC_API_KEY=...`, or a
line `ANTHROPIC_API_KEY=...` in a `.env` file in the project folder (`.env` is not committed). It
uses Claude Opus 5.5 at `high` effort; 8 finalists cost roughly $0.30 to $0.50 per review (about
50,000 tokens in, mostly listing pages). If the model's safety screening declines a request, the
API retries it on another model automatically. A review takes a minute or more.

## Window

`cargo run -- gui` opens a window with the same features as the command line. It starts by
showing the current listings from the database.

- **Dealers**: tick which dealers to read, then press **Collect**. Progress and each dealer's
  result show below the button; the table reloads from the database when it finishes.
- **Filter**: every filter the command line has. The table updates as you type. Vs market % takes
  a signed number (`-10`); First seen takes a date (`2026-12-01`).
- **Sort**: pick an order, or click a column title; click it again to reverse. `^`/`v` marks the
  sorted column.
- **Star**: click the star at the start of a row to mark or unmark a favourite; tick
  **Starred only** to see just those.
- **Claude review**: set how many of the listings shown to review and press **Ask Claude**; the
  report opens in its own window when done and is saved in `reports/`.
- **Export**: saves the listings currently shown to the CSV file named.
- The **Link** column opens the listing on the site it came from; **Carfax** opens the Carfax
  report link Autotrader gives, where there is one (a free report or a page to buy one). Columns
  can be resized; scroll sideways if the window is narrow. Engine comes from the VIN decode.

On WSL, if the window fails to open with `Connection reset by peer`, run it through X11 instead:
`WAYLAND_DISPLAY= cargo run -- gui`.

## Editing `config.toml`

- `[fetch]`: `delay_ms` is the pause between requests; `user_agent` is the browser name sent to
  sites.
- `[area]`: `city` is where vehicles must be. Sources that list a dealer group's stores in several
  cities keep only this one.
- `[listings]`: `min_price`: prices below this are treated as placeholders and recorded as no
  price. `skip_models`: listings with these models are dropped, unless their body type contains
  one of `keep_bodies`.
- `[storage]`: `database` is the database file. Delete it to start over.
- `[autotrader_details]`: `max_pages_per_run` is the most Autotrader vehicle pages read in one
  collection; the rest wait for the next run.
- `[vin_decoding]`: the vPIC address and how many VINs go in one request (at most 50).
- `[judgment]`: the Claude model, `effort` (`low` to `max`; more costs more), `max_tokens` for the
  reply, how many `finalists` and `comparables`, and the `reports` folder.
- Each `[[dealers]]` block is one dealer or site:
  - `name`: how it appears in progress messages and `--only`.
  - `platform` and `inventory_url`, by the platform the site runs on:
    - `d2c_media`: `https://<site>/used/search.html`
    - `convertus`: `https://<site>/vehicles/used/`
    - `leadbox`: `https://<site>/wp-content/uploads/data/inventory.json`
    - `autotrader`: an Autotrader search URL. Set the search up on autotrader.ca, sort it by
      price, and copy the address without its `page=` part. Keep a fixed sort: the default order
      repeats and skips listings across pages. Leave out body type and drivetrain filters: the
      tool runs one search per body type and per drivetrain itself to label each listing.
  - `[dealers.stores]` (optional, `d2c_media` only): some sites list a whole dealer group's
    inventory. List the store IDs to keep, each with the name to record.
- A vehicle listed more than once is kept once, from whichever entry comes first in the file. Keep
  Autotrader last so a dealer's own listing (with VIN) wins. Listings match on VIN, or on year,
  make and exact km.

## Editing `criteria.toml`

- `[exclude]`: vehicles you never want: `makes` and `models` (whole names), `bodies` (part of the
  body type name, so `truck` catches "Pick-up Truck" and "Trucks") and `drives` (AWD, 4WD, FWD,
  RWD). They are not collected at all (no pages read for them) and are hidden if already stored;
  remove a rule and the stored ones show again, new ones from the next collect. Listings with an
  unknown body type or drivetrain are kept. Price, year and km limits are filters, not exclusions,
  because the market estimate learns from vehicles outside your range.
- `[market]`: `year_range` is how many model years either side count as similar vehicles;
  `min_comparables` is the fewest similar vehicles needed for a market estimate.
- `[mileage]`: `high_km_per_year`: km per year above this is marked `!`.
- `[judgment]`: `red_flags` Claude checks each finalist for. Claude receives the whole file as
  written, so other notes you add (target models, budget including tax, financing rate) reach it
  too.
