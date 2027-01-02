//! Compact, zero-copy canonical Mongolian `WrittenUnit` shape lexicon (`ShapeLexicon`).
//!
//! Stores canonical single-word Mongolian shapes (including chachlag forms) and UTN #57 nominal
//! particles as a pure boolean membership set in a block-indexed, front-coded, 6-bit bit-packed
//! binary table (`MFLX` v1) with zero `unsafe`, zero runtime decompression, and zero heap
//! allocation on typical lookups.
//!
//! When the default `lexicon` Cargo feature is enabled, `build.rs` compiles the human-editable
//! UTF-8 wordlists `data/words/*.txt` and `data/particles.txt` at build time into
//! `$OUT_DIR/shape_lexicon.bin`, exposed via [`ShapeLexicon::builtin`]. Callers can also construct
//! custom lexicons directly from plain text ([`ShapeLexicon::from_words_text`]) or canonical
//! [`WrittenUnit`] slices ([`ShapeLexicon::from_entries`]).
//!
//! 紧凑零拷贝标准蒙古文字形词表（[`ShapeLexicon`]）：采用分块索引、前缀差分与 6-bit 位打包的纯布尔
//! 集合格式（`MFLX` v1），无 `unsafe`、零启动解压开销、常规查询零堆分配。启用默认 `lexicon` 特性时，
//! 由 `build.rs` 在编译期将可人工直接编辑的纯文本词表 `data/words/*.txt` 与 UTN #57 附着助词表
//! `data/particles.txt` 打包并通过 [`ShapeLexicon::builtin`] 内嵌；亦支持通过
//! [`ShapeLexicon::from_words_text`] 或 [`ShapeLexicon::from_entries`] 构建自定义词形表。

use std::borrow::Cow;
use std::cmp::Ordering;
#[cfg(feature = "lexicon")]
use std::sync::OnceLock;

use mongol_norm::WrittenUnit;

use crate::error::Error;
use crate::shaper::{utn57_shaper, MVS, NNBSP};

const MAGIC: &[u8; 4] = b"MFLX";
const FORMAT_VERSION: u8 = 1;
const HEADER_LEN: usize = 24;
const DEFAULT_BLOCK_SIZE: usize = 32;
const MAX_BLOCK_SIZE: usize = 64;
const STACK_UNIT_CAP: usize = 64;
const LETTER_A: char = '\u{1820}'; // ᠠ

const MVS_ID: u8 = match unit_to_id(WrittenUnit::Mvs) {
    Some(id) => id,
    None => unreachable!(),
};
const AA_ID: u8 = match unit_to_id(WrittenUnit::Aa) {
    Some(id) => id,
    None => unreachable!(),
};
const NIRUGU_ID: u8 = match unit_to_id(WrittenUnit::Nirugu) {
    Some(id) => id,
    None => unreachable!(),
};

/// How a candidate canonical [`WrittenUnit`] sequence matched a [`ShapeLexicon`].
///
/// Uses a two-level priority hierarchy for `Mvs`-joined forms so genuine nominal particles
/// (`WordOrParticle`) always take precedence over `Mvs`-joined ordinary word compounds
/// (`MvsCompound`).
///
/// 候选标准 [`WrittenUnit`] 序列在 [`ShapeLexicon`] 中的命中层级：词形/UTN #57 附着助词组合
/// （[`LexiconMatchKind::WordOrParticle`]）优先于 `Mvs` 连接的普通词复合形式
/// （[`LexiconMatchKind::MvsCompound`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexiconMatchKind {
    /// Highest-priority match: a direct word or particle, an intrinsic chachlag word in the
    /// wordlist, a standalone leading-`Mvs` particle sequence, or a word / chachlag word followed
    /// by one or more UTN #57 nominal particles.
    ///
    /// 第一优先级命中：完整单词或独立助词、词表内固有隔音尾词、独立前导 `Mvs` 助词序列，或单词/
    /// 隔音尾词后接一个或多个 UTN #57 附着助词。
    WordOrParticle,
    /// Secondary match for `Mvs`-joined sequences (non-particle suffixes such as ` ᠪᠠᠷ`/` ᠲᠠᠢ`/
    /// ` ᠯᠤᠭ᠎ᠠ` or `NNBSP`-joined ordinary words) where every chunk resolves to a known particle,
    /// ordinary word, or chachlag word.
    ///
    /// 第二优先级命中：由 `Mvs` 连接的多段序列（如不改变塑形的非助词后缀 ` ᠪᠠᠷ`/` ᠲᠠᠢ`/` ᠯᠤᠭ᠎ᠠ`
    /// 或以窄不换行空格相连的普通词），其中各分段均可拆解为词表内助词、单词或隔音尾词。
    MvsCompound,
}

/// Compact, zero-copy canonical Mongolian `WrittenUnit` shape membership set and UTN #57 nominal
/// particle table.
///
/// 紧凑零拷贝的标准蒙古文 `WrittenUnit` 单词与 UTN #57 附着助词集合表。
#[derive(Clone, Debug)]
pub struct ShapeLexicon {
    bytes: Cow<'static, [u8]>,
    block_size: usize,
    word_count: usize,
    block_count: usize,
    block_dir_start: usize,
    block_data_start: usize,
    particles: Vec<Vec<u8>>,
}

impl ShapeLexicon {
    /// Access the built-in compiled [`ShapeLexicon`] (generated at build time from
    /// `data/words/*.txt` and `data/particles.txt`).
    ///
    /// 获取内置编译好的 [`ShapeLexicon`]（编译期由 `data/words/*.txt` 与 `data/particles.txt` 打包生成）。
    #[cfg(feature = "lexicon")]
    pub fn builtin() -> &'static Self {
        static BUILTIN: OnceLock<ShapeLexicon> = OnceLock::new();
        BUILTIN.get_or_init(|| {
            const BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shape_lexicon.bin"));
            Self::from_bytes(BYTES)
                .expect("built-in shape_lexicon.bin compiled by build.rs must be valid")
        })
    }

    /// Parse and validate a zero-copy [`ShapeLexicon`] backed by static `MFLX` v1 bytes.
    /// 从静态 `MFLX` v1 字节切片零拷贝加载并校验 [`ShapeLexicon`]。
    pub fn from_bytes(bytes: &'static [u8]) -> Result<Self, Error> {
        Self::parse(Cow::Borrowed(bytes))
    }

    /// Parse and validate a [`ShapeLexicon`] taking ownership of `MFLX` v1 bytes.
    /// 从拥有的 `MFLX` v1 字节缓冲区加载并校验 [`ShapeLexicon`]。
    pub fn from_owned_bytes(bytes: Vec<u8>) -> Result<Self, Error> {
        Self::parse(Cow::Owned(bytes))
    }

    /// Build a [`ShapeLexicon`] in memory from canonical [`WrittenUnit`] word and particle slices.
    /// Duplicate and empty entries are deduplicated and ignored automatically.
    ///
    /// 从标准 [`WrittenUnit`] 词形与助词序列构建内存中的 [`ShapeLexicon`]（自动去重并忽略空序列）。
    pub fn from_entries<'a>(
        words: impl IntoIterator<Item = &'a [WrittenUnit]>,
        particles: impl IntoIterator<Item = &'a [WrittenUnit]>,
    ) -> Result<Self, Error> {
        let encoded = Self::encode_bytes(words, particles)?;
        Self::from_owned_bytes(encoded)
    }

    /// Build a [`ShapeLexicon`] directly from plain UTF-8 word and particle lists
    /// (one entry per line; blank lines and `#` comment lines are ignored).
    ///
    /// Each non-empty line accepts either:
    /// 1. The canonical two-column or shape-only format `<WrittenUnit+...>[\t<preview>]` (matching
    ///    `data/words/*.txt` and `data/particles.txt`, e.g. `T+A+L+Mvs+Aa\tᠲᠠᠯ᠎ᠠ` or `O+A\t ᠤ᠋ᠠ᠌`),
    ///    where the `+`-joined `WrittenUnit` column before `\t` is parsed directly; OR
    /// 2. Raw Mongolian Unicode text (shaped via `utn57_shaper()`; particle lines starting with
    ///    `U+202F` or `U+180E` are shaped in post-word `Mvs` context `"ᠠ" + line` and sliced
    ///    strictly after `WrittenUnit::Mvs`). Only ASCII whitespace is trimmed so leading `U+202F`
    ///    is never stripped.
    ///
    /// 直接从纯文本 UTF-8 词表与助词表（每行一条，忽略空行与 `#` 注释）构建 [`ShapeLexicon`]。
    /// 每行同时兼容 `<WrittenUnit+...>[\t<预览文本>]` 两列/纯字形格式（直接解析 `\t` 之前的
    /// `+` 分隔单元序列）以及原始蒙古文文本行（带前导 `U+202F`/`U+180E` 的助词行在真实词后
    /// `Mvs` 上下文中塑形，仅裁剪 ASCII 空白以确保不误删 `U+202F`）。
    pub fn from_words_text(words_txt: &str, particles_txt: &str) -> Result<Self, Error> {
        let shaper = utn57_shaper();

        let mut word_vecs: Vec<Vec<WrittenUnit>> = Vec::new();
        for (idx, line) in words_txt.lines().enumerate() {
            let trimmed = line.trim_matches(|c: char| c.is_ascii_whitespace());
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let units = if let Some(parsed) = parse_canonical_shape_line(trimmed, idx + 1)? {
                parsed
            } else {
                shaper.shape(trimmed).map_err(|e| {
                    Error::InvalidLexicon(format!("failed to shape word line {}: {e}", idx + 1))
                })?
            };
            if !units.is_empty() {
                word_vecs.push(units);
            }
        }

        let mut particle_vecs: Vec<Vec<WrittenUnit>> = Vec::new();
        for (idx, line) in particles_txt.lines().enumerate() {
            let trimmed = line.trim_matches(|c: char| c.is_ascii_whitespace());
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let units = if let Some(parsed) = parse_canonical_shape_line(trimmed, idx + 1)? {
                parsed
            } else if trimmed.starts_with(NNBSP) || trimmed.starts_with(MVS) {
                let shaped = shaper.shape(&format!("{LETTER_A}{trimmed}")).map_err(|e| {
                    Error::InvalidLexicon(format!("failed to shape particle line {}: {e}", idx + 1))
                })?;
                let mvs_pos = shaped
                    .iter()
                    .position(|&u| u == WrittenUnit::Mvs)
                    .ok_or_else(|| {
                        Error::InvalidLexicon(format!(
                            "particle line {} did not yield Mvs in post-word context",
                            idx + 1
                        ))
                    })?;
                shaped[mvs_pos + 1..].to_vec()
            } else {
                shaper.shape(trimmed).map_err(|e| {
                    Error::InvalidLexicon(format!("failed to shape particle line {}: {e}", idx + 1))
                })?
            };
            if !units.is_empty() {
                particle_vecs.push(units);
            }
        }

        Self::from_entries(
            word_vecs.iter().map(Vec::as_slice),
            particle_vecs.iter().map(Vec::as_slice),
        )
    }

    /// Encode canonical [`WrittenUnit`] words and particles into the compact `MFLX` v1 format.
    /// 将标准 [`WrittenUnit`] 词形与助词编码为紧凑的 `MFLX` v1 二进制字节。
    pub fn encode_bytes<'a>(
        words: impl IntoIterator<Item = &'a [WrittenUnit]>,
        particles: impl IntoIterator<Item = &'a [WrittenUnit]>,
    ) -> Result<Vec<u8>, Error> {
        let mut encoded_words: Vec<Vec<u8>> = Vec::new();
        for w in words {
            if w.is_empty() {
                continue;
            }
            encoded_words.push(encode_unit_slice(w)?);
        }
        encoded_words.sort_unstable();
        encoded_words.dedup();

        let mut encoded_particles: Vec<Vec<u8>> = Vec::new();
        for p in particles {
            if p.is_empty() {
                continue;
            }
            encoded_particles.push(encode_unit_slice(p)?);
        }
        encoded_particles.sort_unstable();
        encoded_particles.dedup();

        encode_mflx_v1(&encoded_words, &encoded_particles)
    }

    /// Raw underlying `MFLX` v1 binary bytes.
    /// 返回底层原始 `MFLX` v1 二进制字节切片。
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Number of distinct canonical word shapes in this lexicon.
    /// 词表中包含的不同标准单词词形数量。
    pub fn len(&self) -> usize {
        self.word_count
    }

    /// Alias for [`ShapeLexicon::len`]: number of distinct canonical word shapes.
    /// [`ShapeLexicon::len`] 的别名：词表中包含的不同标准单词词形数量。
    pub fn word_count(&self) -> usize {
        self.word_count
    }

    /// Returns `true` if this lexicon contains zero word shapes and zero particles.
    /// 判断词表（单词与助词）是否均为空。
    pub fn is_empty(&self) -> bool {
        self.word_count == 0 && self.particles.is_empty()
    }

    /// Number of distinct canonical UTN #57 nominal particle shapes in this lexicon.
    /// 词表中包含的不同标准 UTN #57 附着助词字形数量。
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }

    /// Returns `true` if `units` is directly present in the word table.
    ///
    /// Calligraphic `WrittenUnit::Nirugu` (`U+180A`) appearing strictly inside a word (or inside a
    /// chunk of a chachlag word, never at a chunk's leading or trailing edge) is ignored during
    /// lookup, whereas leading/trailing `Nirugu` affix/stem notations are not stripped.
    ///
    /// 查询 `units` 是否直接存在于单词表中；词内（非词首/词尾）用于拉长字干的书法延音符
    /// `WrittenUnit::Nirugu`（`U+180A`）在查询时自动忽略，词首或词尾的词缀连接符不剥离。
    pub fn contains(&self, units: &[WrittenUnit]) -> bool {
        if units.is_empty() || self.word_count == 0 {
            return false;
        }
        if units.len() <= STACK_UNIT_CAP {
            let mut buf = [0u8; STACK_UNIT_CAP];
            for (dst, &u) in buf.iter_mut().zip(units) {
                let Some(id) = unit_to_id(u) else {
                    return false;
                };
                *dst = id;
            }
            self.contains_word_ids(&buf[..units.len()])
        } else {
            let mut buf = Vec::with_capacity(units.len());
            for &u in units {
                let Some(id) = unit_to_id(u) else {
                    return false;
                };
                buf.push(id);
            }
            self.contains_word_ids(&buf)
        }
    }

    /// Returns `true` if `particle` is present in the UTN #57 nominal particle table (ignoring
    /// strictly interior calligraphic `WrittenUnit::Nirugu`).
    /// 查询 `particle` 是否存在于 UTN #57 附着助词表中（自动忽略非首尾的书法延音符 `Nirugu`）。
    pub fn contains_particle(&self, particle: &[WrittenUnit]) -> bool {
        if particle.is_empty() || self.particles.is_empty() {
            return false;
        }
        if particle.len() <= STACK_UNIT_CAP {
            let mut buf = [0u8; STACK_UNIT_CAP];
            for (dst, &u) in buf.iter_mut().zip(particle) {
                let Some(id) = unit_to_id(u) else {
                    return false;
                };
                *dst = id;
            }
            self.contains_part_ids(&buf[..particle.len()])
        } else {
            let mut buf = Vec::with_capacity(particle.len());
            for &u in particle {
                let Some(id) = unit_to_id(u) else {
                    return false;
                };
                buf.push(id);
            }
            self.contains_part_ids(&buf)
        }
    }

    /// Match a canonical [`WrittenUnit`] sequence against this lexicon using two-level priority:
    ///
    /// 1. [`LexiconMatchKind::WordOrParticle`]:
    ///    - Without `Mvs`: direct word or particle membership;
    ///    - With `Mvs`: direct chachlag word membership, standalone leading-`Mvs` particle(s),
    ///      word/particle + `Mvs` + particle(s), or chachlag word + `Mvs` + particle(s).
    /// 2. [`LexiconMatchKind::MvsCompound`]:
    ///    - With `Mvs`: every `Mvs`-delimited chunk resolves (via dynamic programming) to a
    ///      particle, ordinary word (including non-particle suffixes), or chachlag word.
    /// 3. `None`: unseen out-of-vocabulary sequence.
    ///
    /// 使用两级优先级在词表中匹配标准 [`WrittenUnit`] 序列：优先命中单词/固有隔音尾词/UTN #57
    /// 附着助词组合（[`LexiconMatchKind::WordOrParticle`]），其次尝试基于动态规划的 `Mvs` 复合词
    /// 拆解（[`LexiconMatchKind::MvsCompound`]），均未命中则返回 `None`。
    pub fn matches(&self, units: &[WrittenUnit]) -> Option<LexiconMatchKind> {
        if units.is_empty() || self.is_empty() {
            return None;
        }
        if units.len() <= STACK_UNIT_CAP {
            let mut buf = [0u8; STACK_UNIT_CAP];
            for (dst, &u) in buf.iter_mut().zip(units) {
                *dst = unit_to_id(u)?;
            }
            self.matches_ids(&buf[..units.len()])
        } else {
            let mut buf = Vec::with_capacity(units.len());
            for &u in units {
                buf.push(unit_to_id(u)?);
            }
            self.matches_ids(&buf)
        }
    }

    fn matches_ids(&self, ids: &[u8]) -> Option<LexiconMatchKind> {
        if !ids.contains(&MVS_ID) {
            return if self.contains_word_ids(ids) || self.contains_part_ids(ids) {
                Some(LexiconMatchKind::WordOrParticle)
            } else {
                None
            };
        }

        // Intrinsic chachlag word stored directly in `words` (e.g. `ᠲᠠᠯ᠎ᠠ`).
        if self.contains_word_ids(ids) {
            return Some(LexiconMatchKind::WordOrParticle);
        }

        let chunks: Vec<&[u8]> = ids.split(|&b| b == MVS_ID).collect();
        let m = chunks.len();
        debug_assert!(m >= 2);

        // Priority 1: `WordOrParticle` (all trailing chunks must be non-empty particles).
        if chunks[1..].iter().all(|c| !c.is_empty()) {
            let c0 = chunks[0];
            let all_tail_particles =
                |start: usize| chunks[start..].iter().all(|c| self.contains_part_ids(c));

            if c0.is_empty() {
                if all_tail_particles(1) {
                    return Some(LexiconMatchKind::WordOrParticle);
                }
            } else {
                if (self.contains_word_ids(c0) || self.contains_part_ids(c0))
                    && all_tail_particles(1)
                {
                    return Some(LexiconMatchKind::WordOrParticle);
                }
                if m >= 3
                    && chunks[1] == [AA_ID]
                    && self.contains_chachlag_ids(c0)
                    && all_tail_particles(2)
                {
                    return Some(LexiconMatchKind::WordOrParticle);
                }
            }
        }

        // Priority 2: `MvsCompound` bottom-up DP over `Mvs`-delimited chunks.
        let mut dp = vec![false; m + 1];
        dp[m] = true;

        for i in (1..m).rev() {
            let ci = chunks[i];
            if ci.is_empty() {
                continue;
            }
            dp[i] = (dp[i + 1] && (self.contains_part_ids(ci) || self.contains_word_ids(ci)))
                || (i + 1 < m
                    && dp[i + 2]
                    && chunks[i + 1] == [AA_ID]
                    && self.contains_chachlag_ids(ci));
        }

        let c0 = chunks[0];
        if c0.is_empty() {
            dp[0] = dp[1];
        } else {
            dp[0] = (dp[1] && (self.contains_word_ids(c0) || self.contains_part_ids(c0)))
                || (dp[2] && chunks[1] == [AA_ID] && self.contains_chachlag_ids(c0));
        }

        dp[0].then_some(LexiconMatchKind::MvsCompound)
    }

    fn contains_word_ids(&self, ids: &[u8]) -> bool {
        if self.contains_ids(ids) {
            return true;
        }
        if can_strip_interior_nirugu(ids) {
            return with_stripped_nirugu(ids, |stripped| self.contains_ids(stripped));
        }
        false
    }

    fn contains_part_ids(&self, ids: &[u8]) -> bool {
        if self.contains_particle_ids(ids) {
            return true;
        }
        if can_strip_interior_nirugu(ids) {
            return with_stripped_nirugu(ids, |stripped| self.contains_particle_ids(stripped));
        }
        false
    }

    fn contains_chachlag_ids(&self, stem: &[u8]) -> bool {
        if stem.is_empty() || self.word_count == 0 {
            return false;
        }
        let total = stem.len() + 2;
        if total <= STACK_UNIT_CAP {
            let mut buf = [0u8; STACK_UNIT_CAP];
            buf[..stem.len()].copy_from_slice(stem);
            buf[stem.len()] = MVS_ID;
            buf[stem.len() + 1] = AA_ID;
            self.contains_word_ids(&buf[..total])
        } else {
            let mut buf = Vec::with_capacity(total);
            buf.extend_from_slice(stem);
            buf.push(MVS_ID);
            buf.push(AA_ID);
            self.contains_word_ids(&buf)
        }
    }

    fn contains_particle_ids(&self, ids: &[u8]) -> bool {
        self.particles
            .binary_search_by(|entry| entry.as_slice().cmp(ids))
            .is_ok()
    }

    fn contains_ids(&self, target: &[u8]) -> bool {
        if self.block_count == 0 {
            return false;
        }

        // Binary search block anchors (entry 0 of each block) to locate the candidate block.
        let mut lo = 0usize;
        let mut hi = self.block_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.compare_block_anchor(mid, target) {
                Ordering::Equal => return true,
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
            }
        }
        if lo == 0 {
            return false;
        }
        self.search_within_block(lo - 1, target)
    }

    fn block_slice(&self, block_idx: usize) -> &[u8] {
        let data = &self.bytes;
        let dir_pos = self.block_dir_start + block_idx * 4;
        let start = self.block_data_start
            + u32::from_le_bytes([
                data[dir_pos],
                data[dir_pos + 1],
                data[dir_pos + 2],
                data[dir_pos + 3],
            ]) as usize;
        let end = if block_idx + 1 < self.block_count {
            let next_pos = dir_pos + 4;
            self.block_data_start
                + u32::from_le_bytes([
                    data[next_pos],
                    data[next_pos + 1],
                    data[next_pos + 2],
                    data[next_pos + 3],
                ]) as usize
        } else {
            data.len()
        };
        &data[start..end]
    }

    fn compare_block_anchor(&self, block_idx: usize, target: &[u8]) -> Ordering {
        let block = self.block_slice(block_idx);
        let mut cursor = 0usize;
        let Some(anchor_len) = read_varint(block, &mut cursor) else {
            return Ordering::Greater;
        };
        let packed_bytes = (anchor_len * 6).div_ceil(8);
        let Some(packed) = block.get(cursor..cursor + packed_bytes) else {
            return Ordering::Greater;
        };
        let min_len = anchor_len.min(target.len());
        for (idx, &t) in target.iter().take(min_len).enumerate() {
            let b = unpack_6bit_at(packed, idx);
            match b.cmp(&t) {
                Ordering::Equal => {}
                ord => return ord,
            }
        }
        anchor_len.cmp(&target.len())
    }

    fn search_within_block(&self, block_idx: usize, target: &[u8]) -> bool {
        let block = self.block_slice(block_idx);
        let entries_in_block = self
            .block_size
            .min(self.word_count.saturating_sub(block_idx * self.block_size));
        if entries_in_block == 0 {
            return false;
        }

        let mut cursor = 0usize;
        let Some(anchor_len) = read_varint(block, &mut cursor) else {
            return false;
        };
        let anchor_packed_bytes = (anchor_len * 6).div_ceil(8);
        let Some(anchor_packed) = block.get(cursor..cursor + anchor_packed_bytes) else {
            return false;
        };
        cursor += anchor_packed_bytes;

        if entries_in_block == 1 {
            return self.compare_block_anchor(block_idx, target) == Ordering::Equal;
        }

        // Parse front-coded `(lcp, rem_len)` headers for entries `1..entries_in_block` onto the stack.
        let non_anchor_count = entries_in_block - 1;
        let mut headers = [(0usize, 0usize); MAX_BLOCK_SIZE];
        let mut max_len = anchor_len;
        let mut prev_len = anchor_len;
        for slot in headers.iter_mut().take(non_anchor_count) {
            let Some(&h) = block.get(cursor) else {
                return false;
            };
            cursor += 1;
            let lcp_nib = (h >> 4) as usize;
            let rem_nib = (h & 0x0F) as usize;
            let lcp = if lcp_nib == 15 {
                let Some(v) = read_varint(block, &mut cursor) else {
                    return false;
                };
                v
            } else {
                lcp_nib
            };
            let rem = if rem_nib == 15 {
                let Some(v) = read_varint(block, &mut cursor) else {
                    return false;
                };
                v
            } else {
                rem_nib
            };
            if lcp > prev_len {
                return false;
            }
            prev_len = lcp + rem;
            if prev_len > max_len {
                max_len = prev_len;
            }
            *slot = (lcp, rem);
        }

        let rem_stream = &block[cursor..];
        let mut bit_unit_idx = 0usize;

        if max_len <= STACK_UNIT_CAP {
            let mut cur = [0u8; STACK_UNIT_CAP];
            for (i, dst) in cur.iter_mut().take(anchor_len).enumerate() {
                *dst = unpack_6bit_at(anchor_packed, i);
            }
            let mut cur_len = anchor_len;
            match cur[..cur_len].cmp(target) {
                Ordering::Equal => return true,
                Ordering::Greater => return false,
                Ordering::Less => {}
            }
            for &(lcp, rem) in headers.iter().take(non_anchor_count) {
                for dst in cur.iter_mut().skip(lcp).take(rem) {
                    *dst = unpack_6bit_at(rem_stream, bit_unit_idx);
                    bit_unit_idx += 1;
                }
                cur_len = lcp + rem;
                match cur[..cur_len].cmp(target) {
                    Ordering::Equal => return true,
                    Ordering::Greater => return false,
                    Ordering::Less => {}
                }
            }
            false
        } else {
            let mut cur = Vec::with_capacity(max_len);
            for i in 0..anchor_len {
                cur.push(unpack_6bit_at(anchor_packed, i));
            }
            match cur.as_slice().cmp(target) {
                Ordering::Equal => return true,
                Ordering::Greater => return false,
                Ordering::Less => {}
            }
            for &(lcp, rem) in headers.iter().take(non_anchor_count) {
                cur.truncate(lcp);
                for _ in 0..rem {
                    cur.push(unpack_6bit_at(rem_stream, bit_unit_idx));
                    bit_unit_idx += 1;
                }
                match cur.as_slice().cmp(target) {
                    Ordering::Equal => return true,
                    Ordering::Greater => return false,
                    Ordering::Less => {}
                }
            }
            false
        }
    }

    fn parse(bytes: Cow<'static, [u8]>) -> Result<Self, Error> {
        let data = bytes.as_ref();
        if data.len() < HEADER_LEN {
            return Err(Error::InvalidLexicon(
                "lexicon data is shorter than 24-byte header".to_owned(),
            ));
        }
        if &data[0..4] != MAGIC {
            return Err(Error::InvalidLexicon("invalid MFLX magic bytes".to_owned()));
        }
        let version = data[4];
        if version != FORMAT_VERSION {
            return Err(Error::InvalidLexicon(format!(
                "unsupported lexicon format version {version} (expected {FORMAT_VERSION})"
            )));
        }
        let block_size = usize::from(data[5]);
        if block_size == 0 || block_size > MAX_BLOCK_SIZE {
            return Err(Error::InvalidLexicon(format!(
                "invalid block size {block_size} (expected 1..={MAX_BLOCK_SIZE})"
            )));
        }
        let unit_count = u16::from_le_bytes([data[6], data[7]]) as usize;
        if unit_count != WrittenUnit::ALL.len() {
            return Err(Error::InvalidLexicon(format!(
                "incompatible WrittenUnit table size {unit_count} (expected {})",
                WrittenUnit::ALL.len()
            )));
        }
        let word_count = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
        let block_count = u32::from_le_bytes([data[12], data[13], data[14], data[15]]) as usize;
        let particle_count = u32::from_le_bytes([data[16], data[17], data[18], data[19]]) as usize;

        let expected_blocks = word_count.div_ceil(block_size);
        if block_count != expected_blocks {
            return Err(Error::InvalidLexicon(format!(
                "block_count {block_count} does not match word_count {word_count} / block_size {block_size}"
            )));
        }

        let mut cursor = HEADER_LEN;
        let mut particles = Vec::with_capacity(particle_count);
        for _ in 0..particle_count {
            let len = read_varint(data, &mut cursor).ok_or_else(|| {
                Error::InvalidLexicon("truncated particle length varint".to_owned())
            })?;
            let packed_bytes = (len * 6).div_ceil(8);
            let packed = data
                .get(cursor..cursor + packed_bytes)
                .ok_or_else(|| Error::InvalidLexicon("truncated particle bitstream".to_owned()))?;
            cursor += packed_bytes;
            let mut ids = Vec::with_capacity(len);
            for i in 0..len {
                let id = unpack_6bit_at(packed, i);
                if usize::from(id) >= unit_count {
                    return Err(Error::InvalidLexicon(format!(
                        "particle contains out-of-range WrittenUnit id {id}"
                    )));
                }
                ids.push(id);
            }
            particles.push(ids);
        }

        let block_dir_start = cursor;
        let dir_bytes = block_count
            .checked_mul(4)
            .ok_or_else(|| Error::InvalidLexicon("block directory size overflow".to_owned()))?;
        let block_data_start = block_dir_start
            .checked_add(dir_bytes)
            .ok_or_else(|| Error::InvalidLexicon("block data offset overflow".to_owned()))?;
        if block_data_start > data.len() {
            return Err(Error::InvalidLexicon(
                "truncated block offset directory".to_owned(),
            ));
        }

        let block_data_len = data.len() - block_data_start;
        let mut prev_offset = 0usize;
        for b in 0..block_count {
            let p = block_dir_start + b * 4;
            let off = u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as usize;
            if b == 0 && off != 0 {
                return Err(Error::InvalidLexicon(format!(
                    "first block offset must be 0, got {off}"
                )));
            }
            if off < prev_offset || off > block_data_len {
                return Err(Error::InvalidLexicon(format!(
                    "invalid block #{b} offset {off} (prev={prev_offset}, data_len={block_data_len})"
                )));
            }
            prev_offset = off;
        }

        // Validate every block's internal framing once at load time so lookups are panic-free.
        for b in 0..block_count {
            let p = block_dir_start + b * 4;
            let start = block_data_start
                + u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as usize;
            let end = if b + 1 < block_count {
                let np = p + 4;
                block_data_start
                    + u32::from_le_bytes([data[np], data[np + 1], data[np + 2], data[np + 3]])
                        as usize
            } else {
                data.len()
            };
            let block = &data[start..end];
            let entries_in_block = block_size.min(word_count - b * block_size);
            validate_block(block, entries_in_block, b)?;
        }

        Ok(Self {
            bytes,
            block_size,
            word_count,
            block_count,
            block_dir_start,
            block_data_start,
            particles,
        })
    }
}

fn parse_canonical_shape_line(
    trimmed: &str,
    line_no: usize,
) -> Result<Option<Vec<WrittenUnit>>, Error> {
    let left = trimmed
        .split('\t')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| c.is_ascii_whitespace());
    if !left.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Ok(None);
    }
    let mut units = Vec::with_capacity(16);
    for tok in left.split('+') {
        let unit = tok.parse::<WrittenUnit>().map_err(|_| {
            Error::InvalidLexicon(format!(
                "unknown WrittenUnit token {tok:?} on line {line_no}"
            ))
        })?;
        units.push(unit);
    }
    Ok(Some(units))
}

fn can_strip_interior_nirugu(ids: &[u8]) -> bool {
    ids.contains(&NIRUGU_ID)
        && ids
            .split(|&b| b == MVS_ID)
            .all(|chunk| chunk.first() != Some(&NIRUGU_ID) && chunk.last() != Some(&NIRUGU_ID))
}

fn with_stripped_nirugu<F: FnOnce(&[u8]) -> bool>(ids: &[u8], f: F) -> bool {
    if ids.len() <= STACK_UNIT_CAP {
        let mut buf = [0u8; STACK_UNIT_CAP];
        let mut len = 0usize;
        for &b in ids {
            if b != NIRUGU_ID {
                buf[len] = b;
                len += 1;
            }
        }
        len > 0 && f(&buf[..len])
    } else {
        let stripped: Vec<u8> = ids.iter().copied().filter(|&b| b != NIRUGU_ID).collect();
        !stripped.is_empty() && f(&stripped)
    }
}

fn validate_block(block: &[u8], entries_in_block: usize, block_idx: usize) -> Result<(), Error> {
    let mut cursor = 0usize;
    let anchor_len = read_varint(block, &mut cursor).ok_or_else(|| {
        Error::InvalidLexicon(format!("block #{block_idx}: truncated anchor length"))
    })?;
    let anchor_bytes = (anchor_len * 6).div_ceil(8);
    if cursor + anchor_bytes > block.len() {
        return Err(Error::InvalidLexicon(format!(
            "block #{block_idx}: truncated anchor units"
        )));
    }
    cursor += anchor_bytes;

    if entries_in_block <= 1 {
        return Ok(());
    }

    let mut prev_len = anchor_len;
    let mut total_rem_units = 0usize;
    for j in 1..entries_in_block {
        let &h = block.get(cursor).ok_or_else(|| {
            Error::InvalidLexicon(format!(
                "block #{block_idx} entry #{j}: truncated header byte"
            ))
        })?;
        cursor += 1;
        let lcp_nib = (h >> 4) as usize;
        let rem_nib = (h & 0x0F) as usize;
        let lcp = if lcp_nib == 15 {
            read_varint(block, &mut cursor).ok_or_else(|| {
                Error::InvalidLexicon(format!("block #{block_idx} entry #{j}: truncated lcp"))
            })?
        } else {
            lcp_nib
        };
        let rem = if rem_nib == 15 {
            read_varint(block, &mut cursor).ok_or_else(|| {
                Error::InvalidLexicon(format!("block #{block_idx} entry #{j}: truncated rem"))
            })?
        } else {
            rem_nib
        };
        if lcp > prev_len {
            return Err(Error::InvalidLexicon(format!(
                "block #{block_idx} entry #{j}: lcp {lcp} exceeds previous length {prev_len}"
            )));
        }
        prev_len = lcp + rem;
        total_rem_units += rem;
    }

    let rem_bytes = (total_rem_units * 6).div_ceil(8);
    if cursor + rem_bytes > block.len() {
        return Err(Error::InvalidLexicon(format!(
            "block #{block_idx}: truncated packed unit stream (need {rem_bytes} bytes, have {})",
            block.len() - cursor
        )));
    }
    Ok(())
}

fn encode_unit_slice(units: &[WrittenUnit]) -> Result<Vec<u8>, Error> {
    let mut ids = Vec::with_capacity(units.len());
    for &u in units {
        let id = unit_to_id(u).ok_or_else(|| {
            Error::InvalidLexicon(format!("unsupported WrittenUnit variant {u:?}"))
        })?;
        ids.push(id);
    }
    Ok(ids)
}

fn encode_mflx_v1(words: &[Vec<u8>], particles: &[Vec<u8>]) -> Result<Vec<u8>, Error> {
    let word_count = u32::try_from(words.len())
        .map_err(|_| Error::InvalidLexicon("word count exceeds u32::MAX".to_owned()))?;
    let block_count = words.len().div_ceil(DEFAULT_BLOCK_SIZE);
    let block_count_u32 = u32::try_from(block_count)
        .map_err(|_| Error::InvalidLexicon("block count exceeds u32::MAX".to_owned()))?;
    let particle_count_u32 = u32::try_from(particles.len())
        .map_err(|_| Error::InvalidLexicon("particle count exceeds u32::MAX".to_owned()))?;

    let mut particle_buf = Vec::new();
    for part in particles {
        push_varint(&mut particle_buf, part.len());
        pack_6bit_into(part, &mut particle_buf);
    }

    let mut block_offsets: Vec<u32> = Vec::with_capacity(block_count);
    let mut block_data: Vec<u8> = Vec::with_capacity(words.len() * 4);
    let mut rem_ids: Vec<u8> = Vec::with_capacity(256);

    for chunk in words.chunks(DEFAULT_BLOCK_SIZE) {
        let offset = u32::try_from(block_data.len())
            .map_err(|_| Error::InvalidLexicon("lexicon data exceeds 4 GiB".to_owned()))?;
        block_offsets.push(offset);

        let first = &chunk[0];
        push_varint(&mut block_data, first.len());
        pack_6bit_into(first, &mut block_data);

        if chunk.len() > 1 {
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
            pack_6bit_into(&rem_ids, &mut block_data);
        }
    }

    let total_size = HEADER_LEN + particle_buf.len() + block_offsets.len() * 4 + block_data.len();
    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_VERSION);
    out.push(DEFAULT_BLOCK_SIZE as u8);
    out.extend_from_slice(&(WrittenUnit::ALL.len() as u16).to_le_bytes());
    out.extend_from_slice(&word_count.to_le_bytes());
    out.extend_from_slice(&block_count_u32.to_le_bytes());
    out.extend_from_slice(&particle_count_u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&particle_buf);
    for off in block_offsets {
        out.extend_from_slice(&off.to_le_bytes());
    }
    out.extend_from_slice(&block_data);
    Ok(out)
}

const fn unit_to_id(unit: WrittenUnit) -> Option<u8> {
    match unit {
        WrittenUnit::A => Some(0),
        WrittenUnit::Aa => Some(1),
        WrittenUnit::B => Some(2),
        WrittenUnit::B2 => Some(3),
        WrittenUnit::C => Some(4),
        WrittenUnit::Ch => Some(5),
        WrittenUnit::Cr => Some(6),
        WrittenUnit::D => Some(7),
        WrittenUnit::Dd => Some(8),
        WrittenUnit::F => Some(9),
        WrittenUnit::G => Some(10),
        WrittenUnit::Gx => Some(11),
        WrittenUnit::H => Some(12),
        WrittenUnit::Hr => Some(13),
        WrittenUnit::Hx => Some(14),
        WrittenUnit::I => Some(15),
        WrittenUnit::Ix => Some(16),
        WrittenUnit::J => Some(17),
        WrittenUnit::K => Some(18),
        WrittenUnit::K2 => Some(19),
        WrittenUnit::L => Some(20),
        WrittenUnit::M => Some(21),
        WrittenUnit::Mvs => Some(22),
        WrittenUnit::N => Some(23),
        WrittenUnit::Nirugu => Some(24),
        WrittenUnit::O => Some(25),
        WrittenUnit::P => Some(26),
        WrittenUnit::R => Some(27),
        WrittenUnit::Rh => Some(28),
        WrittenUnit::S => Some(29),
        WrittenUnit::Sh => Some(30),
        WrittenUnit::Sz => Some(31),
        WrittenUnit::T => Some(32),
        WrittenUnit::U => Some(33),
        WrittenUnit::Ue => Some(34),
        WrittenUnit::Ux => Some(35),
        WrittenUnit::W => Some(36),
        WrittenUnit::Y => Some(37),
        WrittenUnit::Z => Some(38),
        WrittenUnit::Zr => Some(39),
        WrittenUnit::Zwj => Some(40),
        WrittenUnit::Zwnj => Some(41),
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

fn read_varint(data: &[u8], cursor: &mut usize) -> Option<usize> {
    let mut result = 0usize;
    let mut shift = 0u32;
    loop {
        let &byte = data.get(*cursor)?;
        *cursor += 1;
        let low = usize::from(byte & 0x7F);
        result |= low.checked_shl(shift)?;
        if (byte & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= usize::BITS {
            return None;
        }
    }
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

#[inline]
fn unpack_6bit_at(packed: &[u8], unit_idx: usize) -> u8 {
    let bit_pos = unit_idx * 6;
    let byte_pos = bit_pos / 8;
    let shift = bit_pos % 8;
    let lo = u16::from(packed[byte_pos]);
    let hi = if shift > 2 && byte_pos + 1 < packed.len() {
        u16::from(packed[byte_pos + 1])
    } else {
        0
    };
    (((lo | (hi << 8)) >> shift) & 0x3F) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_to_id_matches_written_unit_all_bijection() {
        for (idx, &unit) in WrittenUnit::ALL.iter().enumerate() {
            assert_eq!(unit_to_id(unit), Some(idx as u8), "mismatch on {unit:?}");
        }
    }

    #[test]
    fn encode_decode_roundtrip_and_two_level_mvs_matching() {
        let w_mol = [WrittenUnit::M, WrittenUnit::O, WrittenUnit::L];
        let w_gar = [WrittenUnit::G, WrittenUnit::A, WrittenUnit::R];
        let w_bar = [WrittenUnit::B, WrittenUnit::A, WrittenUnit::R];
        let w_tala = [
            WrittenUnit::T,
            WrittenUnit::A,
            WrittenUnit::L,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ];
        let w_luga = [
            WrittenUnit::L,
            WrittenUnit::O,
            WrittenUnit::H,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ];
        let w_long: Vec<WrittenUnit> = (0..75)
            .map(|i| WrittenUnit::ALL[i % WrittenUnit::ALL.len()])
            .collect();
        let p_un = [WrittenUnit::O, WrittenUnit::A];
        let p_iyan = [
            WrittenUnit::I,
            WrittenUnit::Y,
            WrittenUnit::A,
            WrittenUnit::A,
        ];

        let lex = ShapeLexicon::from_entries(
            [
                w_mol.as_slice(),
                w_gar.as_slice(),
                w_bar.as_slice(),
                w_tala.as_slice(),
                w_luga.as_slice(),
                w_mol.as_slice(),
                &[],
                w_long.as_slice(),
            ],
            [p_un.as_slice(), p_iyan.as_slice(), p_un.as_slice(), &[]],
        )
        .unwrap();

        assert_eq!(lex.len(), 6);
        assert_eq!(lex.word_count(), 6);
        assert_eq!(lex.particle_count(), 2);
        assert!(!lex.is_empty());

        // Whole word, intrinsic chachlag word, and > 64-unit word -> WordOrParticle.
        assert!(lex.contains(&w_mol));
        assert!(lex.contains(&w_tala));
        assert!(lex.contains(&w_long));
        assert_eq!(lex.matches(&w_mol), Some(LexiconMatchKind::WordOrParticle));
        assert_eq!(lex.matches(&w_tala), Some(LexiconMatchKind::WordOrParticle));
        assert_eq!(lex.matches(&w_long), Some(LexiconMatchKind::WordOrParticle));

        // Particle membership & standalone / single / chained particle sequences -> WordOrParticle.
        assert!(lex.contains_particle(&p_un));
        assert!(lex.contains_particle(&p_iyan));
        assert!(!lex.contains_particle(&w_bar));

        let leading_part = [WrittenUnit::Mvs, WrittenUnit::O, WrittenUnit::A];
        assert_eq!(
            lex.matches(&leading_part),
            Some(LexiconMatchKind::WordOrParticle)
        );

        let inflected = [
            WrittenUnit::G,
            WrittenUnit::A,
            WrittenUnit::R,
            WrittenUnit::Mvs,
            WrittenUnit::O,
            WrittenUnit::A,
        ];
        assert_eq!(
            lex.matches(&inflected),
            Some(LexiconMatchKind::WordOrParticle)
        );

        let chained_particles = [
            WrittenUnit::G,
            WrittenUnit::A,
            WrittenUnit::R,
            WrittenUnit::Mvs,
            WrittenUnit::O,
            WrittenUnit::A,
            WrittenUnit::Mvs,
            WrittenUnit::I,
            WrittenUnit::Y,
            WrittenUnit::A,
            WrittenUnit::A,
        ];
        assert_eq!(
            lex.matches(&chained_particles),
            Some(LexiconMatchKind::WordOrParticle)
        );

        // Chachlag word + particle -> WordOrParticle.
        let tala_un = [
            WrittenUnit::T,
            WrittenUnit::A,
            WrittenUnit::L,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
            WrittenUnit::Mvs,
            WrittenUnit::O,
            WrittenUnit::A,
        ];
        assert_eq!(
            lex.matches(&tala_un),
            Some(LexiconMatchKind::WordOrParticle)
        );

        // Word + non-particle word (` ᠪᠠᠷ`) & word + chachlag suffix (` ᠯᠤᠭ᠎ᠠ`) -> MvsCompound.
        let gar_bar = [
            WrittenUnit::G,
            WrittenUnit::A,
            WrittenUnit::R,
            WrittenUnit::Mvs,
            WrittenUnit::B,
            WrittenUnit::A,
            WrittenUnit::R,
        ];
        assert_eq!(lex.matches(&gar_bar), Some(LexiconMatchKind::MvsCompound));

        let mol_luga = [
            WrittenUnit::M,
            WrittenUnit::O,
            WrittenUnit::L,
            WrittenUnit::Mvs,
            WrittenUnit::L,
            WrittenUnit::O,
            WrittenUnit::H,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ];
        assert_eq!(lex.matches(&mol_luga), Some(LexiconMatchKind::MvsCompound));

        // Chachlag word + non-particle suffix -> MvsCompound.
        let tala_bar = [
            WrittenUnit::T,
            WrittenUnit::A,
            WrittenUnit::L,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
            WrittenUnit::Mvs,
            WrittenUnit::B,
            WrittenUnit::A,
            WrittenUnit::R,
        ];
        assert_eq!(lex.matches(&tala_bar), Some(LexiconMatchKind::MvsCompound));

        // Unknown chunk or empty trailing chunk fails cleanly.
        let bad_tail = [
            WrittenUnit::G,
            WrittenUnit::A,
            WrittenUnit::R,
            WrittenUnit::Mvs,
            WrittenUnit::T,
        ];
        assert_eq!(lex.matches(&bad_tail), None);
        let trailing_mvs = [
            WrittenUnit::G,
            WrittenUnit::A,
            WrittenUnit::R,
            WrittenUnit::Mvs,
        ];
        assert_eq!(lex.matches(&trailing_mvs), None);
    }

    #[test]
    fn from_words_text_preserves_nnbsp_context_for_particles() {
        let words_txt = "\n# word list\nᠮᠣᠩᠭᠣᠯ\n\n  ᠭᠡᠷ  \n";
        let particles_txt = "# UTN #57 particles\n\u{202F}ᠠ\n\u{202F}ᠤᠨ\n\u{202F}ᠨᠦᠭᠦᠳ\nᠤᠤ\n";
        let lex = ShapeLexicon::from_words_text(words_txt, particles_txt).unwrap();
        assert_eq!(lex.word_count(), 2);
        assert_eq!(lex.particle_count(), 4);

        // `\u{202F}ᠠ` must produce `[Aa]` (NOT `[A, Aa]`!) and `\u{202F}ᠨᠦᠭᠦᠳ` must produce
        // `[N, O, G, O, O, A]` in post-word MVS context.
        assert!(lex.contains_particle(&[WrittenUnit::Aa]));
        assert!(!lex.contains_particle(&[WrittenUnit::A, WrittenUnit::Aa]));
        assert!(lex.contains_particle(&[
            WrittenUnit::N,
            WrittenUnit::O,
            WrittenUnit::G,
            WrittenUnit::O,
            WrittenUnit::O,
            WrittenUnit::A,
        ]));

        let shaper = utn57_shaper();
        let mongol = shaper.shape("ᠮᠣᠩᠭᠣᠯ").unwrap();
        let mongol_un = shaper.shape("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ").unwrap();
        let uu = shaper.shape("ᠤᠤ").unwrap();
        assert_eq!(lex.matches(&mongol), Some(LexiconMatchKind::WordOrParticle));
        assert_eq!(
            lex.matches(&mongol_un),
            Some(LexiconMatchKind::WordOrParticle)
        );
        assert_eq!(lex.matches(&uu), Some(LexiconMatchKind::WordOrParticle));

        // Also supports `<shape>\t<preview>` two-column and `<shape>`-only lines directly.
        let two_col = ShapeLexicon::from_words_text(
            "# two-column + shape-only\nT+A+L+Mvs+Aa\tᠲᠠᠯ\u{180E}ᠠ\nG+A+R\n",
            "O+A\t\u{202F}ᠤ\u{180B}ᠠ\u{180C}\nAa\n",
        )
        .unwrap();
        assert_eq!(two_col.word_count(), 2);
        assert_eq!(two_col.particle_count(), 2);
        assert!(two_col.contains(&[
            WrittenUnit::T,
            WrittenUnit::A,
            WrittenUnit::L,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ]));
        assert!(two_col.contains(&[WrittenUnit::G, WrittenUnit::A, WrittenUnit::R]));
        assert!(two_col.contains_particle(&[WrittenUnit::O, WrittenUnit::A]));
        assert!(two_col.contains_particle(&[WrittenUnit::Aa]));

        assert!(ShapeLexicon::from_words_text("NotAUnit+A\tfoo\n", "").is_err());
    }

    #[test]
    fn empty_lexicon_and_corrupt_header_rejection() {
        let empty = ShapeLexicon::from_entries([], []).unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.particle_count(), 0);
        assert!(!empty.contains(&[WrittenUnit::A]));
        assert_eq!(empty.matches(&[WrittenUnit::A]), None);

        assert!(ShapeLexicon::from_owned_bytes(vec![0; 10]).is_err());
        let mut bad_magic = empty.as_bytes().to_vec();
        bad_magic[0] = b'X';
        assert!(ShapeLexicon::from_owned_bytes(bad_magic).is_err());
        let mut bad_ver = empty.as_bytes().to_vec();
        bad_ver[4] = 99;
        assert!(ShapeLexicon::from_owned_bytes(bad_ver).is_err());
    }

    #[test]
    fn interior_nirugu_is_ignored_while_edge_nirugu_is_rejected() {
        let lex =
            ShapeLexicon::from_words_text("ᠡᠨᠳᠡ\nᠲᠠᠯ\u{180E}ᠠ\n", "\u{202F}ᠡᠴᠡ\n\u{202F}ᠶᠢᠨ\n")
                .unwrap();
        let shaper = utn57_shaper();

        // Interior spine-stretching Nirugu matches in plain word, inflected word, and chachlag word.
        for ok in [
            "ᠡ\u{180A}ᠨᠳᠡ",
            "ᠡ\u{180A}ᠨᠳᠡ\u{202F}ᠡᠴᠡ",
            "ᠲᠠ\u{180A}ᠯ\u{180E}ᠠ",
            "ᠲᠠ\u{180A}ᠯ\u{180E}ᠠ\u{202F}ᠶᠢᠨ",
        ] {
            let u = shaper.shape(ok).unwrap();
            assert_eq!(
                lex.matches(&u),
                Some(LexiconMatchKind::WordOrParticle),
                "expected interior Nirugu match for {ok:?}"
            );
        }

        // Leading or trailing Nirugu (or edge Nirugu adjacent to Mvs) is NOT stripped.
        for bad in [
            "\u{180A}ᠡᠨᠳᠡ",
            "ᠡᠨᠳᠡ\u{180A}",
            "ᠲᠠᠯ\u{180A}\u{180E}ᠠ",
            "ᠡᠨᠳᠡ\u{202F}\u{180A}ᠡᠴᠡ",
        ] {
            let u = shaper.shape(bad).unwrap();
            assert!(!lex.contains(&u), "edge Nirugu must not match {bad:?}");
            assert_eq!(lex.matches(&u), None, "edge Nirugu must not match {bad:?}");
        }
    }

    #[cfg(feature = "lexicon")]
    #[test]
    fn builtin_lexicon_loads_and_matches_core_words_and_particles() {
        let lex = ShapeLexicon::builtin();
        assert_eq!(lex.word_count(), 62_880);
        assert_eq!(lex.particle_count(), 35);
        assert!(lex.as_bytes().len() < 300_000);

        let shaper = utn57_shaper();
        let mongol = shaper.shape("ᠮᠣᠩᠭᠣᠯ").unwrap();
        assert!(lex.contains(&mongol));
        assert_eq!(lex.matches(&mongol), Some(LexiconMatchKind::WordOrParticle));

        // Affix/stem fragments containing Nirugu or ZWJ/ZWNJ are NOT in the built-in lexicon.
        for fragment in ["\u{180A}ᠩᠬᠠᠢ", "ᠠ\u{180A}", "ᠠᠭᠤᠯ\u{200D}", "\u{200D}ᠨ"]
        {
            let u = shaper.shape(fragment).unwrap();
            assert!(
                !lex.contains(&u),
                "fragment {fragment:?} must not be in builtin words"
            );
            assert_eq!(
                lex.matches(&u),
                None,
                "fragment {fragment:?} must not match builtin lexicon"
            );
        }

        // Interior calligraphic spine-stretching `Nirugu` is ignored during lookup, while leading
        // or trailing `Nirugu` is NOT stripped.
        let ende_inner = shaper.shape("ᠡ\u{180A}ᠨᠳᠡ").unwrap();
        assert!(ende_inner.contains(&WrittenUnit::Nirugu));
        assert!(lex.contains(&ende_inner));
        assert_eq!(
            lex.matches(&ende_inner),
            Some(LexiconMatchKind::WordOrParticle)
        );

        let ende_inner_ece = shaper.shape("ᠡ\u{180A}ᠨᠳᠡ\u{202F}ᠡᠴᠡ").unwrap();
        assert_eq!(
            lex.matches(&ende_inner_ece),
            Some(LexiconMatchKind::WordOrParticle)
        );

        let ende_leading = shaper.shape("\u{180A}ᠡᠨᠳᠡ").unwrap();
        let ende_trailing = shaper.shape("ᠡᠨᠳᠡ\u{180A}").unwrap();
        assert!(!lex.contains(&ende_leading));
        assert!(!lex.contains(&ende_trailing));
        assert_eq!(lex.matches(&ende_leading), None);
        assert_eq!(lex.matches(&ende_trailing), None);

        // UTN #57 particle shapes (` ᠠ/ ᠡ` -> `[Aa]`, ` ᠨᠦᠭᠦᠳ` -> `[N, O, G, O, O, A]`) are in
        // `particles`, while ordinary word `ᠨᠥᠬᠦᠳ` (`[N, O, I, G, O, O, A]`) is in `words` only.
        assert!(lex.contains_particle(&[WrittenUnit::Aa]));
        assert!(lex.contains_particle(&[
            WrittenUnit::N,
            WrittenUnit::O,
            WrittenUnit::G,
            WrittenUnit::O,
            WrittenUnit::O,
            WrittenUnit::A,
        ]));
        let nokud = [
            WrittenUnit::N,
            WrittenUnit::O,
            WrittenUnit::I,
            WrittenUnit::G,
            WrittenUnit::O,
            WrittenUnit::O,
            WrittenUnit::A,
        ];
        assert!(lex.contains(&nokud));
        assert!(!lex.contains_particle(&nokud));
    }
}
