//! VIN decoding through NHTSA's vPIC service (`DecodeVINValuesBatch`).
//!
//! The service takes up to 50 VINs per request, separated by `;`, and returns one flat record of
//! text fields per VIN. Fields it cannot fill are empty strings, read here as `None`. It still
//! decodes what it can when a VIN has a problem (for example a wrong check digit), and says so in
//! `ErrorCode`/`ErrorText`.

use anyhow::Result;
use serde::Deserialize;

use crate::config::VinDecoding;
use crate::fetch::Fetcher;
use crate::listing::Drive;

/// What vPIC says about one VIN.
#[derive(Debug, Clone, PartialEq)]
pub struct VinDecode {
    pub vin: String,
    pub make: Option<String>,
    pub model: Option<String>,
    pub model_year: Option<u16>,
    pub trim: Option<String>,
    pub series: Option<String>,
    /// vPIC's wording, e.g. `AWD/All-Wheel Drive`.
    pub drive_type: Option<String>,
    pub body_class: Option<String>,
    pub displacement_l: Option<String>,
    pub cylinders: Option<String>,
    pub fuel_type: Option<String>,
    pub plant_country: Option<String>,
    /// `0` when vPIC reports the VIN decoded clean; other codes come with `error_text`.
    pub error_code: Option<String>,
    pub error_text: Option<String>,
}

impl VinDecode {
    pub fn drive(&self) -> Option<Drive> {
        self.drive_type.as_deref().and_then(Drive::from_text)
    }

    /// Displacement and cylinders, e.g. `3.0 L 6 cyl`; whichever is known.
    pub fn engine(&self) -> Option<String> {
        let parts: Vec<String> = [
            self.displacement_l.as_ref().map(|l| format!("{l} L")),
            self.cylinders.as_ref().map(|c| format!("{c} cyl")),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

/// Decodes `vins`, `settings.batch_size` per request.
pub fn decode(
    fetcher: &mut Fetcher,
    settings: &VinDecoding,
    vins: &[String],
) -> Result<Vec<VinDecode>> {
    let mut decoded = Vec::new();
    for batch in vins.chunks(settings.batch_size) {
        let data = batch.join(";");
        let json = fetcher.post_form(&settings.url, &[("format", "json"), ("data", &data)])?;
        decoded.extend(parse_batch(&json)?);
    }
    Ok(decoded)
}

pub fn parse_batch(json: &str) -> Result<Vec<VinDecode>> {
    let response: BatchResponse = serde_json::from_str(json)?;
    Ok(response
        .results
        .into_iter()
        .map(ApiResult::into_decode)
        .collect())
}

#[derive(Deserialize)]
struct BatchResponse {
    #[serde(rename = "Results")]
    results: Vec<ApiResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ApiResult {
    #[serde(rename = "VIN")]
    vin: String,
    make: String,
    model: String,
    model_year: String,
    trim: String,
    series: String,
    drive_type: String,
    body_class: String,
    #[serde(rename = "DisplacementL")]
    displacement_l: String,
    engine_cylinders: String,
    fuel_type_primary: String,
    plant_country: String,
    error_code: String,
    error_text: String,
}

impl ApiResult {
    fn into_decode(self) -> VinDecode {
        let given = |text: String| {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        VinDecode {
            vin: self.vin.trim().to_ascii_uppercase(),
            model_year: self.model_year.trim().parse().ok(),
            make: given(self.make),
            model: given(self.model),
            trim: given(self.trim),
            series: given(self.series),
            drive_type: given(self.drive_type),
            body_class: given(self.body_class),
            displacement_l: given(self.displacement_l),
            cylinders: given(self.engine_cylinders),
            fuel_type: given(self.fuel_type_primary),
            plant_country: given(self.plant_country),
            error_code: given(self.error_code),
            error_text: given(self.error_text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BATCH: &str = include_str!("../tests/fixtures/vpic/batch.json");

    #[test]
    fn reads_every_vin_in_the_batch() {
        let decoded = parse_batch(BATCH).unwrap();
        let vins: Vec<&str> = decoded.iter().map(|d| d.vin.as_str()).collect();
        assert_eq!(
            vins,
            [
                "1FMDK041X5GA24153",
                "1C6RD7LT8CS119666",
                "1G1PJ5SB0D7284498",
                "1G1PJ5SB0D7284490"
            ]
        );
    }

    #[test]
    fn reads_all_fields_of_a_clean_decode() {
        let decoded = parse_batch(BATCH).unwrap();
        let expected = VinDecode {
            vin: "1C6RD7LT8CS119666".into(),
            make: Some("DODGE".into()),
            model: Some("Ram".into()),
            model_year: Some(2012),
            trim: Some("SLT".into()),
            series: Some("1500".into()),
            drive_type: Some("4WD/4-Wheel Drive/4x4".into()),
            body_class: Some("Pickup".into()),
            displacement_l: Some("5.7".into()),
            cylinders: Some("8".into()),
            fuel_type: Some("Gasoline".into()),
            plant_country: Some("UNITED STATES (USA)".into()),
            error_code: Some("0".into()),
            error_text: Some("0 - VIN decoded clean. Check Digit (9th position) is correct".into()),
        };
        assert_eq!(decoded[1], expected);
        assert_eq!(expected.drive(), Some(Drive::FourWd));
        assert_eq!(expected.engine().as_deref(), Some("5.7 L 8 cyl"));
    }

    #[test]
    fn empty_fields_are_none() {
        let cruze = &parse_batch(BATCH).unwrap()[2];
        assert_eq!(cruze.drive_type, None);
        assert_eq!(cruze.drive(), None);
    }

    #[test]
    fn bad_check_digit_still_decodes_and_reports_the_error() {
        let bad = &parse_batch(BATCH).unwrap()[3];
        assert_eq!(bad.error_code.as_deref(), Some("1"));
        assert_eq!(bad.model.as_deref(), Some("Cruze"));
    }
}
