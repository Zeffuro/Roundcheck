pub const WIDTH: usize = 256;
const HEIGHT: usize = 5;
pub const BYTES: usize = WIDTH * HEIGHT * 4;

pub fn measure(buf: &[u8], tolerance: i32) -> i32 {
    if buf.len() != BYTES * 2 || !(0..=442).contains(&tolerance) {
        return -1;
    }
    let mut scores = [0; WIDTH];
    for (x, score) in scores.iter_mut().enumerate() {
        let mut matches = 0;
        for y in 0..HEIGHT {
            let at = (y * WIDTH + x) * 4;
            let mut distance = 0;
            for k in at..at + 3 {
                let d = buf[k] as i32 - buf[k + BYTES] as i32;
                distance += d * d;
            }
            if distance <= tolerance * tolerance {
                matches += 1;
            }
        }
        *score = if matches >= 3 { 1 } else { -1 };
    }
    let mut best = 0;
    let mut width = 0;
    for reverse in [false, true] {
        let mut sum = 0;
        for i in 0..WIDTH {
            sum += scores[if reverse { WIDTH - 1 - i } else { i }];
            if sum > best {
                best = sum;
                width = i + 1;
            }
        }
    }
    let matches = scores.iter().filter(|&&s| s == 1).count() as i32;
    if matches - best > 30 || width < 4 {
        return -1;
    }
    ((width * 100 + WIDTH / 2) / WIDTH) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_both_directions_and_hidden_bars() {
        for n in [0, 64, 128, 192, 256] {
            for reverse in [true, false] {
                let mut strips = vec![0; 2 * BYTES];
                for row in 0..HEIGHT {
                    for i in n..WIDTH {
                        let x = if reverse { WIDTH - 1 - i } else { i };
                        strips[BYTES + (row * WIDTH + x) * 4] = 240;
                    }
                }
                assert_eq!(
                    measure(&strips, 88),
                    if n == 0 { -1 } else { (n * 100 / WIDTH) as i32 }
                );
            }
        }
    }
}
