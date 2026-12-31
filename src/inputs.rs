use serde_json::{Value, json};

const MAX_WORDS: usize = 36_000;

type Run = (u32, u16, u16);

fn runs(words: &Value, expected: &Value) -> Option<Vec<Run>> {
    let words = words.as_array()?;
    if words.is_empty() || words.len() > MAX_WORDS {
        return None;
    }
    let mut start = 0u32;
    let mut result = Vec::with_capacity(words.len());
    for word in words {
        let word = u32::try_from(word.as_u64()?).ok()?;
        let held = (word >> 16) as u16;
        // Afterimage removes the terminator. A zero mask with a positive duration is valid.
        if held == 0 {
            return None;
        }
        result.push((start, held, word as u16));
        start = start.checked_add(u32::from(held))?;
    }
    (expected.as_u64()? == u64::from(start)).then_some(result)
}

/// Read a single Afterimage JSONL inputs record. Frame numbers are local to each seat.
pub fn decode_inputs(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > 1_048_576 {
        return None;
    }
    let row: Value = serde_json::from_slice(bytes).ok()?;
    if row["type"] != "inputs" || !row["error"].is_null() {
        return None;
    }
    let [a, b] = row["seats"].as_array()?.as_slice() else {
        return None;
    };
    let [n, m] = row["frames"].as_array()?.as_slice() else {
        return None;
    };
    let seats = [runs(a, n)?, runs(b, m)?];
    let origin = match row["source"].as_str() {
        Some("live") => "live",
        Some("observed") => "observed segment",
        _ => "replay",
    };
    let data = json!({
        "origin": origin,
        "columns": ["startFrame0", "heldFrames", "rawFlags"],
        "frames": [n,m],
        "seats": seats
    });
    serde_json::to_vec(&data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Value {
        json!({"type":"inputs","error":null,"frames":[6,6],
            "seats":[[0x0002_0025u32,0x0004_0005u32],[0x0006_0012u32]]})
    }

    #[test]
    fn recovers_both_held_streams() {
        let data = decode_inputs(record().to_string().as_bytes()).unwrap();
        let output: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(
            output["seats"],
            json!([[[0, 2, 37], [2, 4, 5]], [[0, 6, 18]]])
        );
    }

    #[test]
    fn handles_unsigned_words_and_unequal_live_streams_without_padding() {
        let row = json!({"type":"inputs","source":"live","frames":[1,65535],
            "seats":[[65536],[u32::MAX]]});
        let data = decode_inputs(row.to_string().as_bytes()).unwrap();
        let output: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(output["origin"], "live");
        assert_eq!(output["seats"], json!([[[0, 1, 0]], [[0, 65535, 65535]]]));
    }

    #[test]
    fn rejects_bad_words_lengths_and_failed_captures() {
        for bad in [
            json!(0),
            json!(1),
            json!(-1),
            json!(4_295_098_917u64),
            json!(1.5),
        ] {
            let mut row = record();
            row["seats"][0][0] = bad;
            assert!(decode_inputs(row.to_string().as_bytes()).is_none());
        }
        for (field, bad) in [
            ("frames", json!([5, 6])),
            ("error", json!("failed")),
            ("seats", json!([[]])),
            ("type", json!("frame")),
        ] {
            let mut row = record();
            row[field] = bad;
            assert!(decode_inputs(row.to_string().as_bytes()).is_none());
        }
        assert!(runs(&json!(vec![65536; MAX_WORDS + 1]), &json!(MAX_WORDS + 1)).is_none());
    }
}
