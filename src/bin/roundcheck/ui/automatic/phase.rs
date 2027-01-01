use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub(in crate::ui) enum Phase {
    Waiting,
    Preparing,
    Encoder,
    Build,
    Launching,
    Observing,
    Recording,
    Finalizing,
    Verifying,
    Done,
}

impl Phase {
    pub(in crate::ui) fn advance(self, stage: &str, recording: bool) -> Self {
        if stage.starts_with("Checking FFmpeg") {
            Self::Encoder
        } else if stage.starts_with("Checking the Strive build") {
            Self::Build
        } else if stage.starts_with("Starting an offline")
            || stage.starts_with("Connecting to Strive")
        {
            Self::Launching
        } else if stage.starts_with("Waiting for the replay")
            || stage.starts_with("Both streams matched")
            || stage.starts_with("Waiting for the offline scene")
        {
            Self::Observing
        } else if stage.starts_with("Adding game audio") || stage == "Recording stopped" {
            Self::Finalizing
        } else if stage.starts_with("Comparing recorded") || stage.starts_with("Rechecking saved") {
            Self::Verifying
        } else if recording {
            Self::Recording
        } else {
            self
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for Strive to close",
            Self::Preparing => "Preparing replay",
            Self::Encoder => "Checking FFmpeg encoder",
            Self::Build => "Checking game build",
            Self::Launching => "Launching playback",
            Self::Observing => "Checking replay inputs",
            Self::Recording => "Recording",
            Self::Finalizing => "Finalizing video",
            Self::Verifying => "Verifying output",
            Self::Done => "Saved",
        }
    }

    pub(in crate::ui) fn failure(self, error: &str) -> String {
        let detail = error.to_ascii_lowercase();
        let phase = if detail.contains("encoder") || detail.contains("gfxcapture") {
            Self::Encoder
        } else if detail.contains("unsupported") && detail.contains("build") {
            Self::Build
        } else if detail.contains("mux")
            || detail.contains("mp4")
            || detail.contains("audio output")
        {
            Self::Finalizing
        } else if detail.contains("ffmpeg") && self != Self::Encoder {
            Self::Recording
        } else {
            self
        };
        format!("{}. {error}", phase.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_and_failures_keep_the_capture_stage_across_cleanup() {
        let mut phase = Phase::Preparing;
        for (stage, recording, expected) in [
            (
                "Checking FFmpeg window capture and video encoders.",
                false,
                Phase::Encoder,
            ),
            ("Checking the Strive build.", false, Phase::Build),
            (
                "Starting an offline replay through Roundcheck Direct.",
                false,
                Phase::Launching,
            ),
            (
                "Both streams matched. Waiting for the first sample.",
                false,
                Phase::Observing,
            ),
            ("Recording started", true, Phase::Recording),
            ("Analyzing 23%", true, Phase::Recording),
            (
                "Adding game audio to the recording.",
                true,
                Phase::Finalizing,
            ),
            (
                "Comparing recorded inputs with the replay.",
                false,
                Phase::Verifying,
            ),
            (
                "Waiting for the offline Strive window to close.",
                false,
                Phase::Verifying,
            ),
        ] {
            phase = phase.advance(stage, recording);
            assert_eq!(phase, expected);
        }
        assert!(
            phase
                .failure("FFmpeg never confirmed a video frame.")
                .starts_with("Recording.")
        );
        assert!(
            phase
                .failure("Encoder unavailable")
                .starts_with("Checking FFmpeg encoder.")
        );
        assert!(
            phase
                .failure("Unsupported game build")
                .starts_with("Checking game build.")
        );
    }
}
