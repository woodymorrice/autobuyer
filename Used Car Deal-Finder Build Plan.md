# Used Car Deal-Finder: Build Plan

Dec 7, 2026 · @Woody

## Core approach

Split the system in two: ordinary code collects and scores listings, and an LLM is used only where judgment is needed. A single agent that browses every dealer site is slow, costly to run, misses listings without saying so, and gives different results from run to run.

## Components

Five stages run in order. Only stage 4 uses an LLM routinely, and stage 5 stays manual.

1. **Collector (code, no LLM).** For each dealer site, fetch the inventory and save each vehicle in one format: VIN, year, make, model, trim, km, price, drivetrain, dealer, URL, date seen.
   - Most Canadian dealer sites run on a few platforms (Dealer.com, D2C Media, eDealer, Convertus, DealerInspire). Many embed vehicle data as schema.org `Vehicle` JSON-LD, or load inventory from a background data request visible in the browser's network tab. Write one reader per platform, not per dealer.
   - Pages that need JavaScript: Playwright.
   - Fallback for odd pages: send the page text to the Claude API and request the fields in a fixed format.
   - Store in SQLite and run daily. Price history and days on the lot come free; 60+ days with price cuts is a negotiating point.
2. **Enrichment (code plus free data).**
   - VIN decoding: NHTSA vPIC API (free) returns trim, engine and assembly country.
   - Warranty rules: a hand-written table per make with basic and powertrain terms and whether each transfers to a second owner (GM terms transfer; Mitsubishi's 10-year powertrain does not).
   - Recalls: check manually on the manufacturer's site by VIN; automated VIN lookups for Canadian vehicles are not dependable.
3. **Scoring (code).**
   - Market price: compare each listing to similar ones in your own database (same model, year range, trim). Fit price against km and rank by distance below expected price.
   - Km per year: compute it; flag anything above about 25,000 km/year.
   - Hard filters: AWD, price ceiling, maximum km.
4. **Judgment (LLM, finalists only).** Give Claude the top 5–10 listings, the scores and the criteria file. It reports listing contradictions, real remaining warranty, price versus comparable cars, red flags, and questions for the dealer.
5. **Carfax (manual).** Carfax Canada reports sit behind a reCAPTCHA. Getting past it automatically breaks Carfax's terms of service. Add finalists' reports by hand as PDFs or screenshots.

## Criteria file

Most of what makes an evaluation useful is rules, not intelligence. Write them down for stages 3 and 4.

- **Targets:** models and trims, minimum equipment.
- **Limits:** maximum price including tax, maximum km, maximum km per year.
- **Warranty:** minimum remaining, counting only coverage that transfers.
- **Red flags:**
  - rental or fleet use
  - registered in another province (salt exposure, inspection needed)
  - no service records
  - stock photos only
  - features listed inconsistently within the listing
  - no VIN on the page
  - price conditional on dealer financing
- **Financing:** your pre-approved rate, so the tool compares total cost rather than sticker price.

## Constraints

Scrape only dealers' own sites, slowly and within their stated rules.

- **Dealer sites:** respect each site's `robots.txt`, wait a few seconds between requests, run at most once a day.
- **Autotrader and CarGurus:** their terms of service ban scraping and they actively block bots. Leave them out of the automated part.
- **Carfax:** manual only (stage 5).

## Build path

Start with a collector for 3–4 dealers in Claude Code; add the database, scoring and LLM report once collected data is clean.

| Part | Choice |
| --- | --- |
| Language | Python |
| Fetching pages | httpx |
| Extracting fields | selectolax or BeautifulSoup |
| JavaScript-heavy pages | Playwright |
| Storage | SQLite |
| Extraction and judgment | Anthropic SDK with structured outputs |
| Scheduling | cron on an always-on machine, or GitHub Actions, daily |
| Output | short report of new listings, price drops, top-ranked cars |

**Lower-effort alternative:** a scheduled Claude task with your dealer URLs and the criteria file, checking weekly and reporting. Quick to set up, but it misses listings on JavaScript-heavy sites, keeps no price history, and cannot compare against the market statistically. Adequate for watching a few dealers; worse at finding the best deal.
