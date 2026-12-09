# Used Car Deal-Finder: Build Plan

Dec 7, 2026 · @Woody

## Core approach

Split the system in two: ordinary code collects and scores listings, and an LLM is used only where judgment is needed. A single agent that browses every dealer site is slow, costly to run, misses listings without saying so, and gives different results from run to run.

## Components

Five stages run in order. Only stage 4 uses an LLM routinely, and stage 5 stays manual.

1. **Collector (code, no LLM).** For each source (dealer sites, Autotrader, CarGurus), fetch the inventory of Saskatoon dealerships and save each vehicle in one format: VIN, year, make, model, trim, km, price, drivetrain, dealer, URL, date seen.
   - Most Canadian dealer sites run on a few platforms (Dealer.com, D2C Media, eDealer, Convertus, DealerInspire). Many embed vehicle data as schema.org `Vehicle` JSON-LD, or load inventory from a background data request visible in the browser's network tab. Write one reader per platform, not per dealer.
   - Pages that need JavaScript: Playwright.
   - Fallback for odd pages: send the page text to the Claude API and request the fields in a fixed format.
   - Store in SQLite and run as often as useful (several times a day is fine). Price history and days on the lot come free; 60+ days with price cuts is a negotiating point.
2. **Enrichment (code plus free data).**
   - VIN decoding: NHTSA vPIC API (free) returns trim, engine and assembly country.
   - Warranty rules: a hand-written table per make with basic and powertrain terms and whether each transfers to a second owner (GM terms transfer; Mitsubishi's 10-year powertrain does not).
   - Recalls: check manually on the manufacturer's site by VIN; automated VIN lookups for Canadian vehicles are not dependable.
3. **Scoring (code).**
   - Market price: compare each listing to similar ones in your own database (same model, year range, trim). Fit price against km and rank by distance below expected price.
   - Km per year: compute it; flag anything above about 25,000 km/year.
   - Hard filters: AWD, price ceiling, maximum km.
4. **Judgment (LLM, finalists only).** Give Claude the top 5–10 listings, the scores and the criteria file. It reports listing contradictions, real remaining warranty, price versus comparable cars, red flags, and questions for the dealer.
5. **Carfax.** Collect the Carfax report links and badges dealers publish with their listings (D2C Media pages request a Carfax badge per vehicle). Carfax Canada's own VIN lookup sits behind a reCAPTCHA; reports not linked by a dealer are added by hand as PDFs or screenshots.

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

Collect as much as possible from as many sources as possible. The only restriction is on what is collected: listings from Saskatoon dealerships.

- **Sources:** dealer sites, Autotrader, CarGurus and Carfax are all in scope. `robots.txt` is not checked.
- **Pace:** at most half a second between requests to the same site. No limit on runs per day.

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
| Scheduling | cron on an always-on machine, or GitHub Actions, as often as useful |
| Output | short report of new listings, price drops, top-ranked cars |

**Lower-effort alternative:** a scheduled Claude task with your dealer URLs and the criteria file, checking weekly and reporting. Quick to set up, but it misses listings on JavaScript-heavy sites, keeps no price history, and cannot compare against the market statistically. Adequate for watching a few dealers; worse at finding the best deal.
