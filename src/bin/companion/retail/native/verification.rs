use super::{Result, queue};
use serde_json::{Value, json};
use std::path::Path;

fn flags(key: u16) -> Option<u16> {
    let directions = [0, 6, 2, 10, 4, 0, 8, 5, 1, 9];
    Some(key & !15 | directions.get(usize::from(key & 15))?)
}

pub(super) fn compare(streams: &[Vec<u8>; 2], path: &Path) -> Result<[Value; 2]> {
    let csv = queue::read(path, queue::CSV_LIMIT)?;
    compare_bytes(streams, &csv)
}

fn compare_bytes(streams: &[Vec<u8>; 2], csv: &[u8]) -> Result<[Value; 2]> {
    let mut lines = std::str::from_utf8(csv)?.lines();
    lines.next().ok_or("Missing observation header")?;
    let mut seen = streams.each_ref().map(|stream| {
        let mut frames = vec![];
        for &[a, b, c, d] in stream.as_chunks::<4>().0 {
            let mask = flags(u16::from_le_bytes([a, b]));
            frames.extend(std::iter::repeat_n(
                (mask, None, false),
                u16::from_le_bytes([c, d]) as usize,
            ));
        }
        frames
    });
    for line in lines {
        let fields: Vec<_> = line.split(',').collect();
        for (seat, frames) in seen.iter_mut().enumerate() {
            let clock: usize = fields.get(2 + seat).ok_or("Missing clock")?.parse()?;
            let mask: u16 = fields.get(4 + seat * 5).ok_or("Missing input")?.parse()?;
            // The read cursor points just beyond the input in the current tick.
            if let Some((_, previous, conflict)) =
                clock.checked_sub(1).and_then(|i| frames.get_mut(i))
            {
                *conflict |= previous.replace(mask).is_some_and(|p| p != mask);
            }
        }
    }
    Ok(seen.map(|frames| {
        let mut agreed = 0;
        let mut conflicts = 0;
        let mut missing = 0;
        let mut different = 0;
        for (expected, actual, conflict) in frames {
            if conflict {
                conflicts += 1;
            } else if actual.is_none() {
                missing += 1;
            } else if actual == expected {
                agreed += 1;
            } else {
                different += 1;
            }
        }
        json!({"agreed":agreed,"conflicts":conflicts,"missing":missing,"different":different})
    }))
}

fn reusable(dir: &Path, hash: &str, reference: &super::Reference) -> Result<bool> {
    let receipt: Value =
        serde_json::from_slice(&queue::read(&dir.join("verified-inputs.json"), 16384)?)?;
    if receipt["version"] != 1
        || receipt["bothInputStreamsMatched"] != true
        || receipt["observationFinished"] != true
        || receipt["requestedSha256"] != hash
        || receipt["frames"] != json!(reference.frames)
        || receipt["battleVersion"] != reference.version
        || receipt["characters"] != json!(reference.characters)
        || receipt["stage"] != reference.stage
    {
        return Ok(false);
    }
    let csv = queue::read(&dir.join("observed.csv"), queue::CSV_LIMIT)?;
    if receipt["observedSha256"] != queue::digest(&csv) {
        return Ok(false);
    }
    let comparison = compare_bytes(&reference.streams, &csv)?;
    Ok(receipt["clockComparison"] == json!(comparison)
        && comparison
            .iter()
            .all(|seat| seat["missing"] == 0 && seat["different"] == 0 && seat["agreed"] != 0))
}

pub(super) fn cached(
    root: &Path,
    hash: &str,
    reference: &super::Reference,
) -> Result<Option<String>> {
    let mut candidates = Vec::new();
    let root = root.join("observations");
    if !root.try_exists()? || !root.symlink_metadata()?.is_dir() {
        return Ok(None);
    }
    for entry in std::fs::read_dir(root)?.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if id.len() == 32
            && id.bytes().all(|c| c.is_ascii_hexdigit())
            && entry.file_type().is_ok_and(|t| t.is_dir())
            && let Ok(time) = entry.metadata().and_then(|m| m.modified())
        {
            candidates.push((time, id, entry.path()));
        }
    }
    candidates.sort_unstable();
    for (_, id, dir) in candidates.into_iter().rev() {
        super::pad::check()?;
        if reusable(&dir, hash, reference).unwrap_or(false) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuse_checks_both_clocks_digest_and_completion() {
        let root = std::env::temp_dir().join(queue::id());
        let id = queue::id();
        let dir = root.join("observations").join(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let reference = super::super::Reference {
            streams: [vec![5, 0, 1, 0], vec![8, 0, 1, 0]],
            frames: [1, 1],
            characters: [1, 20],
            stage: 7,
            version: 41,
        };
        for (clock, mask, finished, expected) in [
            (1, 1, true, true),
            (1, 1, false, false),
            (0, 1, true, false),
            (1, 2, true, false),
        ] {
            let csv = format!("header\n1,0,1,{clock},0,0,0,0,0,{mask}\n");
            let comparison = compare_bytes(&reference.streams, csv.as_bytes()).unwrap();
            let receipt = json!({"version":1,"bothInputStreamsMatched":true,"observationFinished":finished,"requestedSha256":"abc","observedSha256":queue::digest(csv.as_bytes()),"frames":[1,1],"characters":[1,20],"stage":7,"battleVersion":41,"clockComparison":comparison});
            std::fs::write(dir.join("verified-inputs.json"), receipt.to_string()).unwrap();
            std::fs::write(dir.join("observed.csv"), csv).unwrap();
            assert_eq!(
                cached(&root, "abc", &reference).unwrap(),
                expected.then(|| id.clone())
            );
            assert!(cached(&root, "def", &reference).unwrap().is_none());
            std::fs::write(dir.join("observed.csv"), "changed").unwrap();
            assert!(cached(&root, "abc", &reference).unwrap().is_none());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn converts_all_directions_without_losing_buttons() {
        for (key, bits) in [0, 6, 2, 10, 4, 0, 8, 5, 1, 9].into_iter().enumerate() {
            assert_eq!(flags(0x8450 | key as u16), Some(0x8450 | bits));
        }
        assert_eq!(flags(0x0a), None);
    }
    #[test]
    fn each_clock_counts_once_and_disagreement_is_preserved() {
        let file = std::env::temp_dir().join(queue::id());
        std::fs::write(&file,"header\n1,0,0,0,0,0,0,0,0,0\n1,1,1,1,6,0,0,0,0,9\n1,1,1,1,6,0,0,0,0,4\n1,2,2,3,7,0,0,0,0,9\n").unwrap();
        let out = compare(&[vec![1, 0, 3, 0], vec![9, 0, 3, 0]], &file).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(
            out[0],
            json!({"agreed":1,"conflicts":0,"missing":1,"different":1})
        );
        assert_eq!(
            out[1],
            json!({"agreed":1,"conflicts":1,"missing":1,"different":0})
        );
    }
}
