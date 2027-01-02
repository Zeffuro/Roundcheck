# Replay analysis and recording

Roundcheck reads numbered saves in `%LOCALAPPDATA%\GGST\Saved\SaveGames`. The app checks for changes every two seconds and waits for a stable save. Keep playing while you review previous matches, add notes or check replays for later. Press F5 in Library for a full rescan. To switch accounts, use **⋯ → Link replay folder** and pick one numbered save. Reviews follow the contents of a save even if the slot changes.

## Reviewing matches

1. Filter the list by matchup, result, version, log or video. The Patch menu lists battle versions present in your saves. Older replays may no longer play in Strive.
2. Select your side. Automatic results use confirmed KOs. Choose **Auto** for verified scores or **Unset** to hide a score. A manual win or loss follows your side.
3. Choose **Analyze** for a fresh observation, **Reuse log** to check for saved data first, or **Record video** for both a movie and a fresh log. Fresh playback runs at normal speed.
4. Check matches with Space, Shift-click a range or use **⋯ → Check shown**. Filtering keeps hidden matches checked. Enable **Direct DLL** for multiple matches. **Stop player** leaves unfinished items checked.
5. Open **Review** to see paired video. Hover over the graph to preview a moment, click an event or drag to scrub. Space plays or pauses the preview. Each recording opens muted. Choose **Unmute** for recorded game audio. Use **0.5x** for slow motion or step through samples with the arrow keys. The two input rows below the graph use zero-based replay frames, which can differ from the game clock. Timing is approximate. Use the **Frame** panel to adjust video alignment one frame at a time. Roundcheck saves the correction for that capture and applies it to exported clips. Reset restores the original timing.

For automatic menu selection use the English menus, default keyboard controls and Saved Replay sorted by Match Date. Keep the game in focus. Direct playback skips those steps. Keep the companion and launcher from the same build. Roundcheck temporarily clips the new game window during startup and checks its offscreen position before capture. Steam can still take focus and the game window may briefly appear. Strive can update its system saves even in offline playback. Roundcheck asks its own offscreen replay window to close after each match.

Open **Frame** for each player’s hitstop and blockstun counters. **Normals** shows whether Strive enabled normal attacks. When several logs match, Roundcheck prefers one with timing and cancel data if both sides have no input differences and at most one missing or conflicting tick per thousand. Older logs only have estimates from observed actions. Startup, active windows, gaps and recovery use the current move reference. Treat them as estimates. Conflicting actions and ambiguous variants can leave the timing blank.

In **Frame**, choose **Flags & cancels** to inspect both players. **Previous** and **Next** jump to observed follow-ups. A Chain flag requires contact and a matching move entry. Flex can also appear on a whiff. Contact includes blocks. Flags describe the preceding attack and cannot confirm the exact cancel target. Check meter and character restrictions before trying a route.

Open **Guard** to compare each player's next recorded action and the first HP drop within 15 game frames of the last guard loop. Choose a row to jump there. Missing or conflicting frames can shorten the comparison. These observations alone cannot confirm a punish or frame advantage.

Choose **Data** on a Guard row to see the opposing move's listed advantage on block. Positive numbers favor that player. Dustloop values assume the move was blocked and can differ with the patch, spacing, active frame and cancels. The movement comparison shows when each player actually walked or entered an idle stance. When the log shows both players regaining normal attacks, **Normals** gives their measured difference. For example, P1 +3f means P1 regained normals three game frames earlier. Cancels, movement and other actions can become available at different times. Try the suggested normals in training mode to check their reach and timing.

In **Activity → Moves**, choose **Variants** when available. Select a row to inspect the recorded inputs and preceding moves. **Unresolved** filters to ambiguous starts. A question mark flags an input pattern or a conflicting reading that could not identify the variant. Inputs here use facing-relative numpad notation with repeated holds collapsed. Tick offsets count back from the recorded start. Full match JSON includes both players' evidence.

## Trends

Select **Session summary** in Library or **Latest session** in Trends. The newest local replay date sets the session, even if those matches still need logs. The other filters stay in effect. Each topic shows the most frequent group with an eligible example.

Choose the full library, the selected matchup, pinned games or checked games. Pins stay with the match after restarting Roundcheck. Checking a replay adds it to the current batch. Only verified logs with a detected or manually chosen side count. Use **Checked** to isolate a patch or session. Results follow your overrides. A question mark means the result is unknown.

- **Conversions** counts a recognized move at an HP drop followed by a fresh hit reaction within two game frames. The rate measures how often another move starts and damage follows within 60 frames while the reaction continues. Finishing openers and incomplete windows stay out of the rate.
- **Habits** finds moves where the opponent was guarding, then hit you as your move ended. **Defense** ranks opposing openers by frequency. These observations cannot prove a punish or a guaranteed combo.
- **Spacing** groups opening hits by horizontal gap relative to round start. **Resources** shows your gauges before confirmed round losses.
- **Rematches** compares the first and later results against repeat profiles in the selection. Group numbers can change with the selection. Roundcheck compares profiles in memory and leaves them out of summaries.

Click a row to open the original frame log. **Next** cycles examples. **Copy summary** copies the current table without notes or player identities.

## Practice

**Save drill** records an example and its training setup. For a tracked drill, the baseline covers the example's local date, matchup and patch. Later dates use the same side, evidence and result filters. Checked and pinned sets follow your current selection. Changes to the move reference revision or a baseline side require a new drill.

Use **Review** beside the comparison to inspect a later game. Add a question, target or notes and mark the drill resolved yourself. Examples without a measurable event stay available for manual review.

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

Use **Export & files → Open recording folder** in Review to find `replay.mp4`. Keep `replay.ass` alongside it for subtitles. Keep `observed.csv`, `verified-inputs.json` and `video-ms.json` together for review. The log can contain repeated or missing samples even after both input buffers match.

In Review, choose **Export & files → Clip 8s around cursor** to save an MP4 in the recordings folder under `Clips`. Choose original size or up to 720p. You can omit inputs and HP, add a switchable subtitle track or burn them permanently into the picture. Clips keep recorded audio even when the preview is muted. Check for visible names before sharing.

## Automatic recording

Leave Roundcheck open and pick a mode in **Settings → Automatic**. Both use your recording quality, folder and audio settings.

- **Live matches** watches the Strive window without loading a DLL. FFmpeg continuously encodes a rolling buffer on disk, keeping about five seconds before the match HUD appears. This can include menus. HUD detection is experimental and can miss or split matches. Game audio is optional. Clips have no frame log or subtitles.
- **After playing** queues new saves while you play. Twelve seconds after Strive closes, Roundcheck starts offline playback with Direct DLL for video and frame logs. Pending jobs survive a restart. Choose **Resume queue** under **Settings → Automatic**. Enable replay copies to keep a queued save available if Strive reuses its slot.

Live clips include a small `health.json` with estimates from both health bars sampled five times a second, even when names are hidden. Roundcheck checks unpaired clips again as saves and logs arrive. It compares duration and save time, or both health histories when a log is available. These links are estimates. Use **Export & files** to play, unlink or pair a clip yourself. Unlinking prevents automatic relinking. Use offline playback for frame accuracy.

Set a video count, a size limit or both. **Replay archive** keeps a separate number of save copies. After a new save, Roundcheck removes the oldest eligible automatic files in that folder first. It skips protected, changed, busy and newest files, so disk usage can exceed the limit. **Export & files → Protect automatic files** keeps a match outside the limits. Original saves, manual recordings, notes and logs stay in place.

## Sharing a match

In **Export & files → Share for coaching**, copy a short summary or save a file. **Moment JSON** includes up to six 90-frame windows. **Full match JSON** includes both input tracks and all available paired samples. These exports omit names and profile links. Notes are optional for summaries and moments. Check the preview before sharing. Files stay local unless you share them.

Inputs are screen-relative. An attempted command can fail to become a move. HP losses can include chip or self-damage, and character positions alone cannot establish attack reach. Ask an experienced player to check the footage.

## Command line

```powershell
.\companion.exe play --slot 44 --direct --fast
.\companion.exe play --slot 44 --direct --record --height 1080 --fps 60 --quality high --overlay both --game-audio
.\companion.exe help
```

Use `--out DIR` to set the output root. Direct playback keeps the most recent prepared replay in `%LOCALAPPDATA%\Roundcheck\direct`. Keep that directory private.

The optional legacy `--theater DIR` route requires a separate [GGSTheater v1.1](https://github.com/ENVYFGC/GGSTheater/releases/tag/v1.1) installation. It can sign in, store a login token and change replay display settings. Only the explicit `companion mute` command changes the Windows game mute setting.
