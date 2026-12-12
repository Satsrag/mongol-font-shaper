use mongol_font_shaper::{
    cli, menk_pua_lexicon, DetectionStatus, EncodingClass, FontPool, FontProfile, FontShaper,
    InferenceStatus, PositionalForms, ShapeLexicon,
};

const YI: &str = "ᠰᠠᠶᠢᠬᠠᠨ";
const II: &str = "ᠰᠠᠢᠢᠬᠠᠨ";
const I: &str = "ᠰᠠᠢᠬᠠᠨ";
const NOTO: &str = "tests/fonts/NotoSansMongolian-Regular.ttf";

fn paired_shapes() -> ShapeLexicon {
    include_str!("fixtures/paired-shapes.txt")
        .lines()
        .map(str::to_owned)
        .collect()
}

// Exercise real shaping offline. The modified in-memory profile simulates two
// mapping differences and a joining error. It does not represent any vendor.
fn pool(labels: &[&str]) -> FontPool {
    let mut pool = FontPool::new();
    for &label in labels {
        let mut profile = FontProfile::builtin_utn57();
        if matches!(label, "alt" | "single") {
            profile.id = format!("synthetic-{label}");
            for rule in &mut profile.rules {
                for name in &rule.glyph_names {
                    match (label, name.as_str()) {
                        ("alt", "uni1836.Y.medi") | (_, "uni1822.II.medi") => {
                            rule.forms = Some(PositionalForms::uniform("I:medi"));
                        }
                        ("alt", "uni1837.R.fina") => {
                            rule.forms = Some(PositionalForms::uniform("R:medi"))
                        }
                        _ => {}
                    }
                }
            }
        }
        pool.push(label, FontShaper::from_path(NOTO, 0, &profile).unwrap());
    }
    pool
}

#[test]
fn intersect_independent_words_without_rewriting_the_ambiguous_one() {
    let pool = pool(&["ref", "single", "alt"]);
    let report = pool
        .infer_input(&format!("{YI} {II} ᠭᠡᠷ"), &paired_shapes())
        .unwrap();
    assert_eq!(report.informative_words, 2);
    assert_eq!(report.words[0].outcomes.len(), 2);
    assert_eq!(report.words[1].supports, ["alt", "single"]);
    assert_eq!(report.words[2].supports, ["ref", "single"]);
    assert_eq!(report.supported_labels, ["single"]);
    assert_eq!(report.rankings[0].support, 2);
    let first = &report.words[0];
    assert!(first.supports.is_empty());
    assert_eq!(first.outcomes[0].key, "SAIIAAAA");
    assert!(first.outcomes[0].context_labels.is_empty());
    assert_eq!(first.outcomes[1].key, "SAYIAAAA");
    assert_eq!(first.outcomes[1].context_labels, ["single"]);
}

#[test]
fn only_a_matching_clean_reading_can_keep_a_joining_warning_in_contention() {
    // Same glyph, same canonical key and text. A position slot alone differs.
    let mut profile = FontProfile::builtin_utn57();
    let rule = profile
        .rules
        .iter_mut()
        .find(|r| r.glyph_names.iter().any(|n| n == "GAa.fina"))
        .unwrap();
    rule.forms = Some(PositionalForms::uniform("G:init Aa:fina"));
    let mut candidates = FontPool::new();
    candidates.push(
        "position",
        FontShaper::from_path(NOTO, 0, &profile).unwrap(),
    );
    let word = "ᠡᠬᠡ";
    let lexicon = ShapeLexicon::new();
    let alone = candidates.infer_input(word, &lexicon).unwrap();
    assert!(alone.words[0].outcomes.is_empty());
    assert_eq!(alone.words[0].rejected["position"].chain_break_count, 1);

    candidates.push(
        "ref",
        FontShaper::from_path(NOTO, 0, &FontProfile::builtin_utn57()).unwrap(),
    );
    let report = candidates.infer_input(word, &lexicon).unwrap();
    assert_eq!(report.status, InferenceStatus::NoEvidence);
    assert_eq!(report.informative_words, 0);
    assert!(report.words[0].supports.is_empty());
    let group = &report.words[0].outcomes[0];
    assert_eq!(group.labels, ["position", "ref"]);
    assert_eq!(group.joining_warnings["position"].chain_break_count, 1);
}

#[test]
fn changing_context_changes_only_the_supported_reading_of_the_first_word() {
    let a = pool(&["alt", "ref"]);
    let b = pool(&["ref", "alt"]);
    for (word, candidate, key) in [(II, "alt", "SAIIAAAA"), (I, "ref", "SAYIAAAA")] {
        let text = format!("{YI} {word}");
        let report = a.infer_input(&text, &paired_shapes()).unwrap();
        assert_eq!(report, b.infer_input(&text, &paired_shapes()).unwrap());
        assert_eq!(report.supported_labels, [candidate]);
        assert_eq!(report.informative_words, 1);
        let first = &report.words[0];
        assert_eq!(first.input, YI);
        assert!(first.supports.is_empty());
        assert_eq!(first.outcomes.len(), 2);
        for outcome in &first.outcomes {
            assert!(outcome.attested);
            if outcome.key == key {
                assert_eq!(outcome.context_labels, [candidate]);
            } else {
                assert!(outcome.context_labels.is_empty());
            }
        }
    }
}

#[test]
fn clean_alternatives_do_not_vote_by_order_multiplicity_or_repetition() {
    let a = pool(&["alt", "ref", "twin"]);
    let b = pool(&["twin", "ref", "alt"]);
    assert_eq!(
        a.detect_text(YI).unwrap().status,
        DetectionStatus::Ambiguous
    );
    for lexicon in [ShapeLexicon::new(), paired_shapes()] {
        let text = format!("{YI} {YI}᠂{YI}");
        let report = a.infer_input(&text, &lexicon).unwrap();
        assert_eq!(report, b.infer_input(&text, &lexicon).unwrap());
        assert_eq!(report.status, InferenceStatus::Ambiguous);
        assert_eq!(report.informative_words, 0);
        assert!(report.supported_labels.is_empty());
        assert!(report.rankings.iter().all(|r| r.support == 0));
        assert_eq!(report.words.len(), 1);
        let word = &report.words[0];
        assert_eq!(word.byte_offsets.len(), 3);
        assert_eq!(word.outcomes.len(), 2);
        let outcomes = &word.outcomes;
        assert_eq!(outcomes[0].key, "SAIIAAAA");
        assert_eq!(outcomes[0].labels, ["alt"]);
        assert_eq!(outcomes[1].key, "SAYIAAAA");
        assert_eq!(outcomes[1].labels, ["ref", "twin"]);
        assert_ne!(outcomes[0].normalized_text, outcomes[1].normalized_text);
        assert!(outcomes
            .iter()
            .all(|o| o.attested == lexicon.contains(&o.key)));
    }
}

#[test]
fn distinguish_words_retain_unlisted_readings_and_flag_conflicts() {
    let pool = pool(&["ref", "alt", "twin"]);
    let keys = paired_shapes();
    let report = pool.infer_input(II, &keys).unwrap();
    assert_eq!(report.status, InferenceStatus::Informative);
    assert_eq!(report.supported_labels, ["alt"]);
    assert_eq!(report.words[0].outcomes.len(), 2);
    assert_eq!(report.words[0].outcomes[1].key, "SAIIIAAAA");
    assert!(!report.words[0].outcomes[1].attested);
    assert_eq!(
        pool.infer_input(II, &ShapeLexicon::new()).unwrap().status,
        InferenceStatus::Ambiguous
    );

    let text = format!("{YI}᠂ {I} {I} \n ᠮᠣᠩᠭᠣᠯ");
    let paragraph = pool.infer_input(&text, &keys).unwrap();
    assert_eq!(paragraph.informative_words, 1);
    assert_eq!(paragraph.supported_labels, ["ref", "twin"]);
    assert_eq!(paragraph.words[0].outcomes.len(), 2);
    assert!(paragraph.words[0].supports.is_empty());
    assert_eq!(paragraph.words[1].supports, ["ref", "twin"]);
    let mixed = pool.infer_input(&format!("{text} {II}"), &keys).unwrap();
    assert_eq!(mixed.status, InferenceStatus::Ambiguous);
    assert!(mixed.conflicting_evidence);
    assert!(mixed.supported_labels.is_empty());
    assert!(mixed.rankings.iter().all(|r| r.support == 1));
}

#[test]
fn preserve_controls_offsets_and_use_independent_defects_without_a_dictionary() {
    let mut pool = pool(&["ref", "alt"]);
    pool.push_menk_pua("unrelated");
    let lexicon = ShapeLexicon::new();
    for text in ["", "abc，中文᠃ ᠑᠒\u{200D}\u{180D}", "ᠮᠣᠩᠭᠣᠯ", "ᠪ᠋ᠠ"] {
        let report = pool.infer_input(text, &lexicon).unwrap();
        assert_eq!(report.status, InferenceStatus::NoEvidence, "{text}");
        assert_eq!(report.rankings.len(), 2);
        assert!(report.supported_labels.is_empty());
    }
    let words = [
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ",
        "ᠠᠬ᠎ᠠ",
        "\u{200D}ᠤᠨ",
        "ᠪ\u{200C}ᠠ",
        "ᠰ᠊ᠠ",
        "ᠲᠦ᠍",
        "ᠲᠦ",
    ];
    let text = format!("汉字{}! abc", words.join("᠂"));
    let report = pool.infer_input(&text, &lexicon).unwrap();
    assert_eq!(report.words.len(), words.len());
    for (word, raw) in report.words.iter().zip(words) {
        assert_eq!(word.input, raw);
        assert!(text[word.byte_offsets[0]..].starts_with(raw));
    }

    let report = pool
        .infer_input(&format!("{YI}，ᠭᠡᠷ ᠭᠡᠷ"), &lexicon)
        .unwrap();
    assert_eq!(report.informative_words, 1);
    assert_eq!(report.supported_labels, ["ref"]);
    assert_eq!(report.words[1].rejected["alt"].chain_break_count, 1);
    assert_eq!(report.words[0].outcomes.len(), 2);
}

#[test]
fn dictionary_entries_are_a_set_and_never_join_across_separators() {
    let word = "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}";
    let keys = menk_pua_lexicon(&format!("{word}\r\n{word}\n{word} {word}\n{word}!\n")).unwrap();
    assert_eq!(keys, ShapeLexicon::from(["MOAGNNOL".into()]));
}

#[test]
fn missing_profile_rules_are_not_evidence_against_the_source() {
    let mut pool = pool(&["ref"]);
    let incomplete = FontProfile::new("unbound", EncodingClass::Unicode);
    pool.push("gap", FontShaper::from_path(NOTO, 0, &incomplete).unwrap());
    let report = pool.infer_input(YI, &paired_shapes()).unwrap();
    assert_eq!(report.status, InferenceStatus::NoEvidence);
    assert!(report.words[0].coverage_gap);
    assert!(report.words[0].rejected["gap"].unmapped_glyph_count > 0);
    assert_eq!(report.words[0].outcomes[0].key, "SAYIAAAA");
    assert!(report.supported_labels.is_empty());
}

#[test]
fn cli_inference_with_paired_fixture() {
    let args = [
        "detect",
        "--infer",
        "--pool",
        &format!("ref={NOTO}:utn57"),
        "--lexicon",
        "tests/fixtures/paired-shapes.txt",
        "--json",
        YI,
    ]
    .map(String::from);
    let mut stdout = Vec::new();
    cli::run_with_io(&args, &mut std::io::empty(), &mut stdout, &mut Vec::new()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(json["status"], "no_evidence"); // One candidate cannot discriminate.
    assert_eq!(json["words"][0]["outcomes"][0]["key"], "SAYIAAAA");
    assert_eq!(json["words"][0]["outcomes"][0]["attested"], true);
}
