use std::io::{self, BufRead};

#[derive(Default, Debug, PartialEq)]
pub(super) enum Playback {
    #[default]
    Waiting,
    Prepared(u32),
    Loaded(u32),
    Playing(u32),
    Duel(u32),
    Finished(u32),
    Interrupted,
    Incompatible,
}

fn positive(word: Option<&str>, prefix: &str) -> Option<u32> {
    word?.strip_prefix(prefix)?.parse().ok().filter(|&v| v > 0)
}

impl Playback {
    pub(super) fn read(input: impl BufRead) -> io::Result<Self> {
        let mut state = Self::Waiting;
        for line in input.split(b'\n') {
            state.event(&String::from_utf8_lossy(&line?));
        }
        Ok(state)
    }

    fn event(&mut self, line: &str) {
        let mut fields = line.split_ascii_whitespace();
        if fields.next().and_then(|v| v.parse::<u64>().ok()).is_none() {
            return;
        }
        match (fields.next(), &*self) {
            (Some("length"), Self::Waiting) => {
                if let Some(total) = positive(fields.next(), "frames=") {
                    *self = Self::Prepared(total);
                }
            }
            (Some("loaded"), Self::Prepared(total)) => {
                println!("Loaded replay with {total} frames.");
                *self = Self::Loaded(*total);
            }
            (Some("fight"), Self::Loaded(total)) => {
                println!("Replay playback started.");
                *self = Self::Playing(*total);
            }
            (Some("duel1"), Self::Playing(total)) => *self = Self::Duel(*total),
            (Some("end"), Self::Duel(total)) => {
                let played = positive(fields.next(), "frame=");
                if played.is_some_and(|n| n >= *total)
                    && fields.next() == Some("of")
                    && positive(fields.next(), "") == Some(*total)
                {
                    *self = Self::Finished(*total);
                } else {
                    *self = Self::Interrupted;
                }
            }
            (Some("left"), Self::Finished(_)) => {}
            (Some("error"), _) if line.contains("a game function was not found") => {
                *self = Self::Incompatible;
            }
            (Some("left" | "error"), _) => *self = Self::Interrupted,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str =
        "1 length frames=500\n2 loaded version=41\n3 requested old mode=14\n4 fight frame=1\n";

    fn read(events: &str) -> Playback {
        Playback::read(events.as_bytes()).unwrap()
    }

    #[test]
    fn early_exit_is_not_a_completed_replay() {
        assert_eq!(
            read("Loaded GGSTheater.dll.\n1 fight frame=1\n2 end frame=50\nReplay finished."),
            Playback::Waiting
        );
        assert_eq!(
            read(&format!(
                "{START}5 left before the last frame\n6 end frame=500 of 500"
            )),
            Playback::Interrupted
        );
        assert_eq!(
            read("125 error a game function was not found; the game build may have changed"),
            Playback::Incompatible
        );
    }

    #[test]
    fn requires_duel_and_consistent_frame_totals() {
        assert_eq!(
            read(&format!("{START}5 end frame=500 of 500")),
            Playback::Playing(500)
        );
        for end in [
            "frame=499 of 500",
            "frame=500 of 499",
            "frame=500",
            "frame=x of 500",
        ] {
            assert_eq!(
                read(&format!("{START}5 duel1 frame=24\n6 end {end}")),
                Playback::Interrupted
            );
        }
        for last in [500, 501] {
            let finished = format!(
                "{START}5 duel1 frame=24\n6 end frame={last} of 500\n7 left after the last frame\n"
            );
            assert_eq!(read(&finished), Playback::Finished(500));
            assert_eq!(read(&(finished + "8 error failed")), Playback::Interrupted);
        }
    }
}
