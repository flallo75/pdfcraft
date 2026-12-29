//! Named header and footer presets: chosen, saved, deleted, imported and exported from the
//! Header & Footer dialog. Each is a `craft::settings::presets` entry holding an engine
//! [`HeaderFooterPreset`]: a file beside the settings on desktop, a settings section on the web.
//! The page range is not part of a preset: it belongs to the current document.

use std::sync::{Arc, Mutex};

use craft::settings::presets::PresetFolder;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Show, ShowContainer};
use craft::ui::dialog::{DialogId, DialogResult, dialog_id};
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind};
use craft::ui::runtime::env::Label;
use pdfcraft_engine::{HEADER_FOOTER_PRESET_KIND, HeaderFooter, HeaderFooterPreset, MarkKind};

use super::{MarginUnits, MarksDraft, opening_fields};
use crate::PdfCraftApp;

const NAME_DIALOG: &str = "marks.header_footer.preset_name";
/// The choice row: the preset's name, empty for none.
pub(super) const PRESET: &str = "preset";
/// Not a row: the button pressed, until the next pass answers it.
const ACTION: &str = "preset.action";
const SAVE: &str = "save";
const DELETE: &str = "delete";
const IMPORT: &str = "import";
const EXPORT: &str = "export";

type Names = Arc<Mutex<Vec<String>>>;

/// The presets of the open dialog.
#[derive(Default)]
pub(super) struct HeaderFooterPresets {
    /// Shared with the dialog, which builds its choice row from it in every pass.
    names: Names,
    /// The preset the dialog was last filled from, with the settings it gave.
    selected: Option<(String, HeaderFooter)>,
    naming: bool,
}

impl HeaderFooterPresets {
    pub(super) fn open(app: &PdfCraftApp) -> Self {
        let presets = Self::default();
        presets.refresh(app);
        presets
    }

    pub(super) fn names(&self) -> Names {
        self.names.clone()
    }

    pub(super) fn refresh(&self, app: &PdfCraftApp) {
        let names = app.header_footer_presets().map(|f| f.list()).unwrap_or_default();
        *self.names.lock().unwrap_or_else(|e| e.into_inner()) = names;
    }

    /// One pass, before the dialog's values are read into the draft: a preset newly chosen fills
    /// `fields`, and a button pressed is answered.
    pub(super) fn pass(
        &mut self,
        app: &mut PdfCraftApp,
        ctx: &egui::Context,
        id: DialogId,
        serial: Option<u64>,
        fields: &mut DialogFields,
        units: &MarginUnits,
    ) {
        let chosen = fields.text(PRESET).unwrap_or_default().to_owned();
        if chosen != self.selected.as_ref().map_or("", |(name, _)| name.as_str()) {
            self.selected = None;
            if !chosen.is_empty() {
                match app.load_header_footer_preset(&chosen) {
                    Ok(settings) => {
                        fill(fields, &settings, units);
                        self.selected = Some((chosen, settings));
                    }
                    Err(e) => {
                        app.notify_fmt("Couldn't read the preset: {error}", &[("error", &e)]);
                        fields.set(PRESET, FieldValue::Text(String::new()));
                    }
                }
            }
        } else if let Some((_, settings)) = &self.selected {
            // Edited by hand: the choice no longer describes what the dialog shows.
            let mut shown = DialogFields::new();
            fill(&mut shown, settings, units);
            // By value, not by field: a value set through automation keeps another form.
            if draft_of(&shown, units) != draft_of(fields, units) {
                self.selected = None;
                fields.set(PRESET, FieldValue::Text(String::new()));
            }
        }

        if let Some(result) = app.dialogs.take_by_id::<HostedParamDialog>(dialog_id(NAME_DIALOG)) {
            if let (true, DialogResult::Ok(answer)) = (std::mem::take(&mut self.naming), result) {
                let name = answer.fields.text("name").unwrap_or_default().trim().to_owned();
                self.save(app, &name, fields, units);
            }
            return;
        }
        let action = fields.text(ACTION).unwrap_or_default().to_owned();
        if action.is_empty() {
            return;
        }
        fields.set(ACTION, FieldValue::Text(String::new()));
        match action.as_str() {
            SAVE => self.ask_name(app, ctx, id),
            DELETE => {
                if let Some((name, _)) = self.selected.take() {
                    // Said aloud too: the button that did it greys out under the focus.
                    match app.change_header_footer_presets(|f| f.delete(&name)) {
                        Ok(()) => app.notify_fmt("Preset {name} deleted", &[("name", &name)]),
                        Err(e) => app.notify_fmt("Couldn't delete the preset: {error}", &[("error", &e)]),
                    }
                    fields.set(PRESET, FieldValue::Text(String::new()));
                    self.refresh(app);
                }
            }
            IMPORT => app.import_header_footer_preset(serial),
            EXPORT => {
                let name = self.selected.as_ref().map_or_else(|| tl!("Header and footer").to_string(), |(name, _)| name.clone());
                app.export_header_footer_preset(&name, &draft_of(fields, units));
            }
            _ => {}
        }
    }

    fn save(&mut self, app: &mut PdfCraftApp, name: &str, fields: &mut DialogFields, units: &MarginUnits) {
        let settings = draft_of(fields, units);
        let preset = HeaderFooterPreset::from(&settings);
        match app.change_header_footer_presets(|f| f.save(name, &preset)) {
            Ok(()) => {
                self.refresh(app);
                // Shown as choosing it shows it, so the choice stands.
                fill(fields, &settings, units);
                fields.set(PRESET, FieldValue::Text(name.to_owned()));
                self.selected = Some((name.to_owned(), settings));
                app.notify_fmt("Preset {name} saved", &[("name", name)]);
            }
            Err(e) => app.notify_fmt("Couldn't save the preset: {error}", &[("error", &e)]),
        }
    }

    fn ask_name(&mut self, app: &mut PdfCraftApp, ctx: &egui::Context, parent: DialogId) {
        let original = self.selected.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
        let fields = DialogFields::from_pairs([("name", FieldValue::Text(original))]);
        let dialog = HostedParamDialog::new(ctx, NAME_DIALOG, fields, move |fields| {
            let ready = craft::settings::presets::checked_name(fields.text("name").unwrap_or_default()).is_ok();
            ParamDialog::new(
                NAME_DIALOG,
                tl!("Save preset").to_string(),
                vec![Param::new("name", tl!("Name"), ParamKind::text("")).max_chars(craft::settings::presets::MAX_NAME_CHARS).select_on_focus()],
            )
            .values(Bind::bound(fields))
            .ok_enabled(ready)
        });
        self.naming = true;
        app.dialogs.open_child(dialog, parent);
    }
}

/// The dialog's header and footer values set to `settings`; its page range stays.
fn fill(fields: &mut DialogFields, settings: &HeaderFooter, units: &MarginUnits) {
    let draft = MarksDraft { hf: settings.clone(), ..MarksDraft::default() };
    let values = opening_fields(&draft, MarkKind::HeaderFooter, units);
    for (key, value) in values.iter() {
        let is_setting = key.starts_with("hf.text.")
            || key.starts_with("hf.margin.")
            || matches!(key, "font" | "hf.size" | "hf.underline" | "marks.hf.colour" | "hf.start" | "shrink");
        if is_setting {
            fields.set(key, value.clone());
        }
    }
}

/// The settings the dialog shows.
fn draft_of(fields: &DialogFields, units: &MarginUnits) -> HeaderFooter {
    let mut draft = MarksDraft::default();
    super::read_fields(&mut draft, fields, MarkKind::HeaderFooter, units);
    draft.hf
}

/// The choice row and, under it, its buttons.
pub(super) fn rows(names: &Mutex<Vec<String>>) -> [Param; 2] {
    let names = names.lock().unwrap_or_else(|e| e.into_inner());
    let choices =
        std::iter::once((String::new(), Label::from(tl!("Custom")))).chain(names.iter().map(|n| (n.clone(), Label::from(n.clone())))).collect();
    let choice = Param::new(PRESET, tl!("Preset"), ParamKind::choice(choices, Some(String::new())));
    let buttons = Param::custom("preset.buttons", tl!("Preset"), |ui, fields, _| {
        let chosen = fields.text(PRESET).is_some_and(|name| !name.is_empty());
        let row = Row::new().show(ui, |ui, _| {
            let mut pressed = None;
            for (action, label, enabled) in [
                (SAVE, tl!("Save preset…"), true),
                (DELETE, tl!("Delete preset"), chosen),
                (IMPORT, tl!("Import preset…"), true),
                (EXPORT, tl!("Export preset…"), true),
            ] {
                if ui.add_enabled_ui(enabled, |ui| Button::new(label).show(ui)).inner.clicked() {
                    pressed = Some(action);
                }
            }
            pressed
        });
        if let Some(action) = row.inner.flatten() {
            fields.set(ACTION, FieldValue::Text(action.into()));
        }
        row.output
    })
    .companions([ACTION])
    .full_width();
    [choice, buttons]
}

type Folder = PresetFolder<HeaderFooterPreset>;

impl PdfCraftApp {
    /// Where the presets are kept; `None` when the app has no settings store to keep them in.
    pub(crate) fn header_footer_presets(&self) -> Option<Folder> {
        let store = self.settings.as_ref()?;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(dir) = store.lock().dir() {
            return Some(PresetFolder::new(Some(dir), HEADER_FOOTER_PRESET_KIND));
        }
        Some(PresetFolder::in_settings(Arc::new(store.clone()), HEADER_FOOTER_PRESET_KIND))
    }

    /// The names the Header & Footer dialog offers.
    pub fn header_footer_preset_names(&self) -> Vec<String> {
        self.header_footer_presets().map(|f| f.list()).unwrap_or_default()
    }

    fn load_header_footer_preset(&self, name: &str) -> Result<HeaderFooter, String> {
        let folder = self.header_footer_presets().ok_or_else(|| tl!("Settings can't be saved here").to_string())?;
        folder.load(name).map_err(|e| e.to_string())?.settings()
    }

    /// Runs `change` on the presets, then writes the settings out where they live in them.
    fn change_header_footer_presets<T>(
        &mut self,
        change: impl FnOnce(&Folder) -> Result<T, craft::settings::presets::PresetFolderError>,
    ) -> Result<T, String> {
        let folder = self.header_footer_presets().ok_or_else(|| tl!("Settings can't be saved here").to_string())?;
        let done = change(&folder).map_err(|e| e.to_string())?;
        if folder.dir().is_none()
            && let Some(store) = &self.settings
        {
            store.lock().flush().map_err(|e| e.to_string())?;
        }
        Ok(done)
    }

    fn import_header_footer_preset(&mut self, serial: Option<u64>) {
        let request = craft::host::PickRequest::open("presets").title(tl!("Import preset…")).filter("JSON", &["json"]);
        self.pick_file(request, None, move |app, _, picked| match app.read_picked(picked).map(|files| files.into_iter().next()) {
            Ok(Some((name, bytes))) => {
                // Read as the dialog reads it, so a file with values it can't use is not kept.
                let imported = app.change_header_footer_presets(|folder| {
                    folder.from_bytes(&bytes)?.settings().map_err(craft::settings::presets::PresetFolderError::Unreadable)?;
                    folder.import(&name, &bytes)
                });
                match imported {
                    Ok(preset) => app.header_footer_preset_imported(serial, &preset),
                    Err(e) => app.notify_fmt("Couldn't import {name}: {error}", &[("name", &name), ("error", &e)]),
                }
            }
            Ok(None) => {}
            Err((name, e)) => app.notify_fmt("Couldn't read {name}: {e}", &[("name", &name), ("e", &e)]),
        });
    }

    fn export_header_footer_preset(&mut self, name: &str, settings: &HeaderFooter) {
        // Only the file format is used: nothing is written to the folder.
        let format = Folder::in_settings(Arc::new(craft::host::MemorySections::default()), HEADER_FOOTER_PRESET_KIND);
        let bytes = match format.to_bytes(&HeaderFooterPreset::from(settings)) {
            Ok(bytes) => bytes,
            Err(e) => return self.notify_fmt("Couldn't export the preset: {error}", &[("error", &e.to_string())]),
        };
        let request =
            craft::host::PickRequest::save("presets").title(tl!("Export preset…")).file_name(format!("{name}.json")).filter("JSON", &["json"]);
        self.pick_file(request, None, move |app, _, picked| {
            let Some(path) = picked.first_path() else { return };
            match app.host.files().write(&path, &bytes, craft::host::WriteIntent::SaveAs) {
                Ok(_) => app.notify_fmt("Exported to {path}", &[("path", &path.display().to_string())]),
                Err(e) => app.notify_fmt("Couldn't write {name}: {e}", &[("name", &path.display().to_string()), ("e", &e.to_string())]),
            }
        });
    }
}
