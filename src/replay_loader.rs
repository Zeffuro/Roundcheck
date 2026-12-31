pub use crate::strive::replay::{LOAD_SIZE, REPLAY_OFFSET};
use crate::strive::{
    replay::{
        INFO_OFFSET, INFO_SIZE, MAX_RUNS, MEMBERS, REPLAY_SIZE, RUN_OFFSET, SLOT_SIZE, TEAM_SIZE,
        TEAMS, request, saved,
    },
    scene,
};
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub enum PrepareError {
    ShortReplay,
    InvalidInfoSize,
    OutOfBounds,
}

impl fmt::Display for PrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ShortReplay => "incomplete GGST replay buffer",
            Self::InvalidInfoSize => "replay info must be exactly 0x2B8 bytes",
            Self::OutOfBounds => "replay field outside the buffer",
        })
    }
}

impl std::error::Error for PrepareError {}

#[derive(Debug)]
pub struct PreparedReplay {
    pub load_buffer: Vec<u8>,
    pub scene_request: [u8; request::SIZE],
    pub total_frames: u32,
}

impl PreparedReplay {
    pub fn replay(&self) -> &[u8] {
        &self.load_buffer[REPLAY_OFFSET..]
    }

    pub fn info(&self) -> &[u8] {
        &self.load_buffer[INFO_OFFSET..REPLAY_OFFSET]
    }
}

fn region(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], PrepareError> {
    bytes
        .get(offset..)
        .and_then(|tail| tail.get(..len))
        .ok_or(PrepareError::OutOfBounds)
}

fn total_frames(raw: &[u8]) -> Result<u32, PrepareError> {
    let runs = region(raw, RUN_OFFSET, MAX_RUNS * 4)?;
    Ok(crate::replay::runs(runs).map(|r| u32::from(r.count)).sum())
}

fn write_i32(bytes: &mut [u8], offset: usize, value: i32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

// Preserve constructor-owned fields and the three padding bytes after each slot.
pub fn fill_request(
    out: &mut [u8; request::SIZE],
    raw: &[u8],
    empty: i32,
) -> Result<(), PrepareError> {
    let raw = raw.get(..REPLAY_SIZE).ok_or(PrepareError::ShortReplay)?;
    out[request::CLEAR].fill(0);
    write_i32(out, request::KIND, request::REPLAY_KIND);
    write_i32(out, request::MODE, i32::from(scene::REPLAY));
    write_i32(out, request::STAGE, i32::from(raw[saved::STAGE]));
    let field = u16::from_le_bytes(raw[saved::FIELD_04..][..2].try_into().unwrap());
    write_i32(out, request::FIELD_9C, i32::from(field));
    for side in 0..TEAMS {
        for member in 0..MEMBERS {
            let offset = side * TEAM_SIZE + member * SLOT_SIZE;
            let source = &raw[saved::PLAYERS + offset..][..SLOT_SIZE];
            let slot = &mut out[request::PLAYERS + offset..][..SLOT_SIZE];
            let active = member == 0 && source[saved::CHARACTER] != saved::EMPTY;
            write_i32(
                slot,
                request::CHARACTER,
                if active {
                    i32::from(source[saved::CHARACTER])
                } else {
                    empty
                },
            );
            write_i32(
                slot,
                request::COLOR,
                if active {
                    i32::from(source[saved::COLOR] as i8)
                } else {
                    0
                },
            );
            write_i32(slot, request::RESERVED, 0);
            write_i32(
                slot,
                request::EXTRA,
                if active {
                    i32::from(source[saved::EXTRA])
                } else {
                    0
                },
            );
            write_i32(slot, request::FLAG, i32::from(source[saved::FLAG]));
            slot[request::LAST] = source[saved::LAST];
        }
    }
    Ok(())
}

pub fn prepare_replay(
    raw: &[u8],
    info: Option<&[u8]>,
    empty_character: u8,
) -> Result<PreparedReplay, PrepareError> {
    let raw = raw.get(..REPLAY_SIZE).ok_or(PrepareError::ShortReplay)?;
    if info.is_some_and(|bytes| bytes.len() != INFO_SIZE) {
        return Err(PrepareError::InvalidInfoSize);
    }
    let total_frames = total_frames(raw)?;
    let mut scene_request = [0; request::SIZE];
    fill_request(&mut scene_request, raw, i32::from(empty_character))?;
    let mut load_buffer = vec![0; LOAD_SIZE];
    if let Some(info) = info {
        load_buffer[INFO_OFFSET..REPLAY_OFFSET].copy_from_slice(info);
    }
    load_buffer[REPLAY_OFFSET..].copy_from_slice(raw);
    Ok(PreparedReplay {
        load_buffer,
        scene_request,
        total_frames,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: u8 = 0x27;

    #[test]
    fn constructor_bytes_outside_scene_fields_survive() {
        let raw = vec![0; REPLAY_SIZE];
        let mut out = [0xAB; request::SIZE];
        fill_request(&mut out, &raw, 39).unwrap();
        assert_eq!(out[0], 0xAB);
        assert_eq!(&out[0x21..0x24], &[0xAB; 3]);
        assert_eq!(&out[0xC0..0xC8], &[0; 8]);
        assert_eq!(out[0xC8], 0xAB);
        assert_eq!(&out[0x28..0x34], &[0; 12]);
    }

    #[test]
    fn scene_matches_both_teams_byte_for_byte() {
        let mut raw = vec![0xAA; REPLAY_SIZE];
        raw[1] = 0xFB;
        raw[4..6].copy_from_slice(&[0x34, 0xFE]);
        for (start, character, color, extra, flag, last) in [
            (0x10, 1, 0x80, 0xFA, 0xF1, 11),
            (0x28, 2, 1, 2, 0xF2, 12),
            (0x40, 3, 2, 3, 0xF3, 13),
            (0x58, 20, 0x7F, 4, 0xF4, 14),
            (0x70, 5, 4, 5, 0xF5, 15),
            (0x88, 6, 5, 6, 0xF6, 16),
        ] {
            raw[start] = character;
            raw[start + 1] = color;
            raw[start + 4] = extra;
            raw[start + 6] = flag;
            raw[start + 8] = last;
        }
        let prepared = prepare_replay(&raw, None, EMPTY).unwrap();
        let mut expected = [0u8; 0x200];
        expected[0x08] = 0x25;
        expected[0x0C] = 1;
        expected[0x10..0x14].copy_from_slice(&[0x80, 0xFF, 0xFF, 0xFF]);
        expected[0x18] = 0xFA;
        expected[0x24] = EMPTY;
        expected[0x3C] = EMPTY;
        expected[0x54] = 20;
        expected[0x58] = 0x7F;
        expected[0x60] = 4;
        expected[0x6C] = EMPTY;
        expected[0x84] = EMPTY;
        for (offset, flag, last) in [
            (0x1C, 0xF1, 11),
            (0x34, 0xF2, 12),
            (0x4C, 0xF3, 13),
            (0x64, 0xF4, 14),
            (0x7C, 0xF5, 15),
            (0x94, 0xF6, 16),
        ] {
            expected[offset] = flag;
            expected[offset + 4] = last;
        }
        expected[0x9C..0x9E].copy_from_slice(&[0x34, 0xFE]);
        expected[0xA0] = 0xFB;
        expected[0xB8] = 0x17;
        assert_eq!(prepared.scene_request, expected);
    }

    #[test]
    fn empty_primaries_keep_only_the_two_unconditional_fields() {
        let mut raw = vec![0; REPLAY_SIZE];
        for start in [0x10, 0x58] {
            raw[start..start + 9].copy_from_slice(&[0x3F, 0xFF, 1, 2, 3, 4, 0xFE, 6, 7]);
        }
        for empty in [EMPTY, 0xD2] {
            let prepared = prepare_replay(&raw, None, empty).unwrap();
            let mut slot = [0; 0x18];
            slot[0] = empty;
            slot[0x10] = 0xFE;
            slot[0x14] = 7;
            assert_eq!(prepared.scene_request[0x0C..0x24], slot);
            assert_eq!(prepared.scene_request[0x54..0x6C], slot);
        }
    }

    #[test]
    fn load_buffer_owns_exact_payload_and_borrows_both_regions() {
        let mut raw = vec![0x55; REPLAY_SIZE + 4];
        raw[REPLAY_SIZE - 1] = 0xAB;
        raw[REPLAY_SIZE..].fill(0xFF);
        let mut info = [0x99; 0x2B8];
        info[0] = 1;
        info[0x2B7] = 2;
        let prepared = prepare_replay(&raw, Some(&info), EMPTY).unwrap();
        assert_eq!(prepared.load_buffer.len(), 0x2C0 + REPLAY_SIZE);
        assert_eq!(prepared.load_buffer[..8], [0; 8]);
        assert_eq!(prepared.info(), info);
        assert_eq!(prepared.replay(), &raw[..REPLAY_SIZE]);
        assert!(std::ptr::eq(
            prepared.info(),
            &prepared.load_buffer[8..0x2C0]
        ));
        assert!(std::ptr::eq(
            prepared.replay(),
            &prepared.load_buffer[0x2C0..]
        ));

        let absent = prepare_replay(&raw, None, EMPTY).unwrap();
        assert_eq!(absent.load_buffer[..0x2C0], [0; 0x2C0]);
        assert_eq!(absent.info(), [0; 0x2B8]);
        assert_eq!(absent.replay(), prepared.replay());
    }

    #[test]
    fn only_a_zero_pair_terminates_little_endian_runs() {
        let mut raw = vec![0; REPLAY_SIZE];
        raw[0x252C..0x2540]
            .copy_from_slice(&[0, 0, 1, 2, 0, 1, 0, 0, 1, 0, 3, 0, 0, 0, 0, 0, 1, 0, 9, 0]);
        let prepared = prepare_replay(&raw, None, EMPTY).unwrap();
        assert_eq!(prepared.total_frames, 0x201 + 3);
        raw[0x252C..0x2530].fill(0);
        assert_eq!(prepare_replay(&raw, None, EMPTY).unwrap().total_frames, 0);
    }

    #[test]
    fn maximum_counts_are_bounded_and_fit_unsigned_total() {
        let raw = vec![0xFF; REPLAY_SIZE];
        let prepared = prepare_replay(&raw, None, EMPTY).unwrap();
        assert_eq!(prepared.total_frames, 36_000 * 65_535);
    }

    #[test]
    fn rejects_incomplete_replays_and_wrong_info_sizes() {
        let raw = vec![0; REPLAY_SIZE];
        for len in [0, 1, 0x252C, REPLAY_SIZE - 1] {
            assert_eq!(
                prepare_replay(&raw[..len], None, EMPTY).unwrap_err(),
                PrepareError::ShortReplay
            );
        }
        for len in [0, 0x2B7, 0x2B9] {
            assert_eq!(
                prepare_replay(&raw, Some(&raw[..len]), EMPTY).unwrap_err(),
                PrepareError::InvalidInfoSize
            );
        }
    }

    #[test]
    fn out_of_bounds_regions_fail_without_wrapping() {
        let bytes = [0; 16];
        for (offset, len) in [(usize::MAX, 2), (1, usize::MAX), (15, 2)] {
            assert_eq!(region(&bytes, offset, len), Err(PrepareError::OutOfBounds));
        }
        let truncated = vec![0; 0x252C + 36_000 * 4 - 1];
        assert_eq!(total_frames(&truncated), Err(PrepareError::OutOfBounds));
    }
}
