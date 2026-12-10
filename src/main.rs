mod gui;

use std::path::PathBuf;

use anyhow::{Result, bail};
use chrono::NaiveDate;
use clap::{Args, Parser, Subcommand};

use autobuyer::collect::{self, Event};
use autobuyer::config::{self, Config, Dealer};
use autobuyer::criteria::{self, Criteria};
use autobuyer::db::{Database, Record};
use autobuyer::export;
use autobuyer::filter::{self, Filter, SortKey};
use autobuyer::judge;
use autobuyer::listing::{Drive, format_percent, format_price_change, format_thousands};
use autobuyer::scoring;

#[derive(Parser)]
#[command(
    version,
    about = "Collects used-car listings from Saskatoon dealerships"
)]
struct Cli {
    /// Config file to read
    #[arg(long, default_value = "config.toml", global = true)]
    config: PathBuf,
    /// Criteria file to read
    #[arg(long, default_value = "criteria.toml", global = true)]
    criteria: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the dealers in the config file
    Dealers,
    /// Collect listings now, save them, then show the current ones
    Collect(CollectArgs),
    /// Show the current listings from the database, without collecting
    List(ViewArgs),
    /// Mark vehicles as favourites, by VIN or listing URL
    Star {
        #[arg(required = true, value_name = "VIN_OR_URL")]
        vehicles: Vec<String>,
    },
    /// Remove vehicles from the favourites, by VIN or listing URL
    Unstar {
        #[arg(required = true, value_name = "VIN_OR_URL")]
        vehicles: Vec<String>,
    },
    /// Have Claude review the first listings shown (filters and sort as for list)
    Judge(JudgeArgs),
    /// Open the graphical interface
    Gui,
}

#[derive(Args)]
struct JudgeArgs {
    /// How many of the listings shown to review (default: [judgment] finalists in config.toml)
    #[arg(long, value_name = "N")]
    finalists: Option<usize>,
    #[command(flatten)]
    view: ViewArgs,
}

#[derive(Args)]
struct CollectArgs {
    /// Collect only from config dealers whose name contains this text (repeatable)
    #[arg(long, value_name = "NAME")]
    only: Vec<String>,
    #[command(flatten)]
    view: ViewArgs,
}

/// Which listings to show and how: shared by `collect` and `list`. Text options match parts of
/// words, case ignored.
#[derive(Args)]
struct ViewArgs {
    /// Words that must each appear somewhere: make, model, trim, dealer, VIN, drivetrain, body...
    #[arg(
        long,
        default_value = "",
        hide_default_value = true,
        value_name = "WORDS"
    )]
    search: String,
    #[arg(long, default_value = "", hide_default_value = true)]
    make: String,
    #[arg(long, default_value = "", hide_default_value = true)]
    model: String,
    #[arg(long, default_value = "", hide_default_value = true)]
    trim: String,
    #[arg(long, default_value = "", hide_default_value = true)]
    dealer: String,
    /// Config entry the listing was collected from, e.g. autotrader
    #[arg(long, default_value = "", hide_default_value = true)]
    source: String,
    /// Body class from the VIN decode, e.g. pickup, sport utility
    #[arg(long, default_value = "", hide_default_value = true)]
    body: String,
    /// Fuel type from the VIN decode, e.g. diesel
    #[arg(long, default_value = "", hide_default_value = true)]
    fuel: String,
    #[arg(long, value_name = "YEAR")]
    min_year: Option<u16>,
    #[arg(long, value_name = "YEAR")]
    max_year: Option<u16>,
    #[arg(long, value_name = "DOLLARS")]
    min_price: Option<u32>,
    #[arg(long, value_name = "DOLLARS")]
    max_price: Option<u32>,
    #[arg(long, value_name = "KM")]
    min_km: Option<u32>,
    #[arg(long, value_name = "KM")]
    max_km: Option<u32>,
    #[arg(long, value_name = "KM")]
    max_km_per_year: Option<u32>,
    #[arg(long, value_name = "DAYS")]
    min_days_on_lot: Option<u32>,
    /// Highest price vs the market estimate, in percent: -10 keeps listings 10% or more below
    #[arg(long, value_name = "PERCENT", allow_negative_numbers = true)]
    max_market: Option<i64>,
    /// Keep vehicles first seen on or after this date
    #[arg(long, value_name = "YYYY-MM-DD")]
    first_seen_since: Option<NaiveDate>,
    /// Keep this drivetrain (repeatable)
    #[arg(long = "drive", value_enum)]
    drives: Vec<Drive>,
    /// Keep only vehicles whose price has dropped since first seen
    #[arg(long)]
    price_dropped: bool,
    /// Keep only listings with a VIN
    #[arg(long)]
    has_vin: bool,
    /// Keep only favourites
    #[arg(long)]
    starred: bool,
    #[arg(long, value_enum, default_value_t = SortKey::Price)]
    sort: SortKey,
    /// Reverse the sort order (missing values stay last)
    #[arg(long)]
    reverse: bool,
    /// Also save the shown listings to this CSV file
    #[arg(long, value_name = "FILE")]
    csv: Option<PathBuf>,
}

impl ViewArgs {
    fn filter(&self) -> Filter {
        Filter {
            text: self.search.clone(),
            make: self.make.clone(),
            model: self.model.clone(),
            trim: self.trim.clone(),
            dealer: self.dealer.clone(),
            source: self.source.clone(),
            body: self.body.clone(),
            fuel: self.fuel.clone(),
            min_year: self.min_year,
            max_year: self.max_year,
            min_price: self.min_price,
            max_price: self.max_price,
            min_km: self.min_km,
            max_km: self.max_km,
            max_km_per_year: self.max_km_per_year,
            min_days_on_lot: self.min_days_on_lot,
            max_market_percent: self.max_market,
            first_seen_since: self.first_seen_since,
            drives: self.drives.clone(),
            price_dropped: self.price_dropped,
            has_vin: self.has_vin,
            starred: self.starred,
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = config::load(&cli.config)?;
    match cli.command {
        Command::Dealers => {
            for dealer in &config.dealers {
                println!(
                    "{} ({:?}) {}",
                    dealer.name, dealer.platform, dealer.inventory_url
                );
            }
            Ok(())
        }
        Command::Collect(args) => {
            let criteria = criteria::load(&cli.criteria)?;
            run_collect(&config, &criteria, &args.only)?;
            show(&config, &criteria, &args.view)
        }
        Command::List(view) => show(&config, &criteria::load(&cli.criteria)?, &view),
        Command::Star { vehicles } => set_starred(&config, &vehicles, true),
        Command::Unstar { vehicles } => set_starred(&config, &vehicles, false),
        Command::Judge(args) => run_judge(&config, &criteria::load(&cli.criteria)?, &args),
        Command::Gui => gui::run(config, criteria::load(&cli.criteria)?),
    }
}

fn run_collect(config: &Config, criteria: &Criteria, only: &[String]) -> Result<()> {
    let dealers = chosen_dealers(&config.dealers, only);
    if dealers.is_empty() {
        bail!("no dealer in the config matches --only {only:?}");
    }
    let run =
        collect::collect_and_save(config, &criteria.exclude, &dealers, |event| match event {
            Event::Started(dealer) => eprint!("{} ... ", dealer.name),
            Event::Finished(outcome) => match &outcome.result {
                Ok(count) => eprintln!("{count} vehicles"),
                Err(error) => eprintln!("failed: {error}"),
            },
            Event::ReadingDetails(count) => eprint!("reading {count} vehicle pages ... "),
            Event::DecodingVins(count) => eprintln!("Decoding {count} new VINs ..."),
        })?;
    eprintln!("{}", run.summary());
    Ok(())
}

fn show(config: &Config, criteria: &Criteria, view: &ViewArgs) -> Result<()> {
    let records = scoring::load_scored(config, criteria)?;
    let shown = filter::select(&records, &view.filter(), view.sort, view.reverse);
    print_table(&shown);
    eprintln!(
        "{} of {} current listings shown",
        shown.len(),
        records.len()
    );
    if let Some(path) = &view.csv {
        export::save_csv(&shown, path)?;
        eprintln!("saved {}", path.display());
    }
    Ok(())
}

fn run_judge(config: &Config, criteria: &Criteria, args: &JudgeArgs) -> Result<()> {
    let records = scoring::load_scored(config, criteria)?;
    let view = &args.view;
    let shown = filter::select(&records, &view.filter(), view.sort, view.reverse);
    let count = args.finalists.unwrap_or(config.judgment.finalists);
    let finalists: Vec<Record> = shown.into_iter().take(count).collect();
    let judgment = judge::judge(config, criteria, &finalists, |text| eprintln!("{text}"))?;
    println!("{}", judgment.markdown);
    eprintln!(
        "saved {} ({} input, {} output tokens)",
        judgment.saved_to.display(),
        judgment.usage.input_tokens,
        judgment.usage.output_tokens
    );
    Ok(())
}

fn set_starred(config: &Config, vehicles: &[String], starred: bool) -> Result<()> {
    let database = Database::open(&config.storage.database)?;
    for vehicle in vehicles {
        match database.find_key(vehicle)? {
            Some(key) => {
                database.set_starred(&key, starred)?;
                eprintln!("{} {key}", if starred { "starred" } else { "unstarred" });
            }
            None => eprintln!("no stored vehicle has the VIN or URL {vehicle}"),
        }
    }
    Ok(())
}

/// The config's dealers whose names contain any of `only` (case ignored); all if `only` is empty.
fn chosen_dealers(dealers: &[Dealer], only: &[String]) -> Vec<Dealer> {
    dealers
        .iter()
        .filter(|dealer| {
            let name = dealer.name.to_lowercase();
            only.is_empty()
                || only
                    .iter()
                    .any(|wanted| name.contains(&wanted.to_lowercase()))
        })
        .cloned()
        .collect()
}

/// One row per record. `*` marks favourites; Km/yr ends in `!` when above the criteria's
/// `high_km_per_year`; Market is the price compared with the market estimate; Rating is
/// Autotrader's price rating.
fn print_table(records: &[Record]) {
    println!(
        "  {:<4}  {:<13} {:<20} {:>9} {:>9} {:>8} {:>7} {:>6} {:<6} {:<5} {:<10} {:<28} URL",
        "Year",
        "Make",
        "Model",
        "Km",
        "Price",
        "Change",
        "Km/yr",
        "Market",
        "Rating",
        "Drive",
        "First seen",
        "Dealer"
    );
    for record in records {
        let l = &record.listing;
        println!(
            "{} {:<4}  {:<13} {:<20} {:>9} {:>9} {:>8} {:>7} {:>6} {:<6} {:<5} {:<10} {:<28} {}",
            if record.starred { '*' } else { ' ' },
            l.year.map_or("?".into(), |year| year.to_string()),
            truncate(&l.make, 13),
            truncate(&l.model, 20),
            l.km.map_or("?".into(), format_thousands),
            l.price
                .map_or("?".into(), |p| format!("${}", format_thousands(p))),
            format_price_change(record.price_change()),
            record.score.km_per_year_text(),
            format_percent(record.market_difference_percent()),
            // First word only, e.g. "Above" for "Above average", to keep the column narrow.
            l.price_rating
                .as_deref()
                .and_then(|rating| rating.split_whitespace().next())
                .unwrap_or(""),
            record.drive().map_or("?", Drive::label),
            record.first_seen.date(),
            truncate(&l.dealer, 28),
            l.url,
        );
    }
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        text.to_string()
    } else {
        let mut cut: String = text.chars().take(width - 1).collect();
        cut.push('~');
        cut
    }
}
