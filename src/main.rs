mod gui;

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand};

use autobuyer::collect::{self, Event};
use autobuyer::config::{self, Config, Dealer};
use autobuyer::db::{Database, Record};
use autobuyer::export;
use autobuyer::filter::{self, Filter, SortKey};
use autobuyer::listing::{Drive, format_price_change, format_thousands};

#[derive(Parser)]
#[command(
    version,
    about = "Collects used-car listings from Saskatoon dealerships"
)]
struct Cli {
    /// Config file to read
    #[arg(long, default_value = "config.toml", global = true)]
    config: PathBuf,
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
    /// Open the graphical interface
    Gui,
}

#[derive(Args)]
struct CollectArgs {
    /// Collect only from config dealers whose name contains this text (repeatable)
    #[arg(long, value_name = "NAME")]
    only: Vec<String>,
    #[command(flatten)]
    view: ViewArgs,
}

/// Which listings to show and how: shared by `collect` and `list`.
#[derive(Args)]
struct ViewArgs {
    /// Keep makes containing this text
    #[arg(long)]
    make: Option<String>,
    /// Keep models containing this text
    #[arg(long)]
    model: Option<String>,
    /// Keep dealer names containing this text
    #[arg(long)]
    dealer: Option<String>,
    #[arg(long, value_name = "YEAR")]
    min_year: Option<u16>,
    #[arg(long, value_name = "DOLLARS")]
    max_price: Option<u32>,
    #[arg(long, value_name = "KM")]
    max_km: Option<u32>,
    /// Keep this drivetrain (repeatable)
    #[arg(long = "drive", value_enum)]
    drives: Vec<Drive>,
    #[arg(long, value_enum, default_value_t = SortKey::Price)]
    sort: SortKey,
    /// Also save the shown listings to this CSV file
    #[arg(long, value_name = "FILE")]
    csv: Option<PathBuf>,
}

impl ViewArgs {
    fn filter(&self) -> Filter {
        Filter {
            make: self.make.clone().unwrap_or_default(),
            model: self.model.clone().unwrap_or_default(),
            dealer: self.dealer.clone().unwrap_or_default(),
            min_year: self.min_year,
            max_price: self.max_price,
            max_km: self.max_km,
            drives: self.drives.clone(),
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
            run_collect(&config, &args.only)?;
            show(&config, &args.view)
        }
        Command::List(view) => show(&config, &view),
        Command::Gui => gui::run(config),
    }
}

fn run_collect(config: &Config, only: &[String]) -> Result<()> {
    let dealers = chosen_dealers(&config.dealers, only);
    if dealers.is_empty() {
        bail!("no dealer in the config matches --only {only:?}");
    }
    let run = collect::collect_and_save(config, &dealers, |event| match event {
        Event::Started(dealer) => eprint!("{} ... ", dealer.name),
        Event::Finished(outcome) => match &outcome.result {
            Ok(count) => eprintln!("{count} vehicles"),
            Err(error) => eprintln!("failed: {error}"),
        },
        Event::DecodingVins(count) => eprintln!("Decoding {count} new VINs ..."),
    })?;
    eprintln!("{}", run.summary());
    Ok(())
}

fn show(config: &Config, view: &ViewArgs) -> Result<()> {
    let database = Database::open(&config.storage.database)?;
    let records = database.current()?;
    let shown = filter::select(&records, &view.filter(), view.sort);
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

fn print_table(records: &[Record]) {
    println!(
        "{:<4}  {:<13} {:<20} {:>9} {:>9} {:>8} {:<5} {:<10} {:<28} URL",
        "Year", "Make", "Model", "Km", "Price", "Change", "Drive", "First seen", "Dealer"
    );
    for record in records {
        let l = &record.listing;
        println!(
            "{:<4}  {:<13} {:<20} {:>9} {:>9} {:>8} {:<5} {:<10} {:<28} {}",
            l.year.map_or("?".into(), |year| year.to_string()),
            truncate(&l.make, 13),
            truncate(&l.model, 20),
            l.km.map_or("?".into(), format_thousands),
            l.price
                .map_or("?".into(), |p| format!("${}", format_thousands(p))),
            format_price_change(record.price_change()),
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
