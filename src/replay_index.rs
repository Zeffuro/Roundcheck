use crate::{
    replay::decode_save,
    strive::replay::{INFO_SIZE, index::*},
};
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::OnceLock,
};

fn rival(row: &[u8], side: usize) -> Option<u64> {
    // Compare profiles only within this process. Never retain the profile string.
    static KEY: OnceLock<RandomState> = OnceLock::new();
    let profile = |seat: usize| {
        let field = &row[PROFILE + seat * PLAYER_STRIDE..][..PROFILE_SIZE];
        field.iter().position(|&b| b == 0).map(|end| &field[..end])
    };
    let other = profile(1 - side)?;
    if other.is_empty() || Some(other) == profile(side) {
        return None;
    }
    Some(KEY.get_or_init(RandomState::new).hash_one(other))
}

struct Entry {
    side: Option<usize>,
    rival: Option<u64>,
    characters: [u8; 2],
    version: u32,
    saved_ms: u64,
}

pub struct ReplayIndex(HashMap<u32, Option<Entry>>);

impl ReplayIndex {
    pub fn from_save(bytes: &[u8], folder: &str) -> Option<Self> {
        const STEAM_INDIVIDUAL: u64 = 76561197960265728;
        let account = folder.parse::<u32>().ok()?;
        if account == 0 || account.to_string() != folder {
            return None;
        }
        let local = STEAM_INDIVIDUAL + u64::from(account);
        let data = decode_save(bytes).ok()?;
        if data.len() != SIZE {
            return None;
        }

        let mut slots = HashMap::new();
        for row in data[FIRST_SLOT..].as_chunks::<INFO_SIZE>().0 {
            let number = u32::from_le_bytes(row[..4].try_into().ok()?);
            let saved = u64::from_le_bytes(row[SAVED_AT..][..8].try_into().ok()?);
            if number >= SLOTS as u32 || saved == 0 {
                continue;
            }
            let players = [0, PLAYER_STRIDE];
            let side = match players.map(|p| row[ACCOUNT + p..][..8] == local.to_le_bytes()) {
                [true, false] => Some(0),
                [false, true] => Some(1),
                _ => None,
            };
            let entry = Entry {
                rival: side.and_then(|p| rival(row, p)),
                side,
                characters: players.map(|p| row[CHARACTER + p]),
                version: u32::from_le_bytes(row[VERSION..][..4].try_into().ok()?),
                saved_ms: saved / 10_000,
            };
            slots
                .entry(number)
                .and_modify(|e| *e = None)
                .or_insert(Some(entry));
        }
        Some(Self(slots))
    }

    /// The index uses local wall-clock ticks since year 1. Slots rotate independently.
    pub fn identify(
        &self,
        slot: u32,
        characters: [u8; 2],
        version: u32,
        local_ms_since_year_one: u64,
    ) -> Option<(usize, Option<u64>)> {
        let row = self.0.get(&slot)?.as_ref()?;
        if row.characters != characters
            || row.version != version
            || row.saved_ms.abs_diff(local_ms_since_year_one) > 1000
        {
            return None;
        }
        Some((row.side?, row.rival))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEN: u64 = 63_930_000_000_000;
    fn fixture(players: [u64; 2]) -> Vec<u8> {
        let mut bytes = vec![0; 16 + SIZE];
        bytes[..4].copy_from_slice(b"REPL");
        let row = &mut bytes[16 + FIRST_SLOT + 3 * INFO_SIZE..];
        row[..4].copy_from_slice(&12u32.to_le_bytes());
        for (i, id) in players.into_iter().enumerate() {
            row[ACCOUNT + i * PLAYER_STRIDE..][..8].copy_from_slice(&id.to_le_bytes());
            row[CHARACTER + i * PLAYER_STRIDE] = 1;
        }
        row[VERSION..][..4].copy_from_slice(&41u32.to_le_bytes());
        row[SAVED_AT..][..8].copy_from_slice(&(WHEN * 10_000).to_le_bytes());
        bytes
    }

    const ME: u64 = 76561197960265770;

    #[test]
    fn mirrors_require_a_unique_account_in_a_matching_slot() {
        for (ids, expected) in [
            ([ME, 0], Some(0)),
            ([0, ME], Some(1)),
            ([0, 0], None),
            ([ME, ME], None),
        ] {
            let index = ReplayIndex::from_save(&fixture(ids), "42").unwrap();
            assert_eq!(
                index.identify(12, [1, 1], 41, WHEN - 10),
                expected.map(|s| (s, None))
            );
            assert_eq!(index.identify(3, [1, 1], 41, WHEN), None);
            assert_eq!(index.identify(12, [1, 2], 41, WHEN), None);
            assert_eq!(index.identify(12, [1, 1], 40, WHEN), None);
            assert_eq!(index.identify(12, [1, 1], 41, WHEN + 1001), None);
        }
    }

    #[test]
    fn rematches_use_the_other_seat_and_skip_empty_or_shared_profiles() {
        let mut row = [0; INFO_SIZE];
        assert_eq!(rival(&row, 0), None);
        row[PROFILE] = b'a';
        let group = rival(&row, 1).unwrap();
        row[PROFILE] = b'b';
        row[PROFILE + PLAYER_STRIDE] = b'a';
        assert_eq!(rival(&row, 0), Some(group));
        assert_ne!(rival(&row, 1), Some(group));
        row[PROFILE] = b'a';
        assert_eq!(rival(&row, 1), None);
    }

    #[test]
    fn ambiguous_and_unknown_formats_are_ignored() {
        let mut bytes = fixture([ME, 0]);
        for folder in ["", "0", "042", "profile", "4294967296"] {
            assert!(ReplayIndex::from_save(&bytes, folder).is_none());
        }
        let start = 16 + FIRST_SLOT + 3 * INFO_SIZE;
        bytes.copy_within(start..start + INFO_SIZE, start + INFO_SIZE);
        assert_eq!(
            ReplayIndex::from_save(&bytes, "42")
                .unwrap()
                .identify(12, [1, 1], 41, WHEN),
            None
        );
        bytes.pop();
        assert!(ReplayIndex::from_save(&bytes, "42").is_none());
    }
}
