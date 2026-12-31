mod digits;
mod screen;
mod stamp;

use super::{Game, Result, pad, progress, queue::Slot, target::Window};
use screen::{Frame, Reader, Word};
use stamp::Stamp;
use std::{
    thread,
    time::{Duration, Instant},
};

fn highlighted(frame: &Frame, words: &[Word], text: &str) -> bool {
    let rows = frame.red_rows();
    let [(top, bottom)] = rows.as_slice() else {
        return false;
    };
    if !(30..=72).contains(&(bottom - top)) {
        return false;
    }
    let mut line = words
        .iter()
        .filter(|w| w.y > *top && w.y < *bottom && (470..1450).contains(&w.x))
        .collect::<Vec<_>>();
    line.sort_by_key(|w| w.x);
    line.iter()
        .map(|w| w.text.as_str())
        .eq(text.split_whitespace())
}

fn tab(frame: &Frame) -> Option<usize> {
    let mut ids = (0..9).filter(|&i| {
        let [r, g, b] = frame.tone([165 + i * 181, 857, 140, 110]);
        let [r2, g2, b2] = frame.tone([165 + i * 181, 964, 140, 24]);
        r > 95 && r > g.max(b) + 49 && r2 > 85 && r2 > g2.max(b2) + 42
    });
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}
fn at(words: &[Word], label: &str, x: usize, y: usize) -> bool {
    words
        .iter()
        .any(|w| w.text == label && w.x.abs_diff(x) < 70 && w.y.abs_diff(y) < 22)
}
fn main_menu(frame: &Frame, words: &[Word]) -> Option<usize> {
    if !at(words, "collection", 1323, 975)
        || !at(words, "local", 598, 975)
        || !(at(words, "network", 235, 975) || at(words, "exit", 1686, 975))
    {
        return None;
    }
    tab(frame)
}

fn send(game: &Game, window: &Window, mode: u8, key: u8) -> Result<()> {
    pad::check()?;
    if window.background() || game.mode()?.map(|m| m.1) != Some(mode) {
        return Err("Strive lost focus or changed menus. Selection stopped.".into());
    }
    let scan = match key {
        b'D' => 0x20,
        b'A' => 0x1e,
        b'W' => 0x11,
        b'S' => 0x1f,
        b'O' => 0x18,
        b'U' => 0x16,
        b'L' => 0x26,
        13 => 0x1c,
        _ => return Err("Invalid menu key".into()),
    };
    window.menu_key(game, key, scan)?;
    thread::sleep(Duration::from_millis(380));
    Ok(())
}

fn selected(frame: &Frame) -> Option<usize> {
    let rows = frame.red_rows();
    let mut list = rows.iter().filter(|(top, bottom)| {
        *top >= 298 && *bottom <= 953 && (68..=90).contains(&(bottom - top))
    });
    let &(a, b) = list.next()?;
    if list.next().is_some() {
        return None;
    }
    let mid = (a + b) / 2;
    (0..7)
        .map(|i| 335 + (i * 923 + 5) / 10)
        .find(|y| mid.abs_diff(*y + 9) < 5)
}

fn read_stamp(
    reader: &Reader,
    digits: &digits::Digits,
    frame: &Frame,
    mid: usize,
) -> Result<Option<Stamp>> {
    let words = reader.words(frame, [1297, mid - 22, 280, 46], 1)?;
    let mut dates = words.iter().filter_map(|w| stamp::date(&w.text));
    let Some(date) = dates.next() else {
        return Ok(None);
    };
    if dates.next().is_some() {
        return Ok(None);
    }
    let mut votes = std::collections::BTreeMap::new();
    for level in [90, 120, 145, 175] {
        if let Some(time) = digits.time(frame, mid, level) {
            *votes.entry(time).or_insert(0) += 1;
        }
    }
    Ok(votes
        .into_iter()
        .find(|(_, count)| *count >= 3)
        .map(|(time, _)| Stamp(date, time)))
}

fn view_prompt(frame: &Frame, words: &[Word]) -> bool {
    highlighted(frame, words, "view replay")
        && at(words, "view", 539, 468)
        && at(words, "replay", 614, 470)
        && at(words, "lock", 541, 520)
        && at(words, "close", 544, 679)
}

pub(super) fn navigate(game: &Game, window: &Window, slot: &Slot, timeout: Duration) -> Result<()> {
    let reader = Reader::new()?;
    let start = Instant::now();
    window.foreground()?;
    let expected = Stamp::from_save(slot.modified)?;
    let digits = digits::Digits::new();
    let mut next = None;
    let mut entering_replay = false;
    let mut visited = std::collections::BTreeSet::new();
    let mut title_presses = 0;
    let mut title_ready = None;
    let mut intro = false;
    let mut opened = false;
    let mut dismissed = false;
    let mut returned = false;
    let mut search = stamp::Search::default();
    let mut progress = Instant::now();
    while start.elapsed() < timeout {
        pad::check()?;
        if window.background() {
            return Err("Lost Strive focus during replay selection.".into());
        }
        if progress.elapsed() > Duration::from_secs(45) {
            return Err(
                "Menu not recognized. Open Saved Replay sorted by Match Date, or use --manual."
                    .into(),
            );
        }
        let mode = game.mode()?.map(|m| m.1);
        if opened && mode != Some(23) {
            return Err("Replay menu closed before starting playback.".into());
        }
        match mode {
            Some(1) if !intro && title_presses == 0 => {
                println!("Skipping Strive opening cinematic.");
                send(game, window, 1, 13)?;
                intro = true;
                progress = Instant::now();
            }
            Some(31) if title_presses < 2 => {
                let frame = screen::capture(window)?;
                let words = reader.words(&frame, [480, 650, 960, 300], 1)?;
                if !at(&words, "main", 812, 786) || !at(&words, "menu", 931, 786) {
                    title_ready = None;
                } else if title_ready.get_or_insert_with(Instant::now).elapsed()
                    >= Duration::from_millis(1600)
                    && (title_presses == 0 || progress.elapsed() > Duration::from_secs(5))
                {
                    progress::stage("Opening Strive main menu. Keep Strive in focus.");
                    send(game, window, 31, 13)?;
                    title_presses += 1;
                    title_ready = None;
                    progress = Instant::now();
                }
            }
            Some(14) if entering_replay => {}
            Some(14) => {
                let frame = screen::capture(window)?;
                let words = reader.words(&frame, [0, 850, 1920, 180], 1)?;
                if let Some(id) = main_menu(&frame, &words)
                    && tab(&screen::capture(window)?) == Some(id)
                {
                    if next.is_some_and(|expected| expected != id) {
                        return Err("Main menu did not advance to the expected tab.".into());
                    }
                    if id == 6 {
                        let items = reader.words(&frame, [0, 480, 1920, 600], 1)?;
                        if at(&items, "replay", 1401, 585)
                            && at(&items, "view", 298, 1034)
                            && at(&items, "replays", 364, 1034)
                            && frame.same(&screen::capture(window)?, [270, 1015, 800, 48])
                        {
                            progress::stage(
                                "Opening Replay from Collection. Keep Strive in focus.",
                            );
                            send(game, window, 14, b'U')?;
                            entering_replay = true;
                            progress = Instant::now();
                            continue;
                        }
                        return Err("Select Replay in Collection.".into());
                    }
                    println!("Main menu tab {id}, moving toward Collection.");
                    let right = id < 6;
                    send(game, window, 14, if right { b'D' } else { b'A' })?;
                    progress = Instant::now();
                    next = Some(if right { id + 1 } else { id - 1 });
                }
            }
            Some(23) => {
                if opened && progress.elapsed() > Duration::from_secs(5) {
                    return Err("Expected View Replay prompt did not appear.".into());
                }
                let frame = screen::capture(window)?;
                if frame
                    .red_rows()
                    .iter()
                    .any(|&(a, b)| a > 400 && b < 700 && (30..=72).contains(&(b - a)))
                {
                    let items = reader.words(&frame, [440, 360, 1040, 360], 1)?;
                    if view_prompt(&frame, &items) {
                        if opened {
                            slot.unchanged()?;
                        }
                        let current = screen::capture(window)?;
                        if !view_prompt(&current, &items)
                            || !frame.same(&current, [480, 420, 955, 280])
                        {
                            return Err("Replay action changed. Selection stopped.".into());
                        }
                        if opened {
                            println!("Starting View Replay.");
                            send(game, window, 23, b'U')?;
                            return Ok(());
                        }
                        if !dismissed {
                            println!("Closing previous replay menu to verify the selected row.");
                            send(game, window, 23, b'O')?;
                            dismissed = true;
                            continue;
                        }
                    }
                    if !returned
                        && !opened
                        && highlighted(&frame, &items, "return to replay list")
                        && at(&items, "again", 629, 576)
                        && at(&items, "main", 540, 627)
                        && frame.same(&screen::capture(window)?, [480, 480, 955, 176])
                    {
                        progress = Instant::now();
                        returned = true;
                        println!("Returning to Replay List.");
                        send(game, window, 23, b'U')?;
                        continue;
                    }
                    return Err("The highlighted command could not be verified.".into());
                }
                if opened {
                    thread::sleep(Duration::from_millis(150));
                    continue;
                }
                let words = reader.words(&frame, [0, 0, 1920, 300], 1)?;
                if at(&words, "replay", 353, 106)
                    && at(&words, "theater", 584, 106)
                    && let Some(label) = words.iter().find(|w| w.y.abs_diff(230) < 20 && w.x < 370)
                {
                    let heading = words
                        .iter()
                        .filter(|w| w.y.abs_diff(230) < 20 && w.x < 650)
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if label.text == "saved"
                        && at(&words, "replay", 271, 236)
                        && at(&words, "match", 250, 267)
                        && at(&words, "date", 318, 267)
                        && at(&words, "sort", 150, 267)
                        && let Some(mid) = selected(&frame)
                    {
                        let actual = read_stamp(&reader, &digits, &frame, mid)?.ok_or(
                            "Cannot read the highlighted match date and time. Use --manual.",
                        )?;
                        if actual == expected {
                            slot.unchanged()?;
                        }
                        let current = screen::capture(window)?;
                        if selected(&current) != Some(mid)
                            || !frame.same(&current, [100, 208, 410, 70])
                            || !frame.same(&current, [1280, mid - 22, 290, 46])
                        {
                            return Err("Saved row changed".into());
                        }
                        if actual == expected {
                            progress::stage(
                                "Opening matching saved replay row. Keep Strive in focus.",
                            );
                            send(game, window, 23, b'U')?;
                            opened = true;
                        } else {
                            send(game, window, 23, search.step(actual, expected)?)?;
                        }
                        progress = Instant::now();
                        continue;
                    }
                    if [
                        "recommended",
                        "search",
                        "ranking",
                        "follow",
                        "favorite",
                        "latest",
                        "player",
                    ]
                    .contains(&label.text.as_str())
                        && !visited.contains(&heading)
                        && frame.same(&screen::capture(window)?, [100, 208, 410, 50])
                    {
                        println!("Advancing from {} replay tab.", label.text);
                        send(game, window, 23, b'L')?;
                        visited.insert(heading);
                        progress = Instant::now();
                    }
                }
            }
            Some(0 | 1 | 31) | None => {}
            _ => return Err("Start from the title, main menu or Saved Replay.".into()),
        }
        thread::sleep(Duration::from_millis(220));
    }
    Err("Could not recognize the Strive menu before timeout.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn band(top: usize, bottom: usize) -> Frame {
        let mut frame = Frame {
            w: 960,
            h: 540,
            pixels: vec![0; 960 * 540],
        };
        frame.pixels[top / 2 * 960..(bottom / 2 + 1) * 960].fill(0xff0000);
        frame
    }
    #[test]
    fn only_the_highlighted_view_action_is_confirmed() {
        let words = [
            ("view", 539, 468),
            ("replay", 614, 470),
            ("lock", 541, 520),
            ("delete", 549, 627),
            ("replay", 634, 629),
            ("close", 544, 679),
        ]
        .map(|(text, x, y)| Word {
            text: text.into(),
            x,
            y,
        });
        let view = band(444, 488);
        let delete = band(604, 648);
        assert!(view_prompt(&view, &words));
        assert!(!view_prompt(&delete, &words));
        assert!(!view_prompt(&view, &words[..2]));
        assert!(!view.same(&delete, [480, 420, 955, 280]));
        assert_eq!(selected(&view), None);
    }
    #[test]
    fn selection_requires_one_aligned_row() {
        let mut frame = band(304, 384);
        assert_eq!(selected(&frame), Some(335));
        frame.pixels[198 * 960..239 * 960].fill(0xff0000);
        assert_eq!(selected(&frame), None);
        assert_eq!(selected(&band(334, 414)), None);
    }
}
