use aes::Aes256;
use aes::cipher::{BlockDecrypt, KeyInit};
use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_zlib_with_limit};
use std::fmt;

pub const MAX_SAVE_SIZE: usize = 8 * 1024 * 1024;
pub use crate::strive::replay::REPLAY_SIZE;
use crate::strive::replay::{MAX_RUNS, RUN_OFFSET, TEAM_SIZE, saved};
const HEADER_SIZE: usize = 16;
const SAVE_KEY: &[u8; 32] = b"uzJnRV7u5P0JOnIzSmXExWOd83vpm9am";

#[derive(Debug, PartialEq, Eq)]
pub enum DecodeError {
    TooLarge,
    InvalidZlib,
    InvalidHeader,
    ShortReplay,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "save or inflated data exceeds 8 MiB",
            Self::InvalidZlib => "invalid compressed save data",
            Self::InvalidHeader => "missing or incomplete REPL header",
            Self::ShortReplay => "incomplete GGST replay buffer",
        })
    }
}

impl std::error::Error for DecodeError {}

#[derive(Debug, PartialEq, Eq)]
pub struct ReplayMetadata {
    pub stage: u8,
    pub characters: [u8; 2],
    pub battle_version: i32,
    pub total_frames: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FrameRun {
    pub key: u16,
    pub count: u16,
}

#[derive(Debug)]
pub struct DecodedReplay {
    pub raw: Vec<u8>,
    pub metadata: ReplayMetadata,
    pub runs: Vec<FrameRun>,
}

fn decrypt(cipher: &Aes256, data: &mut Vec<u8>) {
    // Both passes zero-extend a partial ciphertext block before decryption.
    data.resize(data.len().next_multiple_of(16), 0);
    for block in data.as_chunks_mut::<16>().0 {
        cipher.decrypt_block(block.into());
    }
}

/// Recover the headerless bytes of either REPLAY.sav or a numbered slot.
pub fn decode_save(bytes: &[u8]) -> Result<Vec<u8>, DecodeError> {
    if bytes.len() > MAX_SAVE_SIZE {
        return Err(DecodeError::TooLarge);
    }
    if bytes.starts_with(b"REPL") {
        return bytes
            .get(HEADER_SIZE..)
            .map(<[u8]>::to_vec)
            .ok_or(DecodeError::InvalidHeader);
    }

    let cipher = Aes256::new(SAVE_KEY.into());
    let mut compressed = bytes.to_vec();
    decrypt(&cipher, &mut compressed);
    let mut inner = decompress_to_vec_zlib_with_limit(&compressed, MAX_SAVE_SIZE).map_err(
        |error| match error.status {
            TINFLStatus::HasMoreOutput => DecodeError::TooLarge,
            _ => DecodeError::InvalidZlib,
        },
    )?;
    let len = inner.len();
    decrypt(&cipher, &mut inner);
    inner.truncate(len);
    if inner.len() < HEADER_SIZE || !inner.starts_with(b"REPL") {
        return Err(DecodeError::InvalidHeader);
    }
    inner.drain(..HEADER_SIZE);
    Ok(inner)
}

pub fn decode_replay(bytes: &[u8]) -> Result<DecodedReplay, DecodeError> {
    let raw = decode_save(bytes)?;
    if raw.len() < REPLAY_SIZE {
        return Err(DecodeError::ShortReplay);
    }
    let runs = frame_runs(&raw[RUN_OFFSET..]);
    let metadata = ReplayMetadata {
        stage: raw[saved::STAGE],
        characters: [raw[saved::PLAYERS], raw[saved::PLAYERS + TEAM_SIZE]],
        battle_version: i32::from_le_bytes(raw[saved::VERSION..][..4].try_into().unwrap()),
        total_frames: runs.iter().map(|run| u32::from(run.count)).sum(),
    };
    Ok(DecodedReplay {
        raw,
        metadata,
        runs,
    })
}

impl DecodedReplay {
    pub fn second_seat(&self) -> Vec<FrameRun> {
        // The six inline streams use a fixed stride, independent of the first terminator.
        let start = RUN_OFFSET + MAX_RUNS * 4;
        frame_runs(self.raw.get(start..).unwrap_or_default())
    }
}

fn frame_runs(bytes: &[u8]) -> Vec<FrameRun> {
    runs(bytes).collect()
}
pub(crate) fn runs(bytes: &[u8]) -> impl Iterator<Item = FrameRun> + '_ {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .take(MAX_RUNS)
        .map(|&[a, b, c, d]| FrameRun {
            key: u16::from_le_bytes([a, b]),
            count: u16::from_le_bytes([c, d]),
        })
        .take_while(|run| run.key != 0 || run.count != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncrypt;
    use miniz_oxide::deflate::compress_to_vec_zlib;

    fn plain(size: usize) -> Vec<u8> {
        let mut bytes = vec![0; HEADER_SIZE + size];
        bytes[..4].copy_from_slice(b"REPL");
        bytes
    }

    fn encrypt(key: &[u8; 32], mut bytes: Vec<u8>) -> Vec<u8> {
        let cipher = Aes256::new(key.into());
        bytes.resize(bytes.len().next_multiple_of(16), 0);
        for block in bytes.as_chunks_mut::<16>().0 {
            cipher.encrypt_block(block.into());
        }
        bytes
    }

    fn wrap(inner: &[u8]) -> Vec<u8> {
        encrypt(SAVE_KEY, compress_to_vec_zlib(inner, 1))
    }

    #[test]
    fn plain_replay_reads_little_endian_fields_and_stops_at_zero_pair() {
        let mut bytes = plain(REPLAY_SIZE);
        let raw = &mut bytes[HEADER_SIZE..];
        raw[1] = 7;
        raw[0x10] = 1;
        raw[0x58] = 20;
        raw[0xA0..0xA4].copy_from_slice(&0x0102_0304i32.to_le_bytes());
        raw[0x252C..0x2540].copy_from_slice(&[
            0x34, 0x12, 0, 1, 0, 0, 5, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 9, 0,
        ]);
        let replay = decode_replay(&bytes).unwrap();
        assert_eq!(replay.raw, bytes[16..]);
        assert_eq!(
            replay.metadata,
            ReplayMetadata {
                stage: 7,
                characters: [1, 20],
                battle_version: 0x0102_0304,
                total_frames: 261,
            }
        );
        assert_eq!(
            replay.runs,
            [
                FrameRun {
                    key: 0x1234,
                    count: 256
                },
                FrameRun { key: 0, count: 5 },
                FrameRun { key: 1, count: 0 },
            ]
        );
    }

    #[test]
    fn protected_replay_retains_trailing_bytes() {
        let mut bytes = plain(REPLAY_SIZE.next_multiple_of(16));
        bytes[16 + 0x252C..16 + 0x2530].copy_from_slice(&[0xFF, 0x80, 3, 0]);
        *bytes.last_mut().unwrap() = 0xAB;
        let protected = wrap(&encrypt(SAVE_KEY, bytes.clone()));
        let replay = decode_replay(&protected).unwrap();
        assert_eq!(replay.raw, bytes[16..]);
        assert_eq!(replay.metadata.total_frames, 3);
        assert_eq!(replay.runs[0].key, 0x80FF);
    }

    #[test]
    fn generic_decoder_accepts_short_index_payloads() {
        let mut index = plain(2 * 0x2B8);
        index[16 + 0x10] = 44;
        index[16 + 0x14] = 1;
        let protected = wrap(&encrypt(SAVE_KEY, index.clone()));
        for bytes in [&index, &protected] {
            assert_eq!(decode_save(bytes).unwrap(), index[16..]);
            assert_eq!(decode_replay(bytes).unwrap_err(), DecodeError::ShortReplay);
        }
        assert_eq!(
            decode_replay(&plain(REPLAY_SIZE - 1)).unwrap_err(),
            DecodeError::ShortReplay
        );
    }

    #[test]
    fn reads_independent_dotnet_aes_zlib_fixture() {
        let bytes = [
            0x12, 0x6d, 0xbe, 0x53, 0xa9, 0x33, 0xa8, 0xac, 0x10, 0xbe, 0x12, 0xde, 0xc2, 0x84,
            0x66, 0xd5, 0xe6, 0x40, 0x12, 0x2d, 0x08, 0x84, 0xd7, 0xb8, 0x87, 0xe0, 0x64, 0x68,
            0x1b, 0x71, 0x7d, 0xcc, 0x9b, 0x1b, 0x0f, 0x16, 0x01, 0x71, 0xa0, 0xe7, 0xbc, 0x78,
            0x1f, 0x45, 0xb0, 0xa7, 0xa7, 0x5a,
        ];
        assert_eq!(decode_save(&bytes).unwrap(), b"test-index-bytes");
        assert_eq!(decode_save(&bytes[..32]), Err(DecodeError::InvalidZlib));
    }

    #[test]
    fn rejects_bad_keys_headers_and_damaged_data() {
        let inner = encrypt(SAVE_KEY, plain(16));
        let wrong_outer = encrypt(&[0; 32], compress_to_vec_zlib(&inner, 1));
        assert_eq!(decode_save(&wrong_outer), Err(DecodeError::InvalidZlib));
        let wrong_inner = wrap(&encrypt(&[0; 32], plain(16)));
        assert_eq!(decode_save(&wrong_inner), Err(DecodeError::InvalidHeader));
        assert_eq!(decode_save(b"REPL"), Err(DecodeError::InvalidHeader));
        assert_eq!(
            decode_save(&wrap(&inner[..15])),
            Err(DecodeError::InvalidHeader)
        );
        assert_eq!(
            decode_save(&wrap(&encrypt(SAVE_KEY, vec![0; 32]))),
            Err(DecodeError::InvalidHeader)
        );
        assert!(decode_save(&[]).is_err());
    }

    #[test]
    fn limits_both_file_and_inflated_size() {
        assert_eq!(
            decode_save(&plain(MAX_SAVE_SIZE - 16)).unwrap().len(),
            MAX_SAVE_SIZE - 16
        );
        assert_eq!(
            decode_save(&vec![0; MAX_SAVE_SIZE + 1]),
            Err(DecodeError::TooLarge)
        );
        let oversized = wrap(&vec![0; MAX_SAVE_SIZE + 1]);
        assert_eq!(decode_save(&oversized), Err(DecodeError::TooLarge));
    }

    #[test]
    fn unterminated_runs_are_bounded_and_sum_as_unsigned() {
        let mut bytes = plain(REPLAY_SIZE);
        bytes[16 + 0x252C..].fill(0xff);
        let replay = decode_replay(&bytes).unwrap();
        assert_eq!(replay.runs.len(), 36_000);
        assert_eq!(replay.metadata.total_frames, 36_000 * 65_535);
    }
}
