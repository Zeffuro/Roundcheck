# Replay analysis and recording

Roundcheck reads numbered saves in `%LOCALAPPDATA%\GGST\Saved\SaveGames`. The app checks for changes every two seconds and waits for a stable save. Keep playing while you review previous matches, add notes or check replays for later. Press F5 in Replays for a full rescan. To switch accounts, use **⋯ → Link replay folder** and pick one numbered save. Reviews follow the contents of a save even if the slot changes.

## Reviewing matches

1. Filter the list by matchup, result, version, log or video. The Patch menu lists battle versions present in your saves. Older replays may no longer play in Strive.
2. Select your side. Automatic results use confirmed KOs. Choose **Auto** for verified scores or **Unset** to hide a score. A manual win or loss follows your side.
3. Choose **Analyze** for a fresh observation, **Reuse log** to check for saved data first, or **Record video** for both a movie and a fresh log. Fresh playback runs at normal speed.
4. Check matches with Space, Shift-click a range or use **⋯ → Check shown**. Filtering keeps hidden matches checked. Enable **Direct DLL** for multiple matches. **Stop player** leaves unfinished items checked.
5. Open **Frame log** to see paired video. Hover over the graph to preview a moment, click an event or drag to scrub. Space plays or pauses the silent preview. Use **0.5x** for slow motion or step through samples with the arrow keys. The two input rows below the graph use zero-based replay frames, which can differ from the game clock. Timing is approximate. Open the MP4 externally for sound.

For automatic menu selection use the English menus, default keyboard controls and Saved Replay sorted by Match Date. Keep the game in focus. Direct playback skips those steps and requests an offscreen window. Steam can take focus during startup. Roundcheck asks its own offscreen replay window to close after each match.

## Video

Run `Install FFmpeg.cmd` from the extracted ZIP. It downloads [Gyan's FFmpeg 9.1 Essentials build](https://www.gyan.dev/ffmpeg/builds/), verifies the archive and extracts only `ffmpeg.exe` beside Roundcheck. It leaves existing files and PATH alone. For offline setup, put the original `ffmpeg-9.1-essentials_build.zip` beside the script first. FFmpeg has its [own license](https://ffmpeg.org/legal.html).

You can also place `ffmpeg.exe` next to `companion.exe` or on PATH. The Windows build needs `gfxcapture` with window handle support and the `fd` output protocol. Run `companion.exe encoders` to test the available encoders without starting Strive.

**Auto** tries hardware AV1, then hardware H.264, then CPU H.264. Choose **Auto H.264** for broader player compatibility. The hardware options include NVIDIA, AMD and Intel.

| AV1 target at 60 fps | 720p | 1080p |
| --- | ---: | ---: |
| Compact | 1.2 Mbps | 3.6 Mbps |
| High | 6 Mbps | 11 Mbps |
| Max | 12 Mbps | 22 Mbps |

Compact can lose fine detail in motion. High and Max allow hardware encoders to spend more bits on busy scenes. Recording at 30 fps skips some game frames. For an already running game the window resolution limits available detail.

- **Game audio** captures Strive and its child processes through Windows process loopback on build 20348 or later. Check the game in Windows Volume Mixer if the result is silent. A failed audio track keeps the video and reports a warning. Recording never falls back to the microphone or desktop mix. New analysis-only launches request no sound.
- **Hide player names** blacks out the top 22% including health bars. Check for names elsewhere before sharing. Inputs and health subtitles are optional and separate from the picture.
- **Choose folder** creates a `Roundcheck recordings` subfolder for future recordings. Previous locations remain searchable. **Use default** returns to `%LOCALAPPDATA%\Roundcheck\roundcheck-data`. Allow extra space for temporary audio and a second copy of the video during muxing.

Use **Export & files → Open recording folder** in Frame log to find `replay.mp4`. Keep `replay.ass` alongside it for subtitles. Keep `observed.csv`, `verified-inputs.json` and `video-ms.json` together for review. The log can contain repeated or missing samples even after both input buffers match.

## Sharing a match

**Export & files** groups the local export options. **Copy for coach** copies a short brief. **Export slices** includes up to six 90-frame windows. **Export full data** includes both input tracks and all available paired samples. These exports omit names, profile links and notes. Check **Copy with notes** before sharing. Files stay local unless you share them.

Inputs are screen-relative. An attempted command can fail to become a move. HP losses can include chip or self-damage, and character positions alone cannot establish attack reach. Ask an experienced player to check the footage.

## Command line

```powershell
.\companion.exe play --slot 44 --direct --fast
.\companion.exe play --slot 44 --direct --record --height 1080 --fps 60 --quality high --overlay both --game-audio
.\companion.exe help
```

Use `--out DIR` to set the output root. Direct playback keeps the most recent prepared replay in `%LOCALAPPDATA%\Roundcheck\direct`. Keep that directory private.

The optional legacy `--theater DIR` route requires a separate [GGSTheater v1.1](https://github.com/ENVYFGC/GGSTheater/releases/tag/v1.1) installation. It can sign in, store a login token and change replay display settings. Only the explicit `companion mute` command changes the Windows game mute setting.
