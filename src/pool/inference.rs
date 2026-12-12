//! Evidence about Unicode input conventions, independent of the legacy output recommendation.
//! 根据原始 Unicode 词形判别输入方案，保留所有合法结果。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use super::{FontPool, PoolEntry};
use crate::menk_pua::{is_menk_pua_nirugu, menk_char_shapes};
use crate::{Diagnostics, EncodingClass, Error, FontShaper, WrittenUnit};

/// Distinct canonical shape keys. Concatenate case-sensitive WrittenUnit names without separators.
/// 独立字形词表。按大小写拼接标准书写单元名称，重复收录不增加权重。
pub type ShapeLexicon = HashSet<String>;

fn shape_key(units: &[WrittenUnit]) -> String {
    units.iter().map(|unit| unit.as_str()).collect()
}

/// Build an unweighted shape lexicon from one Menk PUA word per line.
/// Skip malformed entries and mixed lines so separate words never form a synthetic key.
/// 从每行一词的蒙科立 PUA 词表建立字形集合，跳过混排、多词和有错码的行。
pub fn menk_pua_lexicon(words: &str) -> Result<ShapeLexicon, Error> {
    let shaper = FontShaper::builtin_menk_pua();
    let mut lexicon = ShapeLexicon::new();
    for word in words.lines() {
        if !word
            .chars()
            .all(|c| menk_char_shapes(c).is_some() || is_menk_pua_nirugu(c))
        {
            continue;
        }
        let shaped = shaper.shape_units(word)?;
        if shaped.diagnostics.is_clean() && shaped.value.iter().any(|unit| !unit.is_structural()) {
            lexicon.insert(shape_key(&shaped.value));
        }
    }
    Ok(lexicon)
}

/// Evidence for source conventions, separate from the number of possible normalizations.
/// 输入方案判别状态，与合法规范化结果的数量相互独立。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceStatus {
    /// No discriminating words and no competing clean readings.
    NoEvidence,
    /// Competing readings without a preference, or conflicting word evidence.
    Ambiguous,
    /// A strict subset of candidates satisfies every informative word. Ties are retained.
    Informative,
}

/// A reading produced by at least one clean candidate.
/// 按字形键和规范化文本分组，每组至少有一个零错码候选。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShapeOutcome {
    pub key: String,
    pub normalized_text: String,
    pub attested: bool,
    /// All compatible labels, including those with a position warning below.
    pub labels: Vec<String>,
    /// Same key and text as a clean candidate, with only a joining-position discrepancy.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub joining_warnings: BTreeMap<String, Diagnostics>,
    /// For an undecided word, labels still supported by the other words in this input.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context_labels: Vec<String>,
}

/// A distinct raw word and all its zero-based UTF-8 byte offsets in the original text.
/// 同一原词只判别一次，保留每次出现时在输入中的 UTF-8 起始字节偏移。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WordEvidence {
    pub input: String,
    pub byte_offsets: Vec<usize>,
    pub outcomes: Vec<ShapeOutcome>,
    /// Defects or no decoded units. Diagnostic clusters are relative to this word.
    pub rejected: BTreeMap<String, Diagnostics>,
    /// A mapping or normalization gap prevented a fair comparison. This word abstains.
    pub coverage_gap: bool,
    /// Empty when the word cannot distinguish candidates.
    pub supports: Vec<String>,
}

/// Support counts distinct informative words, never duplicate fonts or occurrences.
/// 每条候选方案得到的支持词数，重复词与重复字体不加权。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputRank {
    pub label: String,
    pub profile_id: String,
    pub font_name: String,
    pub support: usize,
}

/// Result of [`FontPool::infer_input`]. No candidate is chosen on a tie.
/// 单词或段落的输入方案判别报告，保留并列方案。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputInference {
    pub status: InferenceStatus,
    pub lexicon_size: usize,
    pub informative_words: usize,
    /// No candidate satisfies every informative word. This can also indicate incomplete data.
    pub conflicting_evidence: bool,
    /// All candidates satisfying every informative word, empty unless status is Informative.
    pub supported_labels: Vec<String>,
    pub rankings: Vec<InputRank>,
    pub words: Vec<WordEvidence>,
}

fn is_letter(c: char) -> bool {
    matches!(c as u32, 0x1820..=0x1878 | 0x1880..=0x18AA)
}

fn is_boundary(c: char) -> bool {
    !is_letter(c)
        && !matches!(
            c as u32,
            0x180A..=0x180F | 0x200C | 0x200D | 0x202F | 0xFEFF
        )
}

fn words(text: &str) -> Vec<WordEvidence> {
    let mut seen = HashMap::new();
    let mut words = Vec::new();
    // Include Nirugu, FVS, MVS, joiners and NNBSP in their original context.
    // split_whitespace would detach a suffix after U+202F.
    let mut offset = 0;
    for part in text.split_inclusive(is_boundary) {
        let word = part.trim_end_matches(is_boundary);
        if word.contains(is_letter) {
            let idx = *seen.entry(word).or_insert_with(|| {
                let index = words.len();
                words.push(WordEvidence {
                    input: word.to_owned(),
                    byte_offsets: Vec::new(),
                    outcomes: Vec::new(),
                    rejected: BTreeMap::new(),
                    coverage_gap: false,
                    supports: Vec::new(),
                });
                index
            });
            words[idx].byte_offsets.push(offset);
        }
        offset += part.len();
    }
    words
}

impl WordEvidence {
    fn evaluate(&mut self, entry: &PoolEntry, lexicon: &ShapeLexicon) -> Result<(), Error> {
        let result = entry.shaper.evaluate_word(&self.input)?;
        let (units, normalized_text) = result.value;
        let diag = result.diagnostics;
        let no_letters = units.iter().all(|unit| unit.is_structural());
        if diag.total_defects() != diag.chain_break_count || no_letters {
            // An unbound glyph can itself break a chain. Never infer the author's
            // convention from a missing profile rule or failed canonicalization.
            self.coverage_gap |= diag.unmapped_glyph_count > 0
                || diag.normalization_error_count > 0
                || (no_letters && diag.is_clean());
            self.rejected.insert(entry.label.clone(), diag);
            return Ok(());
        }
        let key = shape_key(&units);
        let group = if let Some(group) = self
            .outcomes
            .iter_mut()
            .find(|o| o.key == key && o.normalized_text == normalized_text)
        {
            group
        } else {
            self.outcomes.push(ShapeOutcome {
                attested: lexicon.contains(&key),
                key,
                normalized_text,
                labels: Vec::new(),
                joining_warnings: BTreeMap::new(),
                context_labels: Vec::new(),
            });
            self.outcomes.last_mut().unwrap()
        };
        group.labels.push(entry.label.clone());
        if diag.chain_break_count > 0 {
            group.joining_warnings.insert(entry.label.clone(), diag);
        }
        Ok(())
    }

    // A profile's position slots can disagree even when both outputs match.
    // Keep the warning, but never allow a group of only broken chains to vote.
    fn retain_clean_readings(&mut self) {
        self.outcomes.retain_mut(|group| {
            if group.joining_warnings.len() == group.labels.len() {
                self.rejected.append(&mut group.joining_warnings);
                return false;
            }
            true
        });
    }
}

impl FontPool {
    /// Compare *Unicode* profiles on each distinct original word. Use unique pool labels.
    /// With an empty lexicon, only a difference in successful decoding can discriminate.
    /// A word supports all attested readings, or all readings if none is attested.
    /// An isolated position warning cannot distinguish otherwise identical readings.
    /// Unanimous words, coverage gaps and words without clean readings abstain.
    ///
    /// 对每个不同原词比较 Unicode 方案。词表为空时只依靠塑形诊断。
    /// 优先支持词表收录的零错码结果。无法区分或映射不完整时不计票。
    pub fn infer_input(&self, text: &str, lexicon: &ShapeLexicon) -> Result<InputInference, Error> {
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.shaper.encoding_class() == EncodingClass::Unicode)
            .collect();
        entries.sort_by_key(|e| &e.label);
        if let Some(pair) = entries.windows(2).find(|p| p[0].label == p[1].label) {
            return Err(Error::ShapeFailure(format!(
                "infer_input requires unique pool labels / 输入判别的候选标签重复：{}",
                pair[0].label
            )));
        }
        let mut rankings: Vec<_> = entries
            .iter()
            .map(|entry| InputRank {
                label: entry.label.clone(),
                profile_id: entry.shaper.profile_id().to_owned(),
                font_name: entry.shaper.font_name().to_owned(),
                support: 0,
            })
            .collect();
        let mut words = words(text);
        let mut informative_words = 0;
        for word in &mut words {
            for entry in &entries {
                word.evaluate(entry, lexicon)?;
            }
            word.retain_clean_readings();
            if word.coverage_gap {
                continue;
            }
            let any_hit = word.outcomes.iter().any(|o| o.attested);
            let mut supports: Vec<_> = word
                .outcomes
                .iter()
                .filter(|o| o.attested == any_hit)
                .flat_map(|o| o.labels.iter().cloned())
                .collect();
            if !supports.is_empty() && supports.len() < entries.len() {
                informative_words += 1;
                supports.sort();
                for rank in &mut rankings {
                    if supports.contains(&rank.label) {
                        rank.support += 1;
                    }
                }
                word.supports = supports;
            }
        }

        rankings.sort_by_key(|r| std::cmp::Reverse(r.support));
        let supported_labels: Vec<_> = rankings
            .iter()
            .filter(|r| informative_words > 0 && r.support == informative_words)
            .map(|r| r.label.clone())
            .collect();
        let conflicting_evidence = informative_words > 0 && supported_labels.is_empty();
        let status = if !supported_labels.is_empty() {
            // Only annotate abstaining words after scoring. Context never feeds back into votes.
            for word in &mut words {
                if word.supports.is_empty() && word.outcomes.len() > 1 && !word.coverage_gap {
                    for outcome in &mut word.outcomes {
                        outcome.context_labels = outcome
                            .labels
                            .iter()
                            .filter(|label| supported_labels.contains(label))
                            .cloned()
                            .collect();
                    }
                }
            }
            InferenceStatus::Informative
        } else if conflicting_evidence || words.iter().any(|w| w.outcomes.len() > 1) {
            InferenceStatus::Ambiguous
        } else {
            InferenceStatus::NoEvidence
        };
        Ok(InputInference {
            status,
            lexicon_size: lexicon.len(),
            informative_words,
            conflicting_evidence,
            supported_labels,
            rankings,
            words,
        })
    }
}
