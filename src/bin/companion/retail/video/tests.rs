use super::*;

#[test]
fn formats_change_capture_rate_probe_bitrate_and_keyframes_together() {
    for (height, width, fps, expected) in [
        (480, 854, 30, [380, 1500, 3000]),
        (480, 854, 60, [650, 2500, 5000]),
        (720, 1280, 30, [800, 3600, 7200]),
        (720, 1280, 60, [1200, 6000, 12000]),
        (1080, 1920, 30, [2200, 6600, 13200]),
        (1080, 1920, 60, [3600, 11000, 22000]),
    ] {
        for (quality, rate) in Quality::ALL.into_iter().zip(expected) {
            let format = Format::new((height, fps), quality).unwrap();
            let source = window_source(1, format).unwrap();
            assert!(source.contains(&format!(
                "max_framerate={fps}:width={width}:height={height}:"
            )));
            for encoder in ENCODERS {
                let plan = Prepared {
                    exe: PathBuf::from(r"C:\tools\ffmpeg.exe"),
                    format,
                    encoder,
                };
                let command = plan.encode(&source);
                let args: Vec<_> = command
                    .get_args()
                    .map(|arg| arg.to_str().unwrap())
                    .collect();
                let kbps = if encoder == "libx264" {
                    rate * 5 / 3
                } else if encoder.starts_with("h264_") {
                    rate * 2
                } else {
                    rate
                };
                assert!(args.windows(2).any(|p| p == ["-g", &(fps * 2).to_string()]));
                assert!(args.windows(2).any(|p| p == ["-b:v", &format!("{kbps}k")]));
                if quality != Quality::Compact && encoder != "libx264" {
                    for (flag, value) in [("-maxrate", kbps * 2), ("-bufsize", kbps * 4)] {
                        assert!(args.windows(2).any(|p| p == [flag, &format!("{value}k")]));
                    }
                    assert!(!args.contains(&"cbr"));
                    if encoder.ends_with("_amf") {
                        assert!(args.windows(2).any(|p| p == ["-rc", "vbr_peak"]));
                    }
                    if encoder.ends_with("_nvenc") {
                        assert!(args.windows(2).any(|p| p == ["-rc", "vbr"]));
                    }
                } else {
                    assert!(!args.contains(&"-maxrate"));
                    if encoder == "av1_nvenc" {
                        assert!(args.windows(2).any(|p| p == ["-rc", "cbr"]));
                    }
                }
                assert!(
                    args.iter()
                        .any(|arg| arg.ends_with(&format!("fps={fps},format=nv12[v]")))
                );
                assert_eq!(plan.description()["targetKbps"], kbps);
                assert_eq!(plan.description()["quality"], quality.name());
                assert_eq!(plan.height(), height);
            }
        }
    }
    for unsupported in [(360, 60), (720, 0), (1080, 120)] {
        assert!(Format::new(unsupported, Quality::High).is_err());
    }
}

#[test]
fn recording_quality_defaults_to_high_and_rejects_unknown_presets() {
    assert_eq!(Quality::default(), Quality::High);
    for (name, quality) in ["compact", "high", "max"].into_iter().zip(Quality::ALL) {
        assert_eq!(name.parse(), Ok(quality));
    }
    for name in ["", "auto", "MAX", "6000"] {
        assert!(name.parse::<Quality>().is_err());
    }
}

#[test]
fn codec_preferences_are_strict_and_auto_ends_with_cpu() {
    assert_eq!(choices("auto").unwrap().last(), Some(&"libx264"));
    assert_eq!(
        choices("h264").unwrap(),
        ["h264_nvenc", "h264_qsv", "h264_amf", "libx264"]
    );
    assert_eq!(choices("av1").unwrap(), ["av1_nvenc", "av1_qsv", "av1_amf"]);
    for name in ENCODERS {
        assert_eq!(choices(name).unwrap(), [name]);
    }
    assert!(choices("invalid").is_err());
}

#[test]
fn rejects_implicit_or_remote_search_paths() {
    for path in [
        "",
        ".",
        "..",
        r"C:bin",
        r"\bin",
        r"\\server\tools",
        r"\\.\pipe\something",
    ] {
        assert!(!local(Path::new(path)));
    }
    assert!(local(Path::new(r"C:\Program Files\ffmpeg\bin")));
    assert!(local(Path::new(r"\\?\D:\bin")));
}

#[test]
fn masking_is_opt_in_and_applied_before_encoding() {
    let mut plan = Prepared {
        format: Format::new((720, 60), Quality::High).unwrap(),
        exe: PathBuf::from(r"C:\bin\ffmpeg.exe"),
        encoder: "libx264",
    };
    for on in [false, true] {
        plan.format.mask_hud = on;
        let cmd = plan.encode("testsrc2");
        assert_eq!(
            cmd.get_args().any(|a| a
                .to_string_lossy()
                .contains("drawbox=x=0:y=0:w=iw:h=ih*0.22:color=black:t=fill,fps=60")),
            on
        );
        assert_eq!(plan.description()["maskHud"], on);
    }
}

#[test]
fn graph_only_selects_one_nonzero_window() {
    let format = Format::new((720, 60), Quality::High).unwrap();
    assert!(window_source(0, format).is_err());
    let source = window_source(0x1234, format).unwrap();
    assert!(source.starts_with("gfxcapture=hwnd=4660:capture_cursor=0:"));
    assert!(!source.contains("monitor"));
    assert!(source.contains("width=1280:height=720:resize_mode=scale_aspect"));
    for encoder in ENCODERS {
        let config = Prepared {
            format,
            exe: PathBuf::from(r"C:\bin\ffmpeg.exe"),
            encoder,
        };
        let command = config.encode(&source);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert!(args.contains(&"-an"));
        assert!(args.contains(&"-n"));
        assert!(args.windows(2).any(|a| a == ["-c:v", encoder]));
        assert!(
            args.iter()
                .any(|arg| arg.ends_with("fps=60,format=nv12[v]"))
        );
    }
}
