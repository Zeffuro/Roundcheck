use crate::http::*;
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress, inflate_flags::*},
};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    time::{Duration, Instant},
};
mod roster;

const MAX_BYTES: usize = 4 << 20;
const MAX_AGE: Duration = Duration::from_secs(30 * 86400);

fn resource(index: usize) -> Option<String> {
    Some(format!(
        "/ggst/jp/wordpress/wp-content/themes/ggst/img/fankit/{:02}_chibi_{}.png",
        index + 1,
        crate::roster::all().get(index)?.mini.as_deref()?
    ))
}

pub fn refresh(
    dir: &Path,
    force: bool,
    faces: bool,
    renderable: impl Fn(&[u8]) -> bool,
) -> Result<usize, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let rows = crate::roster::all();
    let pending: Vec<_> = (0..rows.len())
        .map(|i| {
            let (path, portrait) = asset(dir, i, faces);
            (i, path, portrait)
        })
        .filter(|(_, path, _)| force || !fresh(path))
        .collect();
    if pending.is_empty() {
        return Ok(0);
    }

    let deadline = Instant::now() + Duration::from_secs(60);
    let session = session().map_err(|e| e.to_string())?;
    let connection = connect(&session).map_err(|e| e.to_string())?;
    let mut failure = None;
    let mut listing = None;
    if pending.iter().any(|&(_, _, portrait)| portrait) {
        let mut html = String::new();
        match response(&connection, "/ggst/en/character/", deadline)
            .and_then(|body| body.take(1024 * 1024).read_to_string(&mut html))
        {
            Ok(_) => listing = Some(html),
            Err(error) => failure = Some(error.to_string()),
        }
    }
    let mut count = 0;
    for (index, path, portrait) in pending {
        let name = if portrait {
            let Some(html) = &listing else { continue };
            let Some(name) = roster::url(html, index) else {
                failure = Some(format!("Missing roster portrait for {}", rows[index].name));
                continue;
            };
            name.to_owned()
        } else {
            let Some(name) = resource(index) else {
                continue;
            };
            name
        };
        match response(&connection, &name, deadline).and_then(|body| read_image(body, portrait)) {
            Ok(bytes) => {
                if !renderable(&bytes) {
                    failure = Some(format!("Unreadable image for {}", rows[index].name));
                    continue;
                }
                replace(&path, &bytes).map_err(|e| format!("Cannot cache icon {index}: {e}"))?;
                count += 1;
            }
            Err(e) => {
                failure = Some(format!("Icon {index}: {e}"));
                // A missing or malformed asset need not block the rest of the roster.
                if e.kind() != io::ErrorKind::InvalidData {
                    break;
                }
            }
        }
    }
    match (count, failure) {
        (0, Some(error)) => Err(error),
        _ => Ok(count),
    }
}

pub fn asset(dir: &Path, index: usize, faces: bool) -> (std::path::PathBuf, bool) {
    let portrait = faces || crate::roster::all()[index].mini.is_none();
    (path(dir, index, portrait), portrait)
}

pub fn path(dir: &Path, index: usize, faces: bool) -> std::path::PathBuf {
    if faces {
        dir.join(format!("{}.jpg", crate::roster::all()[index].slug))
    } else {
        dir.join(format!("{index}.png"))
    }
}

fn fresh(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    meta.is_file()
        && meta.len() <= MAX_BYTES as u64
        && meta
            .modified()
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age <= MAX_AGE))
        && read_image(file, path.extension().is_some_and(|s| s == "jpg")).is_ok()
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn read_image(source: impl Read, faces: bool) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES
        || !(if faces {
            roster::jpeg(&bytes)
        } else {
            valid(&bytes)
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid or oversized character image",
        ));
    }
    Ok(bytes)
}

fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut j = 0;
            while j < 8 {
                crc = (crc >> 1) ^ if crc & 1 == 0 { 0 } else { 0xedb88320 };
                j += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    !bytes
        .iter()
        .fold(!0u32, |crc, b| (crc >> 8) ^ TABLE[(crc as u8 ^ b) as usize])
}

fn chunk<'a>(input: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let (len, rest) = input.split_first_chunk::<4>()?;
    let (kind, rest) = rest.split_first_chunk::<4>()?;
    let (data, rest) = rest.split_at_checked(u32::from_be_bytes(*len) as usize)?;
    let (crc, rest) = rest.split_first_chunk::<4>()?;
    if !kind.iter().all(u8::is_ascii_alphabetic)
        || !kind[2].is_ascii_uppercase()
        || crc32(&input[4..8 + data.len()]) != u32::from_be_bytes(*crc)
    {
        return None;
    }
    *input = rest;
    Some((kind, data))
}

pub fn valid(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_BYTES && parse(bytes).is_some()
}

fn parse(bytes: &[u8]) -> Option<()> {
    let mut input = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (b"IHDR", header) = chunk(&mut input)? else {
        return None;
    };
    let (width, rest) = header.split_first_chunk::<4>()?;
    let (height, rest) = rest.split_first_chunk::<4>()?;
    let (width, height) = (u32::from_be_bytes(*width), u32::from_be_bytes(*height));
    if !(1..=2048).contains(&width) || !(1..=2048).contains(&height) {
        return None;
    }
    let &[depth, color, 0, 0, interlace @ 0..=1] = rest else {
        return None;
    };
    let channels = match (color, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return None,
    };
    let mut palette = false;
    let mut data = Vec::new();
    let mut started = false;
    let mut ended = false;
    loop {
        let (kind, body) = chunk(&mut input)?;
        match kind {
            b"PLTE" if !started && !palette && !matches!(color, 0 | 4) => {
                if body.is_empty()
                    || body.len() % 3 != 0
                    || body.len() > 768
                    || (color == 3 && body.len() / 3 > 1 << depth)
                {
                    return None;
                }
                palette = true;
            }
            b"IDAT" if !ended && (color != 3 || palette) => {
                started = true;
                data.extend_from_slice(body);
            }
            b"IEND" if body.is_empty() && input.is_empty() && !data.is_empty() => break,
            b"acTL" | b"fcTL" | b"fdAT" => return None,
            _ if kind[0].is_ascii_lowercase() => ended |= started,
            _ => return None,
        }
    }

    // Adam7 passes each have their own row widths and filter bytes.
    let passes: &[(u32, u32, u32, u32)] = if interlace == 0 {
        &[(0, 0, 1, 1)]
    } else {
        &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    };
    let rows = passes.iter().filter_map(|&(x, y, dx, dy)| {
        let w = width.saturating_sub(x).div_ceil(dx) as usize;
        let h = height.saturating_sub(y).div_ceil(dy) as usize;
        (w > 0 && h > 0).then_some((1 + (w * channels * depth as usize).div_ceil(8), h))
    });
    let size = rows.clone().map(|(stride, h)| stride * h).sum();
    let mut pixels = vec![0; size];
    let (status, used, written) = decompress(
        &mut Box::<DecompressorOxide>::default(),
        &data,
        &mut pixels,
        0,
        TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if status != TINFLStatus::Done || used != data.len() || written != size {
        return None;
    }
    let mut offset = 0;
    for (stride, h) in rows {
        for _ in 0..h {
            if pixels[offset] > 4 {
                return None;
            }
            offset += stride;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::compress_to_vec_zlib;

    fn append(png: &mut Vec<u8>, kind: &[u8; 4], bytes: &[u8]) {
        png.extend((bytes.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(kind);
        png.extend(bytes);
        png.extend(crc32(&png[start..]).to_be_bytes());
    }

    fn image(w: u32, h: u32, interlace: u8, rows: &[u8]) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = w.to_be_bytes().to_vec();
        header.extend(h.to_be_bytes());
        header.extend([8, 6, 0, 0, interlace]);
        append(&mut png, b"IHDR", &header);
        let stream = compress_to_vec_zlib(rows, 6);
        append(&mut png, b"IDAT", &stream[..3]);
        append(&mut png, b"IDAT", &stream[3..]);
        append(&mut png, b"IEND", &[]);
        png
    }

    #[test]
    fn fan_kit_numbering_matches_roster() {
        assert!(crate::roster::all().len() >= roundcheck::CHARACTERS.len());
        assert!(resource(0).unwrap().ends_with("/01_chibi_sol.png"));
        assert!(resource(1).unwrap().ends_with("/02_chibi_ky.png"));
        assert!(resource(11).unwrap().ends_with("/12_chibi_nag_a.png"));
        assert!(resource(34).unwrap().ends_with("/35_chibi_rgn.png"));
    }

    #[test]
    fn skips_only_recent_valid_files() {
        use std::{os::windows::fs::OpenOptionsExt, time::SystemTime};
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x04000000;
        let path = std::env::temp_dir().join(format!("roundcheck-icon-{}.png", std::process::id()));
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&path)
            .unwrap();
        assert!(!fresh(&path));
        file.write_all(&image(1, 1, 0, &[0; 5])).unwrap();
        assert!(fresh(&path));
        let now = SystemTime::now();
        file.set_modified(now - MAX_AGE - Duration::from_secs(60))
            .unwrap();
        assert!(!fresh(&path));
        file.set_modified(now + Duration::from_secs(60)).unwrap();
        assert!(!fresh(&path));
    }

    #[test]
    fn requires_complete_png_with_intact_chunks() {
        let png = image(1, 1, 0, &[0; 5]);
        assert_eq!(crc32(b"IEND"), 0xae426082);
        assert!(valid(&png));
        for i in 0..png.len() {
            assert!(!valid(&png[..i]));
            let mut damaged = png.clone();
            damaged[i] ^= 0x80;
            assert!(!valid(&damaged));
        }
        let mut extra = png;
        extra.push(0);
        assert!(!valid(&extra));
        extra[8..12].fill(0xff);
        assert!(!valid(&extra));
    }

    #[test]
    fn checks_dimensions_filters_and_inflated_size() {
        assert!(valid(&image(2, 2, 1, &[0; 19])));
        assert!(!valid(&image(2, 2, 0, &[0; 19])));
        assert!(!valid(&image(1, 1, 2, &[0; 5])));
        assert!(!valid(&image(1, 1, 0, &[5; 5])));
        assert!(!valid(&image(1, 1, 0, &[0; 4])));
        assert!(!valid(&image(1, 1, 0, &[0; 65536])));
        assert!(!valid(&image(0, 1, 0, &[0])));
        assert!(!valid(&image(2049, 1, 0, &[0; 8197])));
        assert!(!valid(&image(1, u32::MAX, 0, &[0; 5])));
    }

    #[test]
    fn configures_winhttp_without_sending_and_honors_deadline() {
        let session = session().unwrap();
        let connection = connect(&session).unwrap();
        let name = resource(0).unwrap();
        let request = request(&connection, &name).unwrap();
        let deadline = Instant::now();
        let mut response = Response { request, deadline };
        assert_eq!(
            response.read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(
            super::response(&connection, &name, deadline)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn rejects_redirects_partial_content_and_unbounded_bodies() {
        fn read_response(status: u32, body: impl Read) -> io::Result<Vec<u8>> {
            check_status(status)?;
            read_image(body, false)
        }
        let png = image(1, 1, 0, &[0; 5]);
        assert_eq!(read_response(200, &png[..]).unwrap(), png);
        for status in [206, 301, 302, 307, 308, 404, 429, 500] {
            let mut body = &png[..];
            assert!(read_response(status, &mut body).is_err());
            assert_eq!(body.len(), png.len());
        }
        assert!(read_response(200, &b"<html>"[..]).is_err());
        let mut huge = io::repeat(0).take(MAX_BYTES as u64 + 100);
        assert!(read_response(200, &mut huge).is_err());
        assert_eq!(huge.limit(), 99);
    }
}
