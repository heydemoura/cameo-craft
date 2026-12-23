//! Measure a printed scale target. Readings belong to a window, never a project or a job.
use crate::{doc::Pt, experimental, inspector, print_sheet};
use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{LabelScheme, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::form::FieldGroup;
use craft::ui::notices::Notice;
use craft::ui::sections::Section;

fn percentage(span: f64, measured: f64) -> Option<f64> {
    let percent = 100.0 * measured / span;
    (percent.is_finite() && percent > 0.0).then_some(percent)
}

pub(super) fn panel(ui: &mut Ui, readings: &mut [Option<f64>; 2], size: Pt) {
    Section::new(experimental::SCALE.title()).initially_open(false).show(ui, |ui, _| {
        let span = match print_sheet::scale_span(size) {
            Ok(span) => span,
            Err(message) => {
                Text::new(message).show(ui);
                return;
            }
        };
        Text::new(format!(
            "Use the PDF marked {span:.0} mm. Measure between the tick centres on each axis."
        ))
        .show(ui);
        FieldGroup::new("Measured distances")
            .labels(LabelScheme::Inspector)
            .show(ui, |ui, _| {
                inspector::setting(ui, "Horizontal", &mut readings[0], "mm", 0.0..=1000.0, 0.1);
                inspector::setting(ui, "Vertical", &mut readings[1], "mm", 0.0..=1000.0, 0.1);
            });
        if let [Some(x), Some(y)] = *readings {
            match (percentage(span, x), percentage(span, y)) {
                (Some(horizontal), Some(vertical)) => {
                    Text::new(format!("Horizontal {horizontal:.2}%  ·  Vertical {vertical:.2}%")).show(ui);
                    if x != span || y != span {
                        Notice::new(Tone::Warn, "Check paper size, disable Fit to page and print again at 100%.").show(ui);
                    } else {
                        Text::new("Both measurements match the target.").show(ui);
                    }
                }
                _ => {
                    Notice::new(Tone::Warn, "Enter two positive lengths in millimetres.").show(ui);
                }
            }
        }
        Text::new("These readings leave the design and cutter settings unchanged.").show(ui);
        if Button::new("Clear measurements")
            .enabled(readings.iter().any(Option::is_some))
            .show(ui)
            .clicked()
        {
            *readings = [None; 2];
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_prints_and_independent_axes_use_the_same_target_as_the_pdf() {
        for (page, span) in [((210., 297.), 100.), ((120., 120.), 100.), ((119., 150.), 50.), ((100., 70.), 50.)] {
            let target = print_sheet::scale_span(page).unwrap();
            let pdf = print_sheet::scale_check(page).unwrap();
            assert!(String::from_utf8_lossy(&pdf).contains(&format!("Each side measures {span:.0} mm.")));
            for p in [95., 100., 101.5] {
                assert_eq!(percentage(target, p * span / 100.), Some(p));
            }
        }
        assert!(print_sheet::scale_span((69., 300.)).is_err());
        for invalid in [f64::NAN, 0., -1., f64::INFINITY] {
            assert_eq!(percentage(100., invalid), None);
        }
    }
}
