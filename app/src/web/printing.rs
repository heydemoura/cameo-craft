//! The browser prints the sheet.

pub fn print_pdf(bytes: &[u8], w_mm: f64, h_mm: f64) -> Result<String, String> {
    if !bytes.starts_with(b"%PDF-") {
        return Err("Could not prepare the PDF for printing.".into());
    }
    if ![w_mm, h_mm].into_iter().all(|v| v.is_finite() && v > 0.0) {
        return Err("Choose a valid paper size in Page Setup.".into());
    }
    crate::sys::print(bytes);
    Ok("Print at actual size (100%).".into())
}
