mod bridge;
mod catalog;
#[cfg(windows)]
pub mod ffmpeg;
pub mod health;
mod inputs;
#[cfg(test)]
mod meter;
mod notation;
pub use notation::Notation;
mod replay;
pub mod replay_index;
pub mod replay_loader;
pub mod strive;

pub use catalog::CHARACTERS;
pub use catalog::decode as decode_catalog;
pub use inputs::decode_inputs;
pub use replay::decode_replay;

pub fn replay_json(bytes: &[u8]) -> Vec<u8> {
    let value = match replay::decode_replay(bytes) {
        Ok(decoded) => serde_json::json!({
            "ok": true,
            "stage": decoded.metadata.stage,
            "p1Character": decoded.metadata.characters[0],
            "p2Character": decoded.metadata.characters[1],
            "battleVersion": decoded.metadata.battle_version,
            "frames": decoded.metadata.total_frames,
            "runs": decoded.runs.len(),
            "rawBytes": decoded.raw.len(),
        }),
        Err(error) => serde_json::json!({"ok": false, "error": error.to_string()}),
    };
    serde_json::to_vec(&value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn replay_summary_contains_only_slot_metadata() {
        let mut bytes = vec![0; 16 + replay::REPLAY_SIZE];
        bytes[..4].copy_from_slice(b"REPL");
        let raw = &mut bytes[16..];
        raw[1] = 7;
        raw[0x10] = 1;
        raw[0x58] = 20;
        raw[0xA0..0xA4].copy_from_slice(&0x0102_0304i32.to_le_bytes());
        raw[0x252C..0x2530].copy_from_slice(&[0x34, 0x12, 3, 0]);

        let summary: Value = serde_json::from_slice(&replay_json(&bytes)).unwrap();
        assert_eq!(
            summary,
            json!({
                "ok": true, "stage": 7, "p1Character": 1, "p2Character": 20,
                "battleVersion": 0x0102_0304, "frames": 3, "runs": 1,
                "rawBytes": replay::REPLAY_SIZE,
            })
        );
        let index: Value = serde_json::from_slice(&replay_json(&bytes[..16 + 0x2B8])).unwrap();
        assert_eq!(
            index,
            json!({"ok": false, "error": "incomplete GGST replay buffer"})
        );
    }

    #[test]
    fn history_import_limits_size_and_excludes_player_details() {
        let mut file = serde_json::to_vec(&json!({"history": [{
            "opponent_name": "private", "opponent_character": "May",
            "timestamp": "2026-01-02 12:00:00", "floor": "8", "result_win": true
        }]}))
        .unwrap();
        file.resize(4 * 1024 * 1024, b' ');
        let result: Value = serde_json::from_slice(&decode_catalog(&file, true).unwrap()).unwrap();
        assert_eq!(
            result,
            json!({"history": [{
                "opponent": "May", "time": "2026-01-02 12:00:00", "floor": "8", "won": true
            }]})
        );
        file.push(b' ');
        assert!(decode_catalog(&file, true).is_none());
    }
}
