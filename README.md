# Roundcheck

A lightweight replay manager for Guilty Gear Strive on Windows.

[**Download for Windows x64**](https://github.com/Zeffuro/Roundcheck/releases/latest), extract the ZIP and run `roundcheck-desktop.exe`.

![Ky vs Bridget at frame 3990 with the replay video, health graph, inputs and spacing](.github/screenshots/frame-log.png)

- **Replays** picks up new saves while you play. Use ↑ and ↓ to select a match, Space to check it, or Shift-click to check a range.
- **Feedback** shows round results, unused meter and your biggest HP losses. Click an exchange to see what happened just before it.
- **Usage** counts moves and button presses. Click a move to jump between uses.
- **Patterns** compares openings, follow-ups, defense, spacing, meter and rematches across verified logs. Click a row to inspect an example.
- **Frame log** opens paired video automatically. Scrub the health graph, jump to an event or add a note at the selected frame.

<details>
<summary>More screenshots</summary>

| Replays | Feedback |
| :---: | :---: |
| ![Two replays checked and both input tracks visible](.github/screenshots/replays.png) | ![Round results and the three exchanges where Ky lost the most health](.github/screenshots/feedback.png) |
| **Move usage** | **Recording settings** |
| ![Most used moves for Ky and Bridget with counts and percentages](.github/screenshots/usage.png) | ![High quality recording at 1080p and 60 fps with game audio](.github/screenshots/recording.png) |

</details>

## Getting started

Pick a replay. Roundcheck uses the local Steam save folder and replay index to find your side. Click either character to set it manually. You can already review inputs and add notes. For moves, damage and meter, close Strive, enable **Direct DLL** in Settings and click **Play via DLL**. Use **Reuse log** next time.

Direct playback loads a DLL into a separate offline Strive session. It requires the [supported Steam build](src/strive.rs) and leaves the game folder alone. Keep it off for the regular replay menus.

For recording and video preview, run `Install FFmpeg.cmd` once or use your own [FFmpeg](https://ffmpeg.org/download.html) build. In **Settings → Recording**, choose **Record video**. Try **1080p, 60 fps, High**. Game audio is optional.

Want to record automatically? Choose **Live matches** or **After playing** in **Settings → Automatic**. You can limit disk use and keep copies of new replays. Everything starts off.

[Recording and troubleshooting](COMPANION.md) | [Build and update](DEVELOPMENT.md) | [MIT license](LICENSE)

## Credits

Thanks to [ENVYFGC](https://github.com/ENVYFGC) for [GGSTheater](https://github.com/ENVYFGC/GGSTheater) and [StriveLabs](https://github.com/ENVYFGC/StriveLabs). Their replay format and scene setup research made direct playback possible.

- [Afterimage](https://github.com/Soejii/afterimage), [StriveFrameViewer](https://github.com/Sevoii/StriveFrameViewer) and [Spaghetti Lab](https://github.com/TimesUp94/spaghettilab) for replay logging, inputs and character states.
- [Dustloop](https://www.dustloop.com/w/GGST) and [Strive Plus](https://github.com/WistfulHopes/Guilty-Gear-Strive-Plus) for move references.
- [Puddle Farm](https://github.com/nemasu/puddle-farm), [ggst-api-rs](https://github.com/xynxynxyn/ggst-api-rs) and [Totsugeki](https://github.com/optix2000/totsugeki) for match history formats.

Unofficial fan project. Guilty Gear and character artwork © ARC SYSTEM WORKS. Optional portraits and minis come from the [official roster](https://www.guiltygear.com/ggst/en/character/) and [Fan Kit](https://www.guiltygear.com/ggst/en/fankit/). [Lucy fan content guidelines](https://www.cdprojektred.com/en/fan-content) | [Notices](NOTICES.txt)
