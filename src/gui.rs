//! The graphical interface: the same collect, list, filter, sort and export steps as the CLI, in
//! a window. On opening it shows the current listings from the database.
//!
//! egui redraws the whole window every frame from the app's state, so `ui` reads like a
//! description of the screen. Collecting runs on a separate thread so the window stays
//! responsive; that thread sends progress back over a channel.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui;
use egui_extras::{Column, TableBuilder};

use autobuyer::collect::{self, DealerOutcome, Event, Run};
use autobuyer::config::{Config, Dealer};
use autobuyer::db::{Database, Record};
use autobuyer::export;
use autobuyer::filter::{self, Filter, SortKey};
use autobuyer::listing::{Drive, format_price_change, format_thousands, parse_number};
use autobuyer::vpic::VinDecode;

pub fn run(config: Config) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "autobuyer",
        options,
        Box::new(|_| Ok(Box::new(App::new(config)))),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

/// Messages from the collecting thread to the window.
enum Message {
    Status(String),
    Done(Result<Run, String>),
}

struct App {
    config: Config,
    /// Whether each dealer in `config.dealers` is ticked, by position.
    selected: Vec<bool>,
    inputs: FilterInputs,
    sort: SortKey,
    /// Current listings from the database.
    records: Vec<Record>,
    /// How each dealer went in the last collection.
    outcomes: Vec<DealerOutcome>,
    status: String,
    /// Present while a collection is running.
    running: Option<Receiver<Message>>,
    csv_path: String,
}

/// The filter as typed into the window. Number fields stay text until read, so a half-typed
/// value is simply ignored.
#[derive(Default)]
struct FilterInputs {
    make: String,
    model: String,
    dealer: String,
    min_year: String,
    max_price: String,
    max_km: String,
    /// Ticked drivetrains, in the order of `Drive::ALL`.
    drives: [bool; 4],
}

impl FilterInputs {
    fn to_filter(&self) -> Filter {
        Filter {
            make: self.make.clone(),
            model: self.model.clone(),
            dealer: self.dealer.clone(),
            min_year: parse_number(&self.min_year).and_then(|year| year.try_into().ok()),
            max_price: parse_number(&self.max_price),
            max_km: parse_number(&self.max_km),
            drives: Drive::ALL
                .into_iter()
                .zip(self.drives)
                .filter(|(_, ticked)| *ticked)
                .map(|(drive, _)| drive)
                .collect(),
        }
    }
}

impl App {
    fn new(config: Config) -> Self {
        let mut app = Self {
            selected: vec![true; config.dealers.len()],
            config,
            inputs: FilterInputs::default(),
            sort: SortKey::default(),
            records: Vec::new(),
            outcomes: Vec::new(),
            status: String::new(),
            running: None,
            csv_path: "listings.csv".into(),
        };
        app.status = match app.load_records() {
            Ok(()) => "Showing listings from the database. Press Collect to update them.".into(),
            Err(error) => format!("Could not read the database: {error:#}"),
        };
        app
    }

    fn load_records(&mut self) -> anyhow::Result<()> {
        self.records = Database::open(&self.config.storage.database)?.current()?;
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
        // `move` gives the thread its own copies of everything it uses; the window keeps the
        // receiving end of the channel.
        thread::spawn(move || {
            let result = collect::collect_and_save(&config, &dealers, |event| {
                let text = match event {
                    Event::Started(dealer) => format!("Collecting from {}...", dealer.name),
                    Event::Finished(outcome) => describe(outcome),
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

    fn receive_messages(&mut self) {
        let Some(receiver) = &self.running else {
            return;
        };
        let mut finished = false;
        while let Ok(message) = receiver.try_recv() {
            match message {
                Message::Status(text) => self.status = text,
                Message::Done(Ok(run)) => {
                    self.status = run.summary();
                    self.outcomes = run.outcomes;
                    finished = true;
                }
                Message::Done(Err(error)) => {
                    self.status = format!("Collecting failed: {error}");
                    finished = true;
                }
            }
        }
        if finished {
            self.running = None;
            if let Err(error) = self.load_records() {
                self.status = format!("Could not read the database: {error:#}");
            }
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
        egui::Grid::new("filter").num_columns(2).show(ui, |ui| {
            let inputs = &mut self.inputs;
            for (label, value) in [
                ("Make", &mut inputs.make),
                ("Model", &mut inputs.model),
                ("Dealer", &mut inputs.dealer),
                ("Min year", &mut inputs.min_year),
                ("Max price", &mut inputs.max_price),
                ("Max km", &mut inputs.max_km),
            ] {
                ui.label(label);
                ui.text_edit_singleline(value);
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Drive");
            for (drive, ticked) in Drive::ALL.iter().zip(self.inputs.drives.iter_mut()) {
                ui.checkbox(ticked, drive.label());
            }
        });
        egui::ComboBox::from_label("Sort")
            .selected_text(self.sort.label())
            .show_ui(ui, |ui| {
                for key in SortKey::ALL {
                    ui.selectable_value(&mut self.sort, key, key.label());
                }
            });
        if ui.button("Clear filter").clicked() {
            self.inputs = FilterInputs::default();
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

    fn results(&self, ui: &mut egui::Ui, shown: &[Record]) {
        ui.label(format!(
            "{} of {} current listings",
            shown.len(),
            self.records.len()
        ));
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .columns(Column::auto(), 3)
            .column(Column::initial(180.0).clip(true))
            .columns(Column::auto(), 7)
            .column(Column::initial(200.0).clip(true))
            .column(Column::auto())
            .column(Column::remainder())
            .header(20.0, |mut header| {
                let titles = [
                    "Year",
                    "Make",
                    "Model",
                    "Trim",
                    "Km",
                    "Price",
                    "Change",
                    "Drive",
                    "Engine",
                    "Days",
                    "First seen",
                    "Dealer",
                    "VIN",
                    "Listing",
                ];
                for title in titles {
                    header.col(|ui| {
                        ui.strong(title);
                    });
                }
            })
            .body(|body| {
                body.rows(18.0, shown.len(), |mut row| {
                    let record = &shown[row.index()];
                    let l = &record.listing;
                    let cells = [
                        l.year.map_or(String::new(), |year| year.to_string()),
                        l.make.clone(),
                        l.model.clone(),
                        l.trim.clone().unwrap_or_default(),
                        l.km.map_or(String::new(), format_thousands),
                        l.price
                            .map_or(String::new(), |p| format!("${}", format_thousands(p))),
                        format_price_change(record.price_change()),
                        record.drive().map_or("", Drive::label).to_string(),
                        record
                            .decode
                            .as_ref()
                            .and_then(VinDecode::engine)
                            .unwrap_or_default(),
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
                        ui.hyperlink_to("open", &l.url);
                    });
                });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.receive_messages();
        let shown = filter::select(&self.records, &self.inputs.to_filter(), self.sort);
        egui::Panel::left("controls")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.controls(ui, &shown));
            });
        egui::CentralPanel::default().show(ui, |ui| self.results(ui, &shown));
    }
}

fn describe(outcome: &DealerOutcome) -> String {
    match &outcome.result {
        Ok(count) => format!("{}: {count} vehicles", outcome.dealer),
        Err(error) => format!("{}: failed: {error}", outcome.dealer),
    }
}
