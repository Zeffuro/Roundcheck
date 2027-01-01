# Building Roundcheck

Use stable Rust for Windows x64 with the MSVC toolchain and Windows SDK.

```powershell
cargo build --locked --release --lib --bin companion --bin roundcheck-desktop
cargo build --locked --release --manifest-path direct/Cargo.toml
Copy-Item direct/target/release/roundcheck-launcher.exe,direct/target/release/roundcheck_direct.dll target/release
cargo test --locked
cargo test --locked --manifest-path direct/Cargo.toml
python tests/companion_windows.py
```

The optional preview test reads a local MP4 from `ROUNDCHECK_PREVIEW_VIDEO`. Run it with `cargo test --locked --bin roundcheck-desktop seek_and_stop_local_video -- --ignored`.

Run `python scripts/package.py` from the repository root to build the portable Windows ZIP and its SHA-256 checksum under `release`. It includes the optional direct player and dependency notices. The optional setup script downloads FFmpeg separately. To update it, verify Gyan's archive checksum, folder name, capture support and encoders together.

Run `powershell.exe -NoProfile -File tests/accessibility.ps1` after a Windows debug build to check the native controls in an offscreen preview. Close any existing preview first.

## Portable updates

Settings checks the latest stable release on GitHub. Keep the Windows ZIP name, top-level files and version in sync with `ui/setup.rs`. The app checks GitHub's SHA-256 digest and the archive layout before offering to restart. Test from an extracted ZIP in a writable local folder. Development builds can check for updates.

The previous installation stays in `.roundcheck-previous`. If replacement is interrupted, launch Roundcheck again. If the main executable is missing, run the copy in that backup folder. Keep both folders intact until recovery finishes. If recovery cannot verify every file, extract a fresh ZIP into another folder.

On Windows, `cargo test --locked --bin roundcheck-desktop published_forward_upgrade -- --ignored` checks the updater against two pinned release archives. It starts the upgraded preview on an isolated desktop and verifies the previous files and local data.

## Data updates

The desktop checks [roster.json](data/roster.json) and [moves.json](data/moves.json) daily. Valid updates take effect on restart. Both files have embedded fallbacks. Append fighters in verified numeric replay ID order. Keep existing rows unchanged. Use `null` for missing mini artwork. Never infer IDs from website order. Changes to native playback require a build.

For missing moves, select a replay with a frame log and choose **Export & files → Export unmapped moves**. Check the inputs and timestamps against gameplay before promoting a hint. Keep rows sorted by fighter and state, preserve verified mappings and increase the move revision.

[The move audit](scripts/check-moves.mjs) compares current Dustloop commands with reviewed snapshots of Spaghetti Lab and StriveLabs. Pinned commits keep the comparison reproducible. Review upstream changes before advancing the pins. “Corroborated” means a Strive Plus declaration supports an inferred Lab mapping. Tentative hints, unresolved states and execution phases stay out of move totals.

## Game updates

1. Run `node check-sources.mjs` for patch and roster changes. Run `node scripts/check-moves.mjs --gaps` to audit move mappings. Check the [official notes](https://www.guiltygear.com/ggst/en/news/post-category/patch/) and character IDs before updating the roster. Dustloop lists expire after seven days and optional character art after 30 days.
2. Keep the Steam build, executable digest and native offsets together in [strive.rs](src/strive.rs). Check [replay and request layouts](src/strive/replay.rs) against both save decoding and the offline player. The launcher and companion share the same build check. A new hash alone does not establish compatibility. Verify the scene API, input streams, entity layout and controller fields against the new build before enabling it.
3. Check save decoding separately in [replay.rs](src/replay.rs) and [replay_loader.rs](src/replay_loader.rs). Confirm the layout of both input tracks, stage, characters and round counter. Retain tests for previous saves.
4. Test one known offline replay. Compare both loaded inputs, KO frames, HP, meters and move names against gameplay. Check the [StriveLabs player fields](https://github.com/ENVYFGC/StriveLabs/blob/6f61c8e061095e647f2f1507da8139fb4ad193f1/include/game/arcsys.h) against the current build. Verify frozen action time during hitstop, blockstun expiry and the normal attack flag on both sides. Include a cancel where the flag stays off. Verify the [attack and move flags](https://github.com/ENVYFGC/StriveLabs/blob/6f61c8e061095e647f2f1507da8139fb4ad193f1/include/game/arcsys.h#L671-L745) separately on hits, blocks and whiffs. Check the move count and stride before trusting Chain and Flex matches. Test video, audio, cancellation and shutdown before queueing multiple matches. Keep unsupported live builds disabled.

## Offline host

The desktop and direct launcher do not require the optional [host interface](native/roundcheck.h). A developer host uses `roundcheck.dll` to provide one frame per simulation step. Call `rc_poll` while idle, validate the requested slot and hash, then call `rc_frame` for each step. Finish with `rc_finish` using an independent frame count or call `rc_abort` on cancellation. Only this integration supports speed calibration with `companion run --speed auto`.
