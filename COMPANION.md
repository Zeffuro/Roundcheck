# Replay analysis and recording

Roundcheck reads numbered saves in `%LOCALAPPDATA%\GGST\Saved\SaveGames`. To switch accounts, use **Link replay folder** and pick one numbered save. Reviews follow the contents of a save even if the slot changes.

## Reviewing matches

1. Filter the list by matchup, result, version, log or video. The version button shows the newest battle version in your library. Older replays may no longer play in Strive.
2. Select your side. Automatic results use confirmed KOs. Click the result to override it.
3. Choose **Analyze** for a fresh observation, **Reuse log** to check for saved data first, or **Record video** for both a movie and a fresh log. Fresh playback runs at normal speed.
4. Check matches with Space or **Check shown**. Filtering keeps hidden matches checked. Enable **Direct DLL** for multiple matches. **Stop player** leaves unfinished items checked.
5. In **Frame log**, choose **Show video**, drag the graph or use the arrow keys. Space plays or pauses the silent preview. Timing is approximate. Open the MP4 externally for sound.

For automatic menu selection use the English menus, default keyboard controls and Saved Replay sorted by Match Date. Keep the game in focus. Direct playback skips those steps and requests an offscreen window. Steam can take focus during startup. Roundcheck asks its own offscreen replay window to close after each match.

## Video

Place `ffmpeg.exe` next to `companion.exe` or on PATH. The Windows build needs `gfxcapture` with window handle support and the `fd` output protocol. Run `companion.exe encoders` to test the available encoders without starting Strive.

**Auto** tries hardware AV1, then hardware H.264, then CPU H.264. Choose **Auto H.264** for broader player compatibility. The hardware options include NVIDIA, AMD and Intel.

| AV1 target at 60 fps | 720p | 1080p |
| --- | ---: | ---: |
| Compact | 1.2 Mbps | 3.6 Mbps |
| High | 6 Mbps | 11 Mbps |
| Max | 12 Mbps | 22 Mbps |

Compact can lose fine detail in motion. High and Max allow hardware encoders to spend more bits on busy scenes. Recording at 30 fps skips some game frames. For an already running game the window resolution limits available detail.

- **Game audio** captures Strive and its child processes through Windows process loopback on build 20348 or later. Check the game in Windows Volume Mixer if the result is silent. A failed audio track keeps the video and reports a warning. Recording never falls back to the microphone or desktop mix. New analysis-only launches request no sound.
- **Mask upper HUD** blacks out the top 22% including health bars. Check for names elsewhere before sharing. Inputs and health subtitles are optional and separate from the picture.
- **Choose folder** creates a `Roundcheck recordings` subfolder for future recordings. Previous locations remain searchable. **Use default** returns to `%LOCALAPPDATA%\Roundcheck\roundcheck-data`. Allow extra space for temporary audio and a second copy of the video during muxing.

Use **Open recording folder** in Frame log to find `replay.mp4`. Keep `replay.ass` alongside it for subtitles. Keep `observed.csv`, `verified-inputs.json` and `video-ms.json` together for review. The log can contain repeated or missing samples even after both input buffers match.

## Sharing a match

**Copy for coach** copies a short brief. **Export slices** includes up to six 90-frame windows. **Export full data** includes both input tracks and all available paired samples. These exports omit names, profile links and notes. Check **Copy with notes** before sharing. Files stay local unless you share them.

Inputs are screen-relative. An attempted command can fail to become a move. HP losses can include chip or self-damage, and character positions alone cannot establish attack reach. Ask an experienced player to check the footage.

## Command line

```powershell
.\companion.exe play --slot 44 --direct --fast
.\companion.exe play --slot 44 --direct --record --height 1080 --fps 60 --quality high --overlay both --game-audio
.\companion.exe help
```

Use `--out DIR` to set the output root. Direct playback keeps the most recent prepared replay in `%LOCALAPPDATA%\Roundcheck\direct`. Keep that directory private.

The optional legacy `--theater DIR` route requires a separate [GGSTheater v1.1](https://github.com/ENVYFGC/GGSTheater/releases/tag/v1.1) installation. It can sign in, store a login token and change replay display settings. Only the explicit `companion mute` command changes the Windows game mute setting.
