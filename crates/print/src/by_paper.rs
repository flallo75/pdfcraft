//! Paper chosen for each page: which sheet a page's own size asks for, and the print jobs a
//! document on several papers goes to the spooler as.
//!
//! A print job carries one paper: Windows' backend refuses a job whose sheets differ in size, and
//! CUPS takes one `media` for the whole job. So the sheets go as one job for each run of
//! neighbouring sheets on the same paper, in the order they were laid out.

use std::ops::Range;
use std::sync::Arc;

use pdfcraft_cos::{Dict, Document, Object, SaveOptions, write_full};

use crate::spool::{Job, Paper};
use crate::{Layout, PrintError, Settings, Sheet, add_cups_orientation, paper_media};

/// How far a page's side can be from a paper's, in points (about a millimetre): programs round
/// metric sizes differently, and no two standard papers are this close.
const PAGE_TOLERANCE: f64 = 3.0;
/// Sheets this close in size are the same paper, turned or not.
const SAME_PAPER: f64 = 0.5;
/// The most jobs one print is split into: past this the queue would be flooded.
pub const MAX_JOBS: usize = 500;
/// The driver options that name the tray to feed from (CUPS, and macOS' own).
const TRAY_OPTIONS: [&str; 3] = ["InputSlot", "AP_D_InputSlot", "media-source"];

/// The larger difference between the sides of two sizes, whichever way round either is.
fn difference(a: (f64, f64), b: (f64, f64)) -> f64 {
    let short = (a.0.min(a.1) - b.0.min(b.1)).abs();
    let long = (a.0.max(a.1) - b.0.max(b.1)).abs();
    short.max(long)
}

/// The paper in `papers` that a page displayed at `size` was made for, in either orientation: the
/// closest one within about a millimetre a side.
pub fn paper_for_page(size: (f64, f64), papers: &[(f64, f64)]) -> Option<(f64, f64)> {
    let apart = |p: &(f64, f64)| difference(*p, size);
    papers.iter().copied().filter(|p| apart(p) <= PAGE_TOLERANCE).min_by(|a, b| apart(a).total_cmp(&apart(b)))
}

/// The pages `settings` prints (0-based, each once) that none of its `page_papers` is made for:
/// they print on `settings.paper`. Empty when the paper isn't chosen for each page.
pub fn pages_without_paper(sizes: &[(f64, f64)], settings: &Settings) -> Vec<usize> {
    if settings.page_papers.is_empty() || !matches!(settings.layout, Layout::Size(_)) || settings.area.is_some() {
        return Vec::new();
    }
    let mut pages: Vec<usize> =
        settings.pages.iter().copied().filter(|&p| sizes.get(p).is_some_and(|s| paper_for_page(*s, &settings.page_papers).is_none())).collect();
    pages.sort_unstable();
    pages.dedup();
    pages
}

/// Neighbouring sheets on the same paper, turned or not, as ranges in order.
fn runs(sizes: &[(f64, f64)]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (i, size) in sizes.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if sizes.get(run.start).is_some_and(|first| difference(*first, *size) <= SAME_PAPER) => run.end = i + 1,
            _ => runs.push(i..i + 1),
        }
    }
    runs
}

/// A PDF of only `pages` of the print-ready `doc`.
fn only(doc: &Document, pages: &[pdfcraft_model::Page]) -> Result<Vec<u8>, PrintError> {
    let mut doc = doc.clone();
    let root = doc.add(Object::Null);
    for page in pages {
        doc.update_dict(page.obj, |d| d.set(b"Parent".to_vec(), Object::Ref(root)))?;
    }
    let mut tree = Dict::new();
    tree.set(b"Type".to_vec(), Object::name("Pages"));
    tree.set(b"Count".to_vec(), Object::Int(pages.len() as i64));
    tree.set(b"Kids".to_vec(), Object::Array(pages.iter().map(|p| Object::Ref(p.obj)).collect()));
    doc.set(root, Object::Dict(tree));
    // The rest of the catalog stays: the layers' configuration decides what prints.
    let mut catalog = doc.trailer().get(b"Root").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
    catalog.set(b"Pages".to_vec(), Object::Ref(root));
    let catalog = doc.add(Object::Dict(catalog));
    doc.trailer_mut().set(b"Root".to_vec(), Object::Ref(catalog));
    Ok(write_full(&doc, &SaveOptions::default())?)
}

/// One job of a print on several papers.
#[derive(Clone, Debug)]
pub struct PaperJob {
    pub pdf: Arc<Vec<u8>>,
    pub job: Job,
    /// The sheets in `pdf`.
    pub sheets: usize,
}

/// `job` for sheets of `size`. The tray picked in the driver's options holds the paper chosen for
/// the job, so it stays with that paper only: another size is fed from the tray that has it.
fn job_on(job: &Job, size: (f64, f64), sheets: &[(f64, f64)], chosen: (f64, f64), papers: &[Paper]) -> Job {
    let mut job = job.clone();
    if difference(size, chosen) > SAME_PAPER {
        job.options.retain(|(k, _)| !k.eq_ignore_ascii_case("media") && !TRAY_OPTIONS.iter().any(|t| k.eq_ignore_ascii_case(t)));
        let name = papers.iter().find(|(_, s)| difference(*s, size) <= SAME_PAPER).map(|(name, _)| name.as_str());
        job.options.push(("media".to_string(), paper_media(name, (size.0.min(size.1), size.0.max(size.1)))));
    }
    let sheets: Vec<Sheet> = sheets.iter().map(|&size| Sheet { size, ..Sheet::default() }).collect();
    add_cups_orientation(&mut job.options, &sheets);
    job
}

/// The jobs that print the print-ready `pdf` with each sheet on paper of its own size, in the
/// order to send them. `job` is the whole print's, on the `chosen` paper; `papers` are the
/// printer's own, by name.
///
/// Collated copies of more than one job are sent as the jobs repeated, so each copy comes out in
/// order; uncollated ones leave the copies to each job.
pub fn paper_jobs(pdf: Vec<u8>, job: &Job, chosen: (f64, f64), papers: &[Paper]) -> Result<Vec<PaperJob>, PrintError> {
    let pdf = Arc::new(pdf);
    let doc = Document::open(pdf.clone())?;
    let pages = pdfcraft_model::pages(&doc);
    let sizes: Vec<(f64, f64)> = pages.iter().map(|p| p.display_size(&doc)).collect();
    let runs = runs(&sizes);
    let whole = runs.len() == 1;
    let repeats = if whole || !job.collate { 1 } else { job.copies.max(1) as usize };
    if runs.len().saturating_mul(repeats) > MAX_JOBS {
        return Err(PrintError::Invalid(format!(
            "the paper size changes too often: this would take more than {MAX_JOBS} print jobs. Print fewer pages or copies at a time"
        )));
    }
    let mut jobs = Vec::new();
    for run in runs {
        let (Some(sheets), Some(pages), Some(&size)) = (sizes.get(run.clone()), pages.get(run.clone()), sizes.get(run.start)) else { continue };
        let mut job = job_on(job, size, sheets, chosen, papers);
        if repeats > 1 {
            job.copies = 1;
        }
        let pdf = if whole { pdf.clone() } else { Arc::new(only(&doc, pages)?) };
        jobs.push(PaperJob { pdf, job, sheets: run.len() });
    }
    if jobs.is_empty() {
        return Err(PrintError::NoPages);
    }
    Ok(std::iter::repeat_n(jobs, repeats).flatten().collect())
}

/// Sends one PDF as a job, telling the callback `(sent, sheets)`; the spooler's answer.
pub type SendJob<'a> = dyn FnMut(&[u8], &Job, &mut dyn FnMut(usize, usize)) -> Result<String, String> + 'a;

/// Hands `jobs` to `send` in order and stops at the first that fails, saying how much had already
/// gone to the printer. `progress` hears `(sent, sheets)` over all of them.
pub fn send_paper_jobs(jobs: &[PaperJob], progress: &mut dyn FnMut(usize, usize), send: &mut SendJob<'_>) -> Result<String, String> {
    let total: usize = jobs.iter().map(|j| j.sheets).sum();
    let mut before = 0;
    let mut answers: Vec<String> = Vec::new();
    for part in jobs {
        // A job of several copies counts them all; its place in the whole is by its sheets.
        let mut within = |sent: usize, of: usize| {
            let done = part.sheets.saturating_mul(sent.min(of)).checked_div(of).unwrap_or(0);
            progress(before + done, total);
        };
        match send(&part.pdf, &part.job, &mut within) {
            Ok(answer) if answer.is_empty() => {}
            Ok(answer) => answers.push(answer),
            Err(e) if before == 0 => return Err(e),
            Err(e) => return Err(format!("{e} (the first {before} of {total} sheets had already been sent to the printer)")),
        }
        before += part.sheets;
        progress(before, total);
    }
    Ok(answers.join("; "))
}
