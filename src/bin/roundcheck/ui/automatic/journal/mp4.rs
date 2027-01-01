use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

fn header(mut input: impl Read, remaining: u64) -> Option<([u8; 4], u64, u64)> {
    let mut size = [0; 4];
    let mut kind = [0; 4];
    input.read_exact(&mut size).ok()?;
    input.read_exact(&mut kind).ok()?;
    let (size, prefix) = match u32::from_be_bytes(size) {
        1 => {
            let mut large = [0; 8];
            input.read_exact(&mut large).ok()?;
            (u64::from_be_bytes(large), 16)
        }
        n => (u64::from(n), 8),
    };
    (prefix..=remaining)
        .contains(&size)
        .then_some((kind, prefix, size))
}

// Keep the verified file read-only through registration in the recording index.
pub(super) fn open(path: &Path, height: u16) -> Option<File> {
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() < 512 {
        return None;
    }
    let mut pos = 0;
    let mut movie = None;
    let mut media = None;
    for _ in 0..64 {
        file.seek(SeekFrom::Start(pos)).ok()?;
        let (kind, prefix, size) = header(&mut file, meta.len() - pos)?;
        let len = size - prefix;
        match &kind {
            b"ftyp" if pos == 0 && len >= 8 && len % 4 == 0 => (),
            _ if pos == 0 => return None,
            b"mdat" if len > 0 && media.is_none() => media = Some(pos + prefix..pos + size),
            b"moov" if len <= 16 << 20 && movie.is_none() => {
                let mut data = vec![0; len as usize];
                file.read_exact(&mut data).ok()?;
                movie = Some(data);
            }
            b"free" | b"skip" => (),
            _ => return None,
        }
        pos += size;
        if pos == meta.len() {
            check_movie(&movie?, media?, height)?;
            return Some(file);
        }
    }
    None
}

struct Boxes<'a>(Vec<([u8; 4], &'a [u8])>);

impl<'a> Boxes<'a> {
    fn parse(mut data: &'a [u8]) -> Option<Self> {
        let mut boxes = Vec::new();
        while !data.is_empty() {
            if boxes.len() == 64 {
                return None;
            }
            let (kind, prefix, size) = header(data, data.len() as u64)?;
            let (item, rest) = data.split_at(size as usize);
            boxes.push((kind, &item[prefix as usize..]));
            data = rest;
        }
        Some(Self(boxes))
    }

    fn one(&self, kind: &[u8; 4]) -> Option<&'a [u8]> {
        let mut items = self.0.iter().filter(|(k, _)| k == kind);
        let data = items.next()?.1;
        items.next().is_none().then_some(data)
    }
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn clock(data: &[u8], minimum: usize) -> Option<u64> {
    let (scale, ticks) = match data.first()? {
        0 if data.len() >= minimum => (word(data, 12)?, u64::from(word(data, 16)?)),
        1 if data.len() >= minimum + 12 => (
            word(data, 20)?,
            u64::from_be_bytes(data.get(24..32)?.try_into().ok()?),
        ),
        _ => return None,
    };
    (ticks > 0 && ticks <= u64::from(scale) * 86400).then_some(ticks)
}

fn check_movie(data: &[u8], media: Range<u64>, height: u16) -> Option<()> {
    let movie = Boxes::parse(data)?;
    clock(movie.one(b"mvhd")?, 100)?;
    let mut video = None;
    for (_, track) in movie.0.iter().filter(|(k, _)| k == b"trak") {
        let track = Boxes::parse(track)?;
        let mdia = Boxes::parse(track.one(b"mdia")?)?;
        if mdia.one(b"hdlr")?.get(8..12)? == b"vide" {
            if video.is_some() {
                return None;
            }
            video = Some(mdia);
        }
    }
    let video = video?;
    let ticks = clock(video.one(b"mdhd")?, 24)?;
    let info = Boxes::parse(video.one(b"minf")?)?;
    let table = Boxes::parse(info.one(b"stbl")?)?;
    let desc = table.one(b"stsd")?;
    let entries = Boxes::parse(desc.get(8..)?)?;
    let [(codec, entry)] = entries.0.as_slice() else {
        return None;
    };
    let config = Boxes::parse(entry.get(78..)?)?;
    let configured = match codec {
        b"avc1" => config.one(b"avcC")?.len() >= 7,
        b"av01" => config.one(b"av1C")?.len() >= 4,
        _ => false,
    };
    if !configured
        || word(desc, 4)? != 1
        || entry[24..26] == [0, 0]
        || entry[26..28] != height.to_be_bytes()
    {
        return None;
    }
    let mut samples = 0u32;
    let mut duration = 0u64;
    for run in rows(table.one(b"stts")?, 8)? {
        let count = word(run, 0)?;
        let delta = word(run, 4)?;
        if count == 0 || delta == 0 {
            return None;
        }
        samples = samples.checked_add(count)?;
        duration = duration.checked_add(u64::from(count) * u64::from(delta))?;
    }
    if duration != ticks {
        return None;
    }
    check_chunks(&table, media, samples)
}

fn rows(data: &[u8], width: usize) -> Option<std::slice::ChunksExact<'_, u8>> {
    let rows = data.get(8..)?.chunks_exact(width);
    (rows.remainder().is_empty() && rows.len() == word(data, 4)? as usize).then_some(rows)
}

fn check_chunks(table: &Boxes<'_>, media: Range<u64>, samples: u32) -> Option<()> {
    let sizes = table.one(b"stsz")?;
    let fixed = word(sizes, 4)?;
    let (entries, extra) = sizes.get(12..)?.as_chunks::<4>();
    let expected = if fixed == 0 { samples as usize } else { 0 };
    if word(sizes, 8)? != samples || !extra.is_empty() || entries.len() != expected {
        return None;
    }
    let mut sizes_left = entries.iter();
    let offsets = match (table.one(b"stco"), table.one(b"co64")) {
        (Some(data), None) => rows(data, 4)?,
        (None, Some(data)) => rows(data, 8)?,
        _ => return None,
    };
    let mut runs = rows(table.one(b"stsc")?, 12)?.peekable();
    let mut per_chunk = 0;
    let mut remaining = samples;
    let mut end = media.start;
    for (i, offset) in offsets.enumerate() {
        if let Some(run) = runs.peek()
            && word(run, 0)? == i as u32 + 1
        {
            per_chunk = word(run, 4)?;
            if word(run, 8)? != 1 {
                return None;
            }
            runs.next();
        }
        let start = if offset.len() == 4 {
            u64::from(word(offset, 0)?)
        } else {
            u64::from_be_bytes(offset.try_into().ok()?)
        };
        if per_chunk == 0 || start < end {
            return None;
        }
        remaining = remaining.checked_sub(per_chunk)?;
        let mut bytes = u64::from(fixed) * u64::from(per_chunk);
        if fixed == 0 {
            for _ in 0..per_chunk {
                let size = u32::from_be_bytes(*sizes_left.next()?);
                if size == 0 {
                    return None;
                }
                bytes += u64::from(size);
            }
        }
        end = start.checked_add(bytes)?;
        if end > media.end {
            return None;
        }
    }
    (remaining == 0 && runs.next().is_none()).then_some(())
}
