//! The judgment stage: Claude reviews a few finalists and reports what code can't judge:
//! contradictions within a listing, price against comparable vehicles, warranty as the listing
//! states it, red flags from the criteria file, and questions for the dealer.
//!
//! Each finalist is sent with its stored details, VIN decode, scores, price history, comparable
//! vehicles from the database, and the visible text of its listing page (fetched now). The
//! request goes to the Messages API over HTTP (there is no official Rust SDK) with a JSON schema
//! for the reply (`output_config.format`), and with server-side fallback turned on
//! (`fallbacks: "default"`) so a request the model's safety screening declines is retried on
//! another model instead of failing. The report is saved as Markdown in `[judgment] reports`.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::NaiveDateTime;
use reqwest::blocking::Client;
use scraper::{Html, Node};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::{Config, Judgment as Settings};
use crate::criteria::Criteria;
use crate::db::{Database, Record};
use crate::fetch::Fetcher;
use crate::listing::{Listing, format_thousands};
use crate::scoring;

const API_VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Long enough for a large request with thinking; the API's own limit is far higher.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

const SYSTEM_PROMPT: &str = "\
You review used-vehicle listings for a private buyer in Saskatoon, Saskatchewan, who wants an \
independent read before talking to dealers. For each finalist you get the listing as collected \
(fields may be missing), the VIN decode from NHTSA vPIC, scores computed by the buyer's tool (km \
per year; a market estimate fitted from similar vehicles in the buyer's database, with how many \
vehicles it rests on), the price history the tool has recorded, comparable vehicles, and the \
visible text of the listing page. You also get the buyer's criteria file.

For each finalist:
- contradictions: where the listing disagrees with itself, with the VIN decode, or with the \
collected fields (year, trim, drivetrain, engine, km against miles, equipment).
- price_assessment: how the price compares with the market estimate and the comparables, in \
dollars, and which differences in trim, km and year explain it. Say how far the estimate can be \
trusted given how many vehicles it rests on.
- warranty: only what the listing text states. Do not give manufacturer warranty terms from your \
own knowledge; if the listing says nothing, say remaining warranty is unknown and must be asked.
- red_flags: check each red flag in the criteria file and list those the evidence shows, with the \
evidence. Add other concrete concerns, such as high km per year, a long time on the lot, or no \
VIN.
- questions_for_dealer: specific questions this listing raises.
- verdict (shortlist, maybe or skip) and a short summary.

Use only the information given. When something is not in the data, say it is unknown rather than \
guessing. In overall, compare the finalists and say which to pursue first and why.";

/// One finalist with everything sent about it.
#[derive(Debug, Clone)]
pub struct Finalist {
    pub record: Record,
    pub comparables: Vec<Listing>,
    pub price_history: Vec<(NaiveDateTime, Option<u32>)>,
    /// The listing page's visible text, or why it could not be read.
    pub page_text: Result<String, String>,
}

/// Claude's reply, in the shape the request's JSON schema requires.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Report {
    pub finalists: Vec<Verdict>,
    pub overall: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Verdict {
    pub url: String,
    /// `shortlist`, `maybe` or `skip`.
    pub verdict: String,
    pub summary: String,
    pub contradictions: Vec<String>,
    pub price_assessment: String,
    pub warranty: String,
    pub red_flags: Vec<String>,
    pub questions_for_dealer: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// A finished review.
#[derive(Debug, Clone)]
pub struct Judgment {
    pub report: Report,
    pub markdown: String,
    pub saved_to: PathBuf,
    pub usage: Usage,
}

/// Has Claude review `finalists`, saves the report, and returns it. `on_status` receives progress
/// messages.
pub fn judge(
    config: &Config,
    criteria: &Criteria,
    finalists: &[Record],
    mut on_status: impl FnMut(String),
) -> Result<Judgment> {
    if finalists.is_empty() {
        bail!("no listings to review: the filter matches nothing");
    }
    let api_key = api_key()?;
    let settings = &config.judgment;
    let database = Database::open(&config.storage.database)?;
    let history = database.all()?;
    let mut fetcher = Fetcher::new(&config.fetch)?;
    let mut prepared = Vec::new();
    for record in finalists {
        on_status(format!(
            "Reading the listing page of {}...",
            title(&record.listing)
        ));
        let page_text = fetcher
            .get(&record.listing.url)
            .map(|html| page_text(&html))
            .map_err(|error| format!("{error:#}"));
        prepared.push(Finalist {
            comparables: scoring::comparables(
                &record.listing,
                &history,
                &criteria.market,
                settings.comparables,
            )
            .into_iter()
            .cloned()
            .collect(),
            price_history: database.price_history(&record.key())?,
            page_text,
            record: record.clone(),
        });
    }
    on_status(format!(
        "Asking Claude about {} listings (this can take a few minutes)...",
        prepared.len()
    ));
    let response = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()?
        .post(&settings.api_url)
        .header("x-api-key", api_key)
        .header("anthropic-version", API_VERSION)
        .header("anthropic-beta", FALLBACK_BETA)
        .json(&request_body(settings, &criteria.text, &prepared))
        .send()
        .context("sending the request to the Claude API")?;
    let status = response.status();
    let text = response.text()?;
    if !status.is_success() {
        bail!("the Claude API answered {status}: {text}");
    }
    let (report, usage) = parse_response(&text)?;
    let now = chrono::Local::now().naive_local();
    let markdown = render_markdown(&report, &prepared, usage, now);
    std::fs::create_dir_all(&settings.reports)
        .with_context(|| format!("creating {}", settings.reports.display()))?;
    let saved_to = settings
        .reports
        .join(format!("review-{}.md", now.format("%Y-%m-%d-%H%M%S")));
    std::fs::write(&saved_to, &markdown)
        .with_context(|| format!("writing {}", saved_to.display()))?;
    Ok(Judgment {
        report,
        markdown,
        saved_to,
        usage,
    })
}

/// The Anthropic API key from the `ANTHROPIC_API_KEY` environment variable, or from a line
/// `ANTHROPIC_API_KEY=...` in a `.env` file in the folder the program runs in.
fn api_key() -> Result<String> {
    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY")
        && !key.trim().is_empty()
    {
        return Ok(key.trim().to_string());
    }
    let from_file = std::fs::read_to_string(".env").ok().and_then(|text| {
        text.lines().find_map(|line| {
            let value = line.trim().strip_prefix("ANTHROPIC_API_KEY=")?;
            let value = value.trim().trim_matches('"').trim_matches('\'');
            (!value.is_empty()).then(|| value.to_string())
        })
    });
    from_file.context(
        "no Anthropic API key: set ANTHROPIC_API_KEY or put ANTHROPIC_API_KEY=... in a .env file \
         in the project folder",
    )
}

/// The visible text of an HTML page: everything outside scripts, styles and similar, with runs
/// of whitespace collapsed.
pub fn page_text(html: &str) -> String {
    let document = Html::parse_document(html);
    let mut words: Vec<&str> = Vec::new();
    for node in document.tree.nodes() {
        let Node::Text(text) = node.value() else {
            continue;
        };
        let hidden = node.ancestors().any(|ancestor| {
            ancestor.value().as_element().is_some_and(|element| {
                matches!(
                    element.name(),
                    "script" | "style" | "noscript" | "svg" | "template" | "head"
                )
            })
        });
        if !hidden {
            words.extend(text.split_whitespace());
        }
    }
    let mut text = words.join(" ");
    // Keep the page's <title>, which usually names the vehicle and price.
    if let Some(title) = document
        .select(&scraper::Selector::parse("title").expect("valid CSS"))
        .next()
    {
        let title: String = title
            .text()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        text = format!("{title}\n{text}");
    }
    text
}

/// The Messages API request for reviewing `finalists`.
pub fn request_body(settings: &Settings, criteria_text: &str, finalists: &[Finalist]) -> Value {
    let finalists_json: Vec<Value> = finalists.iter().map(finalist_json).collect();
    let user_text = format!(
        "Criteria file:\n```toml\n{criteria_text}\n```\n\nFinalists ({} listings, as JSON):\n{}",
        finalists.len(),
        serde_json::to_string_pretty(&finalists_json).expect("JSON values serialise")
    );
    json!({
        "model": settings.model,
        "max_tokens": settings.max_tokens,
        "system": SYSTEM_PROMPT,
        "messages": [{"role": "user", "content": user_text}],
        "output_config": {
            "effort": settings.effort,
            "format": {"type": "json_schema", "schema": report_schema()},
        },
        "fallbacks": "default",
    })
}

fn report_schema() -> Value {
    let text = json!({"type": "string"});
    let list = json!({"type": "array", "items": {"type": "string"}});
    json!({
        "type": "object",
        "properties": {
            "finalists": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "url": text,
                        "verdict": {"type": "string", "enum": ["shortlist", "maybe", "skip"]},
                        "summary": text,
                        "contradictions": list,
                        "price_assessment": text,
                        "warranty": text,
                        "red_flags": list,
                        "questions_for_dealer": list,
                    },
                    "required": ["url", "verdict", "summary", "contradictions",
                        "price_assessment", "warranty", "red_flags", "questions_for_dealer"],
                    "additionalProperties": false,
                },
            },
            "overall": text,
        },
        "required": ["finalists", "overall"],
        "additionalProperties": false,
    })
}

fn finalist_json(finalist: &Finalist) -> Value {
    let record = &finalist.record;
    let l = &record.listing;
    let decode = record.decode.as_ref().map(|d| {
        json!({
            "year": d.model_year, "make": d.make, "model": d.model, "trim": d.trim,
            "series": d.series, "drive_type": d.drive_type, "body_class": d.body_class,
            "engine": d.engine(), "fuel": d.fuel_type, "plant_country": d.plant_country,
            "error_code": d.error_code, "error_text": d.error_text,
        })
    });
    let market = record.score.market.as_ref().map(|m| {
        json!({
            "expected_price": m.expected_price,
            "based_on_vehicles": m.comparables,
            "price_vs_expected_percent": record.market_difference_percent(),
        })
    });
    let history: Vec<Value> = finalist
        .price_history
        .iter()
        .map(|(seen, price)| json!({"seen": seen.format("%Y-%m-%d %H:%M").to_string(), "price": price}))
        .collect();
    let comparables: Vec<Value> = finalist
        .comparables
        .iter()
        .map(|c| {
            json!({"year": c.year, "make": c.make, "model": c.model, "trim": c.trim, "km": c.km,
                "price": c.price, "drivetrain": c.drivetrain, "dealer": c.dealer})
        })
        .collect();
    let (page_text, page_error) = match &finalist.page_text {
        Ok(text) => (Some(text.as_str()), None),
        Err(error) => (None, Some(error.as_str())),
    };
    json!({
        "url": l.url, "dealer": l.dealer, "collected_from": record.source,
        "year": l.year, "make": l.make, "model": l.model, "trim": l.trim,
        "km": l.km, "price": l.price, "first_price": record.first_price,
        "drivetrain": l.drivetrain, "body": l.body, "condition": l.condition,
        "days_on_lot": l.days_on_lot, "vin": l.vin, "stock_number": l.stock_number,
        "first_seen": record.first_seen.format("%Y-%m-%d").to_string(),
        "last_seen": record.last_seen.format("%Y-%m-%d").to_string(),
        "km_per_year": record.score.km_per_year,
        "km_per_year_above_criteria_limit": record.score.high_km_per_year,
        "market_estimate": market,
        "autotrader_price_rating": l.price_rating,
        "autotrader_median_price": record.autotrader.as_ref().and_then(|a| a.median_price),
        "carfax_url": record.autotrader.as_ref().and_then(|a| a.carfax_url.as_deref()),
        "vin_decode": decode, "price_history": history,
        "comparable_vehicles": comparables,
        "listing_page_text": page_text, "listing_page_error": page_error,
    })
}

/// Claude's report and token usage from a Messages API response body.
pub fn parse_response(body: &str) -> Result<(Report, Usage)> {
    let response: Value = serde_json::from_str(body).context("reading the API response")?;
    match response["stop_reason"].as_str() {
        Some("refusal") => bail!(
            "Claude declined to review these listings ({}); try other finalists",
            response["stop_details"]["category"]
                .as_str()
                .unwrap_or("no reason given")
        ),
        Some("max_tokens") => bail!(
            "the review ran out of room before finishing: raise [judgment] max_tokens in \
             config.toml or review fewer finalists"
        ),
        _ => {}
    }
    let text: String = response["content"]
        .as_array()
        .context("the API response has no content")?
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    let report = serde_json::from_str(&text).context("reading Claude's report")?;
    let usage = Usage {
        input_tokens: response["usage"]["input_tokens"].as_u64().unwrap_or(0),
        output_tokens: response["usage"]["output_tokens"].as_u64().unwrap_or(0),
    };
    Ok((report, usage))
}

/// The report as Markdown, finalists in the order Claude gave them, each headed by the stored
/// listing's details when its URL matches.
pub fn render_markdown(
    report: &Report,
    finalists: &[Finalist],
    usage: Usage,
    written_at: NaiveDateTime,
) -> String {
    let mut out = format!(
        "# Review of {} listings, {}\n\n{}\n",
        report.finalists.len(),
        written_at.format("%Y-%m-%d %H:%M"),
        report.overall.trim()
    );
    for (number, verdict) in report.finalists.iter().enumerate() {
        let listing = finalists
            .iter()
            .map(|f| &f.record.listing)
            .find(|l| l.url == verdict.url);
        let heading = listing.map_or_else(|| verdict.url.clone(), heading);
        out += &format!("\n## {}. {heading}: {}\n\n", number + 1, verdict.verdict);
        if let Some(l) = listing {
            out += &format!("{}, <{}>\n\n", l.dealer, l.url);
        }
        out += &format!("{}\n\n", verdict.summary.trim());
        out += &format!("**Price:** {}\n\n", verdict.price_assessment.trim());
        out += &format!("**Warranty:** {}\n\n", verdict.warranty.trim());
        for (label, items) in [
            ("Contradictions", &verdict.contradictions),
            ("Red flags", &verdict.red_flags),
            ("Questions for the dealer", &verdict.questions_for_dealer),
        ] {
            out += &format!("**{label}:**");
            if items.is_empty() {
                out += " none found\n\n";
            } else {
                out += "\n\n";
                for item in items {
                    out += &format!("- {}\n", item.trim());
                }
                out += "\n";
            }
        }
    }
    out += &format!(
        "---\n\n{} input tokens, {} output tokens.\n",
        usage.input_tokens, usage.output_tokens
    );
    out
}

/// e.g. `2017 Infiniti QX70`.
fn title(listing: &Listing) -> String {
    let year = listing.year.map_or(String::new(), |y| format!("{y} "));
    format!("{year}{} {}", listing.make, listing.model)
}

/// e.g. `2017 Infiniti QX70, $22,900, 111,341 km`.
fn heading(listing: &Listing) -> String {
    let mut parts = vec![title(listing)];
    if let Some(price) = listing.price {
        parts.push(format!("${}", format_thousands(price)));
    }
    if let Some(km) = listing.km {
        parts.push(format!("{} km", format_thousands(km)));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::scoring::Score;

    const D2C_PAGE: &str = include_str!("../tests/fixtures/d2c/dodge-city-used-p1.html");

    fn settings() -> Settings {
        Settings {
            api_url: "https://api.example.com/v1/messages".into(),
            model: "claude-opus-5-5".into(),
            effort: "high".into(),
            max_tokens: 16_000,
            finalists: 8,
            comparables: 10,
            reports: "reports".into(),
        }
    }

    fn finalist() -> Finalist {
        let day = NaiveDate::from_ymd_opt(2026, 12, 8)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        Finalist {
            record: Record {
                listing: Listing {
                    dealer: "Dealer".into(),
                    url: "https://example.com/1".into(),
                    vin: None,
                    stock_number: None,
                    year: Some(2017),
                    make: "Infiniti".into(),
                    model: "QX70".into(),
                    trim: None,
                    km: Some(111_341),
                    price: Some(22_900),
                    drivetrain: Some("All Wheel Drive".into()),
                    body: Some("SUV".into()),
                    condition: None,
                    days_on_lot: None,
                    price_rating: None,
                },
                source: "Autotrader".into(),
                first_seen: day,
                last_seen: day,
                first_price: Some(22_900),
                decode: None,
                score: Score::default(),
                starred: false,
                autotrader: None,
            },
            comparables: Vec::new(),
            price_history: vec![(day, Some(22_900))],
            page_text: Ok("Page text".into()),
        }
    }

    fn report(url: &str) -> Report {
        Report {
            finalists: vec![Verdict {
                url: url.into(),
                verdict: "maybe".into(),
                summary: "Fair price.".into(),
                contradictions: vec![],
                price_assessment: "About average.".into(),
                warranty: "Unknown.".into(),
                red_flags: vec!["No VIN on the page.".into()],
                questions_for_dealer: vec!["Any accidents?".into()],
            }],
            overall: "Start with this one.".into(),
        }
    }

    #[test]
    fn page_text_keeps_visible_text_and_drops_scripts() {
        let text = page_text(D2C_PAGE);
        assert!(text.starts_with("Dodge City Saskatoon | Used Vehicles for sale in Saskatoon\n"));
        assert!(text.contains("Freestyle"));
        assert!(!text.contains("function("));
        assert!(!text.contains("  "));
    }

    #[test]
    fn request_asks_for_the_report_schema_with_fallback() {
        let body = request_body(&settings(), "[market]", &[finalist()]);
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["output_config"]["effort"], "high");
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
        let user = body["messages"][0]["content"].as_str().unwrap();
        assert!(user.contains("[market]"));
        assert!(user.contains("\"listing_page_text\": \"Page text\""));
        assert!(body.get("thinking").is_none());
    }

    #[test]
    fn response_text_is_read_as_the_report() {
        let reply = serde_json::to_string(&json!({
            "finalists": [{
                "url": "https://example.com/1", "verdict": "maybe", "summary": "Fair price.",
                "contradictions": [], "price_assessment": "About average.",
                "warranty": "Unknown.", "red_flags": ["No VIN on the page."],
                "questions_for_dealer": ["Any accidents?"],
            }],
            "overall": "Start with this one.",
        }))
        .unwrap();
        let body = json!({
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": reply}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 1200, "output_tokens": 300},
        });
        let (parsed, usage) = parse_response(&body.to_string()).unwrap();
        assert_eq!(parsed, report("https://example.com/1"));
        assert_eq!(usage.input_tokens, 1200);
    }

    #[test]
    fn refusal_and_truncation_are_errors() {
        let refused = json!({"content": [], "stop_reason": "refusal",
            "stop_details": {"type": "refusal", "category": "cyber"}});
        let error = parse_response(&refused.to_string())
            .unwrap_err()
            .to_string();
        assert!(error.contains("declined"), "{error}");
        let cut = json!({"content": [], "stop_reason": "max_tokens"});
        assert!(parse_response(&cut.to_string()).is_err());
    }

    #[test]
    fn markdown_heads_each_finalist_with_its_stored_details() {
        let written = NaiveDate::from_ymd_opt(2026, 12, 9)
            .unwrap()
            .and_hms_opt(14, 30, 0)
            .unwrap();
        let markdown = render_markdown(
            &report("https://example.com/1"),
            &[finalist()],
            Usage::default(),
            written,
        );
        assert!(markdown.starts_with("# Review of 1 listings, 2026-12-09 14:30"));
        assert!(markdown.contains("## 1. 2017 Infiniti QX70, $22,900, 111,341 km: maybe"));
        assert!(markdown.contains("**Contradictions:** none found"));
        assert!(markdown.contains("- No VIN on the page."));
    }
}
