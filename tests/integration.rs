//! Comprehensive integration tests for `mongol-font-shaper`.
//! `mongol-font-shaper` 全链路中英双语集成测试套件。
//!
//! All tests in this suite rely exclusively on the repository's permissively licensed
//! OFL-1.1 reference font (`tests/fonts/NotoSansMongolian-Regular.ttf`) and built-in/in-memory
//! `FontProfile` fixtures so `cargo test` passes 100% offline on any fresh clone.
//! 本测试套件仅依赖仓库内置的 OFL-1.1 开源字体（`tests/fonts/NotoSansMongolian-Regular.ttf`）
//! 与内存中的 `FontProfile` 夹具，确保任何新克隆环境均可离线 100% 通过 `cargo test`。

use std::io::Cursor;

use mongol_font_shaper::{
    audit_font_gids, cli::run_with_io, format_positioned_unit, generate_draft_profile,
    inspect_font, render_calibration_html, utn57_shaper, CalibrationServer, DetectionStatus,
    EncodingClass, FontPool, FontProfile, FontShaper, GidBucket, GlyphRuleSpec, PositionalForms,
    PositionedWrittenUnit, RuleKind, UnitPosition, WrittenUnit,
};

const NOTO_TTF_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fonts/NotoSansMongolian-Regular.ttf"
);

fn noto_bytes() -> Vec<u8> {
    std::fs::read(NOTO_TTF_PATH).expect("NotoSansMongolian-Regular.ttf must exist in tests/fonts/")
}

/// Test Output 1 (`PositionedWrittenUnit`), Output 2 (`WrittenUnit` matching `mongol-norm`),
/// and Output 3 (canonical UTN #57 `String` with mixed-script passthrough).
/// 测试三种标准输出形态：
/// 1. `PositionedWrittenUnit` 位置字形单元序列；
/// 2. 与 `mongol-norm` 完全对齐的 `WrittenUnit` 序列；
/// 3. 保留汉英数字与标点透传的标准 UTN #57 Unicode 文本。
#[test]
fn three_canonical_outputs_and_mongol_norm_parity() {
    let profile = FontProfile::builtin_utn57();
    let shaper = FontShaper::from_bytes(noto_bytes(), 0, &profile)
        .expect("FontShaper should initialize cleanly / FontShaper 应当成功初始化");
    let ref_shaper = utn57_shaper();

    // Representative UTN #57 words covering bowed ligatures, NG+G velar clusters,
    // diphthongs, MVS chachlag (`-a/-e`), NNBSP (`U+202F`) case suffixes, Nirugu, and ZWNJ.
    // 典型蒙古文测试词表：涵盖弯头辅音合字、NG+G 舌根音连写、双元音、MVS 隔音尾、U+202F 格后缀、Nirugu 与 ZWNJ。
    let words = [
        "ᠮᠣᠩᠭᠣᠯ",           // monggol
        "ᠪᠢᠴᠢᠭ",            // bicig
        "ᠦᠨᠳᠦᠰᠦᠨ",          // uenduesuen
        "ᠪᠠᠶᠢᠨ᠎ᠠ",           // bain-a (MVS chachlag)
        "ᠰᠢᠨ᠎ᠡ",             // sin-e
        "ᠠᠬ᠎ᠠ",              // aq-a
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", // monggol-un (NNBSP genitive)
        "ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ",   // aq-a-yin (MVS + NNBSP + yin)
        "ᠤᠯᠤᠰ\u{202F}ᠲᠤ",   // ulus-tu (NNBSP dative)
        "ᠭᠠᠵᠠᠷ\u{202F}ᠠᠴᠠ", // gajar-aca (NNBSP ablative)
        "ᠰᠠᠶᠢᠨ",            // sayin
        "ᠪᠣᠯᠪᠠᠰᠤᠷᠠᠯ",       // bolbasural (bowed BO + BA ligatures)
        "ᠰ\u{180A}ᠠ",       // nirugu
        "ᠪ\u{200C}ᠠ",       // zwnj
    ];

    for word in words {
        // Output 1: PositionedWrittenUnit
        let pos_out = shaper.shape_positioned(word).unwrap();
        assert!(
            pos_out.diagnostics.is_clean(),
            "word '{word}' should shape with 0 defects, got: {:?}",
            pos_out.diagnostics
        );
        assert!(!pos_out.value.is_empty());

        // Output 2: Canonical WrittenUnit parity with `mongol-norm`
        let units_out = shaper.shape_units(word).unwrap();
        assert!(units_out.diagnostics.is_clean());
        let expected_units = ref_shaper
            .shape(word)
            .expect("mongol-norm reference shaper should shape valid UTN #57 word");
        assert_eq!(
            units_out.value, expected_units,
            "WrittenUnit mismatch on '{word}' / 词条 '{word}' 的 WrittenUnit 与 mongol-norm 不一致"
        );

        // Output 3: Canonical UTN #57 Unicode text (idempotent when re-shaped by mongol-norm)
        let norm_out = shaper.normalize_text(word).unwrap();
        assert!(norm_out.diagnostics.is_clean());
        let reshaped = ref_shaper.shape(&norm_out.value).unwrap();
        assert_eq!(
            reshaped, expected_units,
            "Normalized UTN #57 text must round-trip to identical WrittenUnits on '{word}'"
        );
    }

    // Mixed-script sentence passthrough test (Mongolian + CJK + English + digits + punctuation).
    // 多脚本混排透传测试（蒙古文 + 中文 + 英文 + 数字 + 书名号标点原样保留）。
    let mixed = "《ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ ᠪᠢᠴᠢᠭ》 — 传统蒙古文 UTN #57 (2026)!";
    let mixed_norm = shaper.normalize_text(mixed).unwrap();
    assert!(
        mixed_norm.diagnostics.is_clean(),
        "mixed sentence should not penalize missing CJK/ASCII punctuation glyphs: {:?}",
        mixed_norm.diagnostics
    );
    assert!(mixed_norm.value.starts_with('《'));
    assert!(mixed_norm.value.ends_with("— 传统蒙古文 UTN #57 (2026)!"));
}

/// Test explicit `ZWJ` (`U+200D`) dictionary affix entries (such as `\u{200D}ᠤᠨ` or `ᠪ\u{200D}`)
/// to verify they do NOT trigger false-positive `ChainPositionBreak` defects.
/// 测试词典中常见的显式 `ZWJ`（`U+200D`）词缀词头（如 `\u{200D}ᠤᠨ`、`ᠪ\u{200D}`），
/// 验证其不会误报 `ChainPositionBreak` 位置连写断裂。
#[test]
fn explicit_zwj_dictionary_affixes_shape_without_chain_break() {
    let shaper = FontShaper::from_bytes(noto_bytes(), 0, &FontProfile::builtin_utn57()).unwrap();

    // Suffix entry starting with ZWJ (`‍ᠤᠨ`)
    // 以 ZWJ 开头的附加成分词条（`‍ᠤᠨ`）
    let suffix = "\u{200D}ᠤᠨ";
    let suffix_out = shaper.normalize_text(suffix).unwrap();
    assert!(
        suffix_out.diagnostics.is_clean(),
        "explicit leading ZWJ suffix must be clean, got: {:?}",
        suffix_out.diagnostics
    );

    // Stem/prefix entry ending with ZWJ (`ᠪ‍`)
    // 以 ZWJ 结尾的词干前缀词条（`ᠪ‍`）
    let prefix = "ᠪ\u{200D}";
    let prefix_out = shaper.normalize_text(prefix).unwrap();
    assert!(
        prefix_out.diagnostics.is_clean(),
        "explicit trailing ZWJ prefix must be clean, got: {:?}",
        prefix_out.diagnostics
    );
}

/// Simulate a nameless `post v3.0` `.otf` / `.ttf` font by stripping ALL `glyph_names` and `codepoints`
/// from `Units`/`Silent` rules in `FontProfile::builtin_utn57()`, proving that cluster-anchored
/// `ShapingProbe`s alone bind 100% of contextual glyphs cleanly!
/// 模拟剥离了全部字形名称的 `post v3.0` 黑盒字体（清空内置配置中所有 `Units`/`Silent` 规则的 `glyph_names`
/// 与 `codepoints`，仅保留 `probes` 动态塑形探针），证明探针机制可独立实现 100% 零误差绑定！
#[test]
fn nameless_post_v3_probe_only_binding_matches_named_profile() {
    let named_profile = FontProfile::builtin_utn57();
    let mut nameless_profile = named_profile.clone();
    nameless_profile.id = "utn57-nameless-probe-only".to_owned();
    for rule in &mut nameless_profile.rules {
        if matches!(
            rule.kind,
            RuleKind::Units | RuleKind::Control | RuleKind::Silent | RuleKind::VisibleFvs
        ) && !rule.probes.is_empty()
        {
            rule.glyph_names.clear();
            rule.codepoints.clear();
        }
    }

    let bytes = noto_bytes();
    let shaper_named = FontShaper::from_bytes(bytes.clone(), 0, &named_profile).unwrap();
    let shaper_nameless = FontShaper::from_bytes(bytes, 0, &nameless_profile).unwrap();

    let sentence = "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ ᠦᠨᠳᠦᠰᠦᠨ ᠪᠠᠶᠢᠨ᠎ᠠ ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ ᠰᠠᠶᠢᠨ ᠤᠯᠤᠰ\u{202F}ᠲᠤ ᠪᠣᠯᠪᠠᠰᠤᠷᠠᠯ";
    let out_named = shaper_named.normalize_text(sentence).unwrap();
    let out_nameless = shaper_nameless.normalize_text(sentence).unwrap();

    assert!(out_named.diagnostics.is_clean());
    assert!(
        out_nameless.diagnostics.is_clean(),
        "probe-only profile should have 0 unmapped/broken glyphs, got: {:?}",
        out_nameless.diagnostics
    );
    assert_eq!(out_named.value, out_nameless.value);
    assert_eq!(
        shaper_named.shape_units_str(sentence).unwrap().value,
        shaper_nameless.shape_units_str(sentence).unwrap().value
    );
}

/// Test defect diagnostics (`VisibleFvs`, `ChainPositionBreak`, `UnmappedGlyph`) used to detect
/// mismatched fonts (such as Baiti / GB2010 rendering GB2023 FVS3 or medial-at-word-end).
/// 测试错码诊断机制（`VisibleFvs` 显式虚线框变体符、`ChainPositionBreak` 词尾连写断裂、`UnmappedGlyph` 未映射字形）。
#[test]
fn defect_diagnostics_catch_visible_fvs_and_chain_position_break() {
    let bytes = noto_bytes();
    let shaper = FontShaper::from_bytes(bytes.clone(), 0, &FontProfile::builtin_utn57()).unwrap();

    // 1. Invalid `B + FVS1` (`\u{182A}\u{180B}`) leaves an unconsumed visible FVS1 box in Noto!
    // 1. 非法 `B + FVS1`（`\u{182A}\u{180B}`）在 Noto 中未被 GSUB 消费，应精准捕获 `visible_fvs_count == 1`。
    let bad_fvs = shaper.normalize_text("\u{182A}\u{180B}\u{1820}").unwrap();
    assert_eq!(bad_fvs.diagnostics.visible_fvs_count, 1);
    assert!(!bad_fvs.diagnostics.is_clean());

    // 2. Simulate a font bug where final `L` (`uni182F.L.fina`) is erroneously a `Medi` glyph
    //    (mirroring Baiti's broken word-end medial tooth in dictionary `170`), verifying `ChainPositionBreak`.
    // 2. 模拟字体在词尾错误输出 `Medi` 词中连写齿（复现 `170` 词典在 Baiti 下的断连错码），验证 `ChainPositionBreak`。
    let mut broken_profile = FontProfile::builtin_utn57();
    for rule in &mut broken_profile.rules {
        if rule.glyph_names.iter().any(|n| n == "uni182F.L.fina") {
            rule.forms = Some(PositionalForms::uniform("L:medi"));
        }
    }
    let broken_shaper = FontShaper::from_bytes(bytes, 0, &broken_profile).unwrap();
    let broken_out = broken_shaper.normalize_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert!(
        broken_out.diagnostics.chain_break_count >= 1,
        "ending a word without ZWJ on a Medi glyph must trigger ChainPositionBreak: {:?}",
        broken_out.diagnostics
    );
}

/// Test `FontPool::detect_text` (`Exact`, `Ambiguous`, `NoMongolianContent`) and
/// `FontPool::detect_corpus` batch voting + `LatinMapped` opt-in safety guard.
/// 测试多字体池 `FontPool` 的单条判别（共识 `Exact`、错码排除 `Exact`、分歧告警 `Ambiguous`、纯外文透传）
/// 以及整批词典语料投票 `detect_corpus` 与老式 ASCII 映射字体的默认隔离保护。
#[test]
fn font_pool_single_detection_and_corpus_voting() {
    let bytes = noto_bytes();

    // Candidate A ("utn57-std"): standard UTN #57 profile (`\u{202F}ᠶᠢᠨ` -> straight-shin `I:init`).
    // 候选字体 A（"utn57-std"）：标准 UTN #57 映射（`\u{202F}ᠶᠢᠨ` 映射为直胫 `I:init`）。
    let profile_a = FontProfile::builtin_utn57();

    // Candidate B ("alt-yin"): simulates a GB2023-like convention where `uni1836.I.init`
    // maps to hooked `Y:init` while ending on `R` triggers `ChainPositionBreak`.
    // 候选字体 B（"alt-yin"）：模拟在 `-yin` 上产出 `Y:init` 而在特定词条上触发 `ChainPositionBreak` 的另一流派。
    let mut profile_b = FontProfile::builtin_utn57();
    profile_b.id = "alt-yin".to_owned();
    for rule in &mut profile_b.rules {
        if rule.glyph_names.iter().any(|n| n == "uni1836.I.init") {
            rule.forms = Some(PositionalForms::new("Y:init", "Y:init", "Y:medi", "Y:medi"));
        }
        if rule.glyph_names.iter().any(|n| n == "uni1837.R.fina") {
            // Simulate a joining defect whenever a word ends in `R` (`ᠭᠡᠷ`).
            // 模拟在以 `R` 结尾的词（如 `ᠭᠡᠷ`）上发生词尾断连错码。
            rule.forms = Some(PositionalForms::uniform("R:medi"));
        }
    }

    // Candidate C ("danzan-ascii"): `LatinMapped` profile that maps `'·'` (`U+00B7`, present in Noto cmap) -> `A:isol`.
    // Must be excluded from blind detection by default so non-Mongolian text stays untouched!
    // 候选字体 C（"danzan-ascii"）：`LatinMapped` 类别配置（将 Noto `cmap` 中存在的 `U+00B7` `'·'` 映射为 `A:isol`），
    // 默认不参与盲测以保护正常外文与符号。
    let mut profile_c = FontProfile::new("danzan-ascii", EncodingClass::LatinMapped);
    profile_c.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::uniform("A:isol")),
        control: String::new(),
        glyph_names: Vec::new(),
        codepoints: vec!["U+00B7".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: "U+00B7 '·' -> A:isol".to_owned(),
    });

    let mut pool = FontPool::new();
    pool.push(
        "utn57-std",
        FontShaper::from_bytes(bytes.clone(), 0, &profile_a).unwrap(),
    );
    pool.push(
        "alt-yin",
        FontShaper::from_bytes(bytes.clone(), 0, &profile_b).unwrap(),
    );
    pool.push(
        "danzan-ascii",
        FontShaper::from_bytes(bytes, 0, &profile_c).unwrap(),
    );

    // Case 1: Pure English + Chinese + '·' -> `NoMongolianContent` (because `LatinMapped` is off by default!).
    let res_en = pool.detect_text("Hello · 你好").unwrap();
    assert_eq!(res_en.status, DetectionStatus::NoMongolianContent);
    assert_eq!(res_en.best_text, "Hello · 你好");

    // Case 2: Standard word `ᠮᠣᠩᠭᠣᠯ` -> Both `utn57-std` & `alt-yin` produce identical output -> `Exact`!
    let res_common = pool.detect_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert_eq!(res_common.status, DetectionStatus::Exact);
    assert_eq!(res_common.distinct_clean_outputs.len(), 1);

    // Case 3: Word `ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ` -> Both are clean (`penalty=0`), but `utn57-std` produces `I` while `alt-yin` produces `Y` -> `Ambiguous`!
    let res_ambig = pool.detect_text("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(res_ambig.status, DetectionStatus::Ambiguous);
    assert_eq!(res_ambig.distinct_clean_outputs.len(), 2);

    // Case 4: Word `ᠭᠡᠷ` -> `alt-yin` triggers `ChainPositionBreak`, so `utn57-std` wins -> `Exact`!
    let res_defect = pool.detect_text("ᠭᠡᠷ").unwrap();
    assert_eq!(res_defect.status, DetectionStatus::Exact);
    assert_eq!(res_defect.candidates[0].label, "utn57-std");

    // Case 5: Corpus-level voting across all entries locks `utn57-std` as the unique clean winner!
    let corpus = ["ᠮᠣᠩᠭᠣᠯ", "ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ", "ᠭᠡᠷ"];
    let report = pool.detect_corpus(corpus).unwrap();
    assert_eq!(report.total_lines, 3);
    assert_eq!(report.winner_label.as_deref(), Some("utn57-std"));
    assert_eq!(report.rankings[0].clean_mongolian_lines, 3);
    assert_eq!(report.rankings[0].defective_lines, 0);
    assert_eq!(report.rankings[1].defective_lines, 1);

    // Case 6: Enabling `LatinMapped` allows Danzan detection when explicitly requested.
    pool.set_include_latin_mapped(true);
    let res_danzan = pool.detect_text("·").unwrap();
    assert_eq!(res_danzan.status, DetectionStatus::Exact);
    assert_eq!(res_danzan.candidates[0].label, "danzan-ascii");
}

/// Test `inspect_font`, `generate_draft_profile` JSON round-trip, and `render_calibration_html`.
/// 测试字体结构诊断 `inspect_font`、草稿映射表预生成 `generate_draft_profile` 的 JSON 序列化往返，
/// 以及离线 HTML/SVG 可视化标定页生成 `render_calibration_html`。
#[test]
fn init_map_and_calibration_html_generation() {
    let bytes = noto_bytes();

    // 1. Inspect SFNT metadata.
    let report = inspect_font(&bytes, 0).unwrap();
    assert_eq!(report.inferred_encoding_class, EncodingClass::Unicode);
    assert!(report.layout_tables.iter().any(|t| t == "GSUB"));
    assert!(report.num_glyphs > 1000);
    assert!(report.named_glyph_count > 1000);

    // 2. Generate draft profile, serialize to JSON, parse back, and shape a sentence cleanly.
    let draft = generate_draft_profile(&bytes, 0, Some("test-draft")).unwrap();
    assert_eq!(draft.id, "test-draft");
    let json = draft.to_json_pretty().unwrap();
    let parsed = FontProfile::from_json_str(&json).unwrap();
    let shaper = FontShaper::from_bytes(bytes.clone(), 0, &parsed).unwrap();
    let out = shaper.normalize_text("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ ᠪᠠᠶᠢᠨ᠎ᠠ").unwrap();
    assert!(out.diagnostics.is_clean());

    // 3. Render local calibration HTML in memory and verify bilingual notice + SVG paths + CSS/DOM hygiene.
    let html = render_calibration_html(&bytes, 0, &parsed).unwrap();
    assert!(html.contains("<svg"));
    assert!(html.contains("<path"));
    assert!(html.contains("Copyright"));
    assert!(html.contains("版权"));
    assert!(html.contains("--m-bg:"));
    assert!(!html.contains("--background:"));
    assert!(!html.contains("100vh"));
    assert!(!html.contains(".innerHTML"));
    assert!(html.contains("\"isol\""));
    assert!(html.contains("\"init\""));
    assert!(html.contains("\"medi\""));
    assert!(html.contains("\"fina\""));
    assert!(!html.contains("连写"));
    assert!(html.contains("mongol-font-shaper:calib:v2:"));
    assert!(html.contains("id=\"saveBtn\""));
    assert!(html.contains("id=\"resetDraftBtn\""));
    assert!(html.contains("id=\"ioDrawer\""));
    assert!(html.contains("id=\"copyJsonBtn\""));
    assert!(html.contains("id=\"applyImportBtn\""));
    assert!(!html.contains("alert("));
    assert!(!html.contains("confirm("));
    assert!(!html.contains("prompt("));
    assert!(!html.contains("style=\""));
    assert!(html.contains("data:application/json;charset=utf-8,"));
    assert!(html.contains("encodeURIComponent("));
    assert!(!html.contains("URL.createObjectURL"));

    // 4. Verify 100% full-font GID accounting & strict ascending GID order.
    let audit = audit_font_gids(&bytes, 0, &parsed).unwrap();
    assert_eq!(audit.num_glyphs, report.num_glyphs as usize);
    assert_eq!(audit.entries.len(), audit.num_glyphs);
    assert_eq!(
        audit.mapped_hudum_count
            + audit.unmapped_hudum_count
            + audit.pua_only_count
            + audit.excluded_other_count,
        audit.num_glyphs,
        "4 mutually-exclusive GID buckets must sum to 100% of font glyphs"
    );
    for (idx, entry) in audit.entries.iter().enumerate() {
        assert_eq!(
            usize::from(entry.gid),
            idx,
            "entries must be strictly sorted by GID"
        );
    }
    assert_eq!(audit.entries[0].bucket, GidBucket::ExcludedOther);

    // Verify dropping a rule moves its GID cleanly from `MappedHudum` into `UnmappedHudum` with `review: true`.
    let mut partial = parsed.clone();
    let removed = partial
        .rules
        .iter()
        .position(|r| r.glyph_names.iter().any(|n| n == "uni1820.A.isol"))
        .expect("Noto draft must include uni1820.A.isol");
    partial.rules.remove(removed);
    let partial_audit = audit_font_gids(&bytes, 0, &partial).unwrap();
    assert_eq!(
        partial_audit.mapped_hudum_count + 1,
        audit.mapped_hudum_count
    );
    assert_eq!(
        partial_audit.unmapped_hudum_count,
        audit.unmapped_hudum_count + 1
    );
    let missed = partial_audit
        .entries
        .iter()
        .find(|e| e.glyph_name.as_deref() == Some("uni1820.A.isol"))
        .unwrap();
    assert_eq!(missed.bucket, GidBucket::UnmappedHudum);
    assert!(missed.review);

    // Also verify `format_positioned_unit` helper.
    let pu = PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol);
    assert_eq!(format_positioned_unit(pu.unit, pu.position), "Aa:isol");
}

/// Test the bilingual CLI (`shape`, `detect`, `inspect`, `--help`) via `run_with_io`.
/// 通过可注入流接口 `run_with_io` 测试中英双语命令行子命令（`shape`、`detect`、`inspect`、`--help`）。
#[test]
fn cli_subcommands_and_bilingual_output() {
    // 1. `--help` outputs both English and Chinese.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &["--help".to_owned()],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    let help_text = String::from_utf8(stdout).unwrap();
    assert!(help_text.contains("SUBCOMMANDS / 子命令"));

    // 2. `shape --format units` via stdin.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "-f".to_owned(),
            NOTO_TTF_PATH.to_owned(),
            "-p".to_owned(),
            "utn57".to_owned(),
            "--format".to_owned(),
            "units".to_owned(),
        ],
        &mut Cursor::new("ᠮᠣᠩᠭᠣᠯ"),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    assert_eq!(String::from_utf8(stdout).unwrap().trim(), "M+O+A+G+N+N+O+L");
    assert!(stderr.is_empty());

    // 3. `detect --json` with built-in UTN #57 pool entry.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "detect".to_owned(),
            "--pool".to_owned(),
            format!("noto={NOTO_TTF_PATH}:utn57"),
            "--json".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    let detect_json = String::from_utf8(stdout).unwrap();
    assert!(detect_json.contains("\"status\": \"exact\""));

    // 4. `inspect --json`.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "inspect".to_owned(),
            NOTO_TTF_PATH.to_owned(),
            "--json".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    let inspect_json = String::from_utf8(stdout).unwrap();
    assert!(inspect_json.contains("\"inferred_encoding_class\": \"unicode\""));
}

/// Test the 4-slot positional mapping model (`isol`, `init`, `medi`, `fina`) end-to-end:
/// - Menk 2010 `U1824_MEDI`-style crownless open-bottom glyph `{isol: "O:init", init: "O:init", medi: "O:medi", fina: "O:medi"}`
///   resolves cleanly in `isol` (`ᠤ᠋‍`), `init` (` ᠤᠨ`), and `medi` (`ᠤᠯᠤᠰ`), while triggering `ChainPositionBreak`
///   if left unjoined at `fina` without trailing `ZWJ`;
/// - Crownless closed-tail `U1822_FINA`-style glyph `{isol: "I:isol", init: "I:isol", medi: "I:fina", fina: "I:fina"}`
///   resolves cleanly in `isol` and `fina`, while triggering `ChainPositionBreak` if forced into `init` or `medi`;
/// - Empty slots in `PositionalForms` are strictly rejected at profile compilation time.
///
/// 端到端测试四槽位位置映射模型（`isol`、`init`、`medi`、`fina`）：
/// - 验证嘎日迪 `U1824_MEDI` 型无冠敞底字形 `{isol: "O:init", init: "O:init", medi: "O:medi", fina: "O:medi"}`
///   在独立、词首（如 ` ᠤᠨ`）、词中零缺陷归一，而在未闭合词尾触发 `ChainPositionBreak`；
/// - 验证 `U1822_FINA` 型无冠收尾字形在独立与词尾零缺陷归一，而在词首或词中触发 `ChainPositionBreak`；
/// - 验证任一槽位为空时严格拒绝编译。
#[test]
fn four_slot_positional_forms_and_chain_break_semantics() {
    let bytes = noto_bytes();

    // 1. Simulate Menk 2010's shared `U1824_MEDI` glyph across all 4 positional contexts.
    let mut menk_like = FontProfile::builtin_utn57();
    menk_like.id = "four-slot-u1824-medi".to_owned();
    let u1824_medi_forms = PositionalForms::new("O:init", "O:init", "O:medi", "O:medi");
    for rule in &mut menk_like.rules {
        if rule.glyph_names.iter().any(|n| {
            matches!(
                n.as_str(),
                "uni1824.U.isol"
                    | "uni1824.O.init"
                    | "uni1824.O.medi"
                    | "uni1824.U.fina"
                    | "uni1824.O.fina"
            )
        }) {
            rule.forms = Some(u1824_medi_forms.clone());
        }
    }
    let shaper = FontShaper::from_bytes(bytes.clone(), 0, &menk_like).unwrap();

    // Slot `isol`: single borrowed `O:init` in isolation (`"ᠤ᠋"` -> `uni1824.U.isol`) -> `[O:init]` -> `"ᠤ\u{180B}\u{200D}"` cleanly.
    let isol_pos = shaper.shape_positioned("ᠤ\u{180B}").unwrap();
    assert!(
        isol_pos.diagnostics.is_clean(),
        "{:?}",
        isol_pos.diagnostics
    );
    assert_eq!(
        isol_pos.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::O,
            UnitPosition::Init
        )]
    );
    let isol_norm = shaper.normalize_text("ᠤ\u{180B}").unwrap();
    assert!(isol_norm.diagnostics.is_clean());
    assert_eq!(isol_norm.value, "ᠤ\u{180B}\u{200D}");

    // Slot `init`: genitive suffix `\u{202F}ᠤᠨ` -> selects `O:init` cleanly (0 defects, identical WrittenUnits to UTN #57!).
    let init_norm = shaper.normalize_text("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ").unwrap();
    assert!(
        init_norm.diagnostics.is_clean(),
        "{:?}",
        init_norm.diagnostics
    );
    assert_eq!(
        utn57_shaper().shape(&init_norm.value).unwrap(),
        utn57_shaper().shape("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ").unwrap()
    );

    // Slot `medi`: medial `O:medi` inside `ᠤᠯᠤᠰ` -> selects `O:init` at index 0 and `O:medi` at index 2 cleanly!
    let medi_norm = shaper.normalize_text("ᠤᠯᠤᠰ").unwrap();
    assert!(
        medi_norm.diagnostics.is_clean(),
        "{:?}",
        medi_norm.diagnostics
    );

    // Slot `fina`: word ending in unjoined `U1824_MEDI` (`"ᠰᠤ"`) selects `fina: "O:medi"`
    // and flags `ChainPositionBreak` when `!joined_right`.
    let fina_pos = shaper.shape_positioned("ᠰᠤ").unwrap();
    assert_eq!(
        fina_pos.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::S, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Medi),
        ]
    );
    let fina_broken = shaper.normalize_text("ᠰᠤ").unwrap();
    assert_eq!(fina_broken.diagnostics.chain_break_count, 1);

    // Explicit trailing ZWJ (`"ᠰᠤ\u{200D}"`) joins rightward intentionally -> 0 defects!
    let fina_zwj = shaper.normalize_text("ᠰᠤ\u{200D}").unwrap();
    assert!(
        fina_zwj.diagnostics.is_clean(),
        "{:?}",
        fina_zwj.diagnostics
    );

    // 2. Simulate `U1822_FINA` (`{isol: "I:isol", init: "I:isol", medi: "I:fina", fina: "I:fina"}`)
    //    erroneously appearing at word-initial or word-medial position -> must flag `ChainPositionBreak`.
    let mut closed_tail = FontProfile::builtin_utn57();
    let i_fina_forms = PositionalForms::new("I:isol", "I:isol", "I:fina", "I:fina");
    for rule in &mut closed_tail.rules {
        if rule.glyph_names.iter().any(|n| {
            matches!(
                n.as_str(),
                "uni1822.I.isol" | "uni1822.I.init" | "uni1822.I.medi" | "uni1822.I.fina"
            )
        }) {
            rule.forms = Some(i_fina_forms.clone());
        }
    }
    let closed_shaper = FontShaper::from_bytes(bytes.clone(), 0, &closed_tail).unwrap();
    assert!(closed_shaper
        .normalize_text("ᠢ\u{180B}")
        .unwrap()
        .diagnostics
        .is_clean());
    assert!(closed_shaper
        .normalize_text("ᠰᠠᠢ")
        .unwrap()
        .diagnostics
        .is_clean());
    assert!(
        closed_shaper
            .normalize_text("ᠢ\u{180B}ᠨ")
            .unwrap()
            .diagnostics
            .chain_break_count
            >= 1,
        "I:isol at multi-glyph subchain start must flag ChainPositionBreak"
    );
    assert!(
        closed_shaper
            .normalize_text("ᠪᠢᠴᠢᠭ")
            .unwrap()
            .diagnostics
            .chain_break_count
            >= 1,
        "I:fina in subchain interior must flag ChainPositionBreak"
    );

    // 3. Reject any empty slot in `PositionalForms`.
    let mut invalid_profile = FontProfile::new("bad-empty-slot", EncodingClass::Unicode);
    invalid_profile.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("A:isol", "A:init", "", "A:fina")),
        control: String::new(),
        glyph_names: vec!["uni1820.A.isol".to_owned()],
        codepoints: Vec::new(),
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    assert!(FontShaper::from_bytes(bytes, 0, &invalid_profile).is_err());
}

/// Test `CalibrationServer` (`init-map --serve`) on an ephemeral loopback port `127.0.0.1:0`:
/// exercises `GET /`, verifies security headers + token extraction, checks CSRF rejection (`403`)
/// and empty-slot rejection (`400`), exercises `POST /api/save` writing both `.profile.json`,
/// `.state.json`, and updated `.html` to disk, and shuts down deterministically with zero background processes.
///
/// 测试 `CalibrationServer`（`init-map --serve`）在临时回环端口 `127.0.0.1:0` 上的完整读写与安全防护闭环，
/// 并确保测试结束时确定性干净退出、零残留后台进程或线程。
#[test]
fn calibration_server_ephemeral_port_get_and_post_save() {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let tmp_dir = std::env::temp_dir().join(format!(
        "mongol_shaper_serve_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let _guard = TempDirGuard(tmp_dir.clone());

    let profile_path = tmp_dir.join("serve-test.profile.json");
    let html_path = tmp_dir.join("serve-test.html");
    let bytes = noto_bytes();
    let draft = generate_draft_profile(&bytes, 0, Some("serve-test")).unwrap();

    let mut server = CalibrationServer::bind(
        0,
        bytes,
        0,
        draft.clone(),
        profile_path.clone(),
        Some(html_path.clone()),
    )
    .expect("CalibrationServer must bind 127.0.0.1:0");

    let addr = server.local_addr();
    assert_eq!(addr.ip(), Ipv4Addr::LOCALHOST);
    assert!(addr.port() > 0);
    let expected_token = server.save_token().to_owned();
    let state_path = server.state_json_path().to_path_buf();

    let stop_flag = AtomicBool::new(false);

    let send_raw_http = |req_bytes: &[u8]| -> String {
        let mut conn = TcpStream::connect(addr).expect("connect to 127.0.0.1 ephemeral server");
        conn.write_all(req_bytes).unwrap();
        conn.flush().unwrap();
        let mut resp = Vec::new();
        conn.read_to_end(&mut resp).unwrap();
        String::from_utf8(resp).expect("UTF-8 HTTP response")
    };

    std::thread::scope(|s| {
        struct StopGuard<'a>(&'a AtomicBool, std::net::SocketAddr);
        impl Drop for StopGuard<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
                let _ = TcpStream::connect(self.1);
            }
        }
        let srv_handle = s.spawn(|| {
            server.serve_until(Some(&stop_flag)).unwrap();
        });
        let _stop_on_unwind = StopGuard(&stop_flag, addr);

        // 1. GET / -> 200 OK with security headers and m-save-token meta tag.
        let get_req = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", addr.port());
        let get_resp = send_raw_http(get_req.as_bytes());
        assert!(get_resp.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(get_resp.contains("X-Content-Type-Options: nosniff\r\n"));
        assert!(get_resp.contains("X-Frame-Options: SAMEORIGIN\r\n"));
        assert!(get_resp.contains("Content-Security-Policy: default-src 'none';"));
        assert!(
            get_resp.contains(&format!(
                "<meta name=\"m-save-token\" content=\"{expected_token}\">"
            )),
            "served HTML must include ephemeral save token"
        );

        // 2. POST /api/save WITHOUT token -> 403 Forbidden (CSRF guard).
        let unauth_body =
            r#"{"schema":"mongol-font-shaper-profile-v1","id":"serve-test","rules":[]}"#;
        let unauth_req = format!(
            "POST /api/save HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            addr.port(),
            unauth_body.len(),
            unauth_body
        );
        let unauth_resp = send_raw_http(unauth_req.as_bytes());
        assert!(
            unauth_resp.starts_with("HTTP/1.1 403 Forbidden\r\n"),
            "missing X-Calibration-Token must be rejected with 403, got: {unauth_resp}"
        );
        assert!(!profile_path.exists());

        // 3. POST /api/save WITH empty slot in `PositionalForms` -> 400 Bad Request.
        let mut bad_prof = draft.clone();
        bad_prof.rules[0].forms = Some(PositionalForms::new("A:fina", "A:fina", "", "A:fina"));
        let bad_body = serde_json::to_string(&bad_prof).unwrap();
        let bad_req = format!(
            "POST /api/save HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Calibration-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            addr.port(),
            expected_token,
            bad_body.len(),
            bad_body
        );
        let bad_resp = send_raw_http(bad_req.as_bytes());
        assert!(bad_resp.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert!(!profile_path.exists());

        // 4. Valid POST /api/save -> 200 OK and writes `.profile.json`, `.state.json`, and updated `.html`!
        let mut updated_prof = draft;
        updated_prof.rules[0].note = "CALIBRATED_VIA_SERVE_ENDPOINT".to_owned();
        let valid_body = serde_json::json!({
            "profile": updated_prof,
            "state": {
                "version": 2,
                "profile_id": "serve-test",
                "edit_count": 1,
                "edits": { "12": { "note": "CALIBRATED_VIA_SERVE_ENDPOINT" } }
            }
        })
        .to_string();
        let valid_req = format!(
            "POST /api/save HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://127.0.0.1:{}\r\nX-Calibration-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            addr.port(),
            addr.port(),
            expected_token,
            valid_body.len(),
            valid_body
        );
        let valid_resp = send_raw_http(valid_req.as_bytes());
        assert!(
            valid_resp.starts_with("HTTP/1.1 200 OK\r\n"),
            "expected 200 OK, got: {valid_resp}"
        );
        assert!(valid_resp.contains("\"ok\":true"));
        assert!(valid_resp.contains("\"html_updated\":true"));

        let saved_on_disk = FontProfile::from_path(&profile_path).unwrap();
        assert_eq!(saved_on_disk.rules[0].note, "CALIBRATED_VIA_SERVE_ENDPOINT");

        let state_text = std::fs::read_to_string(&state_path).unwrap();
        assert!(state_text.contains("\"edit_count\": 1"));

        let html_text = std::fs::read_to_string(&html_path).unwrap();
        assert!(html_text.contains("CALIBRATED_VIA_SERVE_ENDPOINT"));
        // Static HTML on disk must NOT contain the ephemeral server `<meta name="m-save-token"` tag or token value!
        assert!(!html_text.contains("<meta name=\"m-save-token\""));
        assert!(!html_text.contains(&expected_token));

        // 5. Clean deterministic shutdown: flip stop_flag and open a wakeup socket.
        stop_flag.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(addr);
        srv_handle.join().unwrap();
    });
}

/// Test `mongol-norm 0.5.0` contracts end-to-end:
/// - No `ExplicitZwj` / `ExplicitZwnj` / `RedundantChachlagMvs` / `ChainPositionMismatch` in `shape_positioned`;
/// - Direct `utn57_shaper().canonical_positioned_units` parity;
/// - `ZWNJ` breaks (`"ᠪ\u{200C}ᠠ"`, redundant `"ᠪ\u{200C}ᠢ"`, `"ᠨ\u{200C}ᠠ\u{180C}"`) AND Z-Keep `"ᠪ\u{200C}ᠠ\u{180C}"`;
/// - Chachlag `"ᠠᠨ\u{180E}ᠠ"` / `"ᠪᠠᠶᠢᠨ\u{180E}ᠠ"` / `"ᠠᠨ\u{180E}\u{200C}ᠠ"` vs non-MVS standalone `"ᠠ\u{180C}"`;
/// - NNBSP (`U+202F`) suffixes `"ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ"` and `"ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢ"`;
/// - Dangling trailing `Mvs` (`"ᠠᠨ\u{180E}"`) flagged as `ChainPositionBreak` while keeping records valid for `0.5.0`.
///
/// 端到端测试 `mongol-norm 0.5.0` 的全部契约（`ExplicitZwj`/`ExplicitZwnj` 拦截、Z-Keep `"ᠪ‌ᠠ᠌"`、
/// 隔音尾 `Aa:isol` 隐含 `Mvs`、NNBSP 附加成分与悬空 `Mvs` 防护）。
#[test]
fn mongol_norm_050_contracts_zwj_zwnj_zkeep_chachlag_and_nnbsp() {
    let shaper = FontShaper::from_bytes(noto_bytes(), 0, &FontProfile::builtin_utn57()).unwrap();
    let ref_shaper = utn57_shaper();

    // 1. ZWNJ, Z-Keep, ZWJ, Chachlag, standalone Aa, and NNBSP parity with `utn57_shaper()`.
    let cases = [
        "ᠪ\u{200C}ᠠ",         // bowed B + ZWNJ + A -> [B, Zwnj, A, A]
        "ᠪ\u{200C}ᠠ\u{180C}", // Z-Keep: bowed B + ZWNJ + Aa -> [B, Zwnj, Aa]
        "ᠨ\u{200C}ᠠ\u{180C}", // non-bowed N + ZWNJ + Aa -> [N, Aa] (redundant ZWNJ dropped)
        "ᠪ\u{200C}ᠢ",         // redundant ZWNJ -> [B, I]
        "ᠠ\u{180C}",          // standalone Aa (without MVS!) -> [Aa]
        "ᠠᠨ\u{180E}ᠠ",        // chachlag an-a -> [A, N, Mvs, Aa]
        "ᠪᠠᠶᠢᠨ\u{180E}ᠠ",     // chachlag bayin-a
        "ᠠᠬ\u{180E}ᠠ",        // chachlag aq-a
        "ᠰᠢᠨ\u{180E}ᠡ",       // chachlag sin-e
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ",   // NNBSP + un
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢ",    // NNBSP + i
        "\u{200D}ᠤᠨ",         // leading ZWJ suffix
        "ᠪ\u{200D}",          // trailing ZWJ prefix (consonant)
        "ᠠ\u{180B}\u{200D}",  // trailing ZWJ lone A:init -> [A, Zwj]
        "ᠪᠨ",                 // bowed B + N (Noto nirugu.extend silent connector) -> [B, A]
    ];

    for text in cases {
        let pos_out = shaper.shape_positioned(text).unwrap();
        assert!(
            pos_out.diagnostics.is_clean(),
            "'{text}' must shape with 0 defects, got: {:?}",
            pos_out.diagnostics
        );
        // Every emitted PositionedWrittenUnit slice must NEVER contain ExplicitZwj or ExplicitZwnj,
        // and must be directly accepted by `mongol-norm 0.5.0`'s `canonical_positioned_units`!
        assert!(
            !pos_out
                .value
                .iter()
                .any(|u| matches!(u.unit, WrittenUnit::Zwj | WrittenUnit::Zwnj)),
            "'{text}' must never emit ExplicitZwj/ExplicitZwnj in PositionedWrittenUnit"
        );
        assert!(
            ref_shaper
                .canonical_positioned_units(&pos_out.value)
                .is_ok(),
            "'{text}' positioned units {:?} must satisfy mongol-norm 0.5.0 validation",
            pos_out.value
        );

        let units_out = shaper.shape_units(text).unwrap();
        assert!(units_out.diagnostics.is_clean());
        let expected_units = ref_shaper.shape(text).unwrap();
        assert_eq!(
            units_out.value, expected_units,
            "WrittenUnit mismatch on '{text}'"
        );

        let norm_out = shaper.normalize_text(text).unwrap();
        assert!(
            norm_out.diagnostics.is_clean(),
            "normalize_text('{text}') must have 0 fallback errors, got: {:?}",
            norm_out.diagnostics
        );
        assert_eq!(
            ref_shaper.shape(&norm_out.value).unwrap(),
            expected_units,
            "normalized text '{}' for '{text}' must round-trip to identical WrittenUnits",
            norm_out.value
        );
    }

    // Explicitly pin Z-Keep output `[B, Zwnj, Aa]`!
    assert_eq!(
        shaper.shape_units("ᠪ\u{200C}ᠠ\u{180C}").unwrap().value,
        vec![WrittenUnit::B, WrittenUnit::Zwnj, WrittenUnit::Aa]
    );
    // Explicitly pin chachlag `shape_positioned("ᠠᠨ\u{180E}ᠠ")` having NO redundant `Mvs:Control` before `Aa:Isol`!
    let chachlag_pos = shaper.shape_positioned("ᠠᠨ\u{180E}ᠠ").unwrap().value;
    assert_eq!(
        chachlag_pos.last(),
        Some(&PositionedWrittenUnit::new(
            WrittenUnit::Aa,
            UnitPosition::Isol
        ))
    );
    assert!(
        !chachlag_pos.iter().any(|u| u.unit == WrittenUnit::Mvs),
        "chachlag Aa:isol must omit redundant preceding Mvs:control: {chachlag_pos:?}"
    );

    // 2. Dangling trailing MVS (`"ᠠᠨ\u{180E}"`) flags `ChainPositionBreak` and keeps positioned records valid (`normalization_error_count == 0`).
    let dangling_mvs = shaper.normalize_text("ᠠᠨ\u{180E}").unwrap();
    assert!(dangling_mvs.diagnostics.chain_break_count >= 1);
    assert_eq!(dangling_mvs.diagnostics.normalization_error_count, 0);
    let dangling_pos = shaper.shape_positioned("ᠠᠨ\u{180E}").unwrap();
    assert!(ref_shaper
        .canonical_positioned_units(&dangling_pos.value)
        .is_ok());

    // 3. Explicit `Zwj` / `Zwnj` tokens are rejected in `PositionalForms`, while legacy `"control": "Zwnj"` JSON profiles still load cleanly as subchain breaks.
    assert!(mongol_font_shaper::profile::parse_positioned_unit_token("Zwnj").is_err());
    assert!(mongol_font_shaper::profile::parse_positioned_unit_token("Zwj:control").is_err());
    let mut legacy_zwnj_prof = FontProfile::builtin_utn57();
    for r in &mut legacy_zwnj_prof.rules {
        if r.glyph_names.iter().any(|n| n == "zwnj.ignored") {
            r.kind = RuleKind::Control;
            r.control = "Zwnj".to_owned();
        }
    }
    let legacy_shaper = FontShaper::from_bytes(noto_bytes(), 0, &legacy_zwnj_prof).unwrap();
    assert_eq!(
        legacy_shaper
            .shape_units("ᠪ\u{200C}ᠠ\u{180C}")
            .unwrap()
            .value,
        vec![WrittenUnit::B, WrittenUnit::Zwnj, WrittenUnit::Aa]
    );
}

/// Validate the built-in owner-reviewed Menksoft GB/T 25914-2010 profile (`profiles/menk-gb2010.profile.json`)
/// offline without proprietary `.ttf` files: registry lookup, exact rule breakdown, 0 pending reviews,
/// 4-slot + `mongol-norm 0.5.0` invariants, and exact `to_json_pretty()` serialization parity.
///
/// 离线校验内置的蒙科立 GB/T 25914-2010 家族配置（不依赖商业 `.ttf` 字体）：
/// 检查内置注册查找、规则分类统计、零待复核标记、四槽位与 `mongol-norm 0.5.0` 契约不变量以及 JSON 规范序列化一致性。
#[test]
fn builtin_menk_gb2010_profile_contract_and_invariants() {
    use std::collections::HashSet;

    use mongol_font_shaper::profile::{parse_control_unit_token, parse_letter_slot_units};

    assert!(FontProfile::builtin_ids().contains(&"utn57"));
    assert!(FontProfile::builtin_ids().contains(&"menk-gb2010"));
    assert_eq!(
        FontProfile::builtin_by_id("menk-gb2010"),
        Some(FontProfile::builtin_menk_gb2010())
    );
    assert!(FontProfile::builtin_by_id("nonexistent-profile").is_none());

    let profile = FontProfile::builtin_menk_gb2010();
    assert_eq!(profile.schema, mongol_font_shaper::PROFILE_SCHEMA_V1);
    assert_eq!(profile.id, "menk-gb2010");
    assert_eq!(profile.encoding_class, EncodingClass::Unicode);
    assert_eq!(profile.language, "mn");
    assert!(!profile.description.contains("Draft family profile"));
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 334);

    let mut units_count = 0usize;
    let mut control_count = 0usize;
    let mut silent_count = 0usize;
    let mut visible_fvs_count = 0usize;
    let mut seen_names: HashSet<String> = HashSet::new();

    for rule in &profile.rules {
        assert!(!rule.review, "finalized profile must have review=false");
        for name in &rule.glyph_names {
            assert!(
                seen_names.insert(name.clone()),
                "duplicate glyph_name '{name}' in menk-gb2010 profile"
            );
        }

        match &rule.kind {
            RuleKind::Units => {
                units_count += 1;
                let forms = rule
                    .forms
                    .as_ref()
                    .expect("RuleKind::Units must have 4-slot forms");
                assert!(forms.is_all_non_empty());
                for (slot_name, spec) in [
                    ("isol", &forms.isol),
                    ("init", &forms.init),
                    ("medi", &forms.medi),
                    ("fina", &forms.fina),
                ] {
                    let parsed = parse_letter_slot_units(spec, slot_name).unwrap_or_else(|err| {
                        panic!(
                            "rule {:?} slot '{slot_name}' ('{spec}') failed validation: {err}",
                            rule.glyph_names
                        )
                    });
                    assert!(!parsed.is_empty());
                    assert!(
                        !parsed.iter().any(|u| matches!(
                            u.unit,
                            WrittenUnit::Zwj
                                | WrittenUnit::Zwnj
                                | WrittenUnit::Mvs
                                | WrittenUnit::Nirugu
                        )),
                        "letter slot must never contain control/joiner units: {:?}",
                        rule.glyph_names
                    );
                }
            }
            RuleKind::Control => {
                control_count += 1;
                let ctrl = parse_control_unit_token(&rule.control).unwrap_or_else(|err| {
                    panic!(
                        "control rule {:?} ('{}') failed validation: {err}",
                        rule.glyph_names, rule.control
                    )
                });
                assert!(
                    matches!(ctrl, WrittenUnit::Mvs | WrittenUnit::Nirugu),
                    "finalized 0.5.0 profile must not use legacy Control(Zwnj), found {ctrl:?} on {:?}",
                    rule.glyph_names
                );
            }
            RuleKind::Silent => silent_count += 1,
            RuleKind::VisibleFvs => visible_fvs_count += 1,
            other => panic!("unexpected rule kind {other:?} in menk-gb2010 profile"),
        }
    }

    assert_eq!(units_count, 318);
    assert_eq!(control_count, 8);
    assert_eq!(silent_count, 4);
    assert_eq!(visible_fvs_count, 4);

    // Pin critical calibrated & 0.5.0-migrated rules.
    let find_rule = |gname: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .unwrap_or_else(|| panic!("expected rule for '{gname}'"))
    };

    assert_eq!(
        find_rule("U1833_FINA").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init A:fina",
            "O:init A:fina",
            "O:medi A:fina",
            "O:medi A:fina",
        ))
    );
    assert_eq!(find_rule("U200C").kind, RuleKind::Silent);
    assert_eq!(find_rule("U200D").kind, RuleKind::Silent);
    assert_eq!(find_rule("UMVS").kind, RuleKind::Control);
    assert_eq!(find_rule("UMVS").control, "Mvs");
    assert_eq!(find_rule("U202F").kind, RuleKind::Control);
    assert_eq!(find_rule("U202F").control, "Mvs");
    assert_eq!(
        find_rule("U1820_MVS").forms.as_ref(),
        Some(&PositionalForms::new(
            "Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("U1824_MEDI").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init", "O:init", "O:medi", "O:fina"
        ))
    );

    // Exact canonical JSON serialization round-trip parity with the checked-in file.
    let raw_on_disk = include_str!("../profiles/menk-gb2010.profile.json");
    let reserialized = format!("{}\n", profile.to_json_pretty().unwrap());
    assert_eq!(
        reserialized, raw_on_disk,
        "profiles/menk-gb2010.profile.json must match FontProfile::to_json_pretty() formatting"
    );
}

/// Offline synthetic & probe-driven shaping verification for `menk-gb2010` using only the bundled
/// OFL-1.1 reference font (`NotoSansMongolian-Regular.ttf`), plus CLI `-p menk-gb2010` lookup.
///
/// 仅使用仓库内置开源字体（`NotoSansMongolian-Regular.ttf`）对 `menk-gb2010` 执行合成字形映射塑形、
/// 探针绑定以及 CLI `-p menk-gb2010` 离线集成校验。
#[test]
fn menk_gb2010_synthetic_shaping_and_cli_lookup() {
    let bytes = noto_bytes();
    let menk = FontProfile::builtin_menk_gb2010();
    let ref_shaper = utn57_shaper();

    // 1. Direct probe-based compilation against OFL-1.1 Noto succeeds with >100 probe-bound glyphs.
    let probe_shaper = FontShaper::from_bytes(bytes.clone(), 0, &menk).unwrap();
    assert_eq!(probe_shaper.profile_id(), "menk-gb2010");
    assert!(
        probe_shaper.bound_rule_count() > 100,
        "expected >100 probe-bound rules on Noto, got {}",
        probe_shaper.bound_rule_count()
    );

    // 2. Synthetic Menk-2010 glyph-name binding test: apply exact forms from `menk-gb2010`
    //    (`U1833_FINA`, `U1820_MVS`, `U1824_MEDI`, `U200C`, `UMVS`, `U202F`) onto Noto glyph names
    //    and verify end-to-end 4-slot + `mongol-norm 0.5.0` shaping contracts.
    let menk_forms = |gname: &str| {
        menk.rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .and_then(|r| r.forms.clone())
            .unwrap_or_else(|| panic!("missing forms for {gname}"))
    };
    let mut synth = FontProfile::builtin_utn57();
    synth.id = "menk-gb2010-synthetic".to_owned();
    for rule in &mut synth.rules {
        if rule.glyph_names.iter().any(|n| n == "uni1833.Dd.fina") {
            rule.forms = Some(menk_forms("U1833_FINA"));
        } else if rule.glyph_names.iter().any(|n| n == "uni1820.Aa.isol") {
            rule.forms = Some(menk_forms("U1820_MVS"));
        } else if rule
            .glyph_names
            .iter()
            .any(|n| n == "uni1824.O.init" || n == "uni1824.O.medi")
        {
            rule.forms = Some(menk_forms("U1824_MEDI"));
        }
    }

    let synth_shaper = FontShaper::from_bytes(bytes, 0, &synth).unwrap();
    for (word, expected_units_str) in [
        ("ᠰᠠᠳ", "S+A+O+A"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "B+Zwnj+Aa"),
        ("ᠰ\u{180A}ᠠ", "S+Nirugu+A"),
    ] {
        let pos = synth_shaper.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "synthetic menk-gb2010 word '{word}' had defects: {:?}",
            pos.diagnostics
        );
        assert!(
            !pos.value
                .iter()
                .any(|u| matches!(u.unit, WrittenUnit::Zwj | WrittenUnit::Zwnj)),
            "positioned units for '{word}' must never contain explicit Zwj/Zwnj"
        );
        assert!(ref_shaper.canonical_positioned_units(&pos.value).is_ok());

        let units_str = synth_shaper.shape_units_str(word).unwrap();
        assert!(units_str.diagnostics.is_clean());
        assert_eq!(units_str.value, expected_units_str);

        let norm = synth_shaper.normalize_text(word).unwrap();
        assert!(norm.diagnostics.is_clean());
        assert_eq!(
            ref_shaper.shape(&norm.value).unwrap(),
            synth_shaper.shape_units(word).unwrap().value
        );
    }

    // 3. CLI `--profile menk-gb2010` and `--profile builtin:menk-gb2010` resolve cleanly.
    for spec in ["menk-gb2010", "builtin:menk-gb2010"] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        run_with_io(
            &[
                "shape".to_owned(),
                "-f".to_owned(),
                NOTO_TTF_PATH.to_owned(),
                "-p".to_owned(),
                spec.to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
                "ᠮᠣᠩᠭᠣᠯ".to_owned(),
            ],
            &mut Cursor::new(""),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        let out_json = String::from_utf8(stdout).unwrap();
        assert!(out_json.contains("\"profile_id\": \"menk-gb2010\""));
    }
}
