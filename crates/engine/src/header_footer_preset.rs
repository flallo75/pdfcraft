//! A saved header and footer: the settings the dialog keeps by name, exports to a file and
//! imports, and `doc_header_footer` reads with `preset`. The file is a `craft::settings::presets`
//! one: `{"format": "header_footer", "version": 1, …}` with the fields below, whose names are the
//! tool's arguments. A field left out takes the dialog's default. Pages are not part of it: they
//! belong to the document it is applied to.
//!
//! The field names follow Harrison Booth's storytold/pdfcraft#5510.

use serde::{Deserialize, Serialize};

use crate::{FontFamily, HeaderFooter};

/// The preset kind: the folder name under `presets/` and the file's `format`.
pub const HEADER_FOOTER_PRESET_KIND: &str = "header_footer";

/// The most bytes one text box of a preset may hold, as for a header the document records.
const MAX_TEXT: usize = 16 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeaderFooterPreset {
    pub header_left: String,
    pub header_center: String,
    pub header_right: String,
    pub footer_left: String,
    pub footer_center: String,
    pub footer_right: String,
    pub font: Option<String>,
    pub font_size: Option<f64>,
    pub color: Option<[f64; 3]>,
    pub underline: bool,
    pub margins: Option<[f64; 4]>,
    pub start_number: Option<u32>,
    pub shrink: bool,
}

impl From<&HeaderFooter> for HeaderFooterPreset {
    fn from(h: &HeaderFooter) -> Self {
        let [header_left, header_center, header_right, footer_left, footer_center, footer_right] = h.text.clone();
        Self {
            header_left,
            header_center,
            header_right,
            footer_left,
            footer_center,
            footer_right,
            font: Some(h.font.label().to_string()),
            font_size: Some(h.font_size),
            color: Some(h.color),
            underline: h.underline,
            margins: Some(h.margins),
            start_number: Some(h.start_number),
            shrink: h.shrink,
        }
    }
}

impl HeaderFooterPreset {
    /// The settings this preset holds, or why a file's values can't be used.
    pub fn settings(&self) -> Result<HeaderFooter, String> {
        let d = HeaderFooter::default();
        let text = [&self.header_left, &self.header_center, &self.header_right, &self.footer_left, &self.footer_center, &self.footer_right];
        if text.iter().any(|t| t.len() > MAX_TEXT) {
            return Err("a text box is too long".into());
        }
        let font = match self.font.as_deref() {
            None => d.font,
            Some(name) => [FontFamily::Helvetica, FontFamily::Times, FontFamily::Courier]
                .into_iter()
                .find(|f| f.label() == name)
                .ok_or_else(|| format!("unknown font {name:?}"))?,
        };
        let font_size = self.font_size.unwrap_or(d.font_size);
        if !(font_size > 0.0 && font_size <= 200.0) {
            return Err("the font size is out of range".into());
        }
        let color = self.color.unwrap_or(d.color);
        if !color.iter().all(|c| (0.0..=1.0).contains(c)) {
            return Err("the colour needs three numbers from 0 to 1".into());
        }
        let margins = self.margins.unwrap_or(d.margins);
        if !margins.iter().all(|m| m.is_finite() && *m >= 0.0) {
            return Err("a margin is negative or not a number".into());
        }
        Ok(HeaderFooter {
            text: text.map(String::clone),
            font,
            font_size,
            color,
            underline: self.underline,
            margins,
            start_number: self.start_number.unwrap_or(d.start_number).max(1),
            shrink: self.shrink,
        })
    }
}
