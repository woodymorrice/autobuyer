# DONE

Resolved items moved from `TODO.md`.

- [x] Subaru of Saskatoon listing URLs were broken: the site's inventory data gives URLs like
  `https://www.subaruofsaskatoon.ca/?utm_source=autotrader&...=dealer-info/vehicles/...`, which
  open the home page. The Convertus reader now rebuilds them as the site address plus the
  `/vehicles/...` part. (Found while checking VIN decoding results, 2026-12-08.)
