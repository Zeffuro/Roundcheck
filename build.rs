use std::{env, fs, path::PathBuf};

fn resource(out: &mut Vec<u8>, kind: u32, id: u32, data: &[u8]) {
    // Win32 RESOURCEHEADER with ordinal type and name, followed by DWORD-aligned data.
    let flags = if kind == 0 { 0 } else { 0x1030 };
    for word in [
        data.len() as u32,
        32,
        0xffff | kind << 16,
        0xffff | id << 16,
        0,
        flags,
        0,
        0,
    ] {
        out.extend(word.to_le_bytes());
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn icon(n: u32) -> Vec<u8> {
    let mut image = Vec::new();
    for word in [40, n, 2 * n, 32 << 16 | 1, 0, 4 * n * n, 0, 0, 0, 0] {
        image.extend(word.to_le_bytes());
    }
    for y in (0..n).rev() {
        for x in 0..n {
            let px = (x as f32 + 0.5) * 32.0 / n as f32;
            let py = (y as f32 + 0.5) * 32.0 / n as f32;
            let slant = px + py * 0.25;
            let bar = (6.0..26.0).contains(&py)
                && (9.0..30.0).contains(&slant)
                && (slant - 9.0) % 8.0 < 5.0;
            let color = if bar { 0xff55ef99u32 } else { 0xff101b20 };
            image.extend(color.to_le_bytes());
        }
    }
    image.resize(image.len() + (n.div_ceil(32) * 4 * n) as usize, 0);
    image
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let sizes = [16, 24, 32, 48, 64, 128, 256];
    let mut res = Vec::new();
    resource(&mut res, 0, 0, &[]);
    let mut group = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    for (i, n) in sizes.into_iter().enumerate() {
        let id = i as u16 + 1;
        let image = icon(n);
        resource(&mut res, 3, u32::from(id), &image);
        group.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((image.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
    }
    resource(&mut res, 14, 1, &group);
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("roundcheck.res");
    fs::write(&path, res).expect("write desktop icon");
    println!(
        "cargo:rustc-link-arg-bin=roundcheck-desktop={}",
        path.display()
    );
}
