use super::*;

pub(in crate::ui) enum Scope {
    Full,
    Moments { notes: bool },
}

struct Preview {
    kind: &'static str,
    bytes: Vec<u8>,
    description: String,
}

impl Preview {
    fn new(selected: &brief::Match, full: Report, scope: Scope) -> Outcome<Self> {
        let encode = |r: serde_json::Error| r.to_string();
        let coverage = match full.basis {
            "paired" => "Paired frame log",
            "paired-partial" => "Partial frame log",
            _ => "Inputs only",
        };
        let (kind, bytes, detail) = match scope {
            Scope::Full => {
                let samples = full
                    .observations
                    .as_ref()
                    .map_or(0, |o| o.coverage.sample_count);
                let detail = format!(
                    "Both input tracks and {samples} recorded samples.\nNo notes included."
                );
                ("coach", serde_json::to_vec(&full).map_err(encode)?, detail)
            }
            Scope::Moments { notes } => {
                use std::fmt::Write;
                let mut data = slices(selected, full)?;
                if notes {
                    add_notes(&mut data, &selected.slot.review.notes);
                }
                let mut detail = String::from("Selected moments with clipped inputs\n");
                let mut entries = 0;
                for window in data["windows"].as_array().into_iter().flatten() {
                    let _ = writeln!(
                        detail,
                        "R{}    f{} to f{}    {}",
                        window["round"],
                        window["firstFrame"],
                        window["lastFrame"],
                        window["event"].as_str().unwrap_or_default()
                    );
                    entries += window["notes"].as_array().map_or(0, Vec::len);
                }
                match entries {
                    0 if notes => detail.push_str("No notes matched these moments."),
                    0 => detail.push_str("No notes included."),
                    1 => detail.push_str("One matching note included."),
                    n => {
                        let _ = write!(detail, "{n} note entries across these moments.");
                    }
                }
                (
                    "coach-slices",
                    serde_json::to_vec(&data).map_err(encode)?,
                    detail,
                )
            }
        };
        let slot = selected.slot;
        let side = slot
            .local_side()
            .map_or_else(|| "Side unknown".into(), |i| format!("You play P{}", i + 1));
        let description = format!(
            "{}    {side}\n{coverage}    {} bytes of JSON\n\n{detail}",
            slot.chars.join(" vs "),
            bytes.len()
        );
        Ok(Self {
            kind,
            bytes,
            description,
        })
    }
}

impl App {
    pub(in crate::ui) fn export_coach(&mut self, hwnd: HWND, scope: Scope) -> Outcome<()> {
        let selected = brief::Match::selected(self)?;
        let mut full = report(&selected);
        brief::append_context(self, &mut full.brief);
        let preview = Preview::new(&selected, full, scope)?;
        let question = if self.search.question.is_empty() {
            "No custom question."
        } else {
            "Includes your coach question."
        };
        let text = format!(
            "{}\n{question}\n\nPlayer names, profiles and media are excluded. Check your own text for personal details.\n\nSave to {}?",
            preview.description,
            files::exports()?.display()
        );
        let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
        if unsafe {
            MessageBoxW(
                hwnd,
                wide.as_ptr(),
                w!("Export for coaching"),
                MB_OKCANCEL | MB_ICONINFORMATION,
            )
        } == IDOK
        {
            self.status = files::write_export(preview.kind, |file| {
                file.write_all(&preview.bytes).map_err(|e| e.to_string())
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_counts_only_attached_notes_and_measures_saved_bytes() {
        let log = super::super::tests::observed();
        let mut slot = crate::model::preview().unwrap().remove(0);
        slot.id = log.replay_id.clone().unwrap();
        slot.review.notes = vec![(1, "試し".into()), (999, "excluded".into())];
        let selected = brief::Match {
            slot: &slot,
            runs: &[vec![(0, 3, 5)], vec![(0, 3, 5)]],
            reference: &Default::default(),
            meter: &usage::Meter::new(&log),
            log: Some(&log),
        };
        for scope in [
            Scope::Full,
            Scope::Moments { notes: false },
            Scope::Moments { notes: true },
        ] {
            let include = matches!(scope, Scope::Moments { notes: true });
            let preview = Preview::new(&selected, report(&selected), scope).unwrap();
            let text = std::str::from_utf8(&preview.bytes).unwrap();
            assert!(
                preview
                    .description
                    .contains(&format!("{} bytes", text.len()))
            );
            assert_eq!(text.contains("試し"), include);
            assert!(!text.contains("excluded"));
            assert_eq!(preview.description.contains("One matching note"), include);
            assert!(!preview.description.contains("試し"));
        }
    }
}
