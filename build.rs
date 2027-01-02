//! Zero-dependency compile-time packer turning human-editable two-column (`<shape>\t<preview>`)
//! `data/words/*.txt` and `data/particles.txt` into `$OUT_DIR/shape_lexicon.bin` when the
//! `lexicon` Cargo feature is enabled.
//!
//! 零依赖编译期词表打包脚本：在启用 `lexicon` 特性时，直接解析 `data/words/*.txt` 与
//! `data/particles.txt` 首列 `<shape>`（以 `+` 分隔的 `WrittenUnit` 名称）并打包为紧凑的
//! `$OUT_DIR/shape_lexicon.bin`。

use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"MFLX";
const FORMAT_VERSION: u8 = 1;
const BLOCK_SIZE: usize = 32;
const UNIT_COUNT: u16 = 42;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/words");
    println!("cargo:rerun-if-changed=data/particles.txt");

    if env::var_os("CARGO_FEATURE_LEXICON").is_none() {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));

    let words_dir = manifest_dir.join("data/words");
    let particles_path = manifest_dir.join("data/particles.txt");

    // Strictly scan only `.txt` shard files so `data/words/README.md` is ignored.
    let mut word_files: Vec<PathBuf> = fs::read_dir(&words_dir)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", words_dir.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("failed to read entry in {}: {e}", words_dir.display()))
                .path()
        })
        .filter(|path| path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("txt"))
        .collect();
    word_files.sort();
    assert!(
        !word_files.is_empty(),
        "no *.txt shard files found in {}",
        words_dir.display()
    );

    for path in &word_files {
        if let Ok(rel) = path.strip_prefix(&manifest_dir) {
            println!("cargo:rerun-if-changed={}", rel.display());
        } else {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    let mut words: Vec<Vec<u8>> = Vec::with_capacity(65_000);
    for path in &word_files {
        load_shape_file_into(path, &mut words);
    }
    words.sort_unstable();
    words.dedup();

    let mut particles: Vec<Vec<u8>> = Vec::new();
    load_shape_file_into(&particles_path, &mut particles);
    particles.sort_unstable();
    particles.dedup();

    let encoded = encode_mflx_v1(&words, &particles);
    fs::write(out_dir.join("shape_lexicon.bin"), encoded)
        .expect("failed to write compiled shape_lexicon.bin to OUT_DIR");
}

fn load_shape_file_into(path: &Path, entries: &mut Vec<Vec<u8>>) {
    let file =
        File::open(path).unwrap_or_else(|e| panic!("failed to open {}: {e}", path.display()));
    let reader = BufReader::new(file);

    for (line_no, line_res) in reader.lines().enumerate() {
        let line = line_res.unwrap_or_else(|e| {
            panic!("I/O error reading {}:{}: {e}", path.display(), line_no + 1)
        });
        let trimmed = line.trim_matches(|c: char| c.is_ascii_whitespace());
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Left column before `\t` (and before any inline `#` comment) is the authoritative `<shape>`.
        let left = trimmed
            .split('\t')
            .next()
            .unwrap_or("")
            .split('#')
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| c.is_ascii_whitespace());
        if left.is_empty() {
            continue;
        }

        let mut ids = Vec::with_capacity(16);
        for tok in left.split('+') {
            let id = str_to_unit_id(tok).unwrap_or_else(|| {
                panic!(
                    "unknown WrittenUnit token {tok:?} at {}:{} (line {:?})",
                    path.display(),
                    line_no + 1,
                    left
                )
            });
            ids.push(id);
        }
        if !ids.is_empty() {
            entries.push(ids);
        }
    }
}

/// Exact bijection matching `mongol_norm::WrittenUnit::ALL` (42 variants) and `src/lexicon.rs`.
fn str_to_unit_id(tok: &str) -> Option<u8> {
    match tok {
        "A" => Some(0),
        "Aa" => Some(1),
        "B" => Some(2),
        "B2" => Some(3),
        "C" => Some(4),
        "Ch" => Some(5),
        "Cr" => Some(6),
        "D" => Some(7),
        "Dd" => Some(8),
        "F" => Some(9),
        "G" => Some(10),
        "Gx" => Some(11),
        "H" => Some(12),
        "Hr" => Some(13),
        "Hx" => Some(14),
        "I" => Some(15),
        "Ix" => Some(16),
        "J" => Some(17),
        "K" => Some(18),
        "K2" => Some(19),
        "L" => Some(20),
        "M" => Some(21),
        "Mvs" => Some(22),
        "N" => Some(23),
        "Nirugu" => Some(24),
        "O" => Some(25),
        "P" => Some(26),
        "R" => Some(27),
        "Rh" => Some(28),
        "S" => Some(29),
        "Sh" => Some(30),
        "Sz" => Some(31),
        "T" => Some(32),
        "U" => Some(33),
        "Ue" => Some(34),
        "Ux" => Some(35),
        "W" => Some(36),
        "Y" => Some(37),
        "Z" => Some(38),
        "Zr" => Some(39),
        "Zwj" => Some(40),
        "Zwnj" => Some(41),
        _ => None,
    }
}

fn push_varint(out: &mut Vec<u8>, mut value: usize) {
    while value >= 0x80 {
        out.push(((value & 0x7F) as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn pack_6bit_into(ids: &[u8], out: &mut Vec<u8>) {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &id in ids {
        acc |= u32::from(id & 0x3F) << bits;
        bits += 6;
        while bits >= 8 {
            out.push((acc & 0xFF) as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        out.push((acc & 0xFF) as u8);
    }
}

fn encode_mflx_v1(words: &[Vec<u8>], particles: &[Vec<u8>]) -> Vec<u8> {
    let word_count = u32::try_from(words.len()).expect("word count exceeds u32::MAX");
    let block_count = words.len().div_ceil(BLOCK_SIZE);
    let block_count_u32 = u32::try_from(block_count).expect("block count exceeds u32::MAX");
    let particle_count_u32 =
        u32::try_from(particles.len()).expect("particle count exceeds u32::MAX");

    let mut particle_buf = Vec::new();
    for part in particles {
        push_varint(&mut particle_buf, part.len());
        pack_6bit_into(part, &mut particle_buf);
    }

    let mut block_offsets: Vec<u32> = Vec::with_capacity(block_count);
    let mut block_data: Vec<u8> = Vec::with_capacity(words.len() * 4);
    let mut rem_ids: Vec<u8> = Vec::with_capacity(256);

    for chunk in words.chunks(BLOCK_SIZE) {
        let offset = u32::try_from(block_data.len()).expect("lexicon exceeds 4 GiB");
        block_offsets.push(offset);

        // Anchor entry 0: varint(len) + 6-bit packed unit IDs.
        let first = &chunk[0];
        push_varint(&mut block_data, first.len());
        pack_6bit_into(first, &mut block_data);

        if chunk.len() > 1 {
            // Front-coded metadata for entries 1..chunk.len():
            // packed nibble byte `(lcp_nib << 4) | rem_nib` where nibble 15 escapes to varint.
            rem_ids.clear();
            let mut prev = first.as_slice();
            for cur in &chunk[1..] {
                let lcp = prev
                    .iter()
                    .zip(cur.iter())
                    .take_while(|(a, b)| a == b)
                    .count();
                let rem = cur.len() - lcp;
                let lcp_nib = lcp.min(15) as u8;
                let rem_nib = rem.min(15) as u8;
                block_data.push((lcp_nib << 4) | rem_nib);
                if lcp_nib == 15 {
                    push_varint(&mut block_data, lcp);
                }
                if rem_nib == 15 {
                    push_varint(&mut block_data, rem);
                }
                rem_ids.extend_from_slice(&cur[lcp..]);
                prev = cur.as_slice();
            }
            // Contiguous 6-bit bitstream for all remaining unit IDs in this block.
            pack_6bit_into(&rem_ids, &mut block_data);
        }
    }

    let total_size = 24 + particle_buf.len() + block_offsets.len() * 4 + block_data.len();
    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_VERSION);
    out.push(BLOCK_SIZE as u8);
    out.extend_from_slice(&UNIT_COUNT.to_le_bytes());
    out.extend_from_slice(&word_count.to_le_bytes());
    out.extend_from_slice(&block_count_u32.to_le_bytes());
    out.extend_from_slice(&particle_count_u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&particle_buf);
    for off in block_offsets {
        out.extend_from_slice(&off.to_le_bytes());
    }
    out.extend_from_slice(&block_data);
    out
}
