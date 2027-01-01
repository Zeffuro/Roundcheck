# Roundcheck

A lightweight replay manager for Guilty Gear Strive on Windows.

[**Download for Windows x64**](https://github.com/Zeffuro/Roundcheck/releases/latest), extract the ZIP and run `roundcheck-desktop.exe`.

![Ky vs Bridget at frame 3990 with the replay video, health graph, inputs and spacing](.github/screenshots/frame-log.png)

- **Library** picks up new saves while you play. Use ↑ and ↓ to select, Space to check, Shift-click for a range and Enter to review. Select a set score in Rematches to expand it. Pin matches to compare them in Trends.
- **Review** keeps video, health, inputs and notes on one timeline. Select a loss or move, zoom in and set a loop. Choose **Unmute** to hear recorded audio at normal or half speed.
- **Trends** compares openings, defense, spacing, meter and move usage. Narrow results by patch, date or matchup and open the examples behind a rate.
- **Practice** keeps drills, questions, targets and examples on this PC.

Press **Ctrl+K** to find a replay, move or frame. **F1** explains the shortcuts and evidence. **F10** opens the command menu.

<details>
<summary>More screenshots</summary>

| Library | Feedback |
| :---: | :---: |
| ![Two replays checked and three exchanges ready to review](.github/screenshots/replays.png) | ![Round results and the three exchanges where Ky lost the most health](.github/screenshots/feedback.png) |
| **Move usage** | **Recording settings** |
| ![Most used moves for Ky and Bridget with counts and percentages](.github/screenshots/usage.png) | ![High quality recording at 1080p and 60 fps with game audio](.github/screenshots/recording.png) |

| **Trends** | **Practice** |
| ![Openings and follow-ups for Ky](.github/screenshots/trends.png) | ![Training setup with a saved example](.github/screenshots/practice.png) |

</details>

## Getting started

For a new install, open **Settings → Updates** to check playback support, video tools and disk space. Choose **Check for updates** to check the app. Startup checks are optional. Review the download before choosing **Install and restart**.

Pick a replay. Roundcheck uses the local Steam save folder and replay index to find your side. Click either character to set it manually. You can already review inputs and add notes. For moves, damage and meter, close Strive, enable **Direct DLL** in Settings and click **Play via DLL**. Use **Reuse log** next time.

Direct playback loads a DLL into a separate offline Strive session. It requires the [supported Steam build](src/strive.rs) and leaves the game folder alone. Keep it off for the regular replay menus.

For recording and video preview, run `Install FFmpeg.cmd` once or use your own [FFmpeg](https://ffmpeg.org/download.html) build. In **Settings → Recording**, choose **Record video**. Try **1080p, 60 fps, High**. Game audio is optional.

Choose **Export & files** to save an eight-second clip or share a coaching summary. Compact clips use up to 720p. Video can contain player names. Check the clip before sharing.

Want to record automatically? Choose **Live matches** or **After playing** in **Settings → Automatic**. You can limit disk use and keep copies of new replays. Everything starts off.

[Recording and troubleshooting](COMPANION.md) | [Build and update](DEVELOPMENT.md) | [MIT license](LICENSE)

## Credits

Thanks to [ENVYFGC](https://github.com/ENVYFGC) for [GGSTheater](https://github.com/ENVYFGC/GGSTheater) and [StriveLabs](https://github.com/ENVYFGC/StriveLabs). Their replay format and scene setup research made direct playback possible.

- [Afterimage](https://github.com/Soejii/afterimage), [StriveFrameViewer](https://github.com/Sevoii/StriveFrameViewer) and [Spaghetti Lab](https://github.com/TimesUp94/spaghettilab) for replay logging, inputs and character states.
- [Dustloop](https://www.dustloop.com/w/GGST) and [Strive Plus](https://github.com/WistfulHopes/Guilty-Gear-Strive-Plus) for move references.
- [Puddle Farm](https://github.com/nemasu/puddle-farm), [ggst-api-rs](https://github.com/xynxynxyn/ggst-api-rs) and [Totsugeki](https://github.com/optix2000/totsugeki) for match history formats.

Unofficial fan project. Guilty Gear and character artwork © ARC SYSTEM WORKS. Optional portraits and minis come from the [official roster](https://www.guiltygear.com/ggst/en/character/) and [Fan Kit](https://www.guiltygear.com/ggst/en/fankit/). [Lucy fan content guidelines](https://www.cdprojektred.com/en/fan-content) | [Notices](NOTICES.txt)
