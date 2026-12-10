# TODO

Open issues and decisions. Resolved items are ticked and moved to `DONE.md`.

- [ ] Meidl Honda (meidlhonda.com, eDealer): every inventory and vehicle page returns a Cloudflare
  JavaScript challenge. The public sitemap (`/inventory-listing-sitemap.xml`) lists vehicle URLs but
  not price or km. The block covers every eDealer site checked (Oakwood Nissan, Mainway Mazda too).
  Autotrader carries Meidl's listings (81 used on 2026-12-08), so Autotrader may be enough.
  Tabled: decide later.

- [ ] Carfax history (accidents, maintenance). No automatic route found yet:
  - Carfax's report pages (`vhr.carfax.ca`, linked from about a third of Autotrader listings) send
    the report data only with a Google reCAPTCHA token; without one they answer 403 and show a
    "prove you're human" challenge. The tool won't get around that.
  - Convertus dealer sites (Jubilee Ford, Carget, the FFUN group and others) show Carfax badges
    by asking Carfax's badging service with a token from the dealer's own Carfax account. Using
    that token for our own lookups would be using the dealer's credentials, so it wasn't tried.
  - What works now: the Carfax link is in the GUI (Carfax column) and the CSV, and Claude's review
    reads each finalist's listing page, which often states "Clean Carfax", "1 owner" or "no
    accidents" (dealers write this in trims and descriptions).
  - Options: open the reports by hand for the shortlist; or a Carfax Canada account or API of your
    own, if one is available to you.

- [ ] Warranty table (build plan stage 2). Needs facts: for each make you care about, the basic
  and powertrain terms (years and km), whether each transfers to a second owner, and whether the
  term starts at the in-service date or the model year. Not started; nothing is assumed.

- [ ] Rest of the criteria file (build plan): target models and trims, minimum equipment, maximum
  price including tax, minimum remaining warranty, your pre-approved financing rate. Claude's
  review reads `criteria.toml` as written, so these can be added as plain notes; only the red
  flags from the build plan are there so far.

