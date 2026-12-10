//! The graphical interface: the same collect, list, filter, sort and export steps as the CLI, in
//! a window. On opening it shows the current listings from the database.
//!
//! Clicking a column title sorts by it; clicking it again reverses the order. The star button on
//! each row marks a favourite in the database.
//!
//! egui redraws the whole window every frame from the app's state, so `ui` reads like a
//! description of the screen. Collecting runs on a separate thread so the window stays
//! responsive; that thread sends progress back over a channel.

use std::path::Path;

use std::sync::mpsc::{self, Receiver};
use std::thread;

use chrono::NaiveDate;
use eframe::egui;
use egui_extras::{Column, TableBuilder};
use url::Url;

use autobuyer::collect::{self, DealerOutcome, Event, Run};
use autobuyer::config::{Config, Dealer};
use autobuyer::criteria::Criteria;
use autobuyer::db::{Database, Record};
use autobuyer::export;
use autobuyer::filter::{self, Filter, SortKey};
use autobuyer::judge::{self, Judgment};
use autobuyer::listing::{
    Drive, format_percent, format_price_change, format_thousands, parse_number,
};
use autobuyer::scoring;
use autobuyer::vpic::VinDecode;

pub fn run(config: Config, criteria: Criteria) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "autobuyer",
        options,
        Box::new(|_| Ok(Box::new(App::new(config, criteria)))),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

/// Messages from the collecting thread to the window.
/// Messages from the background thread (collecting or a Claude review) to the window.
enum Message {
    Status(String),
    Done(Result<Run, String>),
    Reviewed(Result<Judgment, String>),
}

struct App {
    config: Config,
    criteria: Criteria,
    /// Whether each dealer in `config.dealers` is ticked, by position.
    selected: Vec<bool>,
    inputs: FilterInputs,
    sort: SortKey,
    reverse: bool,
    /// Current listings from the database.
    records: Vec<Record>,
    /// How each dealer went in the last collection.
    outcomes: Vec<DealerOutcome>,
    status: String,
    /// Present while a collection or a review is running.
    running: Option<Receiver<Message>>,
    /// How many of the listings shown Claude reviews.
    finalists: usize,
    /// The last review's Markdown, shown in its own window while open.
    review: Option<String>,
    csv_path: String,
}

/// The filter as typed into the window. Number and date fields stay text until read, so a
/// half-typed value is simply ignored.
#[derive(Default)]
struct FilterInputs {
    text: String,
    make: String,
    model: String,
    trim: String,
    dealer: String,
    source: String,
    body: String,
    fuel: String,
    min_year: String,
    max_year: String,
    min_price: String,
    max_price: String,
    min_km: String,
    max_km: String,
    max_km_per_year: String,
    min_days_on_lot: String,
    max_market: String,
    first_seen_since: String,
    /// Ticked drivetrains, in the order of `Drive::ALL`.
    drives: [bool; 4],
    price_dropped: bool,
    has_vin: bool,
    starred: bool,
}

impl FilterInputs {
    fn to_filter(&self) -> Filter {
        Filter {
            text: self.text.clone(),
            make: self.make.clone(),
            model: self.model.clone(),
            trim: self.trim.clone(),
            dealer: self.dealer.clone(),
            source: self.source.clone(),
            body: self.body.clone(),
            fuel: self.fuel.clone(),
            min_year: parse_number(&self.min_year).and_then(|year| year.try_into().ok()),
            max_year: parse_number(&self.max_year).and_then(|year| year.try_into().ok()),
            min_price: parse_number(&self.min_price),
            max_price: parse_number(&self.max_price),
            min_km: parse_number(&self.min_km),
            max_km: parse_number(&self.max_km),
            max_km_per_year: parse_number(&self.max_km_per_year),
            min_days_on_lot: parse_number(&self.min_days_on_lot),
            // Typed with its sign, e.g. -10, so not read with `parse_number`.
            max_market_percent: self.max_market.trim().trim_end_matches('%').parse().ok(),
            first_seen_since: NaiveDate::parse_from_str(self.first_seen_since.trim(), "%Y-%m-%d")
                .ok(),
            drives: Drive::ALL
                .into_iter()
                .zip(self.drives)
                .filter(|(_, ticked)| *ticked)
                .map(|(drive, _)| drive)
                .collect(),
            price_dropped: self.price_dropped,
            has_vin: self.has_vin,
            starred: self.starred,
        }
    }
}

impl App {
    fn new(config: Config, criteria: Criteria) -> Self {
        let finalists = config.judgment.finalists;
        let mut app = Self {
            selected: vec![true; config.dealers.len()],
            config,
            criteria,
            inputs: FilterInputs::default(),
            sort: SortKey::default(),
            reverse: false,
            records: Vec::new(),
            outcomes: Vec::new(),
            status: String::new(),
            running: None,
            finalists: 0,
            review: None,
            csv_path: "listings.csv".into(),
        };
        app.finalists = finalists;
        app.status = match app.load_records() {
            Ok(()) => "Showing listings from the database. Press Collect to update them.".into(),
            Err(error) => format!("Could not read the database: {error:#}"),
        };
        app
    }

    fn load_records(&mut self) -> anyhow::Result<()> {
        self.records = scoring::load_scored(&self.config, &self.criteria)?;
        Ok(())
    }

    fn start_collecting(&mut self, ctx: egui::Context) {
        let dealers: Vec<Dealer> = self
            .config
            .dealers
            .iter()
            .zip(&self.selected)
            .filter(|(_, ticked)| **ticked)
            .map(|(dealer, _)| dealer.clone())
            .collect();
        if dealers.is_empty() {
            self.status = "Tick at least one dealer.".into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let config = self.config.clone();
        let exclude = self.criteria.exclude.clone();
        // `move` gives the thread its own copies of everything it uses; the window keeps the
        // receiving end of the channel.
        thread::spawn(move || {
            let result = collect::collect_and_save(&config, &exclude, &dealers, |event| {
                let text = match event {
                    Event::Started(dealer) => format!("Collecting from {}...", dealer.name),
                    Event::Finished(outcome) => describe(outcome),
                    Event::ReadingDetails(count) => {
                        format!("Reading {count} Autotrader vehicle pages (under a second each)...")
                    }
                    Event::DecodingVins(count) => format!("Decoding {count} new VINs..."),
                };
                let _ = sender.send(Message::Status(text));
                ctx.request_repaint();
            });
            let _ = sender.send(Message::Done(result.map_err(|error| format!("{error:#}"))));
            ctx.request_repaint();
        });
        self.running = Some(receiver);
        self.outcomes.clear();
    }

    fn start_review(&mut self, ctx: egui::Context, finalists: Vec<Record>) {
        let (sender, receiver) = mpsc::channel();
        let (config, criteria) = (self.config.clone(), self.criteria.clone());
        thread::spawn(move || {
            let result = judge::judge(&config, &criteria, &finalists, |text| {
                let _ = sender.send(Message::Status(text));
                ctx.request_repaint();
            });
            let _ = sender.send(Message::Reviewed(
                result.map_err(|error| format!("{error:#}")),
            ));
            ctx.request_repaint();
        });
        self.running = Some(receiver);
    }

    fn receive_messages(&mut self) {
        let Some(receiver) = &self.running else {
            return;
        };
        let (mut finished, mut collected) = (false, false);
        while let Ok(message) = receiver.try_recv() {
            match message {
                Message::Status(text) => self.status = text,
                Message::Done(Ok(run)) => {
                    self.status = run.summary();
                    self.outcomes = run.outcomes;
                    (finished, collected) = (true, true);
                }
                Message::Done(Err(error)) => {
                    self.status = format!("Collecting failed: {error}");
                    finished = true;
                }
                Message::Reviewed(Ok(judgment)) => {
                    self.status = format!(
                        "Review saved to {} ({} input, {} output tokens).",
                        judgment.saved_to.display(),
                        judgment.usage.input_tokens,
                        judgment.usage.output_tokens
                    );
                    self.review = Some(judgment.markdown);
                    finished = true;
                }
                Message::Reviewed(Err(error)) => {
                    self.status = format!("Review failed: {error}");
                    finished = true;
                }
            }
        }
        if finished {
            self.running = None;
        }
        if collected && let Err(error) = self.load_records() {
            self.status = format!("Could not read the database: {error:#}");
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, shown: &[Record]) {
        ui.heading("Dealers");
        ui.horizontal(|ui| {
            if ui.button("All").clicked() {
                self.selected.fill(true);
            }
            if ui.button("None").clicked() {
                self.selected.fill(false);
            }
        });
        for (dealer, ticked) in self.config.dealers.iter().zip(self.selected.iter_mut()) {
            ui.checkbox(ticked, &dealer.name);
        }
        let collect_button = egui::Button::new("Collect");
        if ui
            .add_enabled(self.running.is_none(), collect_button)
            .clicked()
        {
            self.start_collecting(ui.ctx().clone());
        }
        ui.label(&self.status);
        for outcome in &self.outcomes {
            ui.small(describe(outcome));
        }

        ui.separator();
        ui.heading("Filter");
        let inputs = &mut self.inputs;
        egui::Grid::new("filter text")
            .num_columns(2)
            .show(ui, |ui| {
                for (label, value) in [
                    ("Search", &mut inputs.text),
                    ("Make", &mut inputs.make),
                    ("Model", &mut inputs.model),
                    ("Trim", &mut inputs.trim),
                    ("Dealer", &mut inputs.dealer),
                    ("Source", &mut inputs.source),
                    ("Body", &mut inputs.body),
                    ("Fuel", &mut inputs.fuel),
                ] {
                    ui.label(label);
                    ui.text_edit_singleline(value);
                    ui.end_row();
                }
            });
        egui::Grid::new("filter ranges")
            .num_columns(3)
            .show(ui, |ui| {
                for (label, min, max) in [
                    ("Year", &mut inputs.min_year, &mut inputs.max_year),
                    ("Price", &mut inputs.min_price, &mut inputs.max_price),
                    ("Km", &mut inputs.min_km, &mut inputs.max_km),
                ] {
                    ui.label(label);
                    ui.add(
                        egui::TextEdit::singleline(min)
                            .hint_text("min")
                            .desired_width(80.0),
                    );
                    ui.add(
                        egui::TextEdit::singleline(max)
                            .hint_text("max")
                            .desired_width(80.0),
                    );
                    ui.end_row();
                }
                for (label, value, hint) in [
                    ("Km/year", &mut inputs.max_km_per_year, "max"),
                    ("Days on lot", &mut inputs.min_days_on_lot, "min"),
                    ("Vs market %", &mut inputs.max_market, "max, e.g. -10"),
                    (
                        "First seen",
                        &mut inputs.first_seen_since,
                        "since YYYY-MM-DD",
                    ),
                ] {
                    ui.label(label);
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .hint_text(hint)
                            .desired_width(166.0),
                    );
                    ui.end_row();
                }
            });
        ui.horizontal(|ui| {
            ui.label("Drive");
            for (drive, ticked) in Drive::ALL.iter().zip(inputs.drives.iter_mut()) {
                ui.checkbox(ticked, drive.label());
            }
        });
        ui.checkbox(&mut inputs.price_dropped, "Price dropped");
        ui.checkbox(&mut inputs.has_vin, "Has VIN");
        ui.checkbox(&mut inputs.starred, "Starred only");
        if ui.button("Clear filter").clicked() {
            self.inputs = FilterInputs::default();
        }

        ui.separator();
        ui.heading("Sort");
        egui::ComboBox::from_id_salt("sort")
            .selected_text(self.sort.label())
            .show_ui(ui, |ui| {
                for key in SortKey::ALL {
                    ui.selectable_value(&mut self.sort, key, key.label());
                }
            });
        ui.checkbox(&mut self.reverse, "Reverse");

        ui.separator();
        ui.heading("Claude review");
        ui.horizontal(|ui| {
            ui.label("Review the first");
            ui.add(egui::DragValue::new(&mut self.finalists).range(1..=20));
            ui.label("listings shown");
        });
        if ui
            .add_enabled(self.running.is_none(), egui::Button::new("Ask Claude"))
            .clicked()
        {
            let finalists: Vec<Record> = shown.iter().take(self.finalists).cloned().collect();
            self.start_review(ui.ctx().clone(), finalists);
        }

        ui.separator();
        ui.heading("Export");
        ui.horizontal(|ui| {
            ui.label("CSV file");
            ui.text_edit_singleline(&mut self.csv_path);
        });
        if ui.button("Save shown listings").clicked() {
            self.status = match export::save_csv(shown, Path::new(&self.csv_path)) {
                Ok(()) => format!("Saved {} listings to {}.", shown.len(), self.csv_path),
                Err(error) => format!("Saving failed: {error:#}"),
            };
        }
    }

    fn results(&mut self, ui: &mut egui::Ui, shown: &[Record]) {
        ui.label(format!(
            "{} of {} current listings",
            shown.len(),
            self.records.len()
        ));
        // (title, sort key it selects when clicked)
        let columns: [(&str, Option<SortKey>); 20] = [
            ("Star", None),
            ("Year", Some(SortKey::Year)),
            ("Make", Some(SortKey::Make)),
            ("Model", Some(SortKey::Make)),
            ("Trim", None),
            ("Km", Some(SortKey::Km)),
            ("Price", Some(SortKey::Price)),
            ("Change", Some(SortKey::PriceDrop)),
            ("Km/yr", Some(SortKey::KmPerYear)),
            ("Market", Some(SortKey::Market)),
            ("Rating", None),
            ("Drive", None),
            ("Engine", None),
            ("Body", None),
            ("Days", Some(SortKey::DaysOnLot)),
            ("First seen", Some(SortKey::FirstSeen)),
            ("Dealer", Some(SortKey::Dealer)),
            ("VIN", None),
            ("Link", None),
            ("Carfax", None),
        ];
        let mut clicked_sort = None;
        let mut star_changes: Vec<(String, bool)> = Vec::new();
        // Long text is cut off rather than wrapped, so every row stays one line high; a window too
        // narrow for all columns scrolls sideways.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        egui::ScrollArea::horizontal().show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .columns(Column::auto(), 4)
                .column(Column::initial(180.0).clip(true))
                .columns(Column::auto(), 8)
                .column(Column::initial(120.0).clip(true))
                .columns(Column::auto(), 2)
                .column(Column::initial(200.0).clip(true))
                .columns(Column::auto(), 3)
                .header(20.0, |mut header| {
                    for (title, key) in columns {
                        header.col(|ui| match key {
                            Some(key) => {
                                let arrow = match (key == self.sort, self.reverse) {
                                    (false, _) => "",
                                    (true, false) => " ^",
                                    (true, true) => " v",
                                };
                                let text = egui::RichText::new(format!("{title}{arrow}")).strong();
                                if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                    clicked_sort = Some(key);
                                }
                            }
                            None => {
                                ui.strong(title);
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(18.0, shown.len(), |mut row| {
                        let record = &shown[row.index()];
                        let l = &record.listing;
                        row.col(|ui| {
                            let star = if record.starred {
                                "\u{2605}"
                            } else {
                                "\u{2606}"
                            };
                            if ui.add(egui::Button::new(star).frame(false)).clicked() {
                                star_changes.push((record.key(), !record.starred));
                            }
                        });
                        let decoded = |field: fn(&VinDecode) -> Option<String>| {
                            record.decode.as_ref().and_then(field).unwrap_or_default()
                        };
                        let cells = [
                            l.year.map_or(String::new(), |year| year.to_string()),
                            l.make.clone(),
                            l.model.clone(),
                            l.trim.clone().unwrap_or_default(),
                            l.km.map_or(String::new(), format_thousands),
                            l.price
                                .map_or(String::new(), |p| format!("${}", format_thousands(p))),
                            format_price_change(record.price_change()),
                            record.score.km_per_year_text(),
                            format_percent(record.market_difference_percent()),
                            l.price_rating.clone().unwrap_or_default(),
                            record.drive().map_or("", Drive::label).to_string(),
                            decoded(VinDecode::engine),
                            l.body
                                .clone()
                                .unwrap_or_else(|| decoded(|d| d.body_class.clone())),
                            l.days_on_lot.map_or(String::new(), |days| days.to_string()),
                            record.first_seen.date().to_string(),
                            l.dealer.clone(),
                            l.vin.clone().unwrap_or_default(),
                        ];
                        for text in cells {
                            row.col(|ui| {
                                ui.label(text);
                            });
                        }
                        row.col(|ui| {
                            ui.hyperlink_to(site_name(&l.url), &l.url);
                        });
                        row.col(|ui| {
                            let carfax = record
                                .autotrader
                                .as_ref()
                                .and_then(|a| a.carfax_url.as_ref());
                            if let Some(url) = carfax {
                                ui.hyperlink_to("Carfax", url);
                            }
                        });
                    });
                });
        });
        if let Some(key) = clicked_sort {
            self.reverse = key == self.sort && !self.reverse;
            self.sort = key;
        }
        if !star_changes.is_empty() {
            self.apply_stars(&star_changes);
        }
    }

    fn apply_stars(&mut self, changes: &[(String, bool)]) {
        let result = Database::open(&self.config.storage.database).and_then(|database| {
            for (key, starred) in changes {
                database.set_starred(key, *starred)?;
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                for record in &mut self.records {
                    if let Some((_, starred)) = changes.iter().find(|(key, _)| *key == record.key())
                    {
                        record.starred = *starred;
                    }
                }
            }
            Err(error) => self.status = format!("Could not save the star: {error:#}"),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.receive_messages();
        let shown = filter::select(
            &self.records,
            &self.inputs.to_filter(),
            self.sort,
            self.reverse,
        );
        egui::Panel::left("controls")
            .resizable(true)
            .default_size(320.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.controls(ui, &shown));
            });
        egui::CentralPanel::default().show(ui, |ui| self.results(ui, &shown));
        if let Some(markdown) = &self.review {
            let mut open = true;
            egui::Window::new("Claude's review")
                .open(&mut open)
                .default_size([700.0, 600.0])
                .vscroll(true)
                .show(ui.ctx(), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.label(markdown);
                });
            if !open {
                self.review = None;
            }
        }
    }
}

fn describe(outcome: &DealerOutcome) -> String {
    match &outcome.result {
        Ok(count) => format!("{}: {count} vehicles", outcome.dealer),
        Err(error) => format!("{}: failed: {error}", outcome.dealer),
    }
}

/// The site a listing URL points to, e.g. `dodgecityauto.com` or `autotrader.ca`.
fn site_name(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_string())
        })
        .unwrap_or_else(|| "open".into())
}
