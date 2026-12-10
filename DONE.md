# DONE

Resolved items moved from `TODO.md`.

- [x] Subaru of Saskatoon listing URLs were broken: the site's inventory data gives URLs like
  `https://www.subaruofsaskatoon.ca/?utm_source=autotrader&...=dealer-info/vehicles/...`, which
  open the home page. The Convertus reader now rebuilds them as the site address plus the
  `/vehicles/...` part. (Found while checking VIN decoding results, 2026-12-08.)

- [x] Non-cars in the Autotrader results: 76 listings had the model `Unspecified` (classic cars,
  hot rods, box trucks, powersports, one Infiniti QX70 SUV). They are now dropped at collection
  unless their body type is SUV (`[listings] skip_models`, `keep_bodies`). (Flagged 2026-12-09;
  decided by the user: drop them as long as no SUVs are lost.)

- [x] FFUN group stores on Kia of Saskatoon's D2C site. Each vehicle page names its store, which
  identified the unnamed store IDs: 5408 is Saskatoon South Hyundai (827 Melville Street), now kept;
  it lists about 40 vehicles that neither the group's Convertus feed nor Autotrader carry. 4074 is
  Saskatoon North Hyundai, which the Convertus feed already carries (64 of its 70 vehicles were in
  the database), so it stays out. The rest are outside Saskatoon and stay out: 4556 FFUN Kia
  Yorkton, 4619 FFUN Chevrolet Yorkton, 5390 South 20 Dodge Humboldt, 5412 Nipawin Chrysler Dodge,
  5413 Country Ford Wilkie, 5414 FFUN Dodge North Battleford, 5421 DriveNation Prince Albert, 5717
  DriveNation Regina, 5890 Yorkton Toyota, 5891 FFUN Chevrolet Swan River MB. (Open item from the
  first collection run; checked 2026-12-09.)

- [x] Autotrader detail pages: each new Autotrader listing that no dealer site has gets its own page
  read once, for its VIN (found on about half), Autotrader's median price and the Carfax link. Up to
  `[autotrader_details] max_pages_per_run` pages per collection. A vehicle that gains a VIN keeps
  its history and star. (Open item from 2026-12-09; the user asked to go ahead with the next item.)

- [x] Autotrader price bands: the site's code numbers them 1 VeryGood, 2 Good, 3 Fair, 4
  SomewhatExpensive, 5 Expensive (autotrader.ca shows only 1 to 4), labelled "Great Price", "Good
  Price", "Fair Price", "Above Average price". Search results carry the same number as vehicle pages
  (9 of 9 compared), so every Autotrader listing now gets a Rating column. (Open item from
  2026-12-09; the user said it is a good/great price ranking.)

- [x] Exclusions at collection: `[exclude]` in `criteria.toml` (makes, models, body types,
  drivetrains) keeps unwanted vehicles out of the database and hides ones already stored. (Asked for
  by the user, 2026-12-09.)
