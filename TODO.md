# TODO

Open issues and decisions. Resolved items are ticked and moved to `DONE.md`.

- [ ] Meidl Honda (meidlhonda.com, eDealer): every inventory and vehicle page returns a Cloudflare
  JavaScript challenge. The public sitemap (`/inventory-listing-sitemap.xml`) lists vehicle URLs but
  not price or km. The block covers every eDealer site checked (Oakwood Nissan, Mainway Mazda too).
  Autotrader carries Meidl's listings (81 used on 2026-12-08), so Autotrader may be enough.
  Tabled: decide later.

- [ ] FFUN group stores. Kia of Saskatoon's D2C site lists the whole group's used inventory by store
  ID without locations; `config.toml` keeps Kia (5410), Acura Centre of Saskatoon (3574) and
  Saskatoon Volkswagen (5409). The group's Convertus feed (via Saskatoon North Hyundai) does give
  each store's city, so its Saskatoon stores (DriveNation Saskatoon, FFUN Cars, both Hyundai stores
  and others) are kept automatically. Unnamed D2C store IDs 4074, 4556, 4619, 5408, 5479, 5717,
  5890, 5891 are left out; check whether any carry Saskatoon vehicles the Convertus feed misses.

- [ ] Autotrader detail pages. Search results have no VIN or drivetrain, so vehicles found only on
  Autotrader (about 1,700 on 2026-12-08) can't be VIN-decoded and are dropped by drivetrain filters.
  (VIN decoding added a drivetrain to only 18 vehicles, since dealer sites mostly state it already;
  the gap is these Autotrader-only vehicles.) Each listing's detail page has the VIN, drivetrain,
  listing date and Autotrader's price rating (median price for similar vehicles). Fetching all of
  them takes about 25 minutes per run; fetching only for vehicles not yet in the database would be a
  few minutes a day after the first run. Decide whether to add this.

- [ ] Warranty table (build plan stage 2). Needs facts: for each make you care about, the basic
  and powertrain terms (years and km), whether each transfers to a second owner, and whether the
  term starts at the in-service date or the model year. Not started; nothing is assumed.
