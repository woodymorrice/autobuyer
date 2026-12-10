/// One vehicle for sale, in the same shape whichever source it came from.
///
/// Fields a source does not provide are `None`. Text fields hold what the source wrote, unchanged;
/// [`Drive::from_text`] normalises drivetrain wording when it is needed.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub dealer: String,
    pub url: String,
    pub vin: Option<String>,
    pub stock_number: Option<String>,
    pub year: Option<u16>,
    pub make: String,
    pub model: String,
    /// Trim as the source wrote it. Some dealers put a marketing headline here.
    pub trim: Option<String>,
    pub km: Option<u32>,
    /// Asking price in dollars. `None` when the dealer shows no price ("Call for pricing").
    pub price: Option<u32>,
    pub drivetrain: Option<String>,
    /// Body type as the source names it, e.g. `SUV`, `Trucks`, `Pick-up Truck`.
    pub body: Option<String>,
    /// The source's own condition label, e.g. `USED`, or `NEW` for demo units.
    pub condition: Option<String>,
    pub days_on_lot: Option<u32>,
    /// Autotrader's price rating, e.g. `Great`; only listings read from Autotrader have one.
    pub price_rating: Option<String>,
}

impl Listing {
    pub fn drive(&self) -> Option<Drive> {
        self.drivetrain.as_deref().and_then(Drive::from_text)
    }
}

/// Drivetrain, normalised from the different ways sources write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Drive {
    Awd,
    #[value(name = "4wd")]
    FourWd,
    Fwd,
    Rwd,
}

impl Drive {
    pub const ALL: [Drive; 4] = [Drive::Awd, Drive::FourWd, Drive::Fwd, Drive::Rwd];

    /// Recognises the wordings seen so far, e.g. `All-wheel drive`, `All Wheel Drive`, `AWD`,
    /// `4x4`, `Four-wheel drive`, and vPIC's four standard values such as `AWD/All-Wheel Drive`.
    /// Anything else is `None`, including vPIC's `4x2` and `2WD/4WD`, which do not say which
    /// wheels drive.
    pub fn from_text(text: &str) -> Option<Drive> {
        let text = text.trim().to_ascii_lowercase().replace('-', " ");
        match text.as_str() {
            "awd" | "all wheel drive" | "awd/all wheel drive" => Some(Drive::Awd),
            "4wd" | "4x4" | "four wheel drive" | "4wd/4 wheel drive/4x4" => Some(Drive::FourWd),
            "fwd" | "front wheel drive" | "fwd/front wheel drive" => Some(Drive::Fwd),
            "rwd" | "rear wheel drive" | "rwd/rear wheel drive" => Some(Drive::Rwd),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Drive::Awd => "AWD",
            Drive::FourWd => "4WD",
            Drive::Fwd => "FWD",
            Drive::Rwd => "RWD",
        }
    }
}

/// Reads a number written with separators and units, e.g. `"233,377 KM"` or `"$6,998"`.
pub fn parse_number(text: &str) -> Option<u32> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Formats a whole number with comma separators, e.g. `233377` as `233,377`.
pub fn format_thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A price change as `-$1,000` or `+$500`; blank when unchanged or unknown.
pub fn format_price_change(change: Option<i64>) -> String {
    match change {
        Some(change) if change != 0 => {
            let sign = if change < 0 { '-' } else { '+' };
            let amount = u32::try_from(change.unsigned_abs()).unwrap_or(u32::MAX);
            format!("{sign}${}", format_thousands(amount))
        }
        _ => String::new(),
    }
}

/// A signed whole percentage, e.g. `-12%` or `+5%`; blank when unknown.
pub fn format_percent(percent: Option<i64>) -> String {
    match percent {
        Some(percent) if percent > 0 => format!("+{percent}%"),
        Some(percent) => format!("{percent}%"),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_percent_shows_sign() {
        assert_eq!(format_percent(Some(-12)), "-12%");
        assert_eq!(format_percent(Some(5)), "+5%");
        assert_eq!(format_percent(Some(0)), "0%");
        assert_eq!(format_percent(None), "");
    }

    #[test]
    fn format_price_change_shows_sign_and_hides_zero() {
        assert_eq!(format_price_change(Some(-1_500)), "-$1,500");
        assert_eq!(format_price_change(Some(500)), "+$500");
        assert_eq!(format_price_change(Some(0)), "");
        assert_eq!(format_price_change(None), "");
    }

    #[test]
    fn format_thousands_groups_digits() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(999), "999");
        assert_eq!(format_thousands(6_998), "6,998");
        assert_eq!(format_thousands(1_233_377), "1,233,377");
    }

    #[test]
    fn parse_number_ignores_separators_and_units() {
        assert_eq!(parse_number("233,377 KM"), Some(233_377));
        assert_eq!(parse_number("$6,998"), Some(6_998));
    }

    #[test]
    fn parse_number_without_digits_is_none() {
        assert_eq!(parse_number("Call for pricing"), None);
    }

    #[test]
    fn drive_recognises_each_sources_wording() {
        assert_eq!(Drive::from_text("All-wheel drive"), Some(Drive::Awd));
        assert_eq!(Drive::from_text("All Wheel Drive"), Some(Drive::Awd));
        assert_eq!(Drive::from_text("AWD"), Some(Drive::Awd));
        assert_eq!(Drive::from_text("4x4"), Some(Drive::FourWd));
        assert_eq!(Drive::from_text("Four-wheel drive"), Some(Drive::FourWd));
        assert_eq!(Drive::from_text("Front Wheel Drive"), Some(Drive::Fwd));
        assert_eq!(Drive::from_text("Rear-wheel drive"), Some(Drive::Rwd));
    }

    #[test]
    fn drive_recognises_vpic_values() {
        assert_eq!(Drive::from_text("AWD/All-Wheel Drive"), Some(Drive::Awd));
        assert_eq!(
            Drive::from_text("4WD/4-Wheel Drive/4x4"),
            Some(Drive::FourWd)
        );
        assert_eq!(Drive::from_text("FWD/Front-Wheel Drive"), Some(Drive::Fwd));
        assert_eq!(Drive::from_text("RWD/Rear-Wheel Drive"), Some(Drive::Rwd));
        assert_eq!(Drive::from_text("4x2"), None);
        assert_eq!(Drive::from_text("2WD/4WD"), None);
    }

    #[test]
    fn drive_unknown_wording_is_none() {
        assert_eq!(Drive::from_text(""), None);
        assert_eq!(Drive::from_text("Part-time"), None);
    }
}
