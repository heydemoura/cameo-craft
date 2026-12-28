//! A review is specific to the complete plan, the workspace and a single output.
use super::*;
use crate::Ask;
use crate::sys::dialogs::Answer;

pub(super) fn confirm(ui: &mut Ui, s: &mut Studio) -> bool {
    let Some(plan) = s.laser.plan() else { return false };
    let ((l, t), (r, b)) = plan.bounds;
    let height = Profile::FalconA1.bed().1;
    Text::new("Falcon A1  ·  381 × 305 mm").role(TypeRole::BodyStrong).show(ui);
    Text::new(format!("X {l:.2}–{r:.2}   Y {:.2}–{:.2} mm", height - b, height - t)).show(ui);
    Text::new("G54 lower left  ·  M4  ·  S1000").show(ui);
    if plan.moves.len() > 35_000 {
        Notice::new(Tone::Warn, "Dense preview sampled. Output includes every move.").show(ui);
    }
    if s.laser.kerf != 0. {
        Text::new(format!("Kerf  ·  {:.3} mm for cuts", s.laser.kerf)).show(ui);
    }
    let mut assigned = HashSet::new();
    for (i, op) in s.doc.laser.ops.iter().enumerate().filter(|(_, o)| o.enabled) {
        assigned.extend(op.shapes.iter().copied());
        Text::new(format!(
            "{}   {}  ·  {}×  ·  Air {}",
            i + 1,
            label(op.mode),
            op.passes,
            if op.air { "on" } else { "off" }
        ))
        .role(TypeRole::BodyStrong)
        .show(ui);
        Text::new(format!("{} mm/min  ·  {}% power", op.speed, op.power)).show(ui);
        if matches!(op.mode, Mode::Image | Mode::Fill) {
            let kind = if op.mode == Mode::Fill {
                "Fill".into()
            } else {
                match op.image {
                    ImageMode::Threshold => format!("Threshold {}", op.threshold),
                    ImageMode::Dither => "Dither".into(),
                    ImageMode::Grayscale => "Grayscale".into(),
                }
            };
            Text::new(format!("{kind}  ·  {} mm interval", op.interval)).show(ui);
        }
    }
    let hidden = s.doc.shapes.iter().filter(|v| s.doc.hidden(v) && assigned.contains(&v.id)).count();
    Text::new(format!(
        "{} included  ·  {} excluded",
        assigned.len(),
        s.doc.shapes.len().saturating_sub(assigned.len())
    ))
    .show(ui);
    if hidden > 0 {
        Notice::new(Tone::Warn, format!("Includes {hidden} hidden shapes.")).show(ui);
    }
    Notice::new(Tone::Warn,"Verify the origin, scale, clearance and settings on known laser-safe stock. No PVC or vinyl. Check the cover, interlocks and extraction. Stay with the machine.").show(ui);
    Switch::new(Bind::bound(&mut s.laser.checked)).label("I checked this job and setup").show(ui);
    s.laser.checked && s.laser.through.is_none() && s.laser.revision == Some(s.doc.revision) && !s.file_busy()
}

pub(super) fn reviewed(s: &Studio) -> Result<String, String> {
    if !s.laser.active
        || !s.preview
        || s.cutting
        || !s.laser.checked
        || s.laser.revision != Some(s.doc.revision)
        || s.laser.through.is_some()
    {
        return Err("Review the full laser job again.".into());
    }
    let plan = compile(&s.doc, s.laser.kerf)?;
    if Some(&plan) != s.laser.plan() {
        return Err("Laser job changed. Review the new preview.".into());
    }
    Ok(plan.gcode())
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    Section::fixed(crate::experimental::LASER_EXPORT.title()).show(ui,|ui,_|{
        let card=s.laser.card;
        Switch::new(Bind::bound(&mut s.laser.card)).label("Save directly to microSD").show(ui);
        if card!=s.laser.card {
            s.laser.checked=false;
            s.laser.message=None;
            s.laser.pending=None;
        }
        if s.laser.card {
            Text::new("Choose the root of a dedicated FAT32 card. Verify the format and location yourself. Keep one job, eject safely and check the adapter.").show(ui);
        } else {
            Text::new("Save a new .gcode file on this computer. Existing files are protected.").show(ui);
        }
        Text::new("The A1’s panel may emit light while framing.").show(ui);
    });
    Section::fixed("Review full job").show(ui, |ui, _| {
        let ready = confirm(ui, s);
        if Button::new(if s.laser.card { "Save to card…" } else { "Save G-code…" })
            .sizing(Sizing::FillWidth)
            .enabled(ready)
            .show(ui)
            .clicked()
        {
            s.laser.pending = Some((s.doc.revision, s.laser.card));
            s.ask = Some(Ask::SaveLaser);
        }
        if let Some(message) = &s.laser.message {
            match message {
                Ok(msg) => {
                    Text::new(msg.clone()).show(ui);
                }
                Err(msg) => {
                    Notice::new(Tone::Warn, msg.clone()).show(ui);
                }
            }
        }
    });
}

pub(crate) fn answer(s: &mut Studio, answer: Answer) {
    let pending = s.laser.pending.take();
    let result = (|| {
        let path = match answer {
            Answer::Saved { path, .. } => Some(path),
            Answer::Paths(paths) => paths.into_iter().next(),
            Answer::Unavailable(e) => return Err(format!("Export unavailable. {e}")),
            _ => None,
        };
        let Some(path) = path else { return Ok("Export cancelled.".into()) };
        if pending != Some((s.doc.revision, s.laser.card)) || s.laser.page != 1 {
            return Err("Review the job and destination again.".into());
        }
        let data = reviewed(s)?;
        media::save(&path, data.as_bytes(), s.laser.card)?;
        // The browser writes the file later, out of the app's sight.
        if cfg!(target_arch = "wasm32") { return Ok(format!("Saved {}. Check it before you run it.", crate::sys::shown(&path))); }
        Ok(format!("Verified {} bytes in {}.", data.len(), path.display()))
    })();
    s.laser.checked = false;
    s.note = match &result {
        Ok(msg) | Err(msg) => msg.clone(),
    };
    s.laser.message = Some(result);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shape;

    fn example() -> Studio {
        let mut s = Studio::new();
        s.doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 10., 20., 15., 5.)]);
        s.doc.selected = vec![1];
        assign(&mut s.doc, Mode::Cut).unwrap();
        s.run(crate::chrome::Action::Laser);
        s.laser.refresh(&s.doc);
        s.laser.page = 1;
        s.laser.card = true;
        s.laser.checked = true;
        s.laser.pending = Some((s.doc.revision, true));
        s
    }

    #[test]
    fn card_matches_preview_and_review_is_one_shot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.gcode");
        let mut s = example();
        let expected = s.laser.plan().unwrap().gcode();
        answer(&mut s, Answer::Paths(vec![path.clone()]));
        assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
        assert!(reviewed(&s).is_err());
    }

    #[test]
    fn stale_partial_and_cancelled_exports_cannot_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.gcode");
        for reason in 0..6 {
            let mut s = example();
            match reason {
                0 => s.doc.laser.ops[0].power = 60.,
                1 => s.laser.through = Some(1),
                2 => answer(&mut s, Answer::Cancelled),
                3 => s.doc.checkpoint(),
                4 => s.laser.card = false,
                _ => s.laser.invalidate(),
            }
            answer(&mut s, Answer::Paths(vec![path.clone()]));
            assert!(!path.exists());
        }
    }
}
