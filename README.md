# autobuyer

A personal tool that collects used-car listings from Saskatoon dealerships, scores them against
your criteria, and has Claude review the best few. See `Used Car Deal-Finder Build Plan.md` for the
plan.

So far it reads the dealers' own sites and Autotrader, removes vehicles listed more than once,
saves everything to a local database (with when each vehicle was first seen and how its price has
changed), decodes each new VIN with NHTSA's free vPIC service (trim, drivetrain, engine, body,
fuel, assembly country), and lets you filter, sort and export the current listings. Scoring and
the Claude review are not built yet. A full collection takes about two and a half minutes, most of
it Autotrader; the first run also spends about a minute decoding VINs, later runs a few seconds.

Autotrader covers dealers whose own sites can't be read. Its search results have no VIN or
drivetrain, so vehicles found only on Autotrader can't be decoded and a drivetrain filter leaves
them out. Where a dealer site gives no drivetrain, the decoded one is used. $1 placeholder prices
are recorded as no price.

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
cargo run -- dealers            # list the dealers in config.toml
cargo run -- collect [options]  # collect now and save, then print the matching listings
cargo run -- list [options]     # print the matching listings from the database (no collecting)
cargo run -- gui                # open the window
cargo run -- help collect       # every option, with descriptions
```

`collect` prints progress per dealer and a summary (new vehicles, price changes, VINs decoded),
then a table. If VIN decoding fails, the listings are still saved and the VINs are tried again
next time.
`list` shows the same table straight from the database, instantly. "Current" listings are those
seen in each dealer's latest successful collection; a dealer that fails keeps showing its last
known listings. Options for both (`--only` is for `collect` only):

| Option | Keeps |
| --- | --- |
| `--only NAME` | collects only from config dealers whose name contains NAME (repeatable) |
| `--make TEXT`, `--model TEXT`, `--dealer TEXT` | names containing TEXT (case ignored) |
| `--min-year YEAR`, `--max-price DOLLARS`, `--max-km KM` | listings within the limit |
| `--drive awd` (also `4wd`, `fwd`, `rwd`; repeatable) | listings with that drivetrain |
| `--sort price` (also `km`, `year`, `days-on-lot`, `price-drop`, `first-seen`, `dealer`) | (sort order) |
| `--csv FILE` | also saves the shown listings to FILE |
| `--config FILE` | reads FILE instead of `config.toml` |

A listing missing a value you limit on (e.g. no price with `--max-price`) is left out.

Example: AWD or 4WD Toyotas under $25,000 and 150,000 km, saved to a spreadsheet:

```bash
cargo run -- list --make toyota --drive awd --drive 4wd --max-price 25000 --max-km 150000 \
  --csv toyotas.csv
```

The table's Change column is the price change since the vehicle was first seen; First seen is the
date this tool first found it. The CSV also has the first price, the last time it was seen, and
the VIN decode in columns starting `vin_` (`vin_error_code` is `0` when vPIC decoded the VIN
cleanly).

## Window

`cargo run -- gui` opens a window with the same features as `collect` and `list`. It starts by
showing the current listings from the database.

- **Dealers**: tick which dealers to read, then press **Collect**. Progress and each dealer's
  result show below the button; the table reloads from the database when it finishes.
- **Filter**: the same filters as the command line. The table updates as you type.
- **Sort**: the same orders as `--sort`.
- **Export**: saves the listings currently shown to the CSV file named.
- The table's **open** link opens the listing in your browser. Columns can be resized. Engine
  comes from the VIN decode.

On WSL, if the window fails to open with `Connection reset by peer`, run it through X11 instead:
`WAYLAND_DISPLAY= cargo run -- gui`.

## Editing `config.toml`

- `[fetch]`: `delay_ms` is the pause between requests; `user_agent` is the browser name sent to
  sites.
- `[area]`: `city` is where vehicles must be. Sources that list a dealer group's stores in several
  cities keep only this one.
- `[listings]`: `min_price`: prices below this are treated as placeholders and recorded as no
  price.
- `[storage]`: `database` is the database file. Delete it to start over.
- `[vin_decoding]`: the vPIC address and how many VINs go in one request (at most 50).
- Each `[[dealers]]` block is one dealer or site:
  - `name`: how it appears in progress messages and `--only`.
  - `platform` and `inventory_url`, by the platform the site runs on:
    - `d2c_media`: `https://<site>/used/search.html`
    - `convertus`: `https://<site>/vehicles/used/`
    - `leadbox`: `https://<site>/wp-content/uploads/data/inventory.json`
    - `autotrader`: an Autotrader search URL. Set the search up on autotrader.ca, sort it by
      price, and copy the address without its `page=` part. Keep a fixed sort: the default order
      repeats and skips listings across pages.
  - `[dealers.stores]` (optional, `d2c_media` only): some sites list a whole dealer group's
    inventory. List the store IDs to keep, each with the name to record.
- A vehicle listed more than once is kept once, from whichever entry comes first in the file. Keep
  Autotrader last so a dealer's own listing (with VIN) wins. Listings match on VIN, or on year,
  make and exact km.
