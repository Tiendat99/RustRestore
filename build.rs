use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let ver = parse_pkg_version(env!("CARGO_PKG_VERSION"));
    let ver_quad = format!("{}.{}.{}.0", ver.0, ver.1, ver.2);

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_obj = out_dir.join("rust_restore_res.o");
    let frames = build_icon_frames();
    let version_info = build_version_info_resource(&ver_quad, ver);
    let manifest_xml = app_manifest_xml(&ver_quad);
    let coff = build_rsrc_coff(&frames, &version_info, manifest_xml.as_bytes());
    fs::write(&res_obj, &coff).expect("failed to write COFF resource object");

    println!("cargo:rustc-link-arg-bins={}", res_obj.display());
}

fn parse_pkg_version(raw: &str) -> (u16, u16, u16) {
    let core = raw.split(['-', '+']).next().unwrap_or("0.0.0");
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn app_manifest_xml(ver_quad: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="{ver_quad}" processorArchitecture="amd64" name="RustRestore.App" type="win32"/>
  <description>Rust Restore - Windows C: Drive Backup and Restore</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#
    )
}

// ═══════════════════════════════════════════════════════════════════════════
// Procedural Vector Icon (256, 48, 32, 16)
// ═══════════════════════════════════════════════════════════════════════════

struct IconFrame {
    size: u32,
    rgba: Vec<u8>, // top-down RGBA
    payload: Vec<u8>,
    is_png: bool,
}

fn build_icon_frames() -> Vec<IconFrame> {
    let sizes = [16u32, 32, 48, 256];
    sizes
        .into_iter()
        .map(|sz| {
            let rgba = render_icon_rgba(sz);
            let (payload, is_png) = if sz >= 256 {
                (encode_png_rgba(sz, sz, &rgba), true)
            } else {
                (encode_bmp_ico_entry(sz, &rgba), false)
            };
            IconFrame {
                size: sz,
                rgba,
                payload,
                is_png,
            }
        })
        .collect()
}

fn render_icon_rgba(size: u32) -> Vec<u8> {
    let mut out = vec![0u8; (size * size * 4) as usize];
    let ss = 4u32;
    let inv = 1.0 / (size as f32 * ss as f32);

    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = ((px * ss + sx) as f32 + 0.5) * inv;
                    let v = ((py * ss + sy) as f32 + 0.5) * inv;
                    let c = sample_icon(u, v);
                    acc[0] += c[0] * c[3];
                    acc[1] += c[1] * c[3];
                    acc[2] += c[2] * c[3];
                    acc[3] += c[3];
                }
            }
            let n = (ss * ss) as f32;
            let a = (acc[3] / n).clamp(0.0, 1.0);
            let idx = ((py * size + px) * 4) as usize;
            if a > 0.001 {
                out[idx] = ((acc[0] / n / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = ((acc[1] / n / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = ((acc[2] / n / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = (a * 255.0).round() as u8;
            }
        }
    }
    out
}

fn sd_round_rect(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - hw + r;
    let qy = (y - cy).abs() - hh + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

fn blend(bg: [f32; 4], fg: [f32; 4]) -> [f32; 4] {
    let a = fg[3];
    [
        bg[0] * (1.0 - a) + fg[0] * a,
        bg[1] * (1.0 - a) + fg[1] * a,
        bg[2] * (1.0 - a) + fg[2] * a,
        (bg[3] + a * (1.0 - bg[3])).clamp(0.0, 1.0),
    ]
}

fn cov(dist: f32) -> f32 {
    (0.5 - dist / 0.012).clamp(0.0, 1.0)
}

fn sample_icon(u: f32, v: f32) -> [f32; 4] {
    // Rounded-square deep navy badge
    let bg_d = sd_round_rect(u, v, 0.5, 0.5, 0.45, 0.45, 0.16);
    let bg_a = cov(bg_d);
    if bg_a <= 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Smooth dark slate gradient
    let r = 0.07 + 0.05 * (1.0 - v);
    let g = 0.10 + 0.08 * (1.0 - v);
    let b = 0.18 + 0.14 * (1.0 - v);
    let mut col = [r, g, b, bg_a];

    // Subtle crisp border inside rounded square
    let border_cov = cov((bg_d + 0.015).abs() - 0.012) * bg_a;
    col = blend(col, [0.35, 0.48, 0.65, border_cov * 0.45]);

    // Drive tray at bottom (cyan/teal accent)
    let drive_d = sd_round_rect(u, v, 0.5, 0.72, 0.28, 0.10, 0.035);
    let drive_a = cov(drive_d);
    if drive_a > 0.0 {
        let dr = 0.04 + 0.06 * (1.0 - u);
        let dg = 0.55 + 0.20 * (1.0 - v);
        let db = 0.78 + 0.18 * (1.0 - v);
        col = blend(col, [dr, dg, db, drive_a]);
    }

    // Small LED dot on drive tray
    let led_d = ((u - 0.69).powi(2) + (v - 0.72).powi(2)).sqrt() - 0.025;
    col = blend(col, [0.65, 0.96, 0.85, cov(led_d)]);

    // Bidirectional Rust-orange sync / backup-restore arrows above drive
    // Left-down arrow (Backup: C: -> Backup)
    let left_shaft = sd_segment(u, v, 0.36, 0.22, 0.36, 0.52) - 0.045;
    let left_head1 = sd_segment(u, v, 0.27, 0.43, 0.36, 0.54) - 0.042;
    let left_head2 = sd_segment(u, v, 0.45, 0.43, 0.36, 0.54) - 0.042;
    let d_backup = left_shaft.min(left_head1).min(left_head2);
    let a_backup = cov(d_backup);
    if a_backup > 0.0 {
        col = blend(col, [0.98, 0.46, 0.12, a_backup]);
    }

    // Right-up arrow (Restore: Backup -> C:)
    let right_shaft = sd_segment(u, v, 0.64, 0.24, 0.64, 0.54) - 0.045;
    let right_head1 = sd_segment(u, v, 0.55, 0.33, 0.64, 0.22) - 0.042;
    let right_head2 = sd_segment(u, v, 0.73, 0.33, 0.64, 0.22) - 0.042;
    let d_restore = right_shaft.min(right_head1).min(right_head2);
    let a_restore = cov(d_restore);
    if a_restore > 0.0 {
        col = blend(col, [0.98, 0.72, 0.22, a_restore]);
    }

    col[3] = bg_a;
    col
}

// ═══════════════════════════════════════════════════════════════════════════
// ICO + BMP + Minimal Stored PNG Encoders
// ═══════════════════════════════════════════════════════════════════════════

fn encode_bmp_ico_entry(size: u32, rgba_top_down: &[u8]) -> Vec<u8> {
    let xor_len = (size * size * 4) as usize;
    let and_row_bytes = (size.div_ceil(32) * 4) as usize;
    let and_len = and_row_bytes * size as usize;

    let mut out = Vec::with_capacity(40 + xor_len + and_len);
    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    out.extend_from_slice(&(xor_len as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&[0u8; 16]); // pels/clr

    // Bottom-up BGRA pixels
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            out.push(rgba_top_down[idx + 2]); // B
            out.push(rgba_top_down[idx + 1]); // G
            out.push(rgba_top_down[idx]); // R
            out.push(rgba_top_down[idx + 3]); // A
        }
    }

    // 1bpp AND mask (all 0s; alpha channel handles transparency)
    out.resize(out.len() + and_len, 0u8);
    out
}

fn encode_png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut png = Vec::new();
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.push(0);
    ihdr.push(0);
    ihdr.push(0);
    write_png_chunk(&mut png, b"IHDR", &ihdr);

    let stride = (w * 4) as usize;
    let mut raw = Vec::with_capacity(h as usize * (stride + 1));
    for y in 0..h as usize {
        raw.push(0); // filter type 0
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }

    // Stored zlib stream (RFC 1950 + RFC 1951 uncompressed blocks)
    let mut zlib = Vec::new();
    zlib.push(0x78);
    zlib.push(0x01);
    let mut pos = 0usize;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65535);
        let is_last = pos + chunk_len == raw.len();
        zlib.push(if is_last { 1 } else { 0 });
        let len16 = chunk_len as u16;
        zlib.extend_from_slice(&len16.to_le_bytes());
        zlib.extend_from_slice(&(!len16).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(tag);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in data {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

#[allow(dead_code)]
fn encode_ico(frames: &[IconFrame]) -> Vec<u8> {
    let count = frames.len() as u16;
    let mut header = Vec::new();
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6 + (frames.len() * 16) as u32;
    let mut dir_entries = Vec::new();
    let mut payloads = Vec::new();

    for f in frames {
        let dim = if f.size >= 256 { 0u8 } else { f.size as u8 };
        dir_entries.push(dim);
        dir_entries.push(dim);
        dir_entries.push(0); // color count
        dir_entries.push(0); // reserved
        dir_entries.extend_from_slice(&1u16.to_le_bytes()); // planes
        dir_entries.extend_from_slice(&32u16.to_le_bytes()); // bit count
        dir_entries.extend_from_slice(&(f.payload.len() as u32).to_le_bytes());
        dir_entries.extend_from_slice(&offset.to_le_bytes());
        offset += f.payload.len() as u32;
        payloads.extend_from_slice(&f.payload);
    }

    let mut out = Vec::with_capacity(header.len() + dir_entries.len() + payloads.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&dir_entries);
    out.extend_from_slice(&payloads);
    out
}

// ═══════════════════════════════════════════════════════════════════════════
// Pure-Rust Windows COFF .rsrc Object Builder (Icon + Version + Manifest)
// ═══════════════════════════════════════════════════════════════════════════

fn build_version_info_resource(ver_quad: &str, ver: (u16, u16, u16)) -> Vec<u8> {
    fn push_wide(buf: &mut Vec<u8>, s: &str) {
        for u in s.encode_utf16().chain(std::iter::once(0)) {
            buf.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn pad4(buf: &mut Vec<u8>) {
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
    }

    fn build_ver_block(
        key: &str,
        value_len_units: u16,
        w_type: u16,
        write_body: impl FnOnce(&mut Vec<u8>),
    ) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
        buf.extend_from_slice(&value_len_units.to_le_bytes());
        buf.extend_from_slice(&w_type.to_le_bytes());
        push_wide(&mut buf, key);
        pad4(&mut buf);
        write_body(&mut buf);
        let len = buf.len() as u16;
        buf[0..2].copy_from_slice(&len.to_le_bytes());
        buf
    }

    let entries = [
        (
            "FileDescription",
            "Rust Restore - Portable Windows C: Backup & Restore",
        ),
        ("FileVersion", ver_quad),
        ("InternalName", "Rust Restore"),
        ("LegalCopyright", "MIT License"),
        ("OriginalFilename", "Rust Restore.exe"),
        ("ProductName", "Rust Restore"),
        ("ProductVersion", ver_quad),
    ];

    let string_table = build_ver_block("040904B0", 0, 1, |st| {
        for (i, (k, v)) in entries.iter().enumerate() {
            if i > 0 {
                pad4(st);
            }
            let val_units = (v.encode_utf16().count() + 1) as u16;
            let entry = build_ver_block(k, val_units, 1, |b| push_wide(b, v));
            st.extend_from_slice(&entry);
        }
    });

    let string_file_info = build_ver_block("StringFileInfo", 0, 1, |sfi| {
        sfi.extend_from_slice(&string_table);
    });

    let var_translation = build_ver_block("Translation", 4, 0, |vb| {
        vb.extend_from_slice(&0x0409u16.to_le_bytes()); // US English
        vb.extend_from_slice(&0x04B0u16.to_le_bytes()); // Unicode (1200)
    });

    let var_file_info = build_ver_block("VarFileInfo", 0, 1, |vfi| {
        vfi.extend_from_slice(&var_translation);
    });

    let ver_ms = ((ver.0 as u32) << 16) | (ver.1 as u32);
    let ver_ls = (ver.2 as u32) << 16;

    build_ver_block("VS_VERSION_INFO", 52, 0, |root| {
        // VS_FIXEDFILEINFO (52 bytes = 13 DWORDs)
        let fixed_info: [u32; 13] = [
            0xFEEF_04BD, // dwSignature
            0x0001_0000, // dwStrucVersion (1.0)
            ver_ms,      // dwFileVersionMS
            ver_ls,      // dwFileVersionLS
            ver_ms,      // dwProductVersionMS
            ver_ls,      // dwProductVersionLS
            0x0000_003F, // dwFileFlagsMask (VS_FFI_FILEFLAGSMASK)
            0x0000_0000, // dwFileFlags
            0x0004_0004, // dwFileOS (VOS_NT_WINDOWS32)
            0x0000_0001, // dwFileType (VFT_APP)
            0x0000_0000, // dwFileSubtype
            0x0000_0000, // dwFileDateMS
            0x0000_0000, // dwFileDateLS
        ];
        for dword in fixed_info {
            root.extend_from_slice(&dword.to_le_bytes());
        }
        pad4(root);
        root.extend_from_slice(&string_file_info);
        pad4(root);
        root.extend_from_slice(&var_file_info);
    })
}

fn build_rsrc_coff(frames: &[IconFrame], version_info: &[u8], manifest_xml: &[u8]) -> Vec<u8> {
    // Build GRPICONDIR payload for RT_GROUP_ICON
    let mut grp = Vec::new();
    grp.extend_from_slice(&0u16.to_le_bytes());
    grp.extend_from_slice(&1u16.to_le_bytes());
    grp.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    for (idx, f) in frames.iter().enumerate() {
        let dim = if f.size >= 256 { 0u8 } else { f.size as u8 };
        grp.push(dim);
        grp.push(dim);
        grp.push(0);
        grp.push(0);
        grp.extend_from_slice(&1u16.to_le_bytes());
        grp.extend_from_slice(&32u16.to_le_bytes());
        grp.extend_from_slice(&(f.payload.len() as u32).to_le_bytes());
        grp.extend_from_slice(&((idx + 1) as u16).to_le_bytes());
        let _ = f.is_png;
        let _ = &f.rgba;
    }

    // Resource types in strict ascending numeric order: 3 (RT_ICON), 14 (RT_GROUP_ICON), 16 (RT_VERSION), 24 (RT_MANIFEST)
    struct Leaf<'a> {
        res_id: u32,
        data: &'a [u8],
    }
    struct TypeGroup<'a> {
        type_id: u32,
        leaves: Vec<Leaf<'a>>,
    }

    let icon_leaves: Vec<Leaf> = frames
        .iter()
        .enumerate()
        .map(|(i, f)| Leaf {
            res_id: (i + 1) as u32,
            data: &f.payload,
        })
        .collect();

    let groups = [
        TypeGroup {
            type_id: 3, // RT_ICON
            leaves: icon_leaves,
        },
        TypeGroup {
            type_id: 14, // RT_GROUP_ICON
            leaves: vec![Leaf {
                res_id: 1,
                data: &grp,
            }],
        },
        TypeGroup {
            type_id: 16, // RT_VERSION
            leaves: vec![Leaf {
                res_id: 1,
                data: version_info,
            }],
        },
        TypeGroup {
            type_id: 24, // RT_MANIFEST
            leaves: vec![Leaf {
                res_id: 1,
                data: manifest_xml,
            }],
        },
    ];

    let total_leaves: usize = groups.iter().map(|g| g.leaves.len()).sum();

    // Compute exact offsets inside .rsrc section:
    // Root directory: 16 + 4*8 = 48 bytes
    let root_size = 16 + groups.len() * 8;
    // Level 2 directories (one per TypeGroup)
    let mut l2_offsets = Vec::with_capacity(groups.len());
    let mut cursor = root_size;
    for g in &groups {
        l2_offsets.push(cursor);
        cursor += 16 + g.leaves.len() * 8;
    }
    // Level 3 language directories (one per leaf, each 16 + 8 = 24 bytes)
    let l3_start = cursor;
    cursor += total_leaves * 24;
    // IMAGE_RESOURCE_DATA_ENTRY records (one per leaf, 16 bytes each)
    let data_entries_start = cursor;
    cursor += total_leaves * 16;
    // Payload blobs (4-byte aligned)
    let mut payload_offsets = Vec::with_capacity(total_leaves);
    for g in &groups {
        for leaf in &g.leaves {
            while !cursor.is_multiple_of(4) {
                cursor += 1;
            }
            payload_offsets.push(cursor);
            cursor += leaf.data.len();
        }
    }
    while !cursor.is_multiple_of(4) {
        cursor += 1;
    }

    let mut rsrc = vec![0u8; cursor];
    // Write Root Directory
    write_dir_header(&mut rsrc, 0, groups.len() as u16);
    for (i, g) in groups.iter().enumerate() {
        write_dir_entry(
            &mut rsrc,
            16 + i * 8,
            g.type_id,
            0x8000_0000 | (l2_offsets[i] as u32),
        );
    }

    // Write Level 2 & Level 3 & Data Entries & Payloads
    let mut relocs: Vec<u32> = Vec::with_capacity(total_leaves);
    let mut leaf_idx = 0usize;

    for (gi, g) in groups.iter().enumerate() {
        let l2_off = l2_offsets[gi];
        write_dir_header(&mut rsrc, l2_off, g.leaves.len() as u16);

        for (li, leaf) in g.leaves.iter().enumerate() {
            let l3_off = l3_start + leaf_idx * 24;
            let de_off = data_entries_start + leaf_idx * 16;
            let pay_off = payload_offsets[leaf_idx];

            write_dir_entry(
                &mut rsrc,
                l2_off + 16 + li * 8,
                leaf.res_id,
                0x8000_0000 | (l3_off as u32),
            );
            write_dir_header(&mut rsrc, l3_off, 1);
            write_dir_entry(&mut rsrc, l3_off + 16, 0x0409, de_off as u32);

            // IMAGE_RESOURCE_DATA_ENTRY
            write_u32(&mut rsrc, de_off, pay_off as u32);
            write_u32(&mut rsrc, de_off + 4, leaf.data.len() as u32);
            write_u32(&mut rsrc, de_off + 8, 0);
            write_u32(&mut rsrc, de_off + 12, 0);
            relocs.push(de_off as u32);

            rsrc[pay_off..pay_off + leaf.data.len()].copy_from_slice(leaf.data);
            leaf_idx += 1;
        }
    }

    // Assemble 1-section COFF object file (AMD64)
    let raw_len = rsrc.len() as u32;
    let ptr_to_raw = 60u32;
    let ptr_to_relocs = ptr_to_raw + raw_len;
    let ptr_to_symtab = ptr_to_relocs + (relocs.len() as u32) * 10;

    let mut obj = Vec::with_capacity(ptr_to_symtab as usize + 18 + 4);
    // COFF File Header (20 bytes)
    obj.extend_from_slice(&0x8664u16.to_le_bytes()); // Machine = AMD64
    obj.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    obj.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    obj.extend_from_slice(&ptr_to_symtab.to_le_bytes());
    obj.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    obj.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    obj.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // Section Header (40 bytes)
    obj.extend_from_slice(b".rsrc\0\0\0");
    obj.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    obj.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    obj.extend_from_slice(&raw_len.to_le_bytes());
    obj.extend_from_slice(&ptr_to_raw.to_le_bytes());
    obj.extend_from_slice(&ptr_to_relocs.to_le_bytes());
    obj.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    obj.extend_from_slice(&(relocs.len() as u16).to_le_bytes());
    obj.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    obj.extend_from_slice(&0x4000_0040u32.to_le_bytes()); // INITIALIZED_DATA | MEM_READ

    // Section raw data
    obj.extend_from_slice(&rsrc);

    // Relocations (IMAGE_REL_AMD64_ADDR32NB = 3)
    for r_va in relocs {
        obj.extend_from_slice(&r_va.to_le_bytes());
        obj.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex = 0 (".rsrc")
        obj.extend_from_slice(&3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }

    // Symbol Table (18 bytes)
    obj.extend_from_slice(b".rsrc\0\0\0");
    obj.extend_from_slice(&0u32.to_le_bytes()); // Value
    obj.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber = 1
    obj.extend_from_slice(&0u16.to_le_bytes()); // Type
    obj.push(3); // StorageClass = IMAGE_SYM_CLASS_STATIC
    obj.push(0); // NumberOfAuxSymbols

    // Empty String Table (4 bytes)
    obj.extend_from_slice(&4u32.to_le_bytes());

    obj
}

fn write_dir_header(buf: &mut [u8], off: usize, id_entries: u16) {
    // Characteristics(4), TimeDateStamp(4), Major(2), Minor(2), NumberOfNamedEntries(2), NumberOfIdEntries(2)
    write_u32(buf, off, 0);
    write_u32(buf, off + 4, 0);
    buf[off + 8..off + 10].copy_from_slice(&0u16.to_le_bytes());
    buf[off + 10..off + 12].copy_from_slice(&0u16.to_le_bytes());
    buf[off + 12..off + 14].copy_from_slice(&0u16.to_le_bytes());
    buf[off + 14..off + 16].copy_from_slice(&id_entries.to_le_bytes());
}

fn write_dir_entry(buf: &mut [u8], off: usize, name_or_id: u32, offset_to_data: u32) {
    write_u32(buf, off, name_or_id);
    write_u32(buf, off + 4, offset_to_data);
}

fn write_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}
