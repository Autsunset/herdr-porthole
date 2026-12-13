use std::{env, fs, path::PathBuf, process::Command};

fn resource(bytes: &mut Vec<u8>, kind: u16, id: u16, payload: &[u8]) {
    for value in [
        payload.len() as u32,
        32,
        u32::from(kind) << 16 | 0xffff,
        u32::from(id) << 16 | 0xffff,
        0,
        0,
        0,
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(payload);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}

fn sample(horizontal: f32, vertical: f32) -> Option<[u32; 3]> {
    let radius = horizontal.hypot(vertical);
    let corner = (horizontal.abs() - 0.60)
        .max(0.)
        .hypot((vertical.abs() - 0.60).max(0.));
    let ivory = Some([244, 241, 233]);
    let ink = Some([48, 52, 56]);
    if corner > 0.32 {
        None
    } else if corner > 0.303 {
        Some([201, 198, 189])
    } else if radius > 0.77
        || (0.535..0.596).contains(&radius)
        || (horizontal.abs() - 0.46).hypot(vertical.abs() - 0.46) < 0.054
    {
        ivory
    } else {
        let along =
            ((-horizontal - 0.065) * 0.25 + vertical.abs() * 0.19) / (0.25 * 0.25 + 0.19 * 0.19);
        let along = along.clamp(0., 1.);
        let prompt = (horizontal + 0.065 + 0.25 * along).hypot(vertical.abs() - 0.19 * along);
        let cursor = (horizontal - horizontal.clamp(0.045, 0.33)).hypot(vertical + 0.19);
        if prompt.min(cursor) < 0.066 {
            ivory
        } else {
            ink
        }
    }
}

fn icon(size: u32) -> Vec<u8> {
    let mut dib = Vec::new();
    for value in [
        40,
        size,
        size * 2,
        (32 << 16) | 1,
        0,
        size * size * 4,
        0,
        0,
        0,
        0,
    ] {
        dib.extend(value.to_le_bytes());
    }
    let stride = size.div_ceil(32) * 4;
    let mut mask = vec![0u8; (stride * size) as usize];
    for row in 0..size {
        for col in 0..size {
            let mut color = [0; 3];
            let mut count = 0;
            for index in 0..16 {
                let coord = |value: u32| (value as f32 + 0.5) / (size as f32 * 2.) - 1.;
                if let Some(rgb) = sample(coord(col * 4 + index % 4), coord(row * 4 + index / 4)) {
                    for (sum, part) in color.iter_mut().zip(rgb) {
                        *sum += part;
                    }
                    count += 1;
                }
            }
            if count == 0 {
                mask[(row * stride + col / 8) as usize] |= 0x80 >> (col % 8);
            }
            dib.extend(color.iter().rev().map(|part| (part / count.max(1)) as u8));
            dib.push(((count * 255 + 8) / 16) as u8);
        }
    }
    dib.extend(mask);
    dib
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
    let mut entries = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut data = Vec::new();
    resource(&mut data, 0, 0, &[]);
    for size in sizes {
        let dib = icon(size);
        entries.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        entries.extend((dib.len() as u32).to_le_bytes());
        entries.extend((size as u16).to_le_bytes());
        resource(&mut data, 3, size as u16, &dib);
    }
    resource(&mut data, 14, 1, &entries);
    let mut path = output.join("porthole.res");
    fs::write(&path, data).unwrap();
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let status = Command::new("windres")
            .current_dir(&output)
            .args(["-J", "res", "-O", "coff", "porthole.res", "porthole.o"])
            .status()
            .expect("MinGW windres is required for the application icon");
        assert!(status.success(), "windres failed");
        path.set_extension("o");
    }
    println!("cargo:rustc-link-arg={}", path.display());
}
