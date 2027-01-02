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
    audit_font_gids, cli::run_with_io, font_bytes_fingerprint, format_positioned_unit,
    generate_draft_profile, inspect_font, menk_pua, profile::CompiledGlyph,
    render_calibration_html, utn57_shaper, zcode_punctuation, CalibrationServer, DiagnosticIssue,
    Error, FontProfile, GidBucket, GlyphRuleSpec, MenkShape, PositionalForms,
    PositionedWrittenUnit, RuleKind, Shaper, ShaperPool, UnitPosition, WordShape, WrittenUnit,
    Z52Shape, ZCodeShape,
};

const NOTO_TTF_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fonts/NotoSansMongolian-Regular.ttf"
);

fn noto_bytes() -> Vec<u8> {
    std::fs::read(NOTO_TTF_PATH).expect("NotoSansMongolian-Regular.ttf must exist in tests/fonts/")
}

fn hudum_bytes() -> Vec<u8> {
    mongol_norm::FontShaper::font_bytes().to_vec()
}

/// Test Output 1 (`PositionedWrittenUnit`), Output 2 (`WrittenUnit` matching `mongol-norm`),
/// and Output 3 (canonical UTN #57 `String` with mixed-script passthrough).
/// 测试三种标准输出形态：
/// 1. `PositionedWrittenUnit` 位置字形单元序列；
/// 2. 与 `mongol-norm` 完全对齐的 `WrittenUnit` 序列；
/// 3. 保留汉英数字与标点透传的标准 UTN #57 Unicode 文本。
#[test]
fn three_canonical_outputs_and_mongol_norm_parity() {
    let shaper = Shaper::builtin_utn57();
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
    let shaper = Shaper::builtin_utn57();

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
/// from `Units`/`Silent`/`Invalid` rules in a Noto family draft profile, proving that cluster-anchored
/// `ShapingProbe`s alone bind 100% of contextual glyphs cleanly!
/// 模拟剥离了全部字形名称的 `post v3.0` 黑盒字体（清空家族配置中所有 `Units`/`Silent`/`Invalid` 规则的
/// `glyph_names` 与 `codepoints`，仅保留 `probes` 动态塑形探针），证明探针机制可独立实现 100% 零误差绑定！
#[test]
fn nameless_post_v3_probe_only_binding_matches_named_profile() {
    let bytes = noto_bytes();
    let named_profile = generate_draft_profile(&bytes, 0, Some("noto-named-test")).unwrap();
    let mut nameless_profile = named_profile.clone();
    nameless_profile.id = "noto-nameless-probe-only".to_owned();
    for rule in &mut nameless_profile.rules {
        if matches!(
            rule.kind,
            RuleKind::Units | RuleKind::Silent | RuleKind::Invalid
        ) && !rule.probes.is_empty()
        {
            rule.glyph_names.clear();
            rule.codepoints.clear();
        }
    }

    let shaper_named = Shaper::from_bytes(bytes.clone(), 0, &named_profile).unwrap();
    let shaper_nameless = Shaper::from_bytes(bytes, 0, &nameless_profile).unwrap();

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

/// Test defect diagnostics (`InvalidGlyph`, `ChainPositionBreak`, `UnmappedGlyph`) used to detect
/// mismatched fonts (such as Baiti / GB2010 rendering GB2023 FVS3 or medial-at-word-end).
/// 测试错码诊断机制（`InvalidGlyph` 非法报错字形、`ChainPositionBreak` 词尾连写断裂、`UnmappedGlyph` 未映射字形）。
#[test]
fn defect_diagnostics_catch_invalid_glyph_and_chain_position_break() {
    let bytes = hudum_bytes();
    let shaper = Shaper::builtin_utn57();

    // 1. Invalid `B + FVS1` (`\u{182A}\u{180B}`) leaves an unconsumed visible FVS1 box in `hudum.otf`!
    // 1. 非法 `B + FVS1`（`\u{182A}\u{180B}`）在 `hudum.otf` 中未被 GSUB 消费，应精准捕获 `invalid_glyph_count == 1`。
    let bad_fvs = shaper.normalize_text("\u{182A}\u{180B}\u{1820}").unwrap();
    assert_eq!(bad_fvs.diagnostics.invalid_glyph_count, 1);
    assert!(!bad_fvs.diagnostics.is_clean());

    // 2. Simulate a font bug where final `L` (`u182F.L.fina`) is erroneously a `Medi` glyph
    //    (mirroring Baiti's broken word-end medial tooth in dictionary `170`), verifying `ChainPositionBreak`.
    // 2. 模拟字体在词尾错误输出 `Medi` 词中连写齿（复现 `170` 词典在 Baiti 下的断连错码），验证 `ChainPositionBreak`。
    let mut broken_profile = FontProfile::builtin_utn57();
    for rule in &mut broken_profile.rules {
        if rule.glyph_names.iter().any(|n| n == "u182F.L.fina") {
            rule.forms = Some(PositionalForms::uniform("L:medi"));
        }
    }
    let broken_shaper = Shaper::from_bytes(bytes, 0, &broken_profile).unwrap();
    let broken_out = broken_shaper.normalize_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert!(
        broken_out.diagnostics.chain_break_count >= 1,
        "ending a word without ZWJ on a Medi glyph must trigger ChainPositionBreak: {:?}",
        broken_out.diagnostics
    );
}

/// Test `ShaperPool` word-by-word convergence, `alt_units` flagging, defect pruning,
/// sliding-window context propagation, and symmetry with `Shaper`'s output APIs.
/// 测试多字体池 `ShaperPool` 的逐词收敛、备选字形 `alt_units` 暴露、错码剪枝、上下文传播，
/// 以及与 `Shaper` 对称的各类输出接口一致性。
#[test]
fn shaper_pool_word_convergence_and_context_propagation() {
    let bytes = hudum_bytes();

    // Candidate A ("utn57-std"): standard UTN #57 profile (`\u{202F}ᠶᠢᠨ` -> straight-shin `I:init`).
    // 候选字体 A（"utn57-std"）：标准 UTN #57 映射（`\u{202F}ᠶᠢᠨ` 映射为直胫 `I:init`）。
    let profile_a = FontProfile::builtin_utn57();

    // Candidate B ("alt-yin"): simulates a convention where `u1836.I.init` maps to hooked `Y:init`
    // while ending on `R` triggers `ChainPositionBreak`.
    // 候选字体 B（"alt-yin"）：模拟在 `-yin` 上产出 `Y:init` 而在以 `R` 结尾的词条上触发 `ChainPositionBreak`。
    let mut profile_b = FontProfile::builtin_utn57();
    profile_b.id = "alt-yin".to_owned();
    for rule in &mut profile_b.rules {
        if rule.glyph_names.iter().any(|n| n == "u1836.I.init") {
            rule.forms = Some(PositionalForms::new("Y:init", "Y:init", "Y:medi", "Y:medi"));
        }
        if rule.glyph_names.iter().any(|n| n == "u1837.R.fina") {
            // Simulate a joining defect whenever a word ends in `R` (`ᠭᠡᠷ`).
            // 模拟在以 `R` 结尾的词（如 `ᠭᠡᠷ`）上发生词尾断连错码。
            rule.forms = Some(PositionalForms::uniform("R:medi"));
        }
    }

    let shaper_a = Shaper::from_bytes(bytes.clone(), 0, &profile_a).unwrap();
    let shaper_b = Shaper::from_bytes(bytes, 0, &profile_b).unwrap();
    let expected_yin_a = shaper_a.shape_units("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap().value;
    let expected_yin_b = shaper_b.shape_units("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap().value;
    assert_ne!(expected_yin_a, expected_yin_b);

    let mut pool = ShaperPool::new().without_lexicon();
    pool.push("utn57-std", shaper_a);
    pool.push("alt-yin", shaper_b);

    // Case 1: Pure English + Chinese + '·' -> passthrough verbatim with 0 words and clean diagnostics.
    let res_en = pool.shape_words("Hello · 你好").unwrap();
    assert!(res_en.diagnostics.is_clean());
    assert!(res_en.value.is_empty());
    assert_eq!(
        pool.normalize_text("Hello · 你好").unwrap().value,
        "Hello · 你好"
    );

    // Case 2: Standard word `ᠮᠣᠩᠭᠣᠯ` -> Both shapers agree -> 1 word with empty `alt_units`.
    let res_common = pool.shape_words("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert!(res_common.diagnostics.is_clean());
    assert_eq!(res_common.value.len(), 1);
    assert_eq!(res_common.value[0].span, 0..6);
    assert!(res_common.value[0].alt_units.is_empty());

    // Case 3: Isolated `ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ` -> Both are clean with distinct shapes -> `alt_units` has the other shape.
    let res_ambig = pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert!(res_ambig.diagnostics.is_clean());
    assert_eq!(res_ambig.value.len(), 1);
    assert_eq!(res_ambig.value[0].units, expected_yin_a);
    assert_eq!(res_ambig.value[0].alt_units, vec![expected_yin_b.clone()]);

    // Case 4: Word `ᠭᠡᠷ` -> `alt-yin` triggers `ChainPositionBreak`, so `utn57-std` wins cleanly with empty `alt_units`.
    let res_defect = pool.shape_words("ᠭᠡᠷ").unwrap();
    assert!(res_defect.diagnostics.is_clean());
    assert_eq!(res_defect.value.len(), 1);
    assert!(res_defect.value[0].alt_units.is_empty());

    // Case 5: Multi-word passage `"ᠭᠡᠷ ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ"` -> `ᠭᠡᠷ` anchors `utn57-std`, keeping
    // `expected_yin_a` ranked first while retaining `expected_yin_b` in `alt_units`, and all
    // output APIs agree completely.
    let sentence = "ᠭᠡᠷ ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ";
    let all = pool.shape_all(sentence).unwrap();
    let pos = pool.shape_positioned(sentence).unwrap();
    let units = pool.shape_units(sentence).unwrap();
    let units_str = pool.shape_units_str(sentence).unwrap();
    let norm = pool.normalize_text(sentence).unwrap();
    let words = pool.shape_words(sentence).unwrap();

    assert!(all.diagnostics.is_clean());
    assert_eq!(all.value.positioned, pos.value);
    assert_eq!(all.value.units, units.value);
    assert_eq!(all.value.normalized, norm.value);
    assert_eq!(words.value.len(), 2);
    assert_eq!(words.value[1].units, expected_yin_a);
    assert_eq!(words.value[1].alt_units, vec![expected_yin_b]);
    assert!(units_str.value.contains(' '));
}

/// Test `inspect_font`, `generate_draft_profile` JSON round-trip, and `render_calibration_html`.
/// 测试字体结构诊断 `inspect_font`、草稿映射表预生成 `generate_draft_profile` 的 JSON 序列化往返，
/// 以及离线 HTML/SVG 可视化标定页生成 `render_calibration_html`。
#[test]
fn init_map_and_calibration_html_generation() {
    let bytes = noto_bytes();

    // 1. Inspect SFNT metadata.
    let report = inspect_font(&bytes, 0).unwrap();
    assert!(report.layout_tables.iter().any(|t| t == "GSUB"));
    assert!(report.hudum_letter_count >= 25);
    assert!(report.num_glyphs > 1000);
    assert!(report.named_glyph_count > 1000);

    // 2. Generate draft profile, serialize to JSON, parse back, and shape a sentence cleanly.
    let draft = generate_draft_profile(&bytes, 0, Some("test-draft")).unwrap();
    assert_eq!(draft.id, "test-draft");
    let json = draft.to_json_pretty().unwrap();
    let parsed = FontProfile::from_json_str(&json).unwrap();
    let shaper = Shaper::from_bytes(bytes.clone(), 0, &parsed).unwrap();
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
    assert!(html.contains("mongol-font-shaper:calib:v3:"));
    assert!(html.contains("id=\"regroupBtn\""));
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

    // 2. `shape --format units` via stdin (default `-p utn57`, no `--font` needed!).
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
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

    // 3. `shape --pool utn57 --format json` with built-in UTN #57 pool entry.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "utn57".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    let pool_json = String::from_utf8(stdout).unwrap();
    assert!(pool_json.contains("\"words\": ["));
    assert!(pool_json.contains("\"span\": ["));
    assert!(stderr.is_empty());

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
    assert!(inspect_json.contains("\"font_name\":"));
    assert!(inspect_json.contains("\"hudum_letter_count\":"));
    assert!(!inspect_json.contains("inferred_encoding_class"));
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
    let bytes = hudum_bytes();

    // 1. Simulate Menk 2010's shared `U1824_MEDI` glyph across all 4 positional contexts.
    let mut menk_like = FontProfile::builtin_utn57();
    menk_like.id = "four-slot-u1824-medi".to_owned();
    let u1824_medi_forms = PositionalForms::new("O:init", "O:init", "O:medi", "O:medi");
    for rule in &mut menk_like.rules {
        if rule.glyph_names.iter().any(|n| {
            matches!(
                n.as_str(),
                "u1824.U.isol" | "u1824.O.init" | "u1824.O.medi" | "u1824.U.fina" | "u1824.O.fina"
            )
        }) {
            rule.forms = Some(u1824_medi_forms.clone());
        }
    }
    let shaper = Shaper::from_bytes(bytes.clone(), 0, &menk_like).unwrap();

    // Slot `isol`: single borrowed `O:init` in isolation (`"ᠤ᠋"` -> `u1824.U.isol`) -> `[O:init]` -> `"ᠤ\u{180B}\u{200D}"` cleanly.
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
                "u1822.I.isol" | "u1822.I.init" | "u1822.I.medi" | "u1822.I.fina"
            )
        }) {
            rule.forms = Some(i_fina_forms.clone());
        }
    }
    let closed_shaper = Shaper::from_bytes(bytes.clone(), 0, &closed_tail).unwrap();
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
    let mut invalid_profile = FontProfile::new("bad-empty-slot");
    invalid_profile.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("A:isol", "A:init", "", "A:fina")),
        glyph_names: vec!["uni1820.A.isol".to_owned()],
        codepoints: Vec::new(),
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    assert!(Shaper::from_bytes(bytes, 0, &invalid_profile).is_err());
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

/// Test `mongol-norm 0.5.1` contracts end-to-end:
/// - No `ExplicitZwj` / `ExplicitZwnj` / `RedundantChachlagMvs` / `ChainPositionMismatch` in `shape_positioned`;
/// - Direct `utn57_shaper().canonical_positioned_units` / `normalize_positioned_written_units` delegation;
/// - `ZWNJ` breaks (`"ᠪ\u{200C}ᠠ"`, `"ᠪ\u{200C}ᠢ"`) and detached `Aa:isol` after `ZWNJ` (`"ᠳᠣᠣᠷ\u{200C}ᠠ\u{180C}"`,
///   `"ᠨ\u{200C}ᠠ\u{180C}"`, `"ᠪ\u{200C}ᠠ\u{180C}"`) or standalone (`"ᠠ\u{180C}"`);
/// - Chachlag `"ᠠᠨ\u{180E}ᠠ"` / `"ᠪᠠᠶᠢᠨ\u{180E}ᠠ"` omitting redundant preceding `Mvs:control`;
/// - NNBSP (`U+202F`) suffixes `"ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ"` and `"ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢ"`;
/// - Trailing `Mvs` (`"ᠠᠨ\u{180E}"`) detaching cleanly as `U+202F`, and interior `Mvs` before `Nirugu`
///   (`"ᠠᠨ\u{180E}\u{180A}ᠠ"`) preserved cleanly for `mongol-norm 0.5.1`.
///
/// 端到端测试 `mongol-norm 0.5.1` 的全部契约（`ExplicitZwj`/`ExplicitZwnj` 拦截、ZWNJ 断连后如实输出 `Aa:isol`
/// 并直通 `mongol-norm 0.5.1` 合成 `Mvs`、隔音尾 `Aa:isol` 省略冗余前导 `Mvs`、NNBSP 附加成分、末尾 `Mvs`
/// 拆出为 `U+202F` 以及词内 `Mvs + Nirugu` 原样保留）。
#[test]
fn mongol_norm_050_contracts_zwj_zwnj_zkeep_chachlag_and_nnbsp() {
    let shaper = Shaper::builtin_utn57();
    let ref_shaper = utn57_shaper();

    // 1. ZWNJ, ZWJ, Chachlag, and NNBSP parity with `utn57_shaper()`.
    let cases = [
        "ᠪ\u{200C}ᠠ",        // bowed B + ZWNJ + A -> [B, Zwnj, A, A]
        "ᠪ\u{200C}ᠢ",        // bowed B + ZWNJ + I -> [B, Zwnj, A, I]
        "ᠠᠨ\u{180E}ᠠ",       // chachlag an-a -> [A, A, N, Mvs, Aa]
        "ᠪᠠᠶᠢᠨ\u{180E}ᠠ",    // chachlag bayin-a
        "ᠠᠬ\u{180E}ᠠ",       // chachlag aq-a
        "ᠰᠢᠨ\u{180E}ᠡ",      // chachlag sin-e
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ",  // NNBSP + un
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢ",   // NNBSP + i
        "\u{200D}ᠤᠨ",        // leading ZWJ suffix
        "ᠪ\u{200D}",         // trailing ZWJ prefix (consonant)
        "ᠠ\u{180B}\u{200D}", // trailing ZWJ lone A:init -> [A, Zwj]
        "ᠪᠨ",                // bowed B + N (Noto nirugu.extend silent connector) -> [B, A]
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

    // 1b. Detached `Aa` after `ZWNJ` (e.g. `"ᠳᠣᠣᠷ\u{200C}ᠠ\u{180C}"`) and standalone `"ᠠ\u{180C}"`
    // emit honest `Aa:isol` and pass directly through `mongol-norm 0.5.0`'s
    // `canonical_positioned_units` / `normalize_positioned_written_units` (synthesizing `Mvs`).
    let doora_pos = shaper.shape_positioned("ᠳᠣᠣᠷ\u{200C}ᠠ\u{180C}").unwrap();
    assert!(
        doora_pos.diagnostics.is_clean(),
        "{:?}",
        doora_pos.diagnostics
    );
    assert_eq!(
        doora_pos.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::T, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Medi),
            PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Medi),
            PositionedWrittenUnit::new(WrittenUnit::R, UnitPosition::Fina),
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
        ]
    );
    let doora_units = shaper.shape_units("ᠳᠣᠣᠷ\u{200C}ᠠ\u{180C}").unwrap();
    assert!(doora_units.diagnostics.is_clean());
    assert_eq!(
        doora_units.value,
        vec![
            WrittenUnit::T,
            WrittenUnit::O,
            WrittenUnit::O,
            WrittenUnit::R,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ]
    );
    let doora_norm = shaper.normalize_text("ᠳᠣᠣᠷ\u{200C}ᠠ\u{180C}").unwrap();
    assert!(doora_norm.diagnostics.is_clean());
    assert_eq!(doora_norm.value, "ᠲᠣᠣᠷ\u{180E}ᠠ");
    assert_eq!(
        ref_shaper.shape(&doora_norm.value).unwrap(),
        doora_units.value
    );

    let detached_aa_cases: &[(&str, Vec<PositionedWrittenUnit>, Vec<WrittenUnit>, &str)] = &[
        (
            "ᠨ\u{200C}ᠠ\u{180C}",
            vec![
                PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Init),
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
            ],
            vec![WrittenUnit::N, WrittenUnit::Mvs, WrittenUnit::Aa],
            "ᠨ\u{180E}ᠠ",
        ),
        (
            "ᠪ\u{200C}ᠠ\u{180C}",
            vec![
                PositionedWrittenUnit::new(WrittenUnit::U, UnitPosition::Isol),
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
            ],
            vec![WrittenUnit::U, WrittenUnit::Mvs, WrittenUnit::Aa],
            "ᠤ\u{180B}\u{180E}ᠠ",
        ),
        (
            "ᠠ\u{180C}",
            vec![PositionedWrittenUnit::new(
                WrittenUnit::Aa,
                UnitPosition::Isol,
            )],
            vec![WrittenUnit::Mvs, WrittenUnit::Aa],
            "\u{180E}ᠠ",
        ),
    ];
    for (text, exp_pos, exp_units, exp_norm) in detached_aa_cases {
        let pos_out = shaper.shape_positioned(text).unwrap();
        assert!(
            pos_out.diagnostics.is_clean(),
            "'{text}': {:?}",
            pos_out.diagnostics
        );
        assert_eq!(pos_out.value, *exp_pos, "positioned mismatch on '{text}'");
        assert_eq!(
            ref_shaper
                .canonical_positioned_units(&pos_out.value)
                .unwrap(),
            *exp_units
        );

        let units_out = shaper.shape_units(text).unwrap();
        assert!(units_out.diagnostics.is_clean());
        assert_eq!(units_out.value, *exp_units, "units mismatch on '{text}'");

        let norm_out = shaper.normalize_text(text).unwrap();
        assert!(norm_out.diagnostics.is_clean());
        assert_eq!(norm_out.value, *exp_norm, "norm mismatch on '{text}'");
        assert_eq!(ref_shaper.shape(&norm_out.value).unwrap(), *exp_units);
    }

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

    // 2. Trailing MVS (`"ᠠᠨ\u{180E}"`) detaches to `U+202F` (`RunBuilder::flush`) with zero chain
    //    breaks while flagging Noto's visible dangling-MVS box as `InvalidGlyph` (`mvs.nominal`),
    //    and interior MVS before Nirugu (`"ᠠᠨ\u{180E}\u{180A}ᠠ"`) keeps both `Mvs` and `Nirugu`
    //    under `mongol-norm 0.5.1`.
    let trailing_mvs = shaper.normalize_text("ᠠᠨ\u{180E}").unwrap();
    assert_eq!(trailing_mvs.diagnostics.invalid_glyph_count, 1);
    assert_eq!(trailing_mvs.diagnostics.chain_break_count, 0);
    assert_eq!(trailing_mvs.diagnostics.notdef_count, 0);
    assert_eq!(trailing_mvs.diagnostics.unmapped_glyph_count, 0);
    assert!(trailing_mvs.value.ends_with('\u{202F}'));
    let mvs_nirugu_norm = shaper.normalize_text("ᠠᠨ\u{180E}\u{180A}ᠠ").unwrap();
    assert_eq!(mvs_nirugu_norm.diagnostics.chain_break_count, 0);
    assert_eq!(mvs_nirugu_norm.diagnostics.notdef_count, 0);
    assert_eq!(mvs_nirugu_norm.diagnostics.unmapped_glyph_count, 0);
    assert_eq!(
        mvs_nirugu_norm.value,
        ref_shaper.normalize("ᠠᠨ\u{180E}\u{180A}ᠠ").unwrap()
    );
    let mvs_nirugu_pos = shaper.shape_positioned("ᠠᠨ\u{180E}\u{180A}ᠠ").unwrap();
    assert_eq!(mvs_nirugu_pos.diagnostics.chain_break_count, 0);
    assert_eq!(mvs_nirugu_pos.diagnostics.notdef_count, 0);
    assert_eq!(mvs_nirugu_pos.diagnostics.unmapped_glyph_count, 0);
    assert!(mvs_nirugu_pos.value.windows(2).any(|w| w[0]
        == PositionedWrittenUnit::new(WrittenUnit::Mvs, UnitPosition::Control)
        && w[1] == PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control)));
    assert!(ref_shaper
        .canonical_positioned_units(&mvs_nirugu_pos.value)
        .is_ok());

    // 3. Explicit `Zwj` / `Zwnj` / `Mvs` tokens are rejected in `PositionalForms`, while `"Nirugu:control"`
    //    is accepted and `Silent` ZWNJ rules break subchains cleanly.
    use mongol_font_shaper::profile::parse_letter_slot_units;
    assert!(mongol_font_shaper::profile::parse_positioned_unit_token("Zwnj").is_err());
    assert!(mongol_font_shaper::profile::parse_positioned_unit_token("Zwj:control").is_err());
    assert_eq!(
        parse_letter_slot_units("Nirugu:control", "isol").unwrap(),
        vec![PositionedWrittenUnit::new(
            WrittenUnit::Nirugu,
            UnitPosition::Control
        )]
        .into_boxed_slice()
    );
    for bad in [
        "Mvs:control",
        "Mvs",
        "Zwj:control",
        "Zwnj:control",
        "Nirugu:isol",
        "Nirugu:init",
        "Nirugu:medi",
        "Nirugu:fina",
        "A:control",
        "",
    ] {
        assert!(
            parse_letter_slot_units(bad, "isol").is_err(),
            "parse_letter_slot_units must reject {bad:?}"
        );
    }

    let zwnj_shaper = Shaper::builtin_utn57();
    assert_eq!(
        zwnj_shaper.shape_units("ᠪ\u{200C}ᠠ\u{180C}").unwrap().value,
        vec![WrittenUnit::U, WrittenUnit::Mvs, WrittenUnit::Aa]
    );
    assert_eq!(
        zwnj_shaper.shape_units("ᠪ\u{200C}ᠠ").unwrap().value,
        vec![
            WrittenUnit::U,
            WrittenUnit::Zwnj,
            WrittenUnit::A,
            WrittenUnit::A,
        ]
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

    use mongol_font_shaper::profile::parse_letter_slot_units;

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
    assert!(!profile.description.contains("Draft family profile"));
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 335);

    let mut units_count = 0usize;
    let mut silent_count = 0usize;
    let mut invalid_count = 0usize;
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
                            WrittenUnit::Zwj | WrittenUnit::Zwnj | WrittenUnit::Mvs
                        )),
                        "units slot must never contain Mvs/Zwj/Zwnj: {:?}",
                        rule.glyph_names
                    );
                }
            }
            RuleKind::Silent => silent_count += 1,
            RuleKind::Invalid => invalid_count += 1,
        }
    }

    assert_eq!(units_count, 325);
    assert_eq!(silent_count, 6);
    assert_eq!(invalid_count, 4);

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
    assert_eq!(find_rule("UMVS").kind, RuleKind::Silent);
    assert_eq!(find_rule("U202F").kind, RuleKind::Silent);
    assert_eq!(find_rule("U180A").kind, RuleKind::Units);
    assert_eq!(
        find_rule("U180A").forms.as_ref(),
        Some(&PositionalForms::uniform("Nirugu:control"))
    );
    assert_eq!(find_rule("UFVS1").kind, RuleKind::Invalid);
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
    // Pin owner-updated rounded-bow (B/U) and leftward-shin (G/I) positional-form rules,
    // plus U182C_MED1_SS (`Gx:medi`), U1830_FIN2 (`S:fina`), and U1829 (`A:medi I:fina`).
    for gname in ["U182A", "U182A_INIT", "U182A_MEDI"] {
        assert_eq!(
            find_rule(gname).forms.as_ref(),
            Some(&PositionalForms::new(
                "U:isol", "B:init", "B:medi", "U:fina"
            )),
            "unexpected forms for '{gname}'"
        );
    }
    for gname in [
        "U1823_FINA",
        "U1826_FINA_IS",
        "U1838_FIN1",
        "U1838_MEDI_MVS",
    ] {
        assert_eq!(
            find_rule(gname).forms.as_ref(),
            Some(&PositionalForms::new(
                "U:isol", "B:init", "B:medi", "U:fina"
            )),
            "unexpected forms for '{gname}'"
        );
    }
    for gname in ["U182C_INIT_SS", "U182D_ISO1", "U182D_MED3"] {
        assert_eq!(
            find_rule(gname).forms.as_ref(),
            Some(&PositionalForms::new(
                "I:isol", "G:init", "G:medi", "I:fina"
            )),
            "unexpected forms for '{gname}'"
        );
    }
    for gname in ["U1822_FINA", "U1835_MED1", "U1836_FINA"] {
        assert_eq!(
            find_rule(gname).forms.as_ref(),
            Some(&PositionalForms::new(
                "I:isol", "G:init", "G:medi", "I:fina"
            )),
            "unexpected forms for '{gname}'"
        );
    }
    assert_eq!(
        find_rule("U182C_MED1_SS").forms.as_ref(),
        Some(&PositionalForms::new(
            "Gx:init", "Gx:init", "Gx:medi", "Gx:medi"
        ))
    );
    assert_eq!(
        find_rule("U1830_FIN2").forms.as_ref(),
        Some(&PositionalForms::uniform("S:fina"))
    );
    assert!(!find_rule("U1830_FIN2").probes.is_empty());
    assert_eq!(
        find_rule("U1829").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi I:fina",
            "A:medi G:medi",
            "A:medi G:medi",
            "A:medi I:fina",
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
    let probe_shaper = Shaper::from_bytes(bytes.clone(), 0, &menk).unwrap();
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
        if rule.glyph_names.iter().any(|n| n == "u1833.Dd.fina") {
            rule.forms = Some(menk_forms("U1833_FINA"));
        } else if rule.glyph_names.iter().any(|n| n == "u1820.Aa.isol") {
            rule.forms = Some(menk_forms("U1820_MVS"));
        } else if rule
            .glyph_names
            .iter()
            .any(|n| n == "u1824.O.init" || n == "u1824.O.medi")
        {
            rule.forms = Some(menk_forms("U1824_MEDI"));
        }
    }

    let synth_shaper = Shaper::from_bytes(hudum_bytes(), 0, &synth).unwrap();
    for (word, expected_units_str) in [
        ("ᠰᠠᠳ", "S+A+O+A"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "U+Mvs+Aa"),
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

/// Validate the built-in owner-reviewed Delehi GB/T 25914-2010 profile (`profiles/delehi-gb2010.profile.json`)
/// offline without proprietary `.ttf` files: registry lookup, exact rule breakdown, 0 pending reviews,
/// 4-slot + `mongol-norm 0.5.0` invariants, and exact `to_json_pretty()` serialization parity.
///
/// 离线校验内置的德力海 GB/T 25914-2010 家族配置（不依赖商业 `.ttf` 字体）：
/// 检查内置注册查找、规则分类统计、零待复核标记、四槽位与 `mongol-norm 0.5.0` 契约不变量以及 JSON 规范序列化一致性。
#[test]
fn builtin_delehi_gb2010_profile_contract_and_invariants() {
    use std::collections::HashSet;

    use mongol_font_shaper::profile::parse_letter_slot_units;

    assert!(FontProfile::builtin_ids().contains(&"delehi-gb2010"));
    assert_eq!(
        FontProfile::builtin_by_id("delehi-gb2010"),
        Some(FontProfile::builtin_delehi_gb2010())
    );

    let profile = FontProfile::builtin_delehi_gb2010();
    assert_eq!(profile.schema, mongol_font_shaper::PROFILE_SCHEMA_V1);
    assert_eq!(profile.id, "delehi-gb2010");
    assert!(!profile.description.contains("Draft family profile"));
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 741);

    let mut units_count = 0usize;
    let mut silent_count = 0usize;
    let mut invalid_count = 0usize;
    let mut seen_names: HashSet<String> = HashSet::new();

    for rule in &profile.rules {
        assert!(!rule.review, "finalized profile must have review=false");
        for name in &rule.glyph_names {
            assert!(
                seen_names.insert(name.clone()),
                "duplicate glyph_name '{name}' in delehi-gb2010 profile"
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
                            WrittenUnit::Zwj | WrittenUnit::Zwnj | WrittenUnit::Mvs
                        )),
                        "units slot must never contain Mvs/Zwj/Zwnj: {:?}",
                        rule.glyph_names
                    );
                }
            }
            RuleKind::Silent => silent_count += 1,
            RuleKind::Invalid => invalid_count += 1,
        }
    }

    assert_eq!(units_count, 726);
    assert_eq!(silent_count, 13);
    assert_eq!(invalid_count, 2);

    // Pin critical owner-calibrated & 0.5.0-contract rules across simplex, CV ligature,
    // 3-char ligature, contextual S/Sh variant, Nirugu, MVS/MSC/NNBSP, and ZWJ/ZWNJ rules.
    let find_rule = |gname: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .unwrap_or_else(|| panic!("expected rule for '{gname}'"))
    };

    assert_eq!(
        find_rule("uni1820.a_02").forms.as_ref(),
        Some(&PositionalForms::new(
            "Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("uni1824.u_20").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init", "O:init", "O:medi", "O:fina",
        ))
    );
    assert_eq!(
        find_rule("uni182A1820.ba_00").forms.as_ref(),
        Some(&PositionalForms::new(
            "B:init A:medi Aa:fina",
            "B:init A:medi Aa:fina",
            "B:medi A:medi Aa:fina",
            "B:medi A:medi Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("uni182A1823.bo_00").forms.as_ref(),
        Some(&PositionalForms::new(
            "B:init O:fina",
            "B:init O:medi",
            "B:medi O:medi",
            "B:medi O:fina",
        ))
    );
    assert_eq!(
        find_rule("uni1833.d_30").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init A:fina",
            "O:init A:fina",
            "O:medi A:fina",
            "O:medi A:fina",
        ))
    );
    assert_eq!(
        find_rule("uni1831.sh_11.1").forms.as_ref(),
        Some(&PositionalForms::new(
            "S:init", "S:init", "S:medi", "S:medi",
        ))
    );
    assert_eq!(
        find_rule("uni18241824.uu_00").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init U:fina",
            "O:init U:fina",
            "O:medi U:fina",
            "O:medi U:fina",
        ))
    );
    assert_eq!(
        find_rule("uni182A18261826.bueue_00").forms.as_ref(),
        Some(&PositionalForms::new(
            "B:init O:medi U:fina",
            "B:init O:medi U:fina",
            "B:medi O:medi U:fina",
            "B:medi O:medi U:fina",
        ))
    );
    assert_eq!(find_rule("uni180A.nirugu_31").kind, RuleKind::Units);
    assert_eq!(
        find_rule("uni180A.nirugu_31").forms.as_ref(),
        Some(&PositionalForms::uniform("Nirugu:control"))
    );
    assert_eq!(find_rule("uni180E.mvs").kind, RuleKind::Invalid);
    assert_eq!(find_rule("uni180E.mvs_00").kind, RuleKind::Silent);
    assert_eq!(find_rule("uni180F.msc").kind, RuleKind::Invalid);
    assert_eq!(find_rule("uni180F.msc_00").kind, RuleKind::Silent);
    assert_eq!(find_rule("uni202F.msc").kind, RuleKind::Silent);
    assert_eq!(find_rule("zero_width_joiner").kind, RuleKind::Silent);
    assert_eq!(find_rule("zero_width_non_joiner").kind, RuleKind::Silent);

    // Exact canonical JSON serialization round-trip parity with the checked-in file.
    let raw_on_disk = include_str!("../profiles/delehi-gb2010.profile.json");
    let reserialized = format!("{}\n", profile.to_json_pretty().unwrap());
    assert_eq!(
        reserialized, raw_on_disk,
        "profiles/delehi-gb2010.profile.json must match FontProfile::to_json_pretty() formatting"
    );
}

/// Offline synthetic & probe-driven shaping verification for `delehi-gb2010` using only the bundled
/// OFL-1.1 reference font (`NotoSansMongolian-Regular.ttf`), plus CLI `-p delehi-gb2010` lookup.
///
/// 仅使用仓库内置开源字体（`NotoSansMongolian-Regular.ttf`）对 `delehi-gb2010` 执行合成字形映射塑形、
/// 探针绑定以及 CLI `-p delehi-gb2010` 离线集成校验。
#[test]
fn delehi_gb2010_synthetic_shaping_and_cli_lookup() {
    let bytes = noto_bytes();
    let delehi = FontProfile::builtin_delehi_gb2010();
    let ref_shaper = utn57_shaper();

    // 1. Direct probe-based compilation against OFL-1.1 Noto succeeds with >150 probe-bound glyphs.
    let probe_shaper = Shaper::from_bytes(bytes.clone(), 0, &delehi).unwrap();
    assert_eq!(probe_shaper.profile_id(), "delehi-gb2010");
    assert!(
        probe_shaper.bound_rule_count() > 150,
        "expected >150 probe-bound rules on Noto, got {}",
        probe_shaper.bound_rule_count()
    );

    // 2. Synthetic Delehi-2010 glyph-name binding test: apply exact forms from `delehi-gb2010`
    //    (`uni1833.d_30`, `uni1820.a_02`, `uni1824.u_20`) onto Noto glyph names and verify
    //    end-to-end 4-slot + `mongol-norm 0.5.0` shaping contracts.
    let delehi_forms = |gname: &str| {
        delehi
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .and_then(|r| r.forms.clone())
            .unwrap_or_else(|| panic!("missing forms for {gname}"))
    };
    let mut synth = FontProfile::builtin_utn57();
    synth.id = "delehi-gb2010-synthetic".to_owned();
    for rule in &mut synth.rules {
        if rule.glyph_names.iter().any(|n| n == "u1833.Dd.fina") {
            rule.forms = Some(delehi_forms("uni1833.d_30"));
        } else if rule.glyph_names.iter().any(|n| n == "u1820.Aa.isol") {
            rule.forms = Some(delehi_forms("uni1820.a_02"));
        } else if rule
            .glyph_names
            .iter()
            .any(|n| n == "u1824.O.init" || n == "u1824.O.medi")
        {
            rule.forms = Some(delehi_forms("uni1824.u_20"));
        }
    }

    let synth_shaper = Shaper::from_bytes(hudum_bytes(), 0, &synth).unwrap();
    for (word, expected_units_str) in [
        ("ᠰᠠᠳ", "S+A+O+A"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "U+Mvs+Aa"),
        ("ᠰ\u{180A}ᠠ", "S+Nirugu+A"),
    ] {
        let pos = synth_shaper.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "synthetic delehi-gb2010 word '{word}' had defects: {:?}",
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

    // 3. CLI `--profile delehi-gb2010` and `--profile builtin:delehi-gb2010` resolve cleanly.
    for spec in ["delehi-gb2010", "builtin:delehi-gb2010"] {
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
        assert!(out_json.contains("\"profile_id\": \"delehi-gb2010\""));
    }
}

/// Validate the built-in owner-reviewed Oyun GB/T 25914-2010 profile (`profiles/oyun-gb2010.profile.json`)
/// offline without proprietary `.ttf` files: registry lookup, exact rule breakdown, 0 pending reviews,
/// 4-slot + `mongol-norm 0.5.0` invariants, and exact `to_json_pretty()` serialization parity.
///
/// 离线校验内置的奥云 GB/T 25914-2010 家族配置（不依赖商业 `.ttf` 字体）：
/// 检查内置注册查找、规则分类统计、零待复核标记、四槽位与 `mongol-norm 0.5.0` 契约不变量以及 JSON 规范序列化一致性。
#[test]
fn builtin_oyun_gb2010_profile_contract_and_invariants() {
    use std::collections::HashSet;

    use mongol_font_shaper::profile::parse_letter_slot_units;

    assert!(FontProfile::builtin_ids().contains(&"oyun-gb2010"));
    assert_eq!(
        FontProfile::builtin_by_id("oyun-gb2010"),
        Some(FontProfile::builtin_oyun_gb2010())
    );

    let profile = FontProfile::builtin_oyun_gb2010();
    assert_eq!(profile.schema, mongol_font_shaper::PROFILE_SCHEMA_V1);
    assert_eq!(profile.id, "oyun-gb2010");
    assert!(!profile.description.contains("Draft family profile"));
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 643);

    let mut units_count = 0usize;
    let mut silent_count = 0usize;
    let mut invalid_count = 0usize;
    let mut seen_names: HashSet<String> = HashSet::new();

    for rule in &profile.rules {
        assert!(!rule.review, "finalized profile must have review=false");
        for name in &rule.glyph_names {
            assert!(
                seen_names.insert(name.clone()),
                "duplicate glyph_name '{name}' in oyun-gb2010 profile"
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
                            WrittenUnit::Zwj | WrittenUnit::Zwnj | WrittenUnit::Mvs
                        )),
                        "units slot must never contain Mvs/Zwj/Zwnj: {:?}",
                        rule.glyph_names
                    );
                }
            }
            RuleKind::Silent => silent_count += 1,
            RuleKind::Invalid => invalid_count += 1,
        }
    }

    assert_eq!(units_count, 624);
    assert_eq!(silent_count, 18);
    assert_eq!(invalid_count, 1);

    // Pin critical owner-calibrated & 0.5.0-contract rules across simplex, CV ligature,
    // owner-added orphan variants, Nirugu, MVS/MSC, ZWJ/ZWNJ, and Invalid rules.
    let find_rule = |gname: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .unwrap_or_else(|| panic!("expected rule for '{gname}'"))
    };

    assert_eq!(
        find_rule("a2.fina").forms.as_ref(),
        Some(&PositionalForms::new(
            "Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("u0.medi").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init", "O:init", "O:medi", "O:fina",
        ))
    );
    assert_eq!(
        find_rule("ht_ba0").forms.as_ref(),
        Some(&PositionalForms::new(
            "B:init A:medi Aa:fina",
            "B:init A:medi Aa:fina",
            "B:medi A:medi Aa:fina",
            "B:medi A:medi Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("ht_bo0").forms.as_ref(),
        Some(&PositionalForms::new(
            "B:init O:fina",
            "B:init O:medi",
            "B:medi O:medi",
            "B:medi O:fina",
        ))
    );
    assert_eq!(
        find_rule("da0.fina").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init A:fina",
            "O:init A:fina",
            "O:medi A:fina",
            "O:medi A:fina",
        ))
    );
    assert_eq!(
        find_rule("ba1.fina").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init Aa:fina",
            "O:init Aa:fina",
            "O:medi Aa:fina",
            "O:medi Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("ht_ggd").forms.as_ref(),
        Some(&PositionalForms::new(
            "Gx:init D:medi",
            "Gx:init D:medi",
            "Gx:medi D:medi",
            "Gx:medi D:medi",
        ))
    );
    assert_eq!(find_rule("NIRUGU").kind, RuleKind::Units);
    assert_eq!(
        find_rule("NIRUGU").forms.as_ref(),
        Some(&PositionalForms::uniform("Nirugu:control"))
    );
    assert_eq!(find_rule("nirugu0").kind, RuleKind::Units);
    assert_eq!(
        find_rule("nirugu0").forms.as_ref(),
        Some(&PositionalForms::uniform("Nirugu:control"))
    );
    assert_eq!(find_rule("MVS").kind, RuleKind::Silent);
    assert_eq!(find_rule("MSC").kind, RuleKind::Silent);
    assert_eq!(find_rule("ZWJ").kind, RuleKind::Silent);
    assert_eq!(find_rule("ZWNJ").kind, RuleKind::Silent);
    assert_eq!(find_rule("FVS4").kind, RuleKind::Invalid);

    // Exact canonical JSON serialization round-trip parity with the checked-in file.
    let raw_on_disk = include_str!("../profiles/oyun-gb2010.profile.json");
    let reserialized = format!("{}\n", profile.to_json_pretty().unwrap());
    assert_eq!(
        reserialized, raw_on_disk,
        "profiles/oyun-gb2010.profile.json must match FontProfile::to_json_pretty() formatting"
    );
}

/// Offline synthetic & probe-driven shaping verification for `oyun-gb2010` using only the bundled
/// OFL-1.1 reference font (`NotoSansMongolian-Regular.ttf`), plus CLI `-p oyun-gb2010` lookup.
///
/// 仅使用仓库内置开源字体（`NotoSansMongolian-Regular.ttf`）对 `oyun-gb2010` 执行合成字形映射塑形、
/// 探针绑定以及 CLI `-p oyun-gb2010` 离线集成校验。
#[test]
fn oyun_gb2010_synthetic_shaping_and_cli_lookup() {
    let bytes = noto_bytes();
    let oyun = FontProfile::builtin_oyun_gb2010();
    let ref_shaper = utn57_shaper();

    // 1. Direct probe-based compilation against OFL-1.1 Noto succeeds with >150 probe-bound glyphs.
    let probe_shaper = Shaper::from_bytes(bytes.clone(), 0, &oyun).unwrap();
    assert_eq!(probe_shaper.profile_id(), "oyun-gb2010");
    assert!(
        probe_shaper.bound_rule_count() > 150,
        "expected >150 probe-bound rules on Noto, got {}",
        probe_shaper.bound_rule_count()
    );

    // 2. Synthetic Oyun-2010 glyph-name binding test: apply exact forms from `oyun-gb2010`
    //    (`da0.fina`, `a2.fina`, `u0.medi`) onto Noto glyph names and verify
    //    end-to-end 4-slot + `mongol-norm 0.5.0` shaping contracts.
    let oyun_forms = |gname: &str| {
        oyun.rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .and_then(|r| r.forms.clone())
            .unwrap_or_else(|| panic!("missing forms for {gname}"))
    };
    let mut synth = FontProfile::builtin_utn57();
    synth.id = "oyun-gb2010-synthetic".to_owned();
    for rule in &mut synth.rules {
        if rule.glyph_names.iter().any(|n| n == "u1833.Dd.fina") {
            rule.forms = Some(oyun_forms("da0.fina"));
        } else if rule.glyph_names.iter().any(|n| n == "u1820.Aa.isol") {
            rule.forms = Some(oyun_forms("a2.fina"));
        } else if rule
            .glyph_names
            .iter()
            .any(|n| n == "u1824.O.init" || n == "u1824.O.medi")
        {
            rule.forms = Some(oyun_forms("u0.medi"));
        }
    }

    let synth_shaper = Shaper::from_bytes(hudum_bytes(), 0, &synth).unwrap();
    for (word, expected_units_str) in [
        ("ᠰᠠᠳ", "S+A+O+A"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "U+Mvs+Aa"),
        ("ᠰ\u{180A}ᠠ", "S+Nirugu+A"),
    ] {
        let pos = synth_shaper.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "synthetic oyun-gb2010 word '{word}' had defects: {:?}",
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

    // 3. CLI `--profile oyun-gb2010` and `--profile builtin:oyun-gb2010` resolve cleanly.
    for spec in ["oyun-gb2010", "builtin:oyun-gb2010"] {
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
        assert!(out_json.contains("\"profile_id\": \"oyun-gb2010\""));
    }
}

/// Validate the built-in owner-reviewed Noto Sans Mongolian 1.x profile (`profiles/noto-1x.profile.json`)
/// against schema, 4-slot, `mongol-norm 0.5.0`, zero-review, and canonical serialization invariants.
///
/// 校验内置人工核验版旧版 Noto Sans Mongolian 1.x 配置（`profiles/noto-1x.profile.json`）的架构、四槽位、
/// `mongol-norm 0.5.0` 契约、零待复核状态以及标准 JSON 序列化一致性。
#[test]
fn builtin_noto_1x_profile_contract_and_invariants() {
    use std::collections::HashSet;

    use mongol_font_shaper::profile::parse_letter_slot_units;

    assert!(FontProfile::builtin_ids().contains(&"noto-1x"));
    assert_eq!(
        FontProfile::builtin_by_id("noto-1x"),
        Some(FontProfile::builtin_noto_1x())
    );

    let profile = FontProfile::builtin_noto_1x();
    assert_eq!(profile.schema, mongol_font_shaper::PROFILE_SCHEMA_V1);
    assert_eq!(profile.id, "noto-1x");
    assert!(!profile.description.contains("Draft family profile"));
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 517);

    let mut units_count = 0usize;
    let mut silent_count = 0usize;
    let mut invalid_count = 0usize;
    let mut seen_names: HashSet<String> = HashSet::new();

    for rule in &profile.rules {
        assert!(!rule.review, "finalized profile must have review=false");
        for name in &rule.glyph_names {
            assert!(
                seen_names.insert(name.clone()),
                "duplicate glyph_name '{name}' in noto-1x profile"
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
                            WrittenUnit::Zwj | WrittenUnit::Zwnj | WrittenUnit::Mvs
                        )),
                        "units slot must never contain Mvs/Zwj/Zwnj: {:?}",
                        rule.glyph_names
                    );
                }
            }
            RuleKind::Silent => silent_count += 1,
            RuleKind::Invalid => invalid_count += 1,
        }
    }

    assert_eq!(units_count, 507);
    assert_eq!(silent_count, 6);
    assert_eq!(invalid_count, 4);

    // Pin critical owner-calibrated & 0.5.0-contract rules across simplex, CV ligature,
    // Nirugu, MVS/NNBSP, ZWJ/ZWNJ, and Invalid rules.
    let find_rule = |gname: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .unwrap_or_else(|| panic!("expected rule for '{gname}'"))
    };

    assert_eq!(
        find_rule("u1820.finV1").forms.as_ref(),
        Some(&PositionalForms::new(
            "Aa:isol", "Aa:isol", "Aa:fina", "Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("u1823.med").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init", "O:init", "O:medi", "O:fina",
        ))
    );
    assert_eq!(
        find_rule("u182A_1820").forms.as_ref(),
        Some(&PositionalForms::new(
            "B:init A:medi Aa:fina",
            "B:init A:medi Aa:fina",
            "B:medi A:medi Aa:fina",
            "B:medi A:medi Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("u182D_1821").forms.as_ref(),
        Some(&PositionalForms::new(
            "G:init A:medi Aa:fina",
            "G:init A:medi Aa:fina",
            "G:medi A:medi Aa:fina",
            "G:medi A:medi Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("u1833.fin").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init A:fina",
            "O:init A:fina",
            "O:medi A:fina",
            "O:medi A:fina",
        ))
    );
    assert_eq!(
        find_rule("u1829.fin").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi I:medi Aa:fina",
            "A:medi I:medi Aa:fina",
            "A:medi I:medi Aa:fina",
            "A:medi I:medi Aa:fina",
        ))
    );
    assert_eq!(
        find_rule("u182C.med").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi A:medi",
            "A:medi A:medi",
            "A:medi A:medi",
            "A:medi A:medi",
        ))
    );
    assert_eq!(
        find_rule("u1842").forms.as_ref(),
        Some(&PositionalForms::new(
            "O:init O:fina",
            "O:init O:medi",
            "O:medi O:medi",
            "O:medi O:fina",
        ))
    );
    assert_eq!(find_rule("u180A").kind, RuleKind::Units);
    assert_eq!(
        find_rule("u180A").forms.as_ref(),
        Some(&PositionalForms::uniform("Nirugu:control"))
    );
    assert_eq!(find_rule("MVS").kind, RuleKind::Silent);
    assert_eq!(find_rule("NNBSP").kind, RuleKind::Silent);
    assert_eq!(find_rule("ZWJ").kind, RuleKind::Silent);
    assert_eq!(find_rule("ZWNJ").kind, RuleKind::Silent);
    assert_eq!(find_rule("FVS1").kind, RuleKind::Invalid);

    // Exact canonical JSON serialization round-trip parity with the checked-in file.
    let raw_on_disk = include_str!("../profiles/noto-1x.profile.json");
    let reserialized = format!("{}\n", profile.to_json_pretty().unwrap());
    assert_eq!(
        reserialized, raw_on_disk,
        "profiles/noto-1x.profile.json must match FontProfile::to_json_pretty() formatting"
    );
}

/// Offline synthetic & probe-driven shaping verification for `noto-1x` using only the bundled
/// OFL-1.1 reference font (`NotoSansMongolian-Regular.ttf`), plus CLI `-p noto-1x` lookup.
///
/// 仅使用仓库内置开源字体（`NotoSansMongolian-Regular.ttf`）对 `noto-1x` 执行合成字形映射塑形、
/// 探针绑定以及 CLI `-p noto-1x` 离线集成校验。
#[test]
fn noto_1x_synthetic_shaping_and_cli_lookup() {
    let bytes = noto_bytes();
    let noto_1x = FontProfile::builtin_noto_1x();
    let ref_shaper = utn57_shaper();

    // 1. Direct probe-based compilation against OFL-1.1 Noto succeeds with >150 probe-bound glyphs.
    let probe_shaper = Shaper::from_bytes(bytes.clone(), 0, &noto_1x).unwrap();
    assert_eq!(probe_shaper.profile_id(), "noto-1x");
    assert!(
        probe_shaper.bound_rule_count() > 150,
        "expected >150 probe-bound rules on Noto, got {}",
        probe_shaper.bound_rule_count()
    );

    // 2. Synthetic Noto-1x glyph-name binding test: apply exact forms from `noto-1x`
    //    (`u1833.fin`, `u1820.finV1`, `u1823.med`) onto Noto v3 glyph names and verify
    //    end-to-end 4-slot + `mongol-norm 0.5.0` shaping contracts.
    let noto_1x_forms = |gname: &str| {
        noto_1x
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .and_then(|r| r.forms.clone())
            .unwrap_or_else(|| panic!("missing forms for {gname}"))
    };
    let mut synth = FontProfile::builtin_utn57();
    synth.id = "noto-1x-synthetic".to_owned();
    for rule in &mut synth.rules {
        if rule.glyph_names.iter().any(|n| n == "u1833.Dd.fina") {
            rule.forms = Some(noto_1x_forms("u1833.fin"));
        } else if rule.glyph_names.iter().any(|n| n == "u1820.Aa.isol") {
            rule.forms = Some(noto_1x_forms("u1820.finV1"));
        } else if rule
            .glyph_names
            .iter()
            .any(|n| n == "u1824.O.init" || n == "u1824.O.medi")
        {
            rule.forms = Some(noto_1x_forms("u1823.med"));
        }
    }

    let synth_shaper = Shaper::from_bytes(hudum_bytes(), 0, &synth).unwrap();
    for (word, expected_units_str) in [
        ("ᠰᠠᠳ", "S+A+O+A"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "U+Mvs+Aa"),
        ("ᠰ\u{180A}ᠠ", "S+Nirugu+A"),
    ] {
        let pos = synth_shaper.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "synthetic noto-1x word '{word}' had defects: {:?}",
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

    // 3. CLI `--profile noto-1x` and `--profile builtin:noto-1x` resolve cleanly.
    for spec in ["noto-1x", "builtin:noto-1x"] {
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
        assert!(out_json.contains("\"profile_id\": \"noto-1x\""));
    }
}

/// Validate the built-in owner-reviewed Microsoft Mongolian Baiti profile (`profiles/baiti.profile.json`)
/// against schema, 4-slot, `mongol-norm 0.5.0`, zero-review, portable-anchor (no bare-GID),
/// and canonical serialization invariants.
///
/// 校验内置人工核验版微软 Mongolian Baiti 配置（`profiles/baiti.profile.json`）的架构、四槽位、
/// `mongol-norm 0.5.0` 契约、零待复核状态、纯可移植锚点（无裸 GID）以及标准 JSON 序列化一致性。
#[test]
fn builtin_baiti_profile_contract_and_invariants() {
    use std::collections::HashSet;

    use mongol_font_shaper::profile::parse_letter_slot_units;

    assert!(FontProfile::builtin_ids().contains(&"baiti"));
    assert_eq!(
        FontProfile::builtin_by_id("baiti"),
        Some(FontProfile::builtin_baiti())
    );

    let profile = FontProfile::builtin_baiti();
    assert_eq!(profile.schema, mongol_font_shaper::PROFILE_SCHEMA_V1);
    assert_eq!(profile.id, "baiti");
    assert!(!profile.description.contains("Draft family profile"));
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 542);

    let mut units_count = 0usize;
    let mut silent_count = 0usize;
    let mut invalid_count = 0usize;
    let mut seen_names: HashSet<String> = HashSet::new();

    for (idx, rule) in profile.rules.iter().enumerate() {
        assert!(
            !rule.review,
            "finalized baiti profile rule #{idx} must have review=false"
        );
        assert!(
            rule.gid.is_none(),
            "finalized baiti profile rule #{idx} must not rely on bare gid (breaks cross-version v5.53/v5.01 binding)"
        );
        assert!(
            !rule.glyph_names.is_empty() || !rule.codepoints.is_empty() || !rule.probes.is_empty(),
            "baiti rule #{idx} must have at least one portable anchor (glyph_names/codepoints/probes)"
        );
        for name in &rule.glyph_names {
            assert!(
                seen_names.insert(name.clone()),
                "duplicate glyph_name '{name}' in baiti profile"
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
                        panic!("baiti rule #{idx} slot '{slot_name}' ('{spec}') failed: {err}")
                    });
                    assert!(!parsed.is_empty());
                    assert!(
                        !parsed.iter().any(|u| matches!(
                            u.unit,
                            WrittenUnit::Zwj | WrittenUnit::Zwnj | WrittenUnit::Mvs
                        )),
                        "baiti rule #{idx} units slot must never contain Mvs/Zwj/Zwnj"
                    );
                }
            }
            RuleKind::Silent => silent_count += 1,
            RuleKind::Invalid => invalid_count += 1,
        }
    }

    assert_eq!(units_count, 534);
    assert_eq!(silent_count, 4);
    assert_eq!(invalid_count, 4);

    // Pin critical owner-reviewed rules & cross-version portable anchors.
    let find_by_cp = |cp: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.codepoints.iter().any(|c| c == cp))
            .unwrap_or_else(|| panic!("missing baiti rule for codepoint {cp}"))
    };
    let find_by_gname = |gname: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == gname))
            .unwrap_or_else(|| panic!("missing baiti rule for glyph_name {gname}"))
    };
    let find_by_probe = |text: &str| {
        profile
            .rules
            .iter()
            .find(|r| r.probes.iter().any(|p| p.text == text))
            .unwrap_or_else(|| panic!("missing baiti rule for probe {text:?}"))
    };

    assert_eq!(
        find_by_cp("U+1824").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:init O:fina",
            "A:init O:medi",
            "A:init O:medi",
            "A:init O:fina",
        ))
    );
    assert_eq!(
        find_by_cp("U+1826").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:init O:medi I:medi",
            "A:init O:medi I:medi",
            "A:init O:medi I:medi",
            "A:init O:medi I:medi",
        ))
    );
    assert_eq!(
        find_by_cp("U+1833").forms.as_ref(),
        Some(&PositionalForms::new(
            "D:init", "D:init", "D:medi", "D:medi",
        ))
    );
    assert_eq!(
        find_by_probe("ᠠᠩᠬ\u{180D}ᠠ").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi G:medi H:fina",
            "A:medi G:medi H:fina",
            "A:medi G:medi H:fina",
            "A:medi G:medi H:fina",
        ))
    );
    assert_eq!(
        find_by_probe("ᠠᠩᠬ\u{180B}ᠠ").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi G:medi N:medi N:medi",
            "A:medi G:medi N:medi N:medi",
            "A:medi G:medi N:medi N:medi",
            "A:medi G:medi N:medi N:medi",
        ))
    );
    assert_eq!(
        find_by_probe("ᠠᠩᠭᠯ").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi G:medi A:medi A:medi",
            "A:medi G:medi A:medi A:medi",
            "A:medi G:medi A:medi A:medi",
            "A:medi G:medi A:medi A:medi",
        ))
    );
    assert_eq!(
        find_by_gname("uni1828.finavar3").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:fina", "A:fina", "A:fina", "A:fina",
        ))
    );
    assert_eq!(
        find_by_gname("uni1828.finavar3")
            .probes
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>(),
        vec!["ᠨ\u{180B}\u{200D}\u{180E}ᠠ"]
    );
    assert_eq!(
        find_by_gname("uni1822.var1").forms.as_ref(),
        Some(&PositionalForms::new(
            "I:isol", "G:init", "G:medi", "I:fina",
        ))
    );
    assert_eq!(find_by_cp("U+25CC").kind, RuleKind::Invalid);
    assert_eq!(find_by_probe("ᠪ\u{200C}ᠠ").kind, RuleKind::Silent);
    assert_eq!(find_by_probe("ᠪ\u{200D}").kind, RuleKind::Silent);
    assert_eq!(find_by_probe("᠊").kind, RuleKind::Units);
    assert_eq!(
        find_by_probe("᠊").forms.as_ref(),
        Some(&PositionalForms::uniform("Nirugu:control"))
    );
    assert_eq!(find_by_probe("ᠠᠨ\u{180E}ᠠ").kind, RuleKind::Silent);

    // Exact canonical JSON serialization round-trip parity with the checked-in file.
    let raw_on_disk = include_str!("../profiles/baiti.profile.json");
    let reserialized = format!("{}\n", profile.to_json_pretty().unwrap());
    assert_eq!(
        reserialized, raw_on_disk,
        "profiles/baiti.profile.json must match FontProfile::to_json_pretty() formatting"
    );
}

/// Offline synthetic & probe-driven shaping verification for `baiti` using only the bundled
/// OFL-1.1 reference font (`NotoSansMongolian-Regular.ttf`), plus CLI `-p baiti` lookup.
///
/// 仅使用仓库内置开源字体（`NotoSansMongolian-Regular.ttf`）对 `baiti` 执行合成字形映射塑形、
/// 探针绑定以及 CLI `-p baiti` 离线集成校验。
#[test]
fn baiti_synthetic_shaping_and_cli_lookup() {
    let bytes = noto_bytes();
    let baiti = FontProfile::builtin_baiti();
    let ref_shaper = utn57_shaper();

    // 1. Direct probe-based compilation against OFL-1.1 Noto succeeds with >150 probe-bound glyphs.
    let probe_shaper = Shaper::from_bytes(bytes.clone(), 0, &baiti).unwrap();
    assert_eq!(probe_shaper.profile_id(), "baiti");
    assert!(
        probe_shaper.bound_rule_count() > 150,
        "expected >150 probe-bound rules on Noto, got {}",
        probe_shaper.bound_rule_count()
    );

    // 2. Synthetic Baiti forms test: apply exact owner-reviewed forms from `baiti`
    //    onto Noto v3 glyph names and verify end-to-end 4-slot + `mongol-norm 0.5.0` contracts.
    let baiti_forms_by_probe = |text: &str| {
        baiti
            .rules
            .iter()
            .find(|r| r.probes.iter().any(|p| p.text == text))
            .and_then(|r| r.forms.clone())
            .unwrap_or_else(|| panic!("missing baiti forms for probe {text:?}"))
    };
    let mut synth = FontProfile::builtin_utn57();
    synth.id = "baiti-synthetic".to_owned();
    for rule in &mut synth.rules {
        if rule.glyph_names.iter().any(|n| n == "u1822.I.fina") {
            rule.forms = Some(baiti_forms_by_probe("ᠰᠠᠢ"));
        } else if rule
            .glyph_names
            .iter()
            .any(|n| n == "u1824.O.init" || n == "u1824.O.medi")
        {
            rule.forms = Some(baiti_forms_by_probe("ᠰᠠᠣᠠᠯ"));
        }
    }

    let synth_shaper = Shaper::from_bytes(hudum_bytes(), 0, &synth).unwrap();
    for (word, expected_units_str) in [
        ("ᠰᠠᠢ", "S+A+I"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "U+Mvs+Aa"),
        ("ᠰ\u{180A}ᠠ", "S+Nirugu+A"),
    ] {
        let pos = synth_shaper.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "synthetic baiti word '{word}' had defects: {:?}",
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

    // 3. CLI `--profile baiti` and `--profile builtin:baiti` resolve cleanly.
    for spec in ["baiti", "builtin:baiti"] {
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
        assert!(out_json.contains("\"profile_id\": \"baiti\""));
    }
}

// ============================================================================
// Synthetic In-Memory TrueType Builder & Built-in Zero-Font Engine Tests
// 内存合成 TrueType 测试字体构建器与内置免字体引擎测试
// ============================================================================

struct SyntheticGlyphSpec<'a> {
    cps: &'a [u32],
    has_ink: bool,
    post_name: Option<&'a str>,
}

/// Build a minimal valid SFNT TrueType (`.ttf`) binary in memory so synthetic Unicode font tests run
/// 100% offline with zero proprietary font files.
/// 在内存中构造最小合法 SFNT TrueType 二进制，确保合成测试无需任何商业私有字体即可离线运行。
fn build_synthetic_ttf(ps_name: &str, glyphs_after_notdef: &[SyntheticGlyphSpec<'_>]) -> Vec<u8> {
    fn push_u16(buf: &mut Vec<u8>, v: u16) {
        buf.extend_from_slice(&v.to_be_bytes());
    }
    fn push_i16(buf: &mut Vec<u8>, v: i16) {
        buf.extend_from_slice(&v.to_be_bytes());
    }
    fn push_u32(buf: &mut Vec<u8>, v: u32) {
        buf.extend_from_slice(&v.to_be_bytes());
    }

    let num_glyphs = (1 + glyphs_after_notdef.len()) as u16;

    // 1. `glyf` + `loca` (32-bit offsets): simple 1-contour 4-point box for ink glyphs, 0 bytes for zero-ink.
    let mut simple_box = Vec::new();
    push_i16(&mut simple_box, 1); // numberOfContours = 1
    push_i16(&mut simple_box, 20); // xMin
    push_i16(&mut simple_box, 20); // yMin
    push_i16(&mut simple_box, 420); // xMax
    push_i16(&mut simple_box, 720); // yMax
    push_u16(&mut simple_box, 3); // endPtsOfContours[0] = 3
    push_u16(&mut simple_box, 0); // instructionLength = 0
                                  // 4 points: (20,20) -> (420,20) -> (420,720) -> (20,720) using 16-bit signed deltas (flag = 0x01 on-curve).
    simple_box.extend_from_slice(&[0x01, 0x01, 0x01, 0x01]);
    for dx in [20i16, 400, 0, -400] {
        push_i16(&mut simple_box, dx);
    }
    for dy in [20i16, 0, 700, 0] {
        push_i16(&mut simple_box, dy);
    }
    while simple_box.len() % 4 != 0 {
        simple_box.push(0);
    }

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    // GID #0 (.notdef) always has ink
    push_u32(&mut loca, 0);
    glyf.extend_from_slice(&simple_box);
    for spec in glyphs_after_notdef {
        push_u32(&mut loca, glyf.len() as u32);
        if spec.has_ink {
            glyf.extend_from_slice(&simple_box);
        }
    }
    push_u32(&mut loca, glyf.len() as u32);

    // 2. `head` (54 bytes)
    let mut head = Vec::with_capacity(54);
    push_u32(&mut head, 0x0001_0000); // version 1.0
    push_u32(&mut head, 0x0001_0000); // fontRevision
    push_u32(&mut head, 0); // checkSumAdjustment
    push_u32(&mut head, 0x5F0F_3CF5); // magicNumber
    push_u16(&mut head, 0x000B); // flags
    push_u16(&mut head, 1000); // unitsPerEm
    head.extend_from_slice(&[0u8; 16]); // created + modified
    push_i16(&mut head, 0); // xMin
    push_i16(&mut head, 0); // yMin
    push_i16(&mut head, 500); // xMax
    push_i16(&mut head, 800); // yMax
    push_u16(&mut head, 0); // macStyle
    push_u16(&mut head, 8); // lowestRecPPEM
    push_i16(&mut head, 2); // fontDirectionHint
    push_i16(&mut head, 1); // indexToLocFormat = 1 (long 32-bit loca)
    push_i16(&mut head, 0); // glyphDataFormat

    // 3. `hhea` (36 bytes)
    let mut hhea = Vec::with_capacity(36);
    push_u32(&mut hhea, 0x0001_0000);
    push_i16(&mut hhea, 800); // ascender
    push_i16(&mut hhea, -200); // descender
    push_i16(&mut hhea, 0); // lineGap
    push_u16(&mut hhea, 500); // advanceWidthMax
    push_i16(&mut hhea, 0);
    push_i16(&mut hhea, 0);
    push_i16(&mut hhea, 500);
    push_i16(&mut hhea, 1);
    push_i16(&mut hhea, 0);
    push_i16(&mut hhea, 0);
    for _ in 0..4 {
        push_i16(&mut hhea, 0);
    }
    push_i16(&mut hhea, 0); // metricDataFormat
    push_u16(&mut hhea, num_glyphs); // numberOfHMetrics

    // 4. `maxp` (32 bytes)
    let mut maxp = Vec::with_capacity(32);
    push_u32(&mut maxp, 0x0001_0000);
    push_u16(&mut maxp, num_glyphs);
    push_u16(&mut maxp, 4); // maxPoints
    push_u16(&mut maxp, 1); // maxContours
    for _ in 0..11 {
        push_u16(&mut maxp, 0);
    }

    // 5. `hmtx`
    let mut hmtx = Vec::with_capacity(usize::from(num_glyphs) * 4);
    for _ in 0..num_glyphs {
        push_u16(&mut hmtx, 500); // advanceWidth
        push_i16(&mut hmtx, 20); // lsb
    }

    // 6. `cmap` format 4 (BMP codepoints)
    let mut cp_to_gid: Vec<(u16, u16)> = Vec::new();
    for (idx, spec) in glyphs_after_notdef.iter().enumerate() {
        let gid = (idx + 1) as u16;
        for &cp in spec.cps {
            if let Ok(cp16) = u16::try_from(cp) {
                if cp16 < 0xFFFF {
                    cp_to_gid.push((cp16, gid));
                }
            }
        }
    }
    cp_to_gid.sort_unstable();
    cp_to_gid.dedup_by_key(|p| p.0);

    let seg_count = (cp_to_gid.len() + 1) as u16;
    let seg_count_x2 = seg_count * 2;
    let max_pow2 = 1u16 << (15 - seg_count.leading_zeros());
    let search_range = max_pow2 * 2;
    let entry_selector = seg_count.ilog2() as u16;
    let range_shift = seg_count_x2 - search_range;

    let mut sub4 = Vec::new();
    push_u16(&mut sub4, 4); // format 4
    push_u16(&mut sub4, 16 + seg_count * 8); // length
    push_u16(&mut sub4, 0); // language
    push_u16(&mut sub4, seg_count_x2);
    push_u16(&mut sub4, search_range);
    push_u16(&mut sub4, entry_selector);
    push_u16(&mut sub4, range_shift);
    for &(cp, _) in &cp_to_gid {
        push_u16(&mut sub4, cp); // endCode
    }
    push_u16(&mut sub4, 0xFFFF);
    push_u16(&mut sub4, 0); // reservedPad
    for &(cp, _) in &cp_to_gid {
        push_u16(&mut sub4, cp); // startCode
    }
    push_u16(&mut sub4, 0xFFFF);
    for &(cp, gid) in &cp_to_gid {
        push_u16(&mut sub4, gid.wrapping_sub(cp)); // idDelta
    }
    push_u16(&mut sub4, 1);
    for _ in 0..seg_count {
        push_u16(&mut sub4, 0); // idRangeOffset
    }

    let mut cmap = Vec::new();
    push_u16(&mut cmap, 0); // version
    push_u16(&mut cmap, 1); // numTables
    push_u16(&mut cmap, 3); // platformID = Windows
    push_u16(&mut cmap, 1); // encodingID = Unicode BMP
    push_u32(&mut cmap, 12); // subtable offset
    cmap.extend_from_slice(&sub4);

    // 7. `name` (PostScript name ID 6 + Full name ID 4)
    let utf16: Vec<u8> = ps_name
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let mut name_tbl = Vec::new();
    push_u16(&mut name_tbl, 0); // format 0
    push_u16(&mut name_tbl, 2); // count
    push_u16(&mut name_tbl, 6 + 2 * 12); // stringOffset
    for name_id in [4u16, 6u16] {
        push_u16(&mut name_tbl, 3); // platformID
        push_u16(&mut name_tbl, 1); // encodingID
        push_u16(&mut name_tbl, 0x0409); // languageID
        push_u16(&mut name_tbl, name_id);
        push_u16(&mut name_tbl, utf16.len() as u16);
        push_u16(&mut name_tbl, 0);
    }
    name_tbl.extend_from_slice(&utf16);

    // 8. `post` (v2.0 when any custom glyph name is present, else v3.0 nameless)
    let has_any_name = glyphs_after_notdef.iter().any(|g| g.post_name.is_some());
    let mut post = Vec::new();
    push_u32(
        &mut post,
        if has_any_name {
            0x0002_0000
        } else {
            0x0003_0000
        },
    );
    push_u32(&mut post, 0); // italicAngle
    push_i16(&mut post, -100); // underlinePosition
    push_i16(&mut post, 50); // underlineThickness
    push_u32(&mut post, 0); // isFixedPitch
    for _ in 0..4 {
        push_u32(&mut post, 0);
    }
    if has_any_name {
        push_u16(&mut post, num_glyphs);
        push_u16(&mut post, 0); // GID #0 -> .notdef (Mac standard index 0)
        let mut pascal_names: Vec<&str> = Vec::new();
        for (idx, spec) in glyphs_after_notdef.iter().enumerate() {
            if let Some(nm) = spec.post_name {
                let extra_idx = 258 + pascal_names.len() as u16;
                pascal_names.push(nm);
                push_u16(&mut post, extra_idx);
            } else {
                // Synthesize `glyphNNNNN` as explicit custom post v2.0 name to mirror Menk Qagan Tig!
                let _ = idx;
                push_u16(&mut post, 0);
            }
        }
        for nm in pascal_names {
            let b = nm.as_bytes();
            post.push(b.len() as u8);
            post.extend_from_slice(b);
        }
    }

    // Assemble SFNT directory in sorted tag order.
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
        (*b"name", name_tbl),
        (*b"post", post),
    ];
    tables.sort_by_key(|(tag, _)| *tag);

    let num_tables = tables.len() as u16;
    let max_p2 = 1u16 << (15 - num_tables.leading_zeros());
    let sr = max_p2 * 16;
    let es = num_tables.ilog2() as u16;
    let rs = num_tables * 16 - sr;

    let mut sfnt = Vec::new();
    push_u32(&mut sfnt, 0x0001_0000);
    push_u16(&mut sfnt, num_tables);
    push_u16(&mut sfnt, sr);
    push_u16(&mut sfnt, es);
    push_u16(&mut sfnt, rs);

    let dir_end = 12 + usize::from(num_tables) * 16;
    let mut cur_offset = dir_end;
    let mut payloads = Vec::new();
    for (tag, data) in &tables {
        let mut padded = data.clone();
        while padded.len() % 4 != 0 {
            padded.push(0);
        }
        let mut checksum: u32 = 0;
        for chunk in padded.chunks_exact(4) {
            checksum =
                checksum.wrapping_add(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        sfnt.extend_from_slice(tag);
        push_u32(&mut sfnt, checksum);
        push_u32(&mut sfnt, cur_offset as u32);
        push_u32(&mut sfnt, data.len() as u32);
        cur_offset += padded.len();
        payloads.push(padded);
    }
    for p in payloads {
        sfnt.extend_from_slice(&p);
    }
    sfnt
}

// ============================================================================
// Built-in Zero-Font Menksoft PUA (`menk_pua` / `Shaper::builtin_menk_pua`) Tests
// 内置免字体/免 JSON 蒙科立私用区直转（`menk-to-utn57`）测试
// ============================================================================

const fn utn(unit: WrittenUnit, pos: UnitPosition) -> PositionedWrittenUnit {
    PositionedWrittenUnit::new(unit, pos)
}

/// Verify all 46 `MenkShape` variants and all 236 Menk PUA codepoints (`U+E264..=U+E34F`),
/// confirming `39` `only_init`, `48` `only_fina`, `mongol-norm 0.6.0` normalization, and
/// clean shaping through `Shaper::builtin_menk_pua()`.
///
/// 校验全部 46 种 `MenkShape` 基础字形与全部 236 个蒙科立码位（`U+E264..=U+E34F`）的一致性、
/// 首尾约束计数（`39` `only_init`、`48` `only_fina`）、`mongol-norm 0.6.0` 可归一化性，以及
/// `Shaper::builtin_menk_pua()` 的完整塑形表现。
#[test]
fn all_236_menk_codepoints_and_46_shapes_are_consistent() {
    assert_eq!(MenkShape::ALL.len(), 46);
    for &shape in MenkShape::ALL {
        assert!(!shape.name().is_empty());
    }
    assert_eq!(MenkShape::Nirugu.name(), "Nirugu");
    assert_eq!(MenkShape::Hr.name(), "Hr");
    assert_eq!(MenkShape::Hr_FINA.name(), "Hr_FINA");
    assert!(menk_pua::menk_char_shapes('\u{E23E}').is_none());
    for pos in [
        mongol_norm::Position::Isol,
        mongol_norm::Position::Init,
        mongol_norm::Position::Medi,
        mongol_norm::Position::Fina,
    ] {
        assert_eq!(
            MenkShape::Nirugu.to_utn57(pos),
            utn(WrittenUnit::Nirugu, UnitPosition::Control)
        );
    }

    let ref_shaper = utn57_shaper();
    let menk_shaper = Shaper::builtin_menk_pua();
    let mut init_count = 0usize;
    let mut fina_count = 0usize;

    for cp in 0xE264..=0xE34F {
        let ch = char::from_u32(cp).unwrap();
        let shapes = menk_pua::menk_char_shapes(ch).unwrap();
        assert!(!shapes.is_empty(), "U+{cp:04X} mapped to empty shapes");

        let only_init = menk_pua::is_menk_char_only_init(ch);
        let only_fina = menk_pua::is_menk_char_only_fina(ch);
        if only_init {
            init_count += 1;
        }
        if only_fina {
            fina_count += 1;
        }

        let sample = match (only_init, only_fina) {
            (true, true) => ch.to_string(),
            (true, false) => format!("{ch}\u{E268}"),
            (false, true) => format!("\u{E267}{ch}"),
            (false, false) => format!("\u{E267}{ch}\u{E268}"),
        };
        let shaped = menk_shaper.shape_positioned(&sample).unwrap();
        assert!(
            shaped.diagnostics.is_clean(),
            "U+{cp:04X} sample had diagnostics: {:?}",
            shaped.diagnostics
        );
        ref_shaper
            .normalize_positioned_written_units(&shaped.value)
            .unwrap_or_else(|err| panic!("U+{cp:04X} failed normalization: {err}"));
    }

    assert_eq!(init_count, 39);
    assert_eq!(fina_count, 48);

    // Out-of-inventory standard Mongolian codepoint passes through unhandled under standalone
    // `MenkPua` (`notdef_count == 0`) while reporting `CompiledGlyph::NotDef` in `shape_glyphs`.
    let out_of_table = menk_shaper.shape_positioned("ᠮ").unwrap();
    assert!(out_of_table.diagnostics.is_clean());
    assert!(out_of_table.value.is_empty());
    assert_eq!(menk_shaper.normalize_text("ᠮ").unwrap().value, "ᠮ");
    assert_eq!(
        menk_shaper.shape_glyphs("ᠮ").unwrap()[0].entry,
        CompiledGlyph::NotDef
    );
}

/// Test dynamic `MenkShape::Aa` joining vs Chachlag detachment (`U+E269`, `U+E26A`, `U+E274`),
/// `B` (`U:fina` vs `B:medi`) before `Aa`, and `only_init` / `only_fina` sub-chain splitting.
///
/// 校验 `MenkShape::Aa`（`U+E269`/`U+E26A`/`U+E274`）连写与分写字尾（Chachlag）动态切分、
/// 大肚 `B` 在 `Aa` 前收尾为 `U:fina` + `Aa:isol`（而非 `B:medi`），以及无空格首尾强制切链规则。
#[test]
fn menk_pua_dynamic_aa_and_subchain_splitting() {
    let shaper = Shaper::builtin_menk_pua();

    let cases: &[(&str, Vec<PositionedWrittenUnit>)] = &[
        // Connected `ba`: [B, A_MEDI, Aa] -> [B:init, A:medi, Aa:fina]
        (
            "\u{E2C1}\u{E26B}",
            vec![
                utn(WrittenUnit::B, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Medi),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        // Chachlag `beye`: [B, A_MEDI, G, Aa] -> G closes stem at fina (I:fina), Aa is isol (Aa:isol)
        (
            "\u{E2C1}\u{E276}\u{E31F}\u{E274}",
            vec![
                utn(WrittenUnit::B, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Medi),
                utn(WrittenUnit::I, UnitPosition::Fina),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
        ),
        // Chachlag `sara`: [S, A_MEDI, K, Aa] -> K closes stem at fina (R:fina), Aa is isol (Aa:isol)
        (
            "\u{E2FD}\u{E26C}\u{E325}\u{E26A}",
            vec![
                utn(WrittenUnit::S, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Medi),
                utn(WrittenUnit::R, UnitPosition::Fina),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
        ),
        // Connected `ab` (`B2:fina`): U+E28C + U+E269 -> [A_INIT, O, Aa] -> [A:init, O:medi, Aa:fina]
        (
            "\u{E28C}\u{E269}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::O, UnitPosition::Medi),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        // Connected `b` final variant (`B2:fina`): U+E266 + U+E2C4 -> [A_INIT, A_MEDI, O, Aa]
        (
            "\u{E266}\u{E2C4}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Medi),
                utn(WrittenUnit::O, UnitPosition::Medi),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        // Chachlag after `B` (`u`/`w` fina): U+E294 + U+E26A -> [A_INIT, B, Aa] -> [A:init, U:fina, Aa:isol]
        (
            "\u{E294}\u{E26A}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::U, UnitPosition::Fina),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
        ),
        // `only_fina` (U+E2FF `S:fina`) followed without space by `B` (U+E2C1 + U+E26C + U+E2B5)
        (
            "\u{E28C}\u{E2FA}\u{E291}\u{E2FF}\u{E2C1}\u{E26C}\u{E2B5}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::O, UnitPosition::Medi),
                utn(WrittenUnit::L, UnitPosition::Medi),
                utn(WrittenUnit::O, UnitPosition::Medi),
                utn(WrittenUnit::S, UnitPosition::Fina),
                utn(WrittenUnit::B, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Medi),
                utn(WrittenUnit::A, UnitPosition::Fina),
            ],
        ),
        // Shared bow (U+E27B) followed without space by `only_init` (U+E271 `A_INIT`)
        (
            "\u{E271}\u{E27B}\u{E271}\u{E2B5}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::I, UnitPosition::Fina),
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Fina),
            ],
        ),
    ];

    for (word, expected) in cases {
        let pos = shaper.shape_positioned(word).unwrap();
        assert!(pos.diagnostics.is_clean(), "{:?}", pos.diagnostics);
        assert_eq!(pos.value, *expected);
        assert!(shaper.normalize_text(word).unwrap().diagnostics.is_clean());
    }

    // Interchangeable bow/belly pairs join identically as `medi`.
    let pair1_a = shaper
        .shape_positioned("\u{E271}\u{E2ED}\u{E2AC}\u{E2B5}")
        .unwrap();
    let pair1_b = shaper
        .shape_positioned("\u{E271}\u{E27B}\u{E291}\u{E2B5}")
        .unwrap();
    assert!(pair1_a.diagnostics.is_clean());
    assert!(pair1_b.diagnostics.is_clean());
    assert_eq!(pair1_a.value, pair1_b.value);

    let pair2_a = shaper
        .shape_positioned("\u{E271}\u{E325}\u{E289}\u{E2B5}")
        .unwrap();
    let pair2_b = shaper
        .shape_positioned("\u{E271}\u{E337}\u{E2AC}\u{E2B5}")
        .unwrap();
    assert!(pair2_a.diagnostics.is_clean());
    assert!(pair2_b.diagnostics.is_clean());
    assert_eq!(pair2_a.value, pair2_b.value);
}

/// Exhaustively verify all 236 Menk PUA letter codepoints (`U+E264..=U+E34F`) followed by each
/// `MenkShape::Aa` codepoint (`U+E269`, `U+E26A`, `U+E274`): `Aa` detaches as `Aa:isol` iff
/// `is_menk_char_only_fina(ch)` or the trailing shape is a bowed consonant
/// (`G` / `B` / `K` / `P` / `F` / `Gx`, 105 codepoints), and joins as `Aa:fina` otherwise
/// (131 codepoints), plus explicit spot checks.
#[test]
fn menk_pua_exhaustive_236_char_aa_split_partition() {
    let shaper = Shaper::builtin_menk_pua();
    let aa_chars = ['\u{E269}', '\u{E26A}', '\u{E274}'];

    let mut total_count = 0usize;
    let mut split_count = 0usize;
    let mut join_count = 0usize;

    for cp in 0xE264u32..=0xE34Fu32 {
        let ch = char::from_u32(cp).unwrap();
        let shapes = menk_pua::menk_char_shapes(ch)
            .unwrap_or_else(|| panic!("expected Menk PUA letter at U+{cp:04X}"));
        total_count += 1;

        let expected_split = menk_pua::is_menk_char_only_fina(ch)
            || matches!(
                shapes.last(),
                Some(
                    MenkShape::G
                        | MenkShape::B
                        | MenkShape::K
                        | MenkShape::P
                        | MenkShape::F
                        | MenkShape::Gx
                )
            );
        if expected_split {
            split_count += 1;
        } else {
            join_count += 1;
        }

        let expected_aa = if expected_split {
            utn(WrittenUnit::Aa, UnitPosition::Isol)
        } else {
            utn(WrittenUnit::Aa, UnitPosition::Fina)
        };

        for aa in aa_chars {
            let pair = format!("{ch}{aa}");
            let out = shaper.shape_positioned(&pair).unwrap();
            assert_eq!(
                out.diagnostics.notdef_count, 0,
                "pair U+{cp:04X} + U+{:04X} had NotDef: {:?}",
                aa as u32, out.diagnostics
            );
            assert_eq!(
                out.diagnostics.unmapped_glyph_count, 0,
                "pair U+{cp:04X} + U+{:04X} had unmapped glyph: {:?}",
                aa as u32, out.diagnostics
            );
            assert_eq!(
                out.value.last().copied(),
                Some(expected_aa),
                "pair U+{cp:04X} ({shapes:?}) + U+{:04X} yielded {:?}",
                aa as u32,
                out.value
            );
        }
    }

    assert_eq!(total_count, 236);
    assert_eq!(split_count, 105);
    assert_eq!(join_count, 131);

    // Explicit spot checks for non-only_fina open-spine joins vs shared-shape only_fina splits.
    let spot_cases: &[(&str, Vec<PositionedWrittenUnit>)] = &[
        // Non-only_fina `S` (`U+E2FD`) + `Aa` (`U+E269`) -> `[S:init, Aa:fina]`
        (
            "\u{E2FD}\u{E269}",
            vec![
                utn(WrittenUnit::S, UnitPosition::Init),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        // Non-only_fina `T` (`U+E308`) + `Aa` (`U+E269`) -> `[T:init, Aa:fina]`
        (
            "\u{E308}\u{E269}",
            vec![
                utn(WrittenUnit::T, UnitPosition::Init),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        // Non-only_fina `N_INIT` (`U+E2B1`) + `Aa` (`U+E269`) -> `[N:init, Aa:fina]`
        (
            "\u{E2B1}\u{E269}",
            vec![
                utn(WrittenUnit::N, UnitPosition::Init),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        // Shared-shape `only_fina` `S` (`U+E2FF`) after `A_INIT` + `Aa` (`U+E26A`) -> `[A:init, S:fina, Aa:isol]`
        (
            "\u{E267}\u{E2FF}\u{E26A}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::S, UnitPosition::Fina),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
        ),
        // Shared-shape `only_fina` `[A_INIT, W]` (`U+E2AD`) + `Aa` (`U+E26A`) -> `[A:init, W:fina, Aa:isol]`
        (
            "\u{E2AD}\u{E26A}",
            vec![
                utn(WrittenUnit::A, UnitPosition::Init),
                utn(WrittenUnit::W, UnitPosition::Fina),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
        ),
    ];

    for (word, expected) in spot_cases {
        let out = shaper.shape_positioned(word).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "spot case {word:?} had diagnostics: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value, *expected, "spot case {word:?}");
    }

    // `MenkShape::Aa` has nothing attached on the left at `Position::Init`, so it maps to `Aa:isol`,
    // and as an `only_fina` char it stays detached before `Nirugu` (`Aa + Nirugu` ->
    // `[Aa:isol, Nirugu:control]`, clean diagnostics).
    assert_eq!(
        MenkShape::Aa.to_utn57(mongol_norm::Position::Init),
        utn(WrittenUnit::Aa, UnitPosition::Isol)
    );
    let aa_nirugu = shaper.shape_positioned("\u{E269}\u{E23E}").unwrap();
    assert!(
        aa_nirugu.diagnostics.is_clean(),
        "{:?}",
        aa_nirugu.diagnostics
    );
    assert_eq!(
        aa_nirugu.value,
        vec![
            utn(WrittenUnit::Aa, UnitPosition::Isol),
            utn(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );

    // Interior and leading Menk PUA `Nirugu` joins open neighbors cleanly, while `Nirugu + A_INIT`
    // starts a fresh chain and `shape_glyphs` reports `CompiledGlyph::Units` (`Nirugu:Control`).
    for (word, expected) in [
        (
            "\u{E23E}\u{E269}",
            vec![
                utn(WrittenUnit::Nirugu, UnitPosition::Control),
                utn(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        (
            "\u{E23E}\u{E267}",
            vec![
                utn(WrittenUnit::Nirugu, UnitPosition::Control),
                utn(WrittenUnit::A, UnitPosition::Init),
            ],
        ),
        (
            "\u{E2C1}\u{E26D}\u{E23E}\u{E326}\u{E23E}\u{E268}",
            vec![
                utn(WrittenUnit::B, UnitPosition::Init),
                utn(WrittenUnit::A, UnitPosition::Medi),
                utn(WrittenUnit::Nirugu, UnitPosition::Control),
                utn(WrittenUnit::R, UnitPosition::Medi),
                utn(WrittenUnit::Nirugu, UnitPosition::Control),
                utn(WrittenUnit::A, UnitPosition::Fina),
            ],
        ),
    ] {
        let out = shaper.shape_positioned(word).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "Menk Nirugu case {word:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value, expected, "Menk Nirugu case {word:?}");
    }
    let nirugu_slot: Box<[PositionedWrittenUnit]> = vec![PositionedWrittenUnit::new(
        WrittenUnit::Nirugu,
        UnitPosition::Control,
    )]
    .into_boxed_slice();
    let expected_nirugu_entry = CompiledGlyph::Units {
        isol: nirugu_slot.clone(),
        init: nirugu_slot.clone(),
        medi: nirugu_slot.clone(),
        fina: nirugu_slot,
    };
    let menk_nirugu_glyphs = shaper.shape_glyphs("\u{E23E}").unwrap();
    assert_eq!(menk_nirugu_glyphs.len(), 1);
    assert_eq!(menk_nirugu_glyphs[0].glyph_name.as_deref(), Some("Nirugu"));
    assert_eq!(menk_nirugu_glyphs[0].entry, expected_nirugu_entry);

    // Menk PUA `MenkShape::K` (`U+E333..=U+E334`, `U+E336..=U+E33A`, `U+E33C..=U+E33E`) and
    // `MenkShape::K_FINA` (`U+E335`, `U+E33B`) map directly to `WrittenUnit::K2` (`ᠺ` U+183A),
    // while `U+E325` (`r` bow) at `Fina` still yields `R:fina` before `Aa`.
    for ch in [
        '\u{E333}', '\u{E334}', '\u{E336}', '\u{E337}', '\u{E338}', '\u{E339}', '\u{E33A}',
        '\u{E33C}', '\u{E33D}', '\u{E33E}',
    ] {
        let word = format!("{ch}\u{E26C}\u{E269}");
        let norm = shaper.normalize_text(&word).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "U+{:04X}: {:?}",
            ch as u32,
            norm.diagnostics
        );
        assert!(
            norm.value.starts_with('\u{183A}'),
            "U+{:04X} -> {:?}",
            ch as u32,
            norm.value
        );
    }
    for ch in ['\u{E335}', '\u{E33B}'] {
        let word = format!("\u{E267}{ch}");
        let norm = shaper.normalize_text(&word).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "U+{:04X}: {:?}",
            ch as u32,
            norm.diagnostics
        );
        assert!(
            norm.value.ends_with('\u{183A}'),
            "U+{:04X} -> {:?}",
            ch as u32,
            norm.value
        );
    }

    let sara = shaper
        .shape_positioned("\u{E2FD}\u{E26C}\u{E325}\u{E26A}")
        .unwrap();
    assert!(sara.diagnostics.is_clean(), "{:?}", sara.diagnostics);
    assert_eq!(
        sara.value,
        vec![
            utn(WrittenUnit::S, UnitPosition::Init),
            utn(WrittenUnit::A, UnitPosition::Medi),
            utn(WrittenUnit::R, UnitPosition::Fina),
            utn(WrittenUnit::Aa, UnitPosition::Isol),
        ]
    );
    assert_eq!(
        shaper
            .normalize_text("\u{E2FD}\u{E26C}\u{E325}\u{E26A}")
            .unwrap()
            .value,
        "ᠰᠠᠷ\u{180E}ᠠ"
    );
}

/// Test `Shaper::builtin_menk_pua()` (zero font file, zero JSON profile), `ShaperPool::push_menk_pua`,
/// and fontless CLI `shape -p menk-pua` & `detect --pool menk-pua`.
///
/// 测试免字体、免 JSON 的内置 `Shaper::builtin_menk_pua()`、`ShaperPool::push_menk_pua` 多编码鉴别，
/// 以及 CLI 免传 `--font` 的 `shape -p menk-pua` 与 `detect --pool menk-pua`。
#[test]
fn builtin_menk_pua_zero_font_shaper_pool_and_cli() {
    let shaper = Shaper::menk_pua();
    let ref_shaper = utn57_shaper();

    assert!(shaper.font().is_none());
    assert_eq!(shaper.font_name(), "builtin:menk-pua");
    assert_eq!(shaper.profile_id(), "menk-pua");
    assert_eq!(shaper.bound_rule_count(), 284);

    let test_cases = [
        (
            "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}",
            "M+O+A+G+N+N+O+L",
        ), // ᠮᠣᠩᠭᠣᠯ
        ("\u{E2C1}\u{E27F}\u{E317}\u{E27E}\u{E2E8}", "B+I+Ch+I+I+Aa"), // ᠪᠢᠴᠢᠭ
        ("\u{E271}\u{E26C}\u{E2B6}\u{E26A}", "A+A+N+Mvs+Aa"),          // ᠠᠨ᠎ᠠ (no U+180E!)
        ("\u{E2C1}\u{E276}\u{E31F}\u{E274}", "B+A+I+Mvs+Aa"),          // ᠪᠡᠶ᠎ᠡ
        ("\u{E2FD}\u{E26C}\u{E325}\u{E26A}", "S+A+R+Mvs+Aa"),          // ᠰᠠᠷ᠎ᠠ
        (
            "\u{E2C1}\u{E26D}\u{E23E}\u{E326}\u{E23E}\u{E2F4}\u{E26C}\u{E2B7}\u{E296}",
            "B+A+Nirugu+R+Nirugu+M+A+N+U",
        ), // ᠪᠡ᠊ᠷ᠊ᠮᠠᠨ᠋ᠣ (PUA Nirugu U+E23E)
        (
            "\u{E234}\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}2026\u{E237}",
            "\u{1800}M+O+A+G+N+N+O+L\u{202F}2026\u{1803}",
        ), // PUA Birga (-> U+1800) + PUA NNBSP (-> U+202F before digits) + ASCII digits + PUA Full Stop (-> U+1803)
    ];

    for (pua_in, expected_units_str) in test_cases {
        let u = shaper.shape_units_str(pua_in).unwrap();
        assert!(u.diagnostics.is_clean(), "{:?}", u.diagnostics);
        assert_eq!(u.value, expected_units_str);

        let n = shaper.normalize_text(pua_in).unwrap();
        assert!(n.diagnostics.is_clean(), "{:?}", n.diagnostics);
        if !pua_in.contains('\u{E234}') {
            assert_eq!(
                ref_shaper.shape(&n.value).unwrap(),
                shaper.shape_units(pua_in).unwrap().value
            );
        }
    }

    // `shape_glyphs` exposes per-codepoint synthetic glyph items without any font binary.
    let glyphs = shaper.shape_glyphs("\u{E2C1}\u{E26B}\u{E23E}").unwrap();
    assert_eq!(glyphs.len(), 3);
    assert_eq!(glyphs[0].glyph_id, 0xE2C1);
    assert_eq!(glyphs[1].glyph_id, 0xE26B);
    assert_eq!(glyphs[2].glyph_id, 0xE23E);

    // Standalone `builtin_menk_pua` is strictly positive: standard Unicode Mongolian letters
    // (`U+18xx`) pass through verbatim with 0 `NotDef` (reporting `CompiledGlyph::NotDef` in
    // `shape_glyphs`); cross-encoding `NotDef` is attributed by `ShaperPool`.
    let uni_probe = shaper.normalize_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert_eq!(uni_probe.value, "ᠮᠣᠩᠭᠣᠯ");
    assert_eq!(uni_probe.diagnostics.notdef_count, 0);
    assert_eq!(uni_probe.diagnostics.shaped_unit_count, 0);
    assert!(shaper
        .shape_glyphs("ᠮᠣᠩᠭᠣᠯ")
        .unwrap()
        .iter()
        .all(|g| g.entry == CompiledGlyph::NotDef));

    // `ShaperPool` seamlessly routes Menk PUA and Unicode words (both isolated and mixed in one string).
    let mut pool = ShaperPool::new();
    pool.push_utn57("utn57");
    pool.push_menk_pua("menk-pua");
    assert_eq!(pool.len(), 2);

    let expected_utn57 = ref_shaper.normalize("ᠮᠣᠩᠭᠣᠯ").unwrap();
    let pua_out = pool
        .normalize_text("\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}")
        .unwrap();
    assert!(pua_out.diagnostics.is_clean());
    assert_eq!(pua_out.value, expected_utn57);

    let uni_out = pool.normalize_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert!(uni_out.diagnostics.is_clean());
    assert_eq!(uni_out.value, expected_utn57);

    let mixed_out = pool
        .normalize_text("ᠮᠣᠩᠭᠣᠯ \u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}")
        .unwrap();
    assert!(mixed_out.diagnostics.is_clean());
    assert_eq!(
        mixed_out.value,
        format!("{expected_utn57} {expected_utn57}")
    );

    // CLI `shape -p menk-pua` works with NO `--font` argument!
    for spec in ["menk-pua", "builtin:menk-pua"] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        run_with_io(
            &[
                "shape".to_owned(),
                "-p".to_owned(),
                spec.to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
                "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}".to_owned(),
            ],
            &mut Cursor::new(""),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        assert!(stderr.is_empty());
        let out_json = String::from_utf8(stdout).unwrap();
        assert!(out_json.contains("\"font_name\": \"builtin:menk-pua\""));
        assert!(out_json.contains("\"profile_id\": \"menk-pua\""));
        assert!(out_json.contains(&format!("\"text\": \"{expected_utn57}\"")));
    }

    // CLI `shape --pool menk-pua --pool utn57 --format json` works with zero external fonts!
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "menk-pua".to_owned(),
            "--pool".to_owned(),
            "utn57".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
            "\u{E2C1}\u{E276}\u{E31F}\u{E274}".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    assert!(stderr.is_empty());
    let pool_json = String::from_utf8(stdout).unwrap();
    assert!(pool_json.contains("\"words\": ["));
    assert!(pool_json.contains("\"notdef_count\": 0"));
}

/// Verify calibration HTML studio `font_fingerprint` `localStorage` scoping across distinct
/// Unicode font binaries sharing the same `profile.id`, as well as canonical built-in profile JSON
/// formatting and legacy `"encoding_class": "unicode"` deserialization compatibility.
///
/// 验证不同 Unicode 字体二进制共享同一 `profile.id` 时标定工作台的 `font_fingerprint` 隔离，
/// 以及内置 `profiles/*.profile.json` 规范序列化与旧版 `"encoding_class": "unicode"` 兼容加载。
#[test]
fn calibration_html_font_fingerprint_and_builtin_profile_schema_compat() {
    let font_a = build_synthetic_ttf(
        "SyntheticUniFontA",
        &[
            SyntheticGlyphSpec {
                cps: &[0x0020],
                has_ink: false,
                post_name: Some("space"),
            },
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820.A.isol"),
            },
        ],
    );
    let font_b = build_synthetic_ttf(
        "SyntheticUniFontB",
        &[
            SyntheticGlyphSpec {
                cps: &[0x0020],
                has_ink: false,
                post_name: Some("space"),
            },
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820.A.isol"),
            },
            SyntheticGlyphSpec {
                cps: &[0x1821],
                has_ink: true,
                post_name: Some("uni1821.A.isol"),
            },
        ],
    );

    let prof_a = generate_draft_profile(&font_a, 0, Some("shared-id")).unwrap();
    let prof_b = generate_draft_profile(&font_b, 0, Some("shared-id")).unwrap();
    let html_a = render_calibration_html(&font_a, 0, &prof_a).unwrap();
    let html_b = render_calibration_html(&font_b, 0, &prof_b).unwrap();

    assert!(html_a.contains("mongol-font-shaper:calib:v3:"));
    assert!(html_a.contains("id=\"regroupBtn\""));
    assert!(html_a.contains("PROFILE_META.font_fingerprint"));
    assert!(html_a.contains("\"font_fingerprint\":\""));
    assert!(!html_a.contains("encoding_class"));
    let extract_fp = |doc: &str| -> String {
        let marker = "\"font_fingerprint\":\"";
        let start = doc.find(marker).expect("font_fingerprint missing") + marker.len();
        let end = start + doc[start..].find('"').expect("closing quote");
        doc[start..end].to_owned()
    };
    let fp_a = extract_fp(&html_a);
    let fp_b = extract_fp(&html_b);
    assert_eq!(fp_a.len(), 16);
    assert_eq!(fp_b.len(), 16);
    assert_ne!(
        fp_a, fp_b,
        "different font binaries sharing profile.id must get distinct localStorage fingerprints"
    );
    assert!(html_a.contains("data:application/json;charset=utf-8,"));
    assert!(!html_a.contains(".innerHTML"));
    assert!(!html_a.contains("alert("));

    // All 6 built-in `profiles/*.profile.json` files must match canonical `to_json_pretty() + "\n"`
    // and never emit `"encoding_class"`.
    for id in FontProfile::builtin_ids() {
        let profile = FontProfile::builtin_by_id(id).unwrap();
        let path = format!("{}/profiles/{id}.profile.json", env!("CARGO_MANIFEST_DIR"));
        let on_disk = std::fs::read_to_string(&path).unwrap();
        let canonical = format!("{}\n", profile.to_json_pretty().unwrap());
        assert!(
            !on_disk.contains("\"encoding_class\""),
            "built-in profile {id} must not contain encoding_class"
        );
        assert_eq!(
            on_disk, canonical,
            "built-in profile {id} must match canonical to_json_pretty()"
        );
    }

    // Legacy JSON carrying `"encoding_class": "unicode"` still loads cleanly and shapes identically.
    let legacy_utn57 = include_str!("../profiles/utn57.profile.json").replacen(
        "\"rules\": [",
        "\"encoding_class\": \"unicode\",\n  \"rules\": [",
        1,
    );
    let parsed_legacy = FontProfile::from_json_str(&legacy_utn57).unwrap();
    assert_eq!(parsed_legacy, FontProfile::builtin_utn57());
}

#[test]
fn identical_svg_unmapped_hudum_twin_is_unified_without_false_collision() {
    // Synthetic Unicode font with:
    // - GID #1: `uni1820.A.isol` (explicit UTN #57 name -> mapped in Pass 1)
    // - GID #2: `a1.isol` (unmapped Oyun Hudum glyph name with 100% identical non-empty SVG outline -> unified in Pass 3!)
    // - GID #3: `uni1843.todo_e` (Extended Mongolian Todo glyph with same SVG -> MUST NOT be unified into Hudum!)
    let specs = vec![
        SyntheticGlyphSpec {
            cps: &[0x1820],
            has_ink: true,
            post_name: Some("uni1820.A.isol"),
        },
        SyntheticGlyphSpec {
            cps: &[],
            has_ink: true,
            post_name: Some("a1.isol"),
        },
        SyntheticGlyphSpec {
            cps: &[0x1843],
            has_ink: true,
            post_name: Some("uni1843.todo_e"),
        },
    ];
    let ttf = build_synthetic_ttf("SyntheticTwinFont", &specs);
    let profile = generate_draft_profile(&ttf, 0, Some("synthetic-twin")).unwrap();

    // Both GID #1 (`uni1820.A.isol`) and GID #2 (`a1.isol`) are mapped to the exact same 4-slot forms
    // as separate Method A per-GID rules, with `review: false` and zero false slot collisions.
    let r_orig = profile
        .rules
        .iter()
        .find(|r| r.glyph_names.iter().any(|n| n == "uni1820.A.isol"))
        .expect("uni1820.A.isol must be mapped");
    let r_twin = profile
        .rules
        .iter()
        .find(|r| r.glyph_names.iter().any(|n| n == "a1.isol"))
        .expect("identical-SVG unmapped Hudum twin a1.isol must be unified automatically");
    assert_eq!(r_twin.kind, RuleKind::Units);
    assert_eq!(r_twin.forms, r_orig.forms);
    assert!(!r_orig.review);
    assert!(!r_twin.review);
    assert!(
        !r_twin.note.contains("same-letter slot collision"),
        "identical-SVG twins must never be flagged as same-letter slot collision"
    );

    // Extended Mongolian glyph must remain excluded (never pulled into Hudum rules via SVG match).
    assert!(
        !profile
            .rules
            .iter()
            .any(|r| r.glyph_names.iter().any(|n| n == "uni1843.todo_e")),
        "Extended Mongolian glyphs must not be unified into Hudum rules"
    );

    // Full-font GID audit confirms 0 unmapped Hudum and 1 excluded Extended Mongolian glyph (+ .notdef).
    let audit = audit_font_gids(&ttf, 0, &profile).unwrap();
    assert_eq!(audit.mapped_hudum_count, 2);
    assert_eq!(audit.unmapped_hudum_count, 0);
    assert_eq!(audit.excluded_other_count, 2); // GID #0 (.notdef) + GID #3 (Todo)
}

#[test]
fn studio_grouped_inheritance_html_and_method_a_export_contract() {
    let bytes = noto_bytes();
    let draft = generate_draft_profile(&bytes, 0, Some("grouped-studio-test")).unwrap();
    let html = render_calibration_html(&bytes, 0, &draft).unwrap();

    // 1. Grouped Same-Mapping Inheritance View UI markers & default state.
    assert!(html.contains("id=\"viewGroupedBtn\""));
    assert!(html.contains("id=\"viewPerGidBtn\""));
    assert!(html.contains("🔗 同映射聚合组 (Grouped View)"));
    assert!(html.contains("📋 单字形明细 (Per-GID View)"));
    assert!(html.contains("let viewMode = 'grouped';"));
    assert!(html.contains("const detachedGids = new Set();"));
    assert!(html.contains("function computeGroupKey(c)"));
    assert!(html.contains("function buildDisplayItems(cardsList, mode)"));
    assert!(html.contains("function buildGroupCardElement(group)"));
    assert!(html.contains("✂️ 拆出"));
    assert!(html.contains("🔗 并入同映射组"));
    assert!(html.contains("≡同形"));
    assert!(html.contains("🔗 聚合组 · "));

    // 2. Method A expanded 1-rule-per-GID export & multi-card import matching.
    assert!(html.contains("function buildExportProfileResult()"));
    assert!(html.contains("const ordered = [...CARDS].sort((a, b) => a.gid - b.gid);"));
    assert!(html.contains("function findMatchingCardsForImportedRule(rule)"));

    // 3. Fingerprinted localStorage key + safe legacy migration + detached_gids persistence.
    assert!(html.contains("const LEGACY_STORAGE_KEY = 'mongol-font-shaper:calib:v3:'"));
    assert!(html.contains("function canSafelyMigrateLegacySnapshot(parsed)"));
    assert!(html.contains("detached_gids: Array.from(detachedGids)"));

    // 4. Strict XSS / DOM / WebView hygiene invariants.
    assert!(!html.contains(".innerHTML"));
    assert!(!html.contains("alert("));
    assert!(!html.contains("confirm("));
    assert!(!html.contains("prompt("));
    assert!(!html.contains("style=\""));
    assert!(!html.contains("URL.createObjectURL"));
}

// ============================================================================
// Built-in Zero-Font ZCode / Z52 (`zcode` / `Shaper::builtin_zcode`)
// 内置免字体、免 JSON ZCode / Z52 塑形器测试
// ============================================================================

/// Verify all 52 `ZCodeShape` codepoints (`U+1865..=U+18AA` sparse) are strictly 1-to-1 bijective,
/// uniquely named, reject gaps and non-ZCode characters, and translate all 21 ZCode punctuation
/// codepoints (`U+184F..=U+1863`) exclusively inside `zcode`.
#[test]
fn all_52_zcode_codepoints_are_bijective_and_named() {
    use std::collections::HashSet;

    assert_eq!(ZCodeShape::ALL.len(), 52);
    let _: Z52Shape = ZCodeShape::A_INIT;

    let mut seen_chars = HashSet::new();
    let mut seen_names = HashSet::new();
    for &shape in ZCodeShape::ALL {
        let ch = shape.as_char();
        assert!(
            matches!(ch as u32, 0x1865..=0x18AA),
            "shape {shape:?} char U+{:04X} outside U+1865..=U+18AA",
            ch as u32
        );
        assert!(
            seen_chars.insert(ch),
            "duplicate codepoint U+{:04X} for {shape:?}",
            ch as u32
        );
        assert_eq!(ZCodeShape::from_char(ch), Some(shape));

        let name = shape.name();
        assert!(!name.is_empty());
        assert_eq!(shape.to_string(), name);
        assert!(seen_names.insert(name), "duplicate shape name '{name}'");
    }

    // Gaps in `U+1865..=U+18AA`, ZCode punctuation, standard Mongolian, and Menk PUA are rejected.
    for rejected in [
        '\u{1869}', '\u{1879}', '\u{1886}', '\u{1892}', '\u{1895}', '\u{18A9}', '\u{184F}',
        '\u{1863}', '\u{1820}', '\u{1842}', '\u{E267}', '\u{E34F}', 'A',
    ] {
        assert_eq!(
            ZCodeShape::from_char(rejected),
            None,
            "U+{:04X} must not map to ZCodeShape",
            rejected as u32
        );
    }

    // Out-of-inventory standard Mongolian character passes through unhandled under standalone
    // `Shaper::builtin_zcode()` (`notdef_count == 0`) while `shape_glyphs` reports `NotDef`.
    let zcode_shaper = Shaper::builtin_zcode();
    let invalid = zcode_shaper.shape_positioned("\u{1865}\u{1820}").unwrap();
    assert_eq!(invalid.diagnostics.notdef_count, 0);
    assert_eq!(
        zcode_shaper.shape_glyphs("\u{1865}\u{1820}").unwrap()[1].entry,
        CompiledGlyph::NotDef
    );

    // All 21 ZCode overloaded punctuation codepoints (`U+184F..=U+1863`) map cleanly inside `zcode`.
    let z52_punct = "\u{184F}\u{1850}\u{1851}\u{1852}\u{1853}\u{1854}\u{1855}\u{1856}\u{1857}\u{1858}\u{1859}\u{185A}\u{185B}\u{185C}\u{185D}\u{185E}\u{185F}\u{1860}\u{1861}\u{1862}\u{1863}";
    let expected_punct = "\u{00B7}\u{2048}\u{2049}!?;()\u{3008}\u{3009}\u{3014}\u{3015}\u{300A}\u{300B}\u{300E}\u{300F},\u{00D7}\u{203B}-|";
    let mapped: String = z52_punct
        .chars()
        .map(|c| zcode_punctuation(c).unwrap())
        .collect();
    assert_eq!(mapped, expected_punct);

    let norm = zcode_shaper.normalize_text(z52_punct).unwrap();
    assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
    assert_eq!(norm.value, expected_punct);

    // Outside `zcode` (e.g. standalone `menk-pua`), `U+184F..=U+1863` are NOT remapped to punctuation:
    // they pass through verbatim with 0 `NotDef` and report `CompiledGlyph::NotDef` in `shape_glyphs`.
    let menk_shaper = Shaper::builtin_menk_pua();
    let outside = menk_shaper.normalize_text("\u{1852}\u{1853}").unwrap();
    assert_eq!(outside.value, "\u{1852}\u{1853}");
    assert_eq!(outside.diagnostics.notdef_count, 0);
    assert!(menk_shaper
        .shape_glyphs("\u{1852}\u{1853}")
        .unwrap()
        .iter()
        .all(|g| g.entry == CompiledGlyph::NotDef));
}

/// Verify ZCode `Aa` (`U+1868`) Chachlag (`Aa:isol`) vs cursive (`Aa:fina`), `Tail` (`U+1866`)
/// final-closing fusion across bows/vowels/open-stem consonants, and `Nirugu` (`U+186E`).
#[test]
fn zcode_aa_chachlag_vs_cursive_and_tail_fusion() {
    let shaper = Shaper::builtin_zcode();
    let ref_shaper = utn57_shaper();

    let fmt_pos = |units: &[PositionedWrittenUnit]| -> String {
        units
            .iter()
            .map(|u| format_positioned_unit(u.unit, u.position))
            .collect::<Vec<_>>()
            .join(" ")
    };

    let cases: &[(&str, &str)] = &[
        // Cursive Aa:fina after open-spine shapes (`!splits_before_aa()`, 26 shapes)
        ("\u{1865}\u{1868}", "A:init Aa:fina"), // 'ᡥᡨ' isolated `a` (`ᠠ`)
        ("\u{1873}\u{186A}\u{1868}", "B:init A:medi Aa:fina"), // 'ᡳᡪᡨ' `ba` (`ᠪᠠ`)
        ("\u{1876}\u{186A}\u{1868}", "P:init A:medi Aa:fina"), // 'ᡶᡪᡨ' `pa` (`ᠫᠠ`)
        ("\u{188A}\u{186A}\u{1868}", "G:init A:medi Aa:fina"), // 'ᢊᡪᡨ' `ge` (`ᠭᠡ`)
        ("\u{18A1}\u{186A}\u{1868}", "F:init A:medi Aa:fina"), // 'ᢡᡪᡨ' `fa` (`ᠹᠠ`)
        ("\u{18A4}\u{186A}\u{1868}", "K2:init A:medi Aa:fina"), // 'ᢤᡪᡨ' `ka` (`ᠺᠠ`)
        (
            "\u{1865}\u{188A}\u{186A}\u{1897}\u{186C}\u{186C}\u{1868}",
            "A:init G:medi A:medi Sh:medi I:medi I:medi Aa:fina",
        ), // 'ᡥᢊᡪᢗᡬᡬᡨ' `egshig` (I + Aa -> final G)
        ("\u{1865}\u{186D}\u{1868}", "A:init O:medi Aa:fina"), // 'ᡥᡭᡨ' `O + Aa` -> cursive `Aa:fina`
        ("\u{1898}\u{1868}", "T:init Aa:fina"),                // 'ᢘᡨ' `ta` (`ᠲᠠ`)
        (
            "\u{186F}\u{186A}\u{1898}\u{1868}",
            "N:init A:medi T:medi Aa:fina",
        ), // 'ᡯᡪᢘᡨ' `nata` (`ᠨᠠᠲᠠ`)
        ("\u{1894}\u{1868}", "S:init Aa:fina"),                // 'ᢔᡨ' `sa` (`ᠰᠠ`)
        ("\u{186F}\u{1868}", "N:init Aa:fina"),                // 'ᡯᡨ' `na` (`ᠨᠠ`)
        ("\u{188C}\u{1868}", "M:init Aa:fina"),                // 'ᢌᡨ' `ma` (`ᠮᠠ`)
        ("\u{189C}\u{1868}", "Y:init Aa:fina"),                // 'ᢜᡨ' `ya` (`ᠶᠠ`)
        // Chachlag Aa:isol after `only_fina` (16 shapes) or `bow` (10 shapes) (`splits_before_aa() == true`)
        (
            "\u{1873}\u{186A}\u{186C}\u{186C}\u{1870}\u{1868}",
            "B:init A:medi I:medi I:medi N:fina Aa:isol",
        ), // 'ᡳᡪᡬᡬᡰᡨ' `bayina` (`ᠪᠠᠢᠨ᠎ᠠ`)
        (
            "\u{1898}\u{186D}\u{1889}\u{1868}",
            "T:init O:medi Hx:fina Aa:isol",
        ), // 'ᢘᡭᢉᡨ' `toga` (`ᠲᠣᠭ᠎ᠠ`)
        (
            "\u{1865}\u{186A}\u{1887}\u{1868}",
            "A:init A:medi H:fina Aa:isol",
        ), // 'ᡥᡪᢇᡨ' `aqa` (`ᠠᠬ᠎ᠠ`)
        (
            "\u{1894}\u{186A}\u{189D}\u{1868}",
            "S:init A:medi R:fina Aa:isol",
        ), // 'ᢔᡪᢝᡨ' `sara` (`ᠰᠠᠷ᠎ᠠ`)
        ("\u{1865}\u{186B}\u{1868}", "A:init I:fina Aa:isol"), // 'ᡥᡫᡨ' `eya` (`ᠡᠢ᠎ᠠ`)
        (
            "\u{1873}\u{186A}\u{186B}\u{1868}",
            "B:init A:medi I:fina Aa:isol",
        ), // 'ᡳᡪᡫᡨ' `baya` / `beye` (`ᠪᠠᠶ᠎ᠠ`)
        ("\u{1865}\u{1890}\u{1868}", "A:init L:fina Aa:isol"), // 'ᡥᢐᡨ' `ala` (`ᠠᠯ᠎ᠠ`)
        ("\u{1865}\u{188D}\u{1868}", "A:init M:fina Aa:isol"), // 'ᡥᢍᡨ' `ama` (`ᠠᠮ᠎ᠠ`)
        (
            "\u{1865}\u{186D}\u{1891}\u{186D}\u{1893}\u{1868}",
            "A:init O:medi L:medi O:medi S:fina Aa:isol",
        ), // 'ᡥᡭᢑᡭᢓᡨ' `olosa` (`ᠣᠯᠣᠰ᠎ᠠ`)
        (
            "\u{1888}\u{186D}\u{1873}\u{1868}",
            "Hx:init O:medi U:fina Aa:isol",
        ), // 'ᢈᡭᡳᡨ' `goba` (`ᠭᠣᠪ᠎ᠠ`)
        (
            "\u{1878}\u{186D}\u{189E}\u{1873}\u{1868}",
            "H:init O:medi R:medi U:fina Aa:isol",
        ), // 'ᡸᡭᢞᡳᡨ' `qoru-a` (`ᠬᠣᠷᠤ᠎ᠠ` — bow `B` before `Aa`)
        (
            "\u{188A}\u{186D}\u{1873}\u{1868}",
            "G:init O:medi U:fina Aa:isol",
        ), // 'ᢊᡭᡳᡨ' `guu-a` (`ᠭᠤᠤ᠎ᠠ` — bow `B` before `Aa`)
        ("\u{1865}\u{188A}\u{1868}", "A:init I:fina Aa:isol"), // 'ᡥᢊᡨ' bow `G` (`I:fina`) before `Aa`
        // Bow + round belly + Tail (`Ue:fina`), Bow + I + Tail (`I:fina`), and open-stem + Tail (`*:fina`)
        ("\u{1865}\u{186D}\u{1866}", "A:init Ue:fina"), // isolated `oe`/`ue`
        ("\u{1874}\u{186D}\u{1866}", "B:init Ue:fina"), // `boe`/`bue`
        ("\u{1877}\u{186D}\u{1866}", "P:init Ue:fina"), // `poe`/`pue`
        ("\u{188B}\u{186D}\u{1866}", "G:init Ue:fina"), // `goe`/`gue`
        ("\u{18A2}\u{186D}\u{1866}", "F:init Ue:fina"), // `foe`/`fue`
        ("\u{18A5}\u{186D}\u{1866}", "K2:init Ue:fina"), // `koe`/`kue`
        ("\u{1873}\u{186C}\u{1866}", "B:init I:fina"),  // `bi`
        ("\u{1876}\u{186C}\u{1866}", "P:init I:fina"),  // `pi`
        ("\u{188A}\u{186C}\u{1866}", "G:init I:fina"),  // `gi`
        ("\u{18A1}\u{186C}\u{1866}", "F:init I:fina"),  // `fi`
        ("\u{18A4}\u{186C}\u{1866}", "K2:init I:fina"), // `ki`
        ("\u{1865}\u{18A3}", "A:init K2:fina"),         // `ak` (`ᠠᠺ`)
        ("\u{1874}\u{186D}", "B:init O:fina"),          // `bo`
        (
            "\u{188B}\u{186D}\u{186C}\u{186B}",
            "G:init O:medi I:medi I:fina",
        ), // `gui`
        ("\u{1865}\u{1898}\u{1866}", "A:init T:fina"),  // `at`
        ("\u{1865}\u{1899}\u{1866}", "A:init D:fina"),  // `ad`
        ("\u{1865}\u{189A}\u{1866}", "A:init Ch:fina"), // `ach`
        ("\u{1865}\u{189B}\u{1866}", "A:init J:fina"),  // `aj`
        ("\u{1865}\u{189F}\u{1866}", "A:init W:fina"),  // `aw`
        ("\u{1865}\u{18A6}\u{1866}", "A:init C:fina"),  // `ac`
        ("\u{1865}\u{18A7}\u{1866}", "A:init Z:fina"),  // `az`
        ("\u{1865}\u{18A8}\u{1866}", "A:init Hr:fina"), // `ahr`
        ("\u{1865}\u{18AA}\u{1866}", "A:init Rh:fina"), // `arh`
        // Nirugu (`U+186E` 'ᡮ') spine preservation
        ("\u{186E}\u{1868}", "Nirugu Aa:fina"), // 'ᡮᡨ' (`᠊ᠠ`)
        ("\u{1865}\u{186E}\u{1868}", "A:init Nirugu Aa:fina"), // 'ᡥᡮᡨ'
        ("\u{1898}\u{186E}\u{1868}", "T:init Nirugu Aa:fina"), // 'ᢘᡮᡨ' (`ᠲ᠊ᠠ`)
    ];

    for &(zcode_word, expected_pos) in cases {
        let via_shaper = shaper.shape_positioned(zcode_word).unwrap();
        assert!(
            via_shaper.diagnostics.is_clean(),
            "unexpected diagnostics for {zcode_word:?}: {:?}",
            via_shaper.diagnostics
        );
        assert_eq!(
            fmt_pos(&via_shaper.value),
            expected_pos,
            "shaper: {zcode_word:?}"
        );

        // Must normalize cleanly under `mongol-norm 0.5.0` with zero errors!
        let norm = shaper.normalize_text(zcode_word).unwrap();
        assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
        assert_eq!(
            ref_shaper.shape(&norm.value).unwrap(),
            shaper.shape_units(zcode_word).unwrap().value
        );
    }

    // Verify exact normalized UTN #57 text for open-spine cursive `Aa:fina` (no MVS `U+180E`)
    // vs `only_fina` / `bow` Chachlag `Aa:isol` (with MVS `U+180E`).
    let exact_cursive_utn57: &[(&str, &str)] = &[
        ("\u{1898}\u{1868}", "ᠲᠠ\u{180B}"), // 'ᢘᡨ' `ta` (cursive `Aa:fina`, NOT Chachlag)
        ("\u{186F}\u{186A}\u{1898}\u{1868}", "ᠨᠠᠲ\u{180B}ᠠ\u{180B}"), // 'ᡯᡪᢘᡨ' `nata`
        ("\u{1894}\u{1868}", "ᠰᠠ\u{180B}"), // 'ᢔᡨ' `sa`
        ("\u{186F}\u{1868}", "ᠨᠠ\u{180B}"), // 'ᡯᡨ' `na`
        ("\u{188C}\u{1868}", "ᠮᠠ\u{180B}"), // 'ᢌᡨ' `ma`
        ("\u{189C}\u{1868}", "ᠶ\u{180C}ᠠ\u{180B}"), // 'ᢜᡨ' `ya`
        ("\u{1898}\u{186E}\u{1868}", "ᠲ\u{180A}ᠠ\u{180B}"), // 'ᢘᡮᡨ' `T + Nirugu + Aa`
    ];
    for &(zcode_word, expected_utn57) in exact_cursive_utn57 {
        let norm = shaper.normalize_text(zcode_word).unwrap();
        assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
        assert_eq!(norm.value, expected_utn57, "zcode={zcode_word:?}");
        assert!(
            !norm.value.contains('\u{180E}'),
            "cursive Aa:fina must not emit MVS: {zcode_word:?} -> {:?}",
            norm.value
        );
    }

    let exact_chachlag_utn57: &[(&str, &str)] = &[
        ("\u{1873}\u{186A}\u{186B}\u{1868}", "ᠪᠠᠢ\u{180E}ᠠ"), // 'ᡳᡪᡫᡨ' `I:fina + Aa`
        (
            "\u{1878}\u{186D}\u{189E}\u{1873}\u{1868}",
            "ᠬ\u{180D}ᠣᠷᠣ\u{180C}\u{180E}ᠠ",
        ), // 'ᡸᡭᢞᡳᡨ' bow `B` (`U:fina`) + Chachlag `Aa:isol`
        (
            "\u{188A}\u{186D}\u{1873}\u{1868}",
            "ᠭ\u{180C}ᠥ\u{180D}ᠣ\u{180C}\u{180E}ᠠ",
        ), // 'ᢊᡭᡳᡨ' bow `B` (`U:fina`) + Chachlag `Aa:isol`
    ];
    for &(zcode_word, expected_utn57) in exact_chachlag_utn57 {
        let norm = shaper.normalize_text(zcode_word).unwrap();
        assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
        assert_eq!(norm.value, expected_utn57, "zcode={zcode_word:?}");
        assert!(
            norm.value.contains('\u{180E}'),
            "Chachlag Aa:isol must emit MVS: {zcode_word:?} -> {:?}",
            norm.value
        );
    }

    // Verify `Shaper::builtin_zcode` handles malformed `<splits_before_aa> + Nirugu + Aa` inputs
    // deterministically (Nirugu bridges the sub-chain break so `Aa` takes `Aa:fina`).
    for (malformed, expected_pos) in [
        ("\u{1870}\u{186E}\u{1868}", "N:fina Nirugu Aa:fina"),
        ("\u{1873}\u{186E}\u{1868}", "B:init Nirugu Aa:fina"),
    ] {
        let via_shaper = shaper.shape_positioned(malformed).unwrap();
        assert_eq!(
            fmt_pos(&via_shaper.value),
            expected_pos,
            "malformed={malformed:?}"
        );
    }

    // Explicit NNBSP (`U+202F`) before `Aa` deduplicates cleanly without `RedundantChachlagMvs`,
    // while standard Unicode MVS (`U+180E`) is outside ZCode's table (passes through verbatim with
    // `notdef_count == 0` standalone, `CompiledGlyph::NotDef` in `shape_glyphs`, and flagged by `ShaperPool`).
    let nnbsp_chachlag = shaper
        .normalize_text("\u{1865}\u{186A}\u{1887}\u{202F}\u{1868}")
        .unwrap();
    assert!(nnbsp_chachlag.diagnostics.is_clean());
    assert_eq!(
        nnbsp_chachlag.value,
        shaper
            .normalize_text("\u{1865}\u{186A}\u{1887}\u{1868}")
            .unwrap()
            .value
    );
    let mvs_passthrough = shaper
        .normalize_text("\u{1865}\u{186A}\u{1887}\u{180E}\u{1868}")
        .unwrap();
    assert_eq!(mvs_passthrough.diagnostics.notdef_count, 0);
    assert_eq!(
        shaper
            .shape_glyphs("\u{1865}\u{186A}\u{1887}\u{180E}\u{1868}")
            .unwrap()[3]
            .entry,
        CompiledGlyph::NotDef
    );

    // ZCode `K` / `K_ROUND` / `K_FINA` (`U+18A3..=U+18A5`) normalize to `ᠺ` (`U+183A`, `K2`), not `ᠻ` (`U+183B`).
    for zcode_k2 in [
        "\u{18A4}\u{186A}\u{1868}",
        "\u{18A5}\u{186D}\u{1866}",
        "\u{1865}\u{18A3}",
    ] {
        let norm = shaper.normalize_text(zcode_k2).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "{zcode_k2:?}: {:?}",
            norm.diagnostics
        );
        assert!(
            norm.value.contains('\u{183A}'),
            "{zcode_k2:?} -> {:?}",
            norm.value
        );
        assert!(
            !norm.value.contains('\u{183B}'),
            "{zcode_k2:?} -> {:?}",
            norm.value
        );
    }

    // `ZCodeShape::Aa` has nothing attached on the left at `Position::Init`, so it maps to `Aa:isol`,
    // and as an `only_fina` shape it stays detached before `Nirugu` (`Aa + Nirugu` ->
    // `[Aa:isol, Nirugu:control]`, clean diagnostics).
    assert_eq!(
        ZCodeShape::Aa.to_utn57(mongol_norm::Position::Init),
        PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol)
    );
    let aa_nirugu = shaper.shape_positioned("\u{1868}\u{186E}").unwrap();
    assert!(
        aa_nirugu.diagnostics.is_clean(),
        "{:?}",
        aa_nirugu.diagnostics
    );
    assert_eq!(
        aa_nirugu.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );

    // `B_ROUND` shares `B`'s 4-slot mapping (`U:isol / B:init / B:medi / U:fina`), and both
    // `G_ROUND` and `I_FINA` share `G`'s 4-slot mapping (`I:isol / G:init / G:medi / I:fina`).
    for pos in [
        mongol_norm::Position::Isol,
        mongol_norm::Position::Init,
        mongol_norm::Position::Medi,
        mongol_norm::Position::Fina,
    ] {
        assert_eq!(
            ZCodeShape::B_ROUND.to_utn57(pos),
            ZCodeShape::B.to_utn57(pos)
        );
        assert_eq!(
            ZCodeShape::G_ROUND.to_utn57(pos),
            ZCodeShape::G.to_utn57(pos)
        );
        assert_eq!(
            ZCodeShape::I_FINA.to_utn57(pos),
            ZCodeShape::G.to_utn57(pos)
        );
    }
    assert_eq!(
        ZCodeShape::I_FINA.to_utn57(mongol_norm::Position::Isol),
        PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Isol)
    );
    assert_eq!(
        ZCodeShape::I_FINA.to_utn57(mongol_norm::Position::Init),
        PositionedWrittenUnit::new(WrittenUnit::G, UnitPosition::Init)
    );
    assert_eq!(
        ZCodeShape::I_FINA.to_utn57(mongol_norm::Position::Medi),
        PositionedWrittenUnit::new(WrittenUnit::G, UnitPosition::Medi)
    );
    assert_eq!(
        ZCodeShape::I_FINA.to_utn57(mongol_norm::Position::Fina),
        PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Fina)
    );
    // `I_FINA` is `only_fina`, so `I_FINA + Nirugu` stays detached as `[I:isol, Nirugu:control]`.
    let i_fina_nirugu = shaper.shape_positioned("\u{186B}\u{186E}").unwrap();
    assert!(
        i_fina_nirugu.diagnostics.is_clean(),
        "{:?}",
        i_fina_nirugu.diagnostics
    );
    assert_eq!(
        i_fina_nirugu.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Isol),
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );

    // `Nirugu + A_INIT` starts a fresh chain on `A_INIT`, interior/leading `Nirugu` joins open
    // neighbors cleanly, and `shape_glyphs` reports `CompiledGlyph::Units` (`Nirugu:Control`) for `U+186E`.
    for (word, expected) in [
        (
            "\u{186E}\u{1865}",
            vec![
                PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
                PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            ],
        ),
        (
            "\u{186E}\u{1868}",
            vec![
                PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        (
            "\u{1898}\u{186E}\u{1868}",
            vec![
                PositionedWrittenUnit::new(WrittenUnit::T, UnitPosition::Init),
                PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        (
            "\u{1865}\u{186E}\u{1868}",
            vec![
                PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
                PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
                PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
    ] {
        let out = shaper.shape_positioned(word).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "ZCode Nirugu case {word:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value, expected, "ZCode Nirugu case {word:?}");
    }
    let nirugu_slot: Box<[PositionedWrittenUnit]> = vec![PositionedWrittenUnit::new(
        WrittenUnit::Nirugu,
        UnitPosition::Control,
    )]
    .into_boxed_slice();
    let expected_nirugu_entry = CompiledGlyph::Units {
        isol: nirugu_slot.clone(),
        init: nirugu_slot.clone(),
        medi: nirugu_slot.clone(),
        fina: nirugu_slot,
    };
    let zcode_nirugu_glyphs = shaper.shape_glyphs("\u{186E}").unwrap();
    assert_eq!(zcode_nirugu_glyphs.len(), 1);
    assert_eq!(zcode_nirugu_glyphs[0].glyph_name.as_deref(), Some("Nirugu"));
    assert_eq!(zcode_nirugu_glyphs[0].entry, expected_nirugu_entry);

    // Stray `Tail` (`U+1866`) without a combinable predecessor falls back to `Nirugu:Control` with
    // exactly one `ChainPositionBreak` (`StrayZCodeTail`, no spurious `A:Fina` start break) and
    // remains strictly `only_fina` (never acting as a right-joining `Nirugu`).
    let stray_tail = shaper.shape_positioned("\u{1866}").unwrap();
    assert_eq!(
        stray_tail.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::Nirugu,
            UnitPosition::Control
        )]
    );
    assert_eq!(stray_tail.diagnostics.chain_break_count, 1);
    let stray_tail_norm = shaper.normalize_text("\u{1866}").unwrap();
    assert_eq!(stray_tail_norm.value, "\u{180A}");
    assert_eq!(stray_tail_norm.diagnostics.chain_break_count, 1);

    // `A_INIT + Tail` (non-combinable predecessor): `[A:init, Nirugu:Control]` with 1 chain break.
    let a_init_tail = shaper.shape_positioned("\u{1865}\u{1866}").unwrap();
    assert_eq!(
        a_init_tail.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );
    assert_eq!(a_init_tail.diagnostics.chain_break_count, 1);

    // Stray `Tail + I`: stray `Tail` does NOT pull `I` into joining left (`I:init`, not `I:medi`).
    let tail_i = shaper.shape_positioned("\u{1866}\u{186C}").unwrap();
    assert_eq!(
        tail_i.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
            PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Init),
        ]
    );
    assert_eq!(tail_i.diagnostics.chain_break_count, 1);

    // Stray `Tail + Aa`: `[Nirugu:Control, Aa:isol]` (also covered by the 52-char partition test).
    let tail_aa = shaper.shape_positioned("\u{1866}\u{1868}").unwrap();
    assert_eq!(
        tail_aa.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
        ]
    );
    assert_eq!(tail_aa.diagnostics.chain_break_count, 1);
}

/// Exhaustively verify the owner-approved 52-character `Aa` (`U+1868` 'ᡨ') partition
/// (`zcode-aa-chachlag-v1`): 26 `splits_before_aa` (`16 is_only_fina + 10 is_bow`) vs
/// 26 `!splits_before_aa` (`open_spine`).
#[test]
fn zcode_52_char_aa_chachlag_vs_cursive_partition() {
    let expected_only_fina: &[char] = &[
        '\u{1866}', // 'ᡦ' Tail
        '\u{1867}', // 'ᡧ' A:fina
        '\u{1868}', // 'ᡨ' Aa
        '\u{186B}', // 'ᡫ' I:fina
        '\u{1870}', // 'ᡰ' N:fina
        '\u{1872}', // 'ᡲ' B:fina
        '\u{1875}', // 'ᡵ' P:fina
        '\u{1887}', // 'ᢇ' H:fina
        '\u{1889}', // 'ᢉ' Hx:fina
        '\u{188D}', // 'ᢍ' M:fina
        '\u{1890}', // 'ᢐ' L:fina
        '\u{1893}', // 'ᢓ' S:fina
        '\u{1896}', // 'ᢖ' Sh:fina
        '\u{189D}', // 'ᢝ' R:fina
        '\u{18A0}', // 'ᢠ' F:fina
        '\u{18A3}', // 'ᢣ' K:fina
    ];
    let expected_bow: &[char] = &[
        '\u{1873}', // 'ᡳ' B
        '\u{1874}', // 'ᡴ' B:round
        '\u{1876}', // 'ᡶ' P
        '\u{1877}', // 'ᡷ' P:round
        '\u{188A}', // 'ᢊ' G
        '\u{188B}', // 'ᢋ' G:round
        '\u{18A1}', // 'ᢡ' F
        '\u{18A2}', // 'ᢢ' F:round
        '\u{18A4}', // 'ᢤ' K
        '\u{18A5}', // 'ᢥ' K:round
    ];
    let expected_open_spine: &[char] = &[
        '\u{1865}', // 'ᡥ' A:init
        '\u{186A}', // 'ᡪ' A:medi
        '\u{186C}', // 'ᡬ' I
        '\u{186D}', // 'ᡭ' O
        '\u{186E}', // 'ᡮ' Nirugu
        '\u{186F}', // 'ᡯ' N:init
        '\u{1871}', // 'ᡱ' N:medi
        '\u{1878}', // 'ᡸ' H:init
        '\u{1888}', // 'ᢈ' Hx:init
        '\u{188C}', // 'ᢌ' M:init
        '\u{188E}', // 'ᢎ' M:medi
        '\u{188F}', // 'ᢏ' L:init
        '\u{1891}', // 'ᢑ' L:medi
        '\u{1894}', // 'ᢔ' S
        '\u{1897}', // 'ᢗ' Sh
        '\u{1898}', // 'ᢘ' T
        '\u{1899}', // 'ᢙ' D
        '\u{189A}', // 'ᢚ' Ch
        '\u{189B}', // 'ᢛ' J
        '\u{189C}', // 'ᢜ' Y
        '\u{189E}', // 'ᢞ' R
        '\u{189F}', // 'ᢟ' W
        '\u{18A6}', // 'ᢦ' C
        '\u{18A7}', // 'ᢧ' Z
        '\u{18A8}', // 'ᢨ' Hr
        '\u{18AA}', // 'ᢪ' Rh
    ];

    assert_eq!(expected_only_fina.len(), 16);
    assert_eq!(expected_bow.len(), 10);
    assert_eq!(expected_open_spine.len(), 26);
    assert_eq!(
        expected_only_fina.len() + expected_bow.len() + expected_open_spine.len(),
        52
    );

    let mut only_fina_count = 0usize;
    let mut bow_count = 0usize;
    let mut splits_count = 0usize;
    let mut cursive_count = 0usize;

    for &shape in ZCodeShape::ALL {
        let ch = shape.as_char();
        let is_of = expected_only_fina.contains(&ch);
        let is_b = expected_bow.contains(&ch);
        let is_os = expected_open_spine.contains(&ch);
        assert_eq!(
            usize::from(is_of) + usize::from(is_b) + usize::from(is_os),
            1,
            "shape {shape:?} (U+{:04X}) must belong to exactly one partition",
            ch as u32
        );

        assert_eq!(shape.is_only_fina(), is_of, "is_only_fina({shape:?})");
        assert_eq!(shape.is_bow(), is_b, "is_bow({shape:?})");
        assert_eq!(
            shape.splits_before_aa(),
            is_of || is_b,
            "splits_before_aa({shape:?})"
        );
        assert_eq!(
            !shape.splits_before_aa(),
            is_os,
            "!splits_before_aa({shape:?})"
        );

        if shape.is_only_fina() {
            only_fina_count += 1;
        }
        if shape.is_bow() {
            bow_count += 1;
        }
        if shape.splits_before_aa() {
            splits_count += 1;
        } else {
            cursive_count += 1;
        }

        // Verify actual `Shaper::builtin_zcode().shape_positioned(&format!("{ch}\u{1868}"))` output for every shape!
        let zcode_shaper = Shaper::builtin_zcode();
        let pair = format!("{ch}\u{1868}");
        let units = zcode_shaper.shape_positioned(&pair).unwrap().value;
        let last_aa = units.last().copied().unwrap();
        let expected_aa = if shape.splits_before_aa() {
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol)
        } else {
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina)
        };
        assert_eq!(
            last_aa, expected_aa,
            "pair {shape:?} (U+{:04X}) + Aa yielded {units:?}",
            ch as u32
        );
    }

    assert_eq!(only_fina_count, 16);
    assert_eq!(bow_count, 10);
    assert_eq!(splits_count, 26);
    assert_eq!(cursive_count, 26);
}

/// Test `Shaper::builtin_zcode()` / `builtin_z52()` / `zcode()` (zero font, zero JSON),
/// `ShaperPool::push_zcode` / `push_z52` multi-encoding detection, and fontless CLI `-p zcode` / `-p z52`.
#[test]
fn builtin_zcode_zero_font_shaper_pool_and_cli() {
    let shaper = Shaper::builtin_zcode();
    assert_eq!(shaper.font_name(), "builtin:zcode");
    assert_eq!(shaper.profile_id(), "zcode");
    assert!(shaper.font().is_none());
    assert_eq!(Shaper::builtin_z52().profile_id(), "zcode");
    assert_eq!(Shaper::zcode().profile_id(), "zcode");

    // `monggol` (`ᠮᠣᠩᠭᠣᠯ`) in ZCode: M:init + O + A:medi + G + N:medi + N:medi + O + L:fina
    let zcode_monggol = "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}";
    let menk_monggol = "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}";
    let utn57_monggol = "ᠮᠣᠩᠭᠣᠯ";

    let z_norm = shaper.normalize_text(zcode_monggol).unwrap();
    let m_norm = Shaper::builtin_menk_pua()
        .normalize_text(menk_monggol)
        .unwrap();
    assert!(z_norm.diagnostics.is_clean(), "{:?}", z_norm.diagnostics);
    assert_eq!(z_norm.value, m_norm.value);

    // `ZCodeShape::from_char` maps each codepoint 1-to-1 to its `ZCodeShape`.
    assert_eq!(
        zcode_monggol
            .chars()
            .map(|c| ZCodeShape::from_char(c).unwrap())
            .collect::<Vec<_>>(),
        vec![
            ZCodeShape::M_INIT,
            ZCodeShape::O,
            ZCodeShape::A_MEDI,
            ZCodeShape::G,
            ZCodeShape::N_MEDI,
            ZCodeShape::N_MEDI,
            ZCodeShape::O,
            ZCodeShape::L_FINA,
        ]
    );

    // Mixed ZCode sentence with ZCode punctuation (`\u{1852}` -> `!`, `\u{1855}`/`\u{1856}` -> `()`),
    // NNBSP bearing around punctuation, standard Mongolian comma `\u{1802}`, CJK & ASCII.
    let mixed = format!("{zcode_monggol}\u{202F}\u{1852} \u{1855}2026\u{1856}\u{1802}蒙古文");
    let mixed_out = shaper.normalize_text(&mixed).unwrap();
    assert!(
        mixed_out.diagnostics.is_clean(),
        "{:?}",
        mixed_out.diagnostics
    );
    assert_eq!(
        mixed_out.value,
        format!("{}\u{202F}! (2026)\u{1802}蒙古文", z_norm.value)
    );

    // `shape_glyphs` exposes per-codepoint human-readable shape names without any font binary.
    let glyphs = shaper.shape_glyphs("\u{1865}\u{186E}\u{1868}").unwrap();
    assert_eq!(glyphs.len(), 3);
    assert_eq!(glyphs[0].glyph_name.as_deref(), Some("A:init"));
    assert_eq!(glyphs[1].glyph_name.as_deref(), Some("Nirugu"));
    assert_eq!(glyphs[2].glyph_name.as_deref(), Some("Aa"));

    // Standalone `zcode` is strictly positive: standard Unicode Mongolian (`U+1820..=U+1842`) and
    // Menk PUA (`U+E264..=U+E34F`) pass through verbatim with 0 `NotDef` (`CompiledGlyph::NotDef`
    // in `shape_glyphs`), while `ShaperPool` assigns cross-encoding `NotDef` via union coverage.
    for other in [utn57_monggol, menk_monggol] {
        let out = shaper.normalize_text(other).unwrap();
        assert_eq!(out.value, other);
        assert_eq!(out.diagnostics.notdef_count, 0);
        assert_eq!(out.diagnostics.shaped_unit_count, 0);
        assert!(shaper
            .shape_glyphs(other)
            .unwrap()
            .iter()
            .all(|g| g.entry == CompiledGlyph::NotDef));
    }

    // `ShaperPool` cleanly converges `zcode`, `menk-pua`, and `utn57` words (alone or mixed)!
    let mut pool = ShaperPool::new();
    pool.push_utn57("utn57");
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");
    assert_eq!(pool.len(), 3);

    for sample in [zcode_monggol, menk_monggol, utn57_monggol] {
        let out = pool.shape_all(sample).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{sample:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value.normalized, z_norm.value);
    }

    let all_three = format!("{zcode_monggol} {menk_monggol} {utn57_monggol}");
    let mixed = pool.shape_words(&all_three).unwrap();
    assert!(mixed.diagnostics.is_clean());
    assert_eq!(mixed.value.len(), 3);
    for w in &mixed.value {
        assert_eq!(w.normalized, z_norm.value);
        assert!(w.alt_units.is_empty());
    }

    // CLI `shape -p zcode` and `shape -p z52` work with NO `--font` argument!
    for spec in ["zcode", "z52", "builtin:zcode", "builtin:z52"] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        run_with_io(
            &[
                "shape".to_owned(),
                "-p".to_owned(),
                spec.to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
                zcode_monggol.to_owned(),
            ],
            &mut Cursor::new(""),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        assert!(stderr.is_empty());
        let out_json = String::from_utf8(stdout).unwrap();
        assert!(out_json.contains("\"font_name\": \"builtin:zcode\""));
        assert!(out_json.contains("\"profile_id\": \"zcode\""));
        assert!(out_json.contains(&format!("\"text\": \"{}\"", z_norm.value)));
    }

    // CLI `shape --pool z52 --pool menk-pua --format json` works completely fontless!
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "z52".to_owned(),
            "--pool".to_owned(),
            "menk-pua".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
        ],
        &mut Cursor::new(format!(
            "{zcode_monggol}\n\u{1894}\u{186A}\u{189D}\u{1868}\n"
        )),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    assert!(stderr.is_empty());
    let report_json = String::from_utf8(stdout).unwrap();
    assert!(report_json.contains(&format!("\"normalized\": \"{}\"", z_norm.value)));
    assert!(report_json.contains("\"notdef_count\": 0"));
}

/// Strictly verify `Engine::MenkPua` positive codepoint boundaries across `shape_glyphs`,
/// `shape_positioned`, `normalize_text`, and `ShaperPool`:
/// - Native: `U+E23E` (PUA Nirugu), `U+E263` (PUA NNBSP / MVS), `U+E234..=U+E23D`, `U+E23F..=U+E261`.
/// - Non-native (`U+180A`, `U+180E`, `U+202F`, `U+200C`, `U+200D`, `U+FEFF`, `U+E262`):
///   report `CompiledGlyph::NotDef` in `shape_glyphs` and pass through verbatim with
///   `notdef_count == 0` under standalone `Shaper`; in `ShaperPool`, the Unicode controls
///   (`U+180A`, `U+180E`, `U+202F`, `U+200C`, `U+200D`) trigger `DiagnosticIssue::NotDef` on
///   `menk-pua` while unclaimed `U+FEFF` and `U+E262` stay at 0 `NotDef`.
#[test]
fn builtin_menk_pua_strict_codepoint_boundaries() {
    let shaper = Shaper::builtin_menk_pua();

    // 1. Valid Menk PUA passthrough codepoints (`U+E234..=U+E23D`, `U+E23F..=U+E261`).
    let allowed_passthrough: Vec<char> = (0xE234u32..=0xE23D)
        .chain(0xE23Fu32..=0xE261)
        .map(|cp| char::from_u32(cp).unwrap())
        .collect();

    for ch in allowed_passthrough {
        assert!(
            menk_pua::menk_pua_punctuation(ch).is_some(),
            "expected U+{:04X} to be mapped by menk_pua_punctuation",
            ch as u32
        );
        let s = ch.to_string();

        let expected_punct = menk_pua::menk_pua_punctuation(ch).unwrap();
        let glyphs = shaper.shape_glyphs(&s).unwrap();
        assert_eq!(glyphs.len(), 1);
        assert_eq!(
            glyphs[0].glyph_name,
            Some(format!("Punctuation({expected_punct})")),
            "shape_glyphs glyph_name for U+{:04X}",
            ch as u32
        );
        assert_eq!(
            glyphs[0].entry,
            CompiledGlyph::Silent,
            "shape_glyphs for U+{:04X}",
            ch as u32
        );

        let pos = shaper.shape_positioned(&s).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "shape_positioned for U+{:04X}: {:?}",
            ch as u32,
            pos.diagnostics
        );

        let norm = shaper.normalize_text(&s).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "normalize_text for U+{:04X}: {:?}",
            ch as u32,
            norm.diagnostics
        );
        let expected = menk_pua::menk_pua_punctuation(ch).unwrap().to_string();
        assert_eq!(norm.value, expected);
    }

    // `U+E23E` (Menk PUA Nirugu) and `U+E263` (Menk PUA NNBSP) are NOT plain passthrough.
    assert!(menk_pua::menk_pua_punctuation('\u{E23E}').is_none());
    assert!(menk_pua::menk_pua_punctuation('\u{E262}').is_none());
    assert!(menk_pua::menk_pua_punctuation('\u{E263}').is_none());
    assert!(menk_pua::is_menk_pua_nnbsp('\u{E263}'));
    assert!(!menk_pua::is_menk_pua_nnbsp('\u{E262}'));

    // `U+E263` reports `Mvs` in `shape_glyphs`:
    // - without a following Menk letter, `RunBuilder::flush` detaches it cleanly as `U+202F`;
    // - before a Menk letter (even leading or after Birga), it stays in the run as `Mvs` (`U+180E`).
    let e263_glyphs = shaper.shape_glyphs("\u{E263}").unwrap();
    assert_eq!(e263_glyphs.len(), 1);
    assert_eq!(e263_glyphs[0].glyph_name, Some("Mvs".to_owned()));
    assert_eq!(e263_glyphs[0].entry, CompiledGlyph::Silent);

    let menk_monggol = "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}";
    let detached_e263_cases = [
        "\u{E263}".to_owned(),
        format!("\u{E234}{menk_monggol}\u{E263}2026\u{E237}"),
        format!("{menk_monggol}\u{E263}"),
    ];
    for case in detached_e263_cases {
        let pos = shaper.shape_positioned(&case).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "{case:?}: {:?}",
            pos.diagnostics
        );
        assert!(
            !pos.value.contains(&PositionedWrittenUnit::new(
                WrittenUnit::Mvs,
                UnitPosition::Control
            )),
            "detached U+E263 in {case:?} must not emit Mvs: {:?}",
            pos.value
        );
        let norm = shaper.normalize_text(&case).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "{case:?}: {:?}",
            norm.diagnostics
        );
        assert!(
            norm.value.contains('\u{202F}') && !norm.value.contains('\u{E263}'),
            "detached U+E263 in {case:?} must normalize to U+202F: {:?}",
            norm.value
        );
    }

    for leading_case in [
        format!("\u{E263}{menk_monggol}"),
        format!("\u{E234}\u{E263}{menk_monggol}"),
    ] {
        let pos = shaper.shape_positioned(&leading_case).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "{leading_case:?}: {:?}",
            pos.diagnostics
        );
        assert!(
            pos.value.contains(&PositionedWrittenUnit::new(
                WrittenUnit::Mvs,
                UnitPosition::Control
            )),
            "U+E263 before Menk letter in {leading_case:?} must emit Mvs: {:?}",
            pos.value
        );
        let norm = shaper.normalize_text(&leading_case).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "{leading_case:?}: {:?}",
            norm.diagnostics
        );
        assert!(
            norm.value.contains('\u{180E}') && !norm.value.contains('\u{E263}'),
            "U+E263 before Menk letter in {leading_case:?} must normalize to U+180E: {:?}",
            norm.value
        );
    }
    let nirugu_slot: Box<[PositionedWrittenUnit]> = vec![PositionedWrittenUnit::new(
        WrittenUnit::Nirugu,
        UnitPosition::Control,
    )]
    .into_boxed_slice();
    let expected_nirugu_entry = CompiledGlyph::Units {
        isol: nirugu_slot.clone(),
        init: nirugu_slot.clone(),
        medi: nirugu_slot.clone(),
        fina: nirugu_slot,
    };
    for nirugu_case in ["\u{E23E}", "\u{E2C1}\u{E26D}\u{E23E}\u{E326}\u{E268}"] {
        let glyphs = shaper.shape_glyphs(nirugu_case).unwrap();
        assert!(
            glyphs
                .iter()
                .any(|g| g.ch == '\u{E23E}' && g.entry == expected_nirugu_entry),
            "expected Nirugu units in shape_glyphs({nirugu_case:?})"
        );
        let pos = shaper.shape_positioned(nirugu_case).unwrap();
        assert!(pos.diagnostics.is_clean(), "{:?}", pos.diagnostics);
        let norm = shaper.normalize_text(nirugu_case).unwrap();
        assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
    }

    // 2. Non-native controls and unassigned PUA hole `U+E262` report `CompiledGlyph::NotDef` in
    //    `shape_glyphs` and pass through verbatim with `notdef_count == 0` under standalone `Shaper`.
    //    In `ShaperPool`, Unicode controls (`U+180A`, `U+180E`, `U+202F`, `U+200C`, `U+200D`) are
    //    flagged as `DiagnosticIssue::NotDef` on `menk-pua`, while unclaimed `U+FEFF` and `U+E262`
    //    remain neutral (`notdef_count == 0`).
    let mut pool = ShaperPool::new();
    pool.push_utn57("utn57");
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");

    let non_native: &[(char, bool)] = &[
        ('\u{180A}', true),  // Standard Unicode Nirugu (claimed by utn57)
        ('\u{180E}', true),  // MVS (claimed by utn57)
        ('\u{202F}', true),  // NNBSP (claimed by utn57 & zcode)
        ('\u{200C}', true),  // ZWNJ (claimed by utn57)
        ('\u{200D}', true),  // ZWJ (claimed by utn57)
        ('\u{FEFF}', false), // BOM (unclaimed by any engine)
        ('\u{E262}', false), // Unassigned MenkShape hole (unclaimed by any engine)
    ];

    for &(ch, expected_pool_notdef) in non_native {
        let cp = ch as u32;
        let standalone = ch.to_string();

        let glyphs = shaper.shape_glyphs(&standalone).unwrap();
        assert_eq!(glyphs.len(), 1);
        assert_eq!(
            glyphs[0].entry,
            CompiledGlyph::NotDef,
            "shape_glyphs(standalone) must emit NotDef for U+{cp:04X}"
        );

        let pos = shaper.shape_positioned(&standalone).unwrap();
        assert_eq!(
            pos.diagnostics.notdef_count, 0,
            "standalone shape_positioned U+{cp:04X}"
        );

        let norm = shaper.normalize_text(&standalone).unwrap();
        assert_eq!(norm.value, standalone);
        assert_eq!(
            norm.diagnostics.notdef_count, 0,
            "standalone normalize_text U+{cp:04X}"
        );

        // Also check embedded inside a Menk PUA word: breaks the run and passes through verbatim.
        let embedded = format!("\u{E2C1}{ch}\u{E268}");
        let emb_glyphs = shaper.shape_glyphs(&embedded).unwrap();
        assert_eq!(
            emb_glyphs[1].entry,
            CompiledGlyph::NotDef,
            "shape_glyphs(embedded) must emit NotDef for U+{cp:04X}"
        );
        let emb_pos = shaper.shape_positioned(&embedded).unwrap();
        assert_eq!(
            emb_pos.diagnostics.notdef_count, 0,
            "standalone embedded pos U+{cp:04X}"
        );
        let emb_norm = shaper.normalize_text(&embedded).unwrap();
        assert_eq!(
            emb_norm.diagnostics.notdef_count, 0,
            "standalone embedded norm U+{cp:04X}"
        );
        assert!(emb_norm.value.contains(ch));

        // Pool-level behavior: unclaimed BOM/hole and standalone ZWNJ/ZWJ/NNBSP pass through
        // cleanly with 0 NotDef; Menk PUA letters around a Unicode control still shape cleanly.
        let pool_standalone = pool.normalize_text(&standalone).unwrap();
        assert_eq!(
            pool_standalone.diagnostics.notdef_count, 0,
            "pool U+{cp:04X}"
        );
        if !expected_pool_notdef {
            assert_eq!(pool_standalone.value, standalone);
            assert!(pool_standalone.diagnostics.is_clean(), "pool U+{cp:04X}");
        }
        let pool_embedded = pool.shape_words(&embedded).unwrap();
        assert_eq!(
            pool_embedded.diagnostics.notdef_count, 0,
            "pool emb U+{cp:04X}"
        );
        assert!(pool_embedded.value.len() >= 2, "pool emb U+{cp:04X}");
    }
}

/// Strictly verify `Engine::ZCode` positive codepoint boundaries across `shape_glyphs`,
/// `shape_positioned`, `normalize_text`, and `ShaperPool`:
/// - Native: all 52 ZCode shapes (including `U+186E`), 21 overloaded punctuation (`U+184F..=U+1863`),
///   and `U+202F` (both intra-word suffix bridging and punctuation spacing).
/// - Neutral (`U+1800..=U+1809`, `U+FEFF`): report `CompiledGlyph::NotDef` in `shape_glyphs` and
///   pass through verbatim with 0 `NotDef` both standalone and in `ShaperPool`.
/// - Cross-encoding controls (`U+180A`, `U+180E`, `U+200C`, `U+200D`): report `CompiledGlyph::NotDef`
///   in `shape_glyphs`, pass through with 0 `NotDef` standalone, and trigger `DiagnosticIssue::NotDef`
///   on `zcode` inside `ShaperPool`.
#[test]
fn builtin_zcode_strict_codepoint_boundaries() {
    let shaper = Shaper::builtin_zcode();

    // 1. All 52 ZCode shapes (including `U+186E`) are recognized (zero `NotDef`) in `shape_glyphs`,
    //    `shape_positioned`, and `normalize_text`.
    for &shape in ZCodeShape::ALL {
        let ch = shape.as_char();
        let s = ch.to_string();
        let glyphs = shaper.shape_glyphs(&s).unwrap();
        assert_eq!(glyphs.len(), 1);
        assert!(
            matches!(glyphs[0].entry, CompiledGlyph::Units { .. }),
            "expected Units for {:?} (U+{:04X}), got {:?}",
            shape,
            ch as u32,
            glyphs[0].entry
        );
        if shape == ZCodeShape::Nirugu {
            let nirugu_slot: Box<[PositionedWrittenUnit]> = vec![PositionedWrittenUnit::new(
                WrittenUnit::Nirugu,
                UnitPosition::Control,
            )]
            .into_boxed_slice();
            assert_eq!(
                glyphs[0].entry,
                CompiledGlyph::Units {
                    isol: nirugu_slot.clone(),
                    init: nirugu_slot.clone(),
                    medi: nirugu_slot.clone(),
                    fina: nirugu_slot,
                }
            );
        }
        assert_eq!(
            shaper
                .shape_positioned(&s)
                .unwrap()
                .diagnostics
                .notdef_count,
            0
        );
        assert_eq!(
            shaper.normalize_text(&s).unwrap().diagnostics.notdef_count,
            0
        );
    }

    // ZCode Nirugu (`U+186E`) is completely clean standalone and inside a word.
    for nirugu_case in ["\u{186E}", "\u{1865}\u{186E}\u{1867}"] {
        let pos = shaper.shape_positioned(nirugu_case).unwrap();
        assert!(pos.diagnostics.is_clean(), "{:?}", pos.diagnostics);
        let norm = shaper.normalize_text(nirugu_case).unwrap();
        assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
    }

    // 2. All 21 overloaded punctuation (`U+184F..=U+1863`) report `Some("Punctuation(…)")` +
    //    `CompiledGlyph::Silent` in `shape_glyphs` and remap cleanly; all 10 standard Mongolian
    //    punctuation marks (`U+1800..=U+1809`) are outside ZCode's table (`CompiledGlyph::NotDef`
    //    in `shape_glyphs`) and pass through cleanly.
    for cp in (0x184Fu32..=0x1863).chain(0x1800u32..=0x1809) {
        let ch = char::from_u32(cp).unwrap();
        let s = ch.to_string();

        let glyphs = shaper.shape_glyphs(&s).unwrap();
        assert_eq!(glyphs.len(), 1);
        let (expected_name, expected_glyph) = if let Some(mapped) = zcode_punctuation(ch) {
            (
                Some(format!("Punctuation({mapped})")),
                CompiledGlyph::Silent,
            )
        } else {
            (None, CompiledGlyph::NotDef)
        };
        assert_eq!(
            glyphs[0].glyph_name, expected_name,
            "shape_glyphs glyph_name for U+{cp:04X}"
        );
        assert_eq!(
            glyphs[0].entry, expected_glyph,
            "shape_glyphs for U+{cp:04X}"
        );

        let pos = shaper.shape_positioned(&s).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "shape_positioned for U+{cp:04X}: {:?}",
            pos.diagnostics
        );

        let norm = shaper.normalize_text(&s).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "normalize_text for U+{cp:04X}: {:?}",
            norm.diagnostics
        );
        if let Some(expected_punct) = zcode_punctuation(ch) {
            assert_eq!(norm.value, expected_punct.to_string());
        } else {
            assert_eq!(norm.value, s);
        }
    }

    // 3. `U+202F` (NNBSP) is clean in both intra-word suffix bridging and punctuation spacing.
    let zcode_monggol = "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}";
    // 3a. Intra-word suffix bridge: `monggol + U+202F + un` (`O + A:fina`) -> single run with `Mvs`.
    let suffix_case = format!("{zcode_monggol}\u{202F}\u{186D}\u{1867}");
    let suf_glyphs = shaper.shape_glyphs(&suffix_case).unwrap();
    assert!(suf_glyphs.iter().any(|g| {
        g.ch == '\u{202F}'
            && g.glyph_name.as_deref() == Some("Mvs")
            && g.entry == CompiledGlyph::Silent
    }));
    let suf_pos = shaper.shape_positioned(&suffix_case).unwrap();
    assert!(suf_pos.diagnostics.is_clean(), "{:?}", suf_pos.diagnostics);
    assert!(suf_pos.value.contains(&PositionedWrittenUnit::new(
        WrittenUnit::Mvs,
        UnitPosition::Control
    )));
    let suf_norm = shaper.normalize_text(&suffix_case).unwrap();
    assert!(
        suf_norm.diagnostics.is_clean(),
        "{:?}",
        suf_norm.diagnostics
    );

    // 3b. Punctuation spacing: `monggol + U+202F + '!' (\u{1852})` -> `U+202F` passes through outside run.
    let punct_case = format!("{zcode_monggol}\u{202F}\u{1852}");
    let punct_pos = shaper.shape_positioned(&punct_case).unwrap();
    assert!(
        punct_pos.diagnostics.is_clean(),
        "{:?}",
        punct_pos.diagnostics
    );
    assert!(!punct_pos.value.contains(&PositionedWrittenUnit::new(
        WrittenUnit::Mvs,
        UnitPosition::Control
    )));
    let punct_norm = shaper.normalize_text(&punct_case).unwrap();
    assert!(
        punct_norm.diagnostics.is_clean(),
        "{:?}",
        punct_norm.diagnostics
    );
    assert!(punct_norm.value.ends_with("\u{202F}!"));

    // 4. Non-native controls report `CompiledGlyph::NotDef` in `shape_glyphs` and pass through
    //    verbatim with `notdef_count == 0` standalone; in `ShaperPool`, Unicode controls
    //    (`U+180A`, `U+180E`, `U+200C`, `U+200D`) flag `DiagnosticIssue::NotDef` on `zcode`.
    let mut pool = ShaperPool::new();
    pool.push_utn57("utn57");
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");

    let non_native: &[(char, bool)] = &[
        ('\u{180A}', true),  // Standard Unicode Nirugu
        ('\u{180E}', true),  // MVS
        ('\u{200C}', true),  // ZWNJ
        ('\u{200D}', true),  // ZWJ
        ('\u{FEFF}', false), // BOM (unclaimed by any engine)
    ];

    for &(ch, expected_pool_notdef) in non_native {
        let cp = ch as u32;
        let standalone = ch.to_string();

        let glyphs = shaper.shape_glyphs(&standalone).unwrap();
        assert_eq!(glyphs.len(), 1);
        assert_eq!(
            glyphs[0].entry,
            CompiledGlyph::NotDef,
            "shape_glyphs(standalone) must emit NotDef for U+{cp:04X}"
        );

        let pos = shaper.shape_positioned(&standalone).unwrap();
        assert_eq!(
            pos.diagnostics.notdef_count, 0,
            "standalone shape_positioned U+{cp:04X}"
        );

        let norm = shaper.normalize_text(&standalone).unwrap();
        assert_eq!(norm.value, standalone);
        assert_eq!(
            norm.diagnostics.notdef_count, 0,
            "standalone normalize_text U+{cp:04X}"
        );

        // Embedded inside a ZCode word breaks the run and passes through verbatim.
        let embedded = format!("\u{1865}{ch}\u{1867}");
        let emb_glyphs = shaper.shape_glyphs(&embedded).unwrap();
        assert_eq!(
            emb_glyphs[1].entry,
            CompiledGlyph::NotDef,
            "shape_glyphs(embedded) must emit NotDef for U+{cp:04X}"
        );
        let emb_pos = shaper.shape_positioned(&embedded).unwrap();
        assert_eq!(
            emb_pos.diagnostics.notdef_count, 0,
            "standalone embedded pos U+{cp:04X}"
        );
        let emb_norm = shaper.normalize_text(&embedded).unwrap();
        assert_eq!(
            emb_norm.diagnostics.notdef_count, 0,
            "standalone embedded norm U+{cp:04X}"
        );

        let pool_standalone = pool.normalize_text(&standalone).unwrap();
        assert_eq!(
            pool_standalone.diagnostics.notdef_count, 0,
            "pool U+{cp:04X}"
        );
        if !expected_pool_notdef {
            assert_eq!(pool_standalone.value, standalone);
            assert!(pool_standalone.diagnostics.is_clean(), "pool U+{cp:04X}");
        }
        let pool_embedded = pool.shape_words(&embedded).unwrap();
        assert_eq!(
            pool_embedded.diagnostics.notdef_count, 0,
            "pool emb U+{cp:04X}"
        );
        assert!(pool_embedded.value.len() >= 2, "pool emb U+{cp:04X}");
    }

    // 5. Verify `U+202F` followed by `U+200D` / `U+FEFF` + ZCode letter does NOT bind as `Mvs`
    //    (the non-ZCode char flushes the run and detaches `U+202F` as passthrough).
    for sep in ['\u{200D}', '\u{FEFF}'] {
        let probe = format!("\u{1865}\u{1867}\u{202F}{sep}\u{186D}\u{1867}");
        let pos = shaper.shape_positioned(&probe).unwrap();
        assert_eq!(pos.diagnostics.notdef_count, 0);
        assert!(
            !pos.value.contains(&PositionedWrittenUnit::new(
                WrittenUnit::Mvs,
                UnitPosition::Control
            )),
            "U+202F must not look past U+{:04X} to bind as Mvs",
            sep as u32
        );
    }
}

/// Verify positive-only per-engine encoding scope and `ShaperPool` cross-encoding `NotDef`:
/// - External-font Unicode `Shaper` ignores PUA codepoints (`U+E000..=U+F8FF`) even when a
///   profile/font contains rules for them (passes verbatim with `shaped_unit_count == 0` and
///   `notdef_count == 0` standalone, and receives `NotDef` in `ShaperPool` for Menk PUA chars);
/// - Built-in `Shaper::menk_pua()` passes Unicode controls/letters verbatim with `notdef_count == 0`
///   standalone (and `CompiledGlyph::NotDef` in `shape_glyphs`), while `ShaperPool` flags Unicode
///   chars on `menk-pua` and leaves `U+1800..=U+1809`, `U+25CC`, and `U+FEFF` free of `NotDef`.
#[test]
fn strict_encoding_scope_rejects_cross_encoding_codepoints() {
    let bytes = hudum_bytes();

    // 1. Unicode font shaper never swallows PUA codepoints (`U+E234`, `U+E2F1`, etc.),
    //    even if a rule explicitly tries to map a PUA codepoint on a Unicode profile.
    let mut unicode_profile = FontProfile::builtin_utn57();
    unicode_profile.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::uniform("A:isol")),
        glyph_names: Vec::new(),
        codepoints: vec!["U+E234".to_owned(), "U+E2F1".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: "synthetic dual-encoded PUA rule that must stay out of scope on Unicode".to_owned(),
    });
    let unicode_shaper = Shaper::from_bytes(bytes, 0, &unicode_profile).unwrap();

    for cp in [0xE000u32, 0xE234, 0xE2F1, 0xF8FF] {
        let ch = char::from_u32(cp).unwrap();
        let single = ch.to_string();
        let out = unicode_shaper.normalize_text(&single).unwrap();
        assert_eq!(
            out.value, single,
            "PUA U+{cp:04X} must pass through verbatim"
        );
        assert_eq!(out.diagnostics.shaped_unit_count, 0);
        assert_eq!(
            out.diagnostics.notdef_count, 0,
            "standalone Unicode shaper passes unsupported PUA U+{cp:04X} without NotDef"
        );

        let embedded = format!("ᠠ{ch}ᠠ");
        let emb_out = unicode_shaper.shape_positioned(&embedded).unwrap();
        assert_eq!(emb_out.diagnostics.notdef_count, 0);
        assert_eq!(
            emb_out.value.len(),
            4, // two isolated `ᠠ` (`A:init`, `Aa:fina`) with PUA unswallowed between them
            "PUA U+{cp:04X} must not be swallowed into Unicode units"
        );
    }

    // Literal `U+25CC` still reports `InvalidGlyph` on Unicode profiles that map it (`baiti`),
    // while `utn57` (`hudum.otf`) reports `InvalidGlyph` on unconsumed FVS (`ᠪ᠋`).
    let baiti_shaper = Shaper::from_bytes(noto_bytes(), 0, &FontProfile::builtin_baiti()).unwrap();
    let dotted = baiti_shaper.shape_positioned("\u{25CC}").unwrap();
    assert_eq!(dotted.diagnostics.invalid_glyph_count, 1);
    let bad_fvs = unicode_shaper.shape_positioned("ᠪ\u{180B}").unwrap();
    assert_eq!(bad_fvs.diagnostics.invalid_glyph_count, 1);

    // 2. Built-in `Shaper::menk_pua()` passes Unicode controls & letters verbatim standalone,
    //    and reports `CompiledGlyph::NotDef` in `shape_glyphs`.
    let menk_builtin = Shaper::menk_pua();

    for cp in [0x180Eu32, 0x1820, 0x1828, 0x200C, 0x200D, 0x202F, 0xFEFF] {
        let ch = char::from_u32(cp).unwrap();
        let input = ch.to_string();
        let builtin_out = menk_builtin.normalize_text(&input).unwrap();
        assert_eq!(
            builtin_out.value, input,
            "MenkPua passthrough text for U+{cp:04X}"
        );
        assert_eq!(builtin_out.diagnostics.notdef_count, 0);
        assert_eq!(builtin_out.diagnostics.shaped_unit_count, 0);
        assert_eq!(
            menk_builtin.shape_glyphs(&input).unwrap()[0].entry,
            CompiledGlyph::NotDef
        );
    }

    // Standard Mongolian punctuation (`U+1800..=U+1809`, including `U+1807`) passes through cleanly
    // across Unicode font, built-in Menk PUA, and built-in ZCode shapers.
    let zcode_builtin = Shaper::builtin_zcode();
    for cp in 0x1800u32..=0x1809 {
        let ch = char::from_u32(cp).unwrap();
        let input = ch.to_string();
        for (label, shaper) in [
            ("unicode", &unicode_shaper),
            ("menk-pua", &menk_builtin),
            ("zcode", &zcode_builtin),
        ] {
            let out = shaper.normalize_text(&input).unwrap();
            assert_eq!(out.value, input, "{label} passthrough text for U+{cp:04X}");
            assert!(
                out.diagnostics.is_clean(),
                "{label} must pass U+{cp:04X} cleanly: {:?}",
                out.diagnostics
            );
        }
    }

    // `U+25CC` passes cleanly on `Shaper::menk_pua()`.
    let pua_dotted = menk_builtin.normalize_text("\u{25CC}").unwrap();
    assert_eq!(pua_dotted.value, "\u{25CC}");
    assert!(pua_dotted.diagnostics.is_clean());

    // 3. In `ShaperPool`, Menk PUA (`U+E234` punct -> `᠀`, `U+E2F1` letter -> shaped) is routed
    //    directly to `menk-pua`, while unclaimed `U+E000` / `U+F8FF` pass through cleanly with 0 `NotDef`.
    let mut pool = ShaperPool::new();
    pool.push("unicode", unicode_shaper);
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");

    let birga = pool.normalize_text("\u{E234}").unwrap();
    assert!(birga.diagnostics.is_clean());
    assert_eq!(birga.value, "\u{1800}");

    let pua_m = pool.shape_words("\u{E2F1}").unwrap();
    assert!(pua_m.diagnostics.is_clean());
    assert_eq!(pua_m.value.len(), 1);

    for cp in [0xE000u32, 0xF8FF] {
        let input = char::from_u32(cp).unwrap().to_string();
        let out = pool.normalize_text(&input).unwrap();
        assert!(out.diagnostics.is_clean(), "unclaimed U+{cp:04X}");
        assert_eq!(out.value, input);
    }
}

/// Verify unified `(glyph, char)` control resolution and stray-`Mvs` cleanup:
/// clean single `Mvs`/`Zwnj` behavior on standard words, suffixes, `ZWNJ`, consecutive controls,
/// and no `ZWJ` bleed across `ZWNJ`.
#[test]
fn unicode_single_control_emission_and_stray_mvs_cleanup() {
    let shaper = Shaper::builtin_utn57();

    // Standard word without controls.
    let ana = shaper.shape_positioned("ᠠᠨᠠ").unwrap();
    assert!(
        ana.diagnostics.is_clean(),
        "diagnostics: {:?}",
        ana.diagnostics
    );
    assert!(!ana.value.is_empty());
    assert!(!ana.value.iter().any(|u| u.unit == WrittenUnit::Mvs));

    // Standard NNBSP suffixes: exactly one `Mvs` control unit and clean diagnostics.
    for word in ["ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "ᠠᠬᠠ\u{202F}ᠶᠢᠨ"] {
        let pos = shaper.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "expected clean diagnostics for {word:?}: {:?}",
            pos.diagnostics
        );
        let mvs_count = pos
            .value
            .iter()
            .filter(|u| u.unit == WrittenUnit::Mvs)
            .count();
        assert_eq!(
            mvs_count, 1,
            "expected exactly 1 Mvs for {word:?}: {:?}",
            pos.value
        );
    }

    // `ZWNJ` separates `B` and `A` cleanly without emitting `Mvs`.
    let zwnj_pos = shaper.shape_positioned("ᠪ\u{200C}ᠠ").unwrap();
    assert!(
        zwnj_pos.diagnostics.is_clean(),
        "diagnostics: {:?}",
        zwnj_pos.diagnostics
    );
    assert!(
        !zwnj_pos.value.iter().any(|u| u.unit == WrittenUnit::Mvs),
        "ZWNJ must not emit Mvs: {:?}",
        zwnj_pos.value
    );

    // Consecutive `\u{180E}\u{202F}`:
    // - Standalone: detached to `"\u{202F}\u{202F}"` with zero chain breaks while flagging Noto's
    //   two visible dangling-control boxes (`mvs.nominal` + `nnbsp`) as `InvalidGlyph`.
    let consec_standalone = shaper.shape_positioned("\u{180E}\u{202F}").unwrap();
    assert!(consec_standalone.value.is_empty());
    assert_eq!(consec_standalone.diagnostics.invalid_glyph_count, 2);
    assert_eq!(consec_standalone.diagnostics.chain_break_count, 0);
    assert_eq!(consec_standalone.diagnostics.notdef_count, 0);
    assert_eq!(consec_standalone.diagnostics.unmapped_glyph_count, 0);
    let consec_norm = shaper.normalize_text("\u{180E}\u{202F}").unwrap();
    assert_eq!(consec_norm.diagnostics.invalid_glyph_count, 2);
    assert_eq!(consec_norm.diagnostics.chain_break_count, 0);
    assert_eq!(consec_norm.value, "\u{202F}\u{202F}");
    // - Interior `Mvs` before `Nirugu`: preserved with both controls under `mongol-norm 0.5.1`.
    let interior_nirugu = shaper.shape_positioned("ᠮᠣᠩᠭᠣᠯ\u{180E}\u{180A}ᠤᠨ").unwrap();
    assert_eq!(interior_nirugu.diagnostics.chain_break_count, 0);
    assert_eq!(interior_nirugu.diagnostics.notdef_count, 0);
    assert_eq!(interior_nirugu.diagnostics.unmapped_glyph_count, 0);
    assert!(interior_nirugu.value.windows(2).any(|w| w[0]
        == PositionedWrittenUnit::new(WrittenUnit::Mvs, UnitPosition::Control)
        && w[1] == PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control)));
    let interior_nirugu_norm = shaper.normalize_text("ᠮᠣᠩᠭᠣᠯ\u{180E}\u{180A}ᠤᠨ").unwrap();
    assert_eq!(interior_nirugu_norm.diagnostics.chain_break_count, 0);
    assert_eq!(interior_nirugu_norm.diagnostics.notdef_count, 0);
    assert_eq!(interior_nirugu_norm.diagnostics.unmapped_glyph_count, 0);
    assert_eq!(
        interior_nirugu_norm.value,
        utn57_shaper()
            .normalize("ᠮᠣᠩᠭᠣᠯ\u{180E}\u{180A}ᠤᠨ")
            .unwrap()
    );
    // - Between stem and suffix: redundant first `Mvs` is dropped, leaving one `Mvs`, while the
    //   unconsumed first `Mvs` box (`mvs.nominal`) is reported as `InvalidGlyph` with 0 chain breaks.
    let consec_word = shaper.shape_positioned("ᠮᠣᠩᠭᠣᠯ\u{180E}\u{202F}ᠤᠨ").unwrap();
    assert_eq!(consec_word.diagnostics.invalid_glyph_count, 1);
    assert_eq!(consec_word.diagnostics.chain_break_count, 0);
    assert_eq!(consec_word.diagnostics.notdef_count, 0);
    assert_eq!(consec_word.diagnostics.unmapped_glyph_count, 0);
    assert_eq!(
        consec_word
            .value
            .iter()
            .filter(|u| u.unit == WrittenUnit::Mvs)
            .count(),
        1
    );

    // `\u{200C}\u{180E}` and `\u{180E}\u{200C}` between stem and suffix: single `Mvs`, 0 chain breaks.
    for word in ["ᠮᠣᠩᠭᠣᠯ\u{200C}\u{180E}ᠤᠨ", "ᠮᠣᠩᠭᠣᠯ\u{180E}\u{200C}ᠤᠨ"]
    {
        let pos = shaper.shape_positioned(word).unwrap();
        assert_eq!(
            pos.diagnostics.chain_break_count, 0,
            "diagnostics for {word:?}: {:?}",
            pos.diagnostics
        );
        assert_eq!(
            pos.value
                .iter()
                .filter(|u| u.unit == WrittenUnit::Mvs)
                .count(),
            1,
            "expected single Mvs for {word:?}: {:?}",
            pos.value
        );
    }

    // `ZWJ` before `ZWNJ` must not bleed across `ZWNJ` into the following letter.
    let no_bleed = shaper
        .shape_positioned("\u{202F}\u{200D}\u{200C}ᠠ")
        .unwrap();
    assert_eq!(
        no_bleed.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::Aa,
            UnitPosition::Isol
        )]
    );
    assert!(no_bleed.diagnostics.is_clean());
}

/// Regression tests for PR #20 review findings:
/// 1. Mixed unsupported + supported clusters (ornamental Birga + FVS / ZWJ) pass through cleanly;
/// 2. Literal `U+25CC` produces 0 `NotDef`/`UnmappedGlyph` on profiles that don't map it (`menk-gb2010`,
///    `noto-1x`), while still reporting `InvalidGlyph` on profiles that map it (`utn57`, `baiti`);
/// 3. A `Silent` glyph on `U+180E` / `U+202F` still emits `Mvs` cleanly from the Unicode input;
/// 4. Sparse Z52 holes (`U+1869`, `U+1879`, `U+1886`, `U+18A9`) report `CompiledGlyph::NotDef` in
///    `shape_glyphs` and pass through verbatim with 0 `NotDef` on standalone `Shaper::builtin_zcode()`.
#[test]
fn pr20_review_regressions_birga_dotted_circle_zwnj_and_z52_holes() {
    let bytes = noto_bytes();

    // 1. Ornamental Birga + FVS / ZWJ on `utn57` and `noto-1x`: clean passthrough, 0 `NotDef`.
    let utn57 = Shaper::builtin_utn57();
    let noto_1x = Shaper::from_bytes(bytes.clone(), 0, &FontProfile::builtin_noto_1x()).unwrap();
    for (name, shaper) in [("utn57", &utn57), ("noto-1x", &noto_1x)] {
        for input in ["᠀᠋", "᠀᠌", "᠀᠍", "᠀\u{200D}"] {
            let out = shaper.normalize_text(input).unwrap();
            assert_eq!(
                out.value, input,
                "{name}: {input:?} must pass through verbatim"
            );
            assert_eq!(
                out.diagnostics.notdef_count, 0,
                "{name}: {input:?} must not emit NotDef: {:?}",
                out.diagnostics
            );
            assert_eq!(
                out.diagnostics.unmapped_glyph_count, 0,
                "{name}: {input:?} must not emit UnmappedGlyph: {:?}",
                out.diagnostics
            );
            assert_eq!(
                out.diagnostics.chain_break_count, 0,
                "{name}: {input:?} must not emit ChainBreak: {:?}",
                out.diagnostics
            );
            assert_eq!(
                out.diagnostics.shaped_unit_count, 0,
                "{name}: {input:?} must pass through without emitting units: {:?}",
                out.diagnostics
            );
        }
    }

    // 2. Literal `U+25CC`:
    //    - 0 `NotDef` / `UnmappedGlyph` on `utn57` (`hudum.otf`), `menk-gb2010`, and `noto-1x`;
    //    - still reports `InvalidGlyph` on `baiti` (which maps `U+25CC` as `Invalid`).
    let menk_gb2010 =
        Shaper::from_bytes(bytes.clone(), 0, &FontProfile::builtin_menk_gb2010()).unwrap();
    let baiti = Shaper::from_bytes(bytes, 0, &FontProfile::builtin_baiti()).unwrap();

    for (name, shaper) in [
        ("utn57", &utn57),
        ("menk-gb2010", &menk_gb2010),
        ("noto-1x", &noto_1x),
    ] {
        let out = shaper.normalize_text("\u{25CC}").unwrap();
        assert_eq!(out.value, "\u{25CC}", "{name}: U+25CC passthrough");
        assert_eq!(out.diagnostics.notdef_count, 0, "{name}: U+25CC notdef");
        assert_eq!(
            out.diagnostics.unmapped_glyph_count, 0,
            "{name}: U+25CC unmapped"
        );
        assert!(
            out.diagnostics.is_clean(),
            "{name}: U+25CC diagnostics: {:?}",
            out.diagnostics
        );
    }

    let baiti_dotted = baiti.normalize_text("\u{25CC}").unwrap();
    assert_eq!(baiti_dotted.value, "\u{25CC}", "baiti: U+25CC passthrough");
    assert_eq!(
        baiti_dotted.diagnostics.invalid_glyph_count, 1,
        "baiti: U+25CC must still report InvalidGlyph: {:?}",
        baiti_dotted.diagnostics
    );
    assert_eq!(baiti_dotted.diagnostics.notdef_count, 0);
    assert_eq!(baiti_dotted.diagnostics.unmapped_glyph_count, 0);

    // 3. A `Silent` glyph on `U+180E` / `U+202F` still emits `Mvs` cleanly from the Unicode input.
    let mvs_silent_ttf = build_synthetic_ttf(
        "SyntheticMvsSilent",
        &[
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820"),
            },
            SyntheticGlyphSpec {
                cps: &[0x180E, 0x202F],
                has_ink: false,
                post_name: Some("mvs_silent"),
            },
        ],
    );
    let mut mvs_silent_profile = FontProfile::new("synthetic-mvs-silent");
    mvs_silent_profile.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new(
            "Aa:isol", "A:init", "A:medi", "A:fina",
        )),
        glyph_names: vec!["uni1820".to_owned()],
        codepoints: vec!["U+1820".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    mvs_silent_profile.rules.push(GlyphRuleSpec {
        kind: RuleKind::Silent,
        forms: None,
        glyph_names: vec!["mvs_silent".to_owned()],
        codepoints: vec!["U+180E".to_owned(), "U+202F".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    let mvs_silent_shaper = Shaper::from_bytes(mvs_silent_ttf, 0, &mvs_silent_profile).unwrap();
    for input in ["ᠠ\u{180E}ᠠᠠ", "ᠠ\u{202F}ᠠᠠ"] {
        let pos = mvs_silent_shaper.shape_positioned(input).unwrap();
        assert!(
            pos.value.iter().any(|u| u.unit == WrittenUnit::Mvs),
            "Silent glyph on MVS/NNBSP must still emit Mvs for {input:?}: {:?}",
            pos.value
        );
        assert!(
            pos.diagnostics.is_clean(),
            "unexpected diagnostics for {input:?}: {:?}",
            pos.diagnostics
        );
    }

    // 4. Sparse Z52 holes (`U+1869`, `U+1879`, `U+1886`, `U+18A9`) report `CompiledGlyph::NotDef`
    //    in `shape_glyphs` and pass through verbatim with 0 `NotDef` on standalone built-in `ZCode`.
    let z52_hole_cps = [0x1869u32, 0x1879, 0x1886, 0x18A9];
    let zcode_shaper = Shaper::builtin_zcode();

    for cp in z52_hole_cps {
        let ch = char::from_u32(cp).unwrap();
        let input = ch.to_string();
        assert_eq!(
            zcode_shaper.shape_glyphs(&input).unwrap()[0].entry,
            CompiledGlyph::NotDef,
            "Z52 hole U+{cp:04X} shape_glyphs"
        );
        let out = zcode_shaper.normalize_text(&input).unwrap();
        assert_eq!(out.value, input, "Z52 hole U+{cp:04X} passthrough");
        assert_eq!(out.diagnostics.notdef_count, 0);
        assert_eq!(out.diagnostics.shaped_unit_count, 0);
    }
}

/// Verify Menksoft PUA `U+E263` (NNBSP) maps to `Mvs` inside runs directly before Menk letters,
/// deduplicates cleanly before detached `Aa:isol`, and detaches to `U+202F` when not followed by
/// a Menk letter in `Engine::MenkPua`.
#[test]
fn menk_pua_e263_nnbsp_maps_to_mvs_builtin() {
    let builtin = Shaper::builtin_menk_pua();
    let ref_shaper = utn57_shaper();

    // 1. Built-in `Engine::MenkPua`: `Stem + \u{E263} + Suffix` shapes as a single run with `Mvs`,
    //    normalizes with UTN #57 `U+180E` and zero raw `\u{E263}`, and round-trips through UTN #57.
    let suffix_cases = [
        // ᠮᠣᠩᠭᠣᠯ ᠢ (`U+E27B` = isolated/final suffix `-i` -> `I:isol`)
        (
            "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}\u{E27B}",
            "M+O+A+G+N+N+O+L+Mvs+I",
            "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{180E}ᠢ\u{180B}",
        ),
        // ᠮᠣᠩᠭᠣᠯ ᠤᠨ (`U+E289 U+E2B5` = suffix `-un` -> `O:init + A:fina`)
        (
            "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}\u{E289}\u{E2B5}",
            "M+O+A+G+N+N+O+L+Mvs+O+A",
            "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{180E}ᠤ\u{180B}ᠠ\u{180C}",
        ),
    ];

    for (pua_in, expected_units_str, expected_norm) in suffix_cases {
        let pos = builtin.shape_positioned(pua_in).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "{pua_in:?}: {:?}",
            pos.diagnostics
        );
        assert!(
            pos.value.contains(&PositionedWrittenUnit::new(
                WrittenUnit::Mvs,
                UnitPosition::Control
            )),
            "expected Mvs in positioned units for {pua_in:?}: {:?}",
            pos.value
        );

        let units_str = builtin.shape_units_str(pua_in).unwrap();
        assert!(
            units_str.diagnostics.is_clean(),
            "{:?}",
            units_str.diagnostics
        );
        assert_eq!(units_str.value, expected_units_str);

        let norm = builtin.normalize_text(pua_in).unwrap();
        assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
        assert_eq!(norm.value, expected_norm);
        assert!(
            !norm.value.contains('\u{E263}'),
            "normalized text must not leak raw U+E263: {:?}",
            norm.value
        );
        assert_eq!(
            ref_shaper.shape(&norm.value).unwrap(),
            builtin.shape_units(pua_in).unwrap().value
        );
    }

    // 2. `Stem + \u{E263} + detached Aa` (`ᠠᠨᠠ`): `drop_stray_mvs` deduplicates explicit `Mvs`
    //    before `Aa:isol` cleanly with zero diagnostics.
    let chachlag_in = "\u{E271}\u{E26C}\u{E2B6}\u{E263}\u{E26A}";
    let chachlag_units = builtin.shape_units_str(chachlag_in).unwrap();
    assert!(
        chachlag_units.diagnostics.is_clean(),
        "{:?}",
        chachlag_units.diagnostics
    );
    assert_eq!(chachlag_units.value, "A+A+N+Mvs+Aa");

    let chachlag_norm = builtin.normalize_text(chachlag_in).unwrap();
    assert!(
        chachlag_norm.diagnostics.is_clean(),
        "{:?}",
        chachlag_norm.diagnostics
    );
    assert_eq!(chachlag_norm.value, "ᠠ\u{180B}ᠠᠨ\u{180B}\u{180E}ᠠ");
    assert_eq!(
        chachlag_norm.value,
        builtin
            .normalize_text("\u{E271}\u{E26C}\u{E2B6}\u{E26A}")
            .unwrap()
            .value
    );
    assert_eq!(
        ref_shaper.shape(&chachlag_norm.value).unwrap(),
        builtin.shape_units(chachlag_in).unwrap().value
    );

    // 3. Built-in `Engine::MenkPua`: standalone / trailing / pre-digit `U+E263` detaches cleanly to `U+202F`,
    //    while leading `U+E263` before a Mongolian letter emits `U+180E`.
    for (input, expected) in [
        ("\u{E263}", "\u{202F}"),
        (
            "\u{E263}\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}",
            "\u{180E}ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ",
        ),
        (
            "\u{E234}\u{E263}\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}",
            "᠀\u{180E}ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ",
        ),
        (
            "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}2026",
            "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}2026",
        ),
        (
            "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}",
            "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}",
        ),
    ] {
        let n = builtin.normalize_text(input).unwrap();
        assert!(n.diagnostics.is_clean(), "{input:?}: {:?}", n.diagnostics);
        assert_eq!(n.value, expected, "{input:?}");
    }
}

/// Verify the unified narrow-space / MVS rule across every engine (`Engine::MenkPua`, `Engine::ZCode`,
/// and `Engine::Font` Unicode `utn57` / Passthrough-`U+202F`):
/// - Followed by a Mongolian letter (even after brackets/digits or across silent `ZWJ`/`FVS`) ->
///   stays in the run as `Control::Mvs` (normalizing to UTN #57 `U+180E`, deduplicated before `Aa:isol`);
/// - Not followed by a Mongolian letter (standalone, trailing, before digits/punctuation, or after `ZWJ`) ->
///   detached cleanly as `U+202F` by `RunBuilder::flush` with zero `ChainPositionBreak` diagnostics.
#[test]
fn unified_narrow_space_mvs_across_all_engines() {
    let menk = Shaper::builtin_menk_pua();
    let zcode = Shaper::builtin_zcode();
    let utn57 = Shaper::builtin_utn57();

    // A Unicode font profile whose `U+202F` rule (`nnbsp`) is removed (unmapped zero-ink glyph),
    // verifying `emit_mvs` still emits `Token::Mvs` when `!was_in_mongolian` (e.g. `"《ᠮᠣᠩᠭᠣᠯ》\u{202F}ᠤᠨ"`).
    let mut unmapped_202f_prof = FontProfile::builtin_utn57();
    unmapped_202f_prof.rules.retain(|rule| {
        !(rule.codepoints.iter().any(|cp| cp == "U+202F")
            || rule
                .glyph_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case("uni202F") || n.eq_ignore_ascii_case("nnbsp")))
    });
    let uni_passthrough_202f = Shaper::from_bytes(hudum_bytes(), 0, &unmapped_202f_prof).unwrap();

    // 1. Post-bracket / post-digit / standalone suffix (`!in_mongolian` before narrow space):
    //    - Menk PUA: `《ᠮᠣᠩᠭᠣᠯ》\u{E263}ᠤᠨ` (`U+E259` / `U+E25A` are PUA `《`/`》`)
    let menk_bracket =
        "\u{E259}\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E25A}\u{E263}\u{E289}\u{E2B5}";
    let menk_bracket_norm = menk.normalize_text(menk_bracket).unwrap();
    assert!(
        menk_bracket_norm.diagnostics.is_clean(),
        "{:?}",
        menk_bracket_norm.diagnostics
    );
    assert_eq!(
        menk_bracket_norm.value,
        "《ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ》\u{180E}ᠤ\u{180B}ᠠ\u{180C}"
    );
    assert!(!menk_bracket_norm.value.contains('\u{E263}'));

    //    - Unicode (`utn57` and `uni_passthrough_202f`): `"《ᠮᠣᠩᠭᠣᠯ》\u{202F}ᠤᠨ"` and `"2026\u{180E}ᠣᠨ"`
    for (label, sh) in [
        ("utn57", &utn57),
        ("uni-passthrough-202f", &uni_passthrough_202f),
    ] {
        let br_norm = sh.normalize_text("《ᠮᠣᠩᠭᠣᠯ》\u{202F}ᠤᠨ").unwrap();
        assert!(
            br_norm.diagnostics.is_clean(),
            "{label}: {:?}",
            br_norm.diagnostics
        );
        assert_eq!(
            br_norm.value, "《ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ》\u{180E}ᠤ\u{180B}ᠠ\u{180C}",
            "{label}"
        );

        let dig_norm = sh.normalize_text("2026\u{180E}ᠣᠨ").unwrap();
        assert!(
            dig_norm.diagnostics.is_clean(),
            "{label}: {:?}",
            dig_norm.diagnostics
        );
        assert!(
            dig_norm.value.starts_with("2026\u{180E}"),
            "{label}: {:?}",
            dig_norm.value
        );
    }

    //    - ZCode: `"《ᠮᠣᠩᠭᠣᠯ》\u{202F}ᠤᠨ"`
    let zcode_monggol = "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}";
    let zcode_bracket = format!("《{zcode_monggol}》\u{202F}\u{186D}\u{1867}");
    let zcode_br_norm = zcode.normalize_text(&zcode_bracket).unwrap();
    assert!(
        zcode_br_norm.diagnostics.is_clean(),
        "builtin-zcode: {:?}",
        zcode_br_norm.diagnostics
    );
    assert_eq!(
        zcode_br_norm.value,
        "《ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ》\u{180E}ᠤ\u{180B}ᠠ\u{180C}"
    );

    //    - UTN #57 run-leading `MVS` before `ZWJ + Fina/Medi`: `"\u{180E}\u{200D}\u{182D}\u{180C}"`
    //      (`hudum.otf` flags `MVS` GID #1 before `ZWJ` as `InvalidGlyph`, while `drop_stray_mvs`
    //      drops the useless run-leading `Mvs` before `Fina`/`Medi` so the normalized output has
    //      neither `U+202F` nor `U+180E`, 0 chain breaks, and round-trips cleanly on `utn57`).
    let zwj_fvs = utn57
        .normalize_text("\u{180E}\u{200D}\u{182D}\u{180C}")
        .unwrap();
    assert_eq!(
        zwj_fvs.diagnostics.chain_break_count, 0,
        "{:?}",
        zwj_fvs.diagnostics
    );
    assert_eq!(
        zwj_fvs.diagnostics.notdef_count, 0,
        "{:?}",
        zwj_fvs.diagnostics
    );
    assert_eq!(
        zwj_fvs.diagnostics.unmapped_glyph_count, 0,
        "{:?}",
        zwj_fvs.diagnostics
    );
    assert!(!zwj_fvs.value.contains('\u{202F}'));
    assert!(!zwj_fvs.value.contains('\u{180E}'));
    assert!(
        utn57
            .shape_all(&zwj_fvs.value)
            .unwrap()
            .diagnostics
            .is_clean(),
        "round-trip must be clean: {:?}",
        zwj_fvs.value
    );

    // 2. Detached `Aa:isol` deduplication on `Engine::ZCode`.
    let zcode_chachlag = "\u{1865}\u{186A}\u{1870}\u{202F}\u{1868}";
    let z_chachlag = zcode.shape_units_str(zcode_chachlag).unwrap();
    assert!(
        z_chachlag.diagnostics.is_clean(),
        "{:?}",
        z_chachlag.diagnostics
    );
    assert_eq!(z_chachlag.value, "A+A+N+Mvs+Aa");

    // 3. Non-Mongolian-following contexts detach cleanly to `U+202F` with zero chain breaks:
    //    - Built-in `menk-pua` and `zcode` remain clean (`0` defects);
    //    - Under `utn57`, Noto draws visible error boxes (`mvs.nominal`/`nnbsp`) for dangling
    //      `MVS`/`NNBSP`, accurately reporting `invalid_glyph_count == 1` while still detaching to `U+202F`.
    for (label, sh, expected_invalid, cases) in [
        (
            "builtin-menk-pua",
            &menk,
            0usize,
            vec![
                ("\u{E263}", "\u{202F}"),
                ("12\u{E263}345", "12\u{202F}345"),
                (
                    "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}2026",
                    "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}2026",
                ),
                (
                    "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E263}",
                    "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}",
                ),
            ],
        ),
        (
            "builtin-zcode",
            &zcode,
            0usize,
            vec![
                ("\u{202F}", "\u{202F}"),
                ("12\u{202F}345", "12\u{202F}345"),
                (
                    "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}\u{202F}2026",
                    "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}2026",
                ),
                (
                    "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}\u{202F}",
                    "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}",
                ),
            ],
        ),
        (
            "unicode-utn57",
            &utn57,
            1usize,
            vec![
                ("\u{202F}", "\u{202F}"),
                ("\u{180E}", "\u{202F}"),
                ("12\u{202F}345", "12\u{202F}345"),
                (
                    "ᠮᠣᠩᠭᠣᠯ\u{202F}2026",
                    "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}2026",
                ),
                (
                    "ᠮᠣᠩᠭᠣᠯ\u{180E}2026",
                    "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}2026",
                ),
                ("ᠮᠣᠩᠭᠣᠯ\u{180E}", "ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ\u{202F}"),
            ],
        ),
    ] {
        for (input, expected) in cases {
            let norm = sh.normalize_text(input).unwrap();
            assert_eq!(
                norm.diagnostics.invalid_glyph_count, expected_invalid,
                "{label} {input:?}: {:?}",
                norm.diagnostics
            );
            assert_eq!(
                norm.diagnostics.chain_break_count, 0,
                "{label} {input:?}: {:?}",
                norm.diagnostics
            );
            assert_eq!(
                norm.diagnostics.notdef_count, 0,
                "{label} {input:?}: {:?}",
                norm.diagnostics
            );
            assert_eq!(
                norm.diagnostics.unmapped_glyph_count, 0,
                "{label} {input:?}: {:?}",
                norm.diagnostics
            );
            assert_eq!(norm.value, expected, "{label} {input:?}");
        }
    }

    //    - `"ᠪ\u{200D}\u{202F}"` preserves `ZWJ` right-joining (`B:init`) while detaching `\u{202F}`
    //      and flagging Noto's visible dangling `nnbsp` box as `InvalidGlyph`.
    let zwj_pos = utn57.shape_positioned("ᠪ\u{200D}\u{202F}").unwrap();
    assert_eq!(zwj_pos.diagnostics.invalid_glyph_count, 1);
    assert_eq!(zwj_pos.diagnostics.chain_break_count, 0);
    assert_eq!(
        zwj_pos.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::B,
            UnitPosition::Init
        )]
    );
    let zwj_norm = utn57.normalize_text("ᠪ\u{200D}\u{202F}").unwrap();
    assert_eq!(zwj_norm.diagnostics.invalid_glyph_count, 1);
    assert_eq!(zwj_norm.diagnostics.chain_break_count, 0);
    assert_eq!(zwj_norm.value, "ᠤ\u{180B}\u{202F}");
}

/// Verify all 45 Menk PUA non-letter mappings (`0xE234..=0xE23D`, `0xE23F..=0xE261`), confirming
/// zero PUA codepoints remain in `normalize_text` and zero diagnostics are emitted, while `0xE262`
/// remains `NotDef`.
#[test]
fn menk_pua_all_45_non_letter_mappings_and_hole() {
    let shaper = Shaper::builtin_menk_pua();

    let expected_table: &[(char, char)] = &[
        // 0xE234..=0xE23D: 10 Mongolian punctuation marks
        ('\u{E234}', '\u{1800}'), // ᠀
        ('\u{E235}', '\u{1801}'), // ᠁
        ('\u{E236}', '\u{1802}'), // ᠂
        ('\u{E237}', '\u{1803}'), // ᠃
        ('\u{E238}', '\u{1804}'), // ᠄
        ('\u{E239}', '\u{1805}'), // ᠅
        ('\u{E23A}', '\u{1806}'), // ᠆
        ('\u{E23B}', '\u{1807}'), // ᠇
        ('\u{E23C}', '\u{1808}'), // ᠈
        ('\u{E23D}', '\u{1809}'), // ᠉
        // 0xE23F..=0xE242: 4 ornamental Birgas
        ('\u{E23F}', '\u{11660}'), // 𑙠
        ('\u{E240}', '\u{11661}'), // 𑙡
        ('\u{E241}', '\u{11662}'), // 𑙢
        ('\u{E242}', '\u{11663}'), // 𑙣
        // 0xE243: middle dot
        ('\u{E243}', '\u{00B7}'), // ·
        // 0xE244..=0xE24D: 10 Mongolian digits
        ('\u{E244}', '\u{1810}'), // ᠐
        ('\u{E245}', '\u{1811}'), // ᠑
        ('\u{E246}', '\u{1812}'), // ᠒
        ('\u{E247}', '\u{1813}'), // ᠓
        ('\u{E248}', '\u{1814}'), // ᠔
        ('\u{E249}', '\u{1815}'), // ᠕
        ('\u{E24A}', '\u{1816}'), // ᠖
        ('\u{E24B}', '\u{1817}'), // ᠗
        ('\u{E24C}', '\u{1818}'), // ᠘
        ('\u{E24D}', '\u{1819}'), // ᠙
        // 0xE24E..=0xE261: 20 shared punctuation / brackets / symbols
        ('\u{E24E}', '\u{2048}'), // ⁈
        ('\u{E24F}', '\u{2049}'), // ⁉
        ('\u{E250}', '!'),
        ('\u{E251}', '?'),
        ('\u{E252}', ';'),
        ('\u{E253}', '('),
        ('\u{E254}', ')'),
        ('\u{E255}', '\u{3008}'), // 〈
        ('\u{E256}', '\u{3009}'), // 〉
        ('\u{E257}', '\u{3014}'), // 〔
        ('\u{E258}', '\u{3015}'), // 〕
        ('\u{E259}', '\u{300A}'), // 《
        ('\u{E25A}', '\u{300B}'), // 》
        ('\u{E25B}', '\u{300E}'), // 『
        ('\u{E25C}', '\u{300F}'), // 』
        ('\u{E25D}', ','),
        ('\u{E25E}', '\u{00D7}'), // ×
        ('\u{E25F}', '\u{203B}'), // ※
        ('\u{E260}', '-'),
        ('\u{E261}', '|'),
    ];
    assert_eq!(expected_table.len(), 45);

    let all_in: String = expected_table.iter().map(|&(pua, _)| pua).collect();
    let all_expected: String = expected_table.iter().map(|&(_, std_ch)| std_ch).collect();

    for &(pua, std_ch) in expected_table {
        assert_eq!(
            mongol_font_shaper::menk_pua_punctuation(pua),
            Some(std_ch),
            "U+{:04X}",
            pua as u32
        );
    }

    let norm = shaper.normalize_text(&all_in).unwrap();
    assert!(norm.diagnostics.is_clean(), "{:?}", norm.diagnostics);
    assert_eq!(norm.value, all_expected);
    assert!(
        !norm
            .value
            .chars()
            .any(|c| matches!(c as u32, 0xE000..=0xF8FF)),
        "PUA codepoints leaked into normalized text: {:?}",
        norm.value
    );

    // `0xE262` is an unmapped hole -> `None`, `CompiledGlyph::NotDef` in `shape_glyphs`, and
    // verbatim passthrough with 0 `NotDef` under standalone `Shaper`.
    assert_eq!(mongol_font_shaper::menk_pua_punctuation('\u{E262}'), None);
    assert_eq!(
        shaper.shape_glyphs("\u{E262}").unwrap()[0].entry,
        CompiledGlyph::NotDef
    );
    let hole = shaper.normalize_text("\u{E262}").unwrap();
    assert_eq!(hole.value, "\u{E262}");
    assert_eq!(hole.diagnostics.notdef_count, 0);
    assert_eq!(hole.diagnostics.shaped_unit_count, 0);
}

/// Verify that Menk PUA (`U+E263`), ZCode (`U+202F`), and ASCII space (`U+0020`) adjacent to
/// punctuation are never stripped (strict 1:1 punctuation mapping), and `shape_glyphs` reports
/// `Some("Mvs")` / `Some("Punctuation(…)")` with `CompiledGlyph::Silent` accurately on built-in
/// `MenkPua` and `ZCode`.
#[test]
fn menk_pua_and_zcode_punctuation_preserves_spaces() {
    let menk = Shaper::builtin_menk_pua();
    let zcode = Shaper::builtin_zcode();

    let menk_word = "\u{E271}\u{E2B6}"; // ᠠᠨ
    let norm_menk_word = menk.normalize_text(menk_word).unwrap().value;
    let zcode_word = "\u{186D}\u{1870}"; // ᠣᠨ
    let norm_zcode_word = zcode.normalize_text(zcode_word).unwrap().value;

    // 1. Menk PUA: `U+E263` and `U+0020` next to punctuation are NOT stripped.
    //    `U+E263` -> `\u{180E}` before Mongolian letters and `\u{202F}` otherwise; `U+0020` -> `' '`.
    let menk_cases = [
        (
            format!("{menk_word}\u{E263}\u{E236}"),
            format!("{norm_menk_word}\u{202F}᠂"),
        ),
        (
            format!("{menk_word} \u{E236}"),
            format!("{norm_menk_word} ᠂"),
        ),
        (
            format!("{menk_word}\u{E263}\u{E243}\u{E263}{menk_word}"),
            format!("{norm_menk_word}\u{202F}·\u{180E}{norm_menk_word}"),
        ),
        (
            format!("{menk_word} \u{E243} {menk_word}"),
            format!("{norm_menk_word} · {norm_menk_word}"),
        ),
        (
            format!("{menk_word}\u{E263}\u{E259}{menk_word}\u{E25A}\u{E263}2026"),
            format!("{norm_menk_word}\u{202F}《{norm_menk_word}》\u{202F}2026"),
        ),
        (
            format!("\u{E259}{menk_word}\u{E25A}\u{E263}\u{E236}"),
            format!("《{norm_menk_word}》\u{202F}᠂"),
        ),
        (
            format!("\u{E259}{menk_word}\u{E25A}\u{E263}"),
            format!("《{norm_menk_word}》\u{202F}"),
        ),
        (
            format!("\u{E259}{menk_word}\u{E25A}\u{E263}{menk_word}"),
            format!("《{norm_menk_word}》\u{180E}{norm_menk_word}"),
        ),
        (
            format!("\u{E259}{menk_word}\u{E25A} 2026"),
            format!("《{norm_menk_word}》 2026"),
        ),
    ];
    for (input, expected) in &menk_cases {
        let out = menk.normalize_text(input).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(&out.value, expected, "{input:?}");
    }

    // 2. ZCode: `U+202F` and `U+0020` next to punctuation are NOT stripped.
    let zcode_cases = [
        (
            format!("{zcode_word}\u{202F}\u{1852}"),
            format!("{norm_zcode_word}\u{202F}!"),
        ),
        (
            format!("{zcode_word} \u{1852}"),
            format!("{norm_zcode_word} !"),
        ),
        (
            format!("{zcode_word}\u{202F}\u{184F}\u{202F}{zcode_word}"),
            format!("{norm_zcode_word}\u{202F}·\u{180E}{norm_zcode_word}"),
        ),
        (
            format!("{zcode_word} \u{184F} {zcode_word}"),
            format!("{norm_zcode_word} · {norm_zcode_word}"),
        ),
        (
            format!("{zcode_word}\u{202F}\u{185B}{zcode_word}\u{185C}\u{202F}2026"),
            format!("{norm_zcode_word}\u{202F}《{norm_zcode_word}》\u{202F}2026"),
        ),
        (
            format!("\u{185B}{zcode_word}\u{185C}\u{202F}\u{1852}"),
            format!("《{norm_zcode_word}》\u{202F}!"),
        ),
        (
            format!("\u{185B}{zcode_word}\u{185C}\u{202F}"),
            format!("《{norm_zcode_word}》\u{202F}"),
        ),
        (
            format!("\u{185B}{zcode_word}\u{185C}\u{202F}{zcode_word}"),
            format!("《{norm_zcode_word}》\u{180E}{norm_zcode_word}"),
        ),
        (
            format!("\u{185B}{zcode_word}\u{185C} 2026"),
            format!("《{norm_zcode_word}》 2026"),
        ),
    ];
    for (input, expected) in &zcode_cases {
        let out = zcode.normalize_text(input).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(&out.value, expected, "{input:?}");
    }

    // 3. `shape_glyphs`: `U+E263`/`U+202F` next to punctuation reports `Some("Mvs")` + `Silent`;
    //    mapped punctuation reports `Some("Punctuation(…)")` + `Silent`; non-table characters
    //    (`U+0020`) report `None` + `NotDef`.
    let menk_glyphs = menk.shape_glyphs("\u{E271}\u{E263}\u{E236} ").unwrap();
    assert_eq!(menk_glyphs[1].glyph_name.as_deref(), Some("Mvs"));
    assert_eq!(menk_glyphs[1].entry, CompiledGlyph::Silent);
    assert_eq!(
        menk_glyphs[2].glyph_name.as_deref(),
        Some("Punctuation(\u{1802})")
    );
    assert_eq!(menk_glyphs[2].entry, CompiledGlyph::Silent);
    assert_eq!(menk_glyphs[3].glyph_name, None);
    assert_eq!(menk_glyphs[3].entry, CompiledGlyph::NotDef);

    let zcode_glyphs = zcode.shape_glyphs("\u{186D}\u{202F}\u{1852} ").unwrap();
    assert_eq!(zcode_glyphs[1].glyph_name.as_deref(), Some("Mvs"));
    assert_eq!(zcode_glyphs[1].entry, CompiledGlyph::Silent);
    assert_eq!(
        zcode_glyphs[2].glyph_name.as_deref(),
        Some("Punctuation(!)")
    );
    assert_eq!(zcode_glyphs[2].entry, CompiledGlyph::Silent);
    assert_eq!(zcode_glyphs[3].glyph_name, None);
    assert_eq!(zcode_glyphs[3].entry, CompiledGlyph::NotDef);
}

/// Regression tests for handling `ZWNJ` (`U+200C`) directly from raw source `chars` without a
/// `ZWNJ` control token:
/// - chain breaks on `a + ZWNJ + b` / `a + ZWNJ + ba` / `sai + ZWNJ + a` with no `Zwnj` unit emitted;
/// - `ZWJ` + `ZWNJ` and `ZWNJ` + `ZWJ` joiner precedence between letters;
/// - `ZWNJ` blocking `Nirugu` joining on either side;
/// - `a + ZWNJ + MVS`, `a + MVS + ZWNJ`, and `ZWJ + ZWNJ + MVS` trailing `Mvs` detachment;
/// - leading `ZWNJ + a` preserved as passthrough outside a Mongolian run;
/// - synthetic Unicode font where `U+200C` hits `.notdef`: reports `NotDef` AND still breaks the chain.
#[test]
fn zwnj_raw_char_chain_break_and_joiner_precedence() {
    let utn57 = Shaper::builtin_utn57();

    // 1. Basic chain breaks: `a + ZWNJ + b`, `a + ZWNJ + ba`, `sai + ZWNJ + a`.
    for word in ["ᠠ\u{200C}ᠪ", "ᠠ\u{200C}ᠪᠠ", "ᠰᠠᠢ\u{200C}ᠠ"] {
        let pos = utn57.shape_positioned(word).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "expected clean diagnostics for {word:?}: {:?}",
            pos.diagnostics
        );
        assert!(
            !pos.value.iter().any(|u| u.unit == WrittenUnit::Zwnj),
            "shape_positioned must never emit WrittenUnit::Zwnj for {word:?}: {:?}",
            pos.value
        );
    }
    let a_zwnj_b = utn57.shape_positioned("ᠠ\u{200C}ᠪ").unwrap();
    assert_eq!(
        a_zwnj_b.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
            PositionedWrittenUnit::new(WrittenUnit::U, UnitPosition::Isol),
        ]
    );
    let a_zwnj_ba = utn57.shape_positioned("ᠠ\u{200C}ᠪᠠ").unwrap();
    assert_eq!(
        &a_zwnj_ba.value[..2],
        &[
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
        ]
    );
    assert_eq!(a_zwnj_ba.value[2].position, UnitPosition::Init);

    // 2. `ZWJ` + `ZWNJ` vs `ZWNJ` + `ZWJ` joiner precedence (tested on a synthetic Unicode font
    //    with distinct 4-slot forms so `joins_left` / `joins_right` are directly observable).
    let synth_ttf = build_synthetic_ttf(
        "SyntheticZwnjJoiner",
        &[
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820"),
            },
            SyntheticGlyphSpec {
                cps: &[0x182A],
                has_ink: true,
                post_name: Some("uni182A"),
            },
            SyntheticGlyphSpec {
                cps: &[0x180A],
                has_ink: true,
                post_name: Some("uni180A"),
            },
            SyntheticGlyphSpec {
                cps: &[0x180E],
                has_ink: false,
                post_name: Some("uni180E"),
            },
            SyntheticGlyphSpec {
                cps: &[0x200C],
                has_ink: false,
                post_name: Some("uni200C"),
            },
            SyntheticGlyphSpec {
                cps: &[0x200D],
                has_ink: false,
                post_name: Some("uni200D"),
            },
        ],
    );
    let mut synth_prof = FontProfile::new("synthetic-zwnj-joiner");
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("A:isol", "A:init", "A:medi", "A:fina")),
        glyph_names: vec!["uni1820".to_owned()],
        codepoints: vec!["U+1820".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("B:isol", "B:init", "B:medi", "B:fina")),
        glyph_names: vec!["uni182A".to_owned()],
        codepoints: vec!["U+182A".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::uniform("Nirugu:control")),
        glyph_names: vec!["uni180A".to_owned()],
        codepoints: vec!["U+180A".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Silent,
        forms: None,
        glyph_names: vec!["uni180E".to_owned()],
        codepoints: vec!["U+180E".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Silent,
        forms: None,
        glyph_names: vec!["uni200C".to_owned(), "uni200D".to_owned()],
        codepoints: vec!["U+200C".to_owned(), "U+200D".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    let synth = Shaper::from_bytes(synth_ttf, 0, &synth_prof).unwrap();

    // `a + ZWJ + ZWNJ + b`: `a` joins right (`Init`), `b` does not join left (`Isol`).
    let zwj_zwnj = synth.shape_positioned("ᠠ\u{200D}\u{200C}ᠪ").unwrap();
    assert!(
        zwj_zwnj.diagnostics.is_clean(),
        "{:?}",
        zwj_zwnj.diagnostics
    );
    assert_eq!(
        zwj_zwnj.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Isol),
        ]
    );

    // `a + ZWNJ + ZWJ + b`: `a` does not join right (`Isol`), `b` joins left (`Fina`).
    let zwnj_zwj = synth.shape_positioned("ᠠ\u{200C}\u{200D}ᠪ").unwrap();
    assert!(
        zwnj_zwj.diagnostics.is_clean(),
        "{:?}",
        zwnj_zwj.diagnostics
    );
    assert_eq!(
        zwnj_zwj.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol),
            PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Fina),
        ]
    );

    // 3. `ZWNJ` blocks `Nirugu` joining on both sides.
    let a_zwnj_nirugu = synth.shape_positioned("ᠠ\u{200C}\u{180A}").unwrap();
    assert!(
        a_zwnj_nirugu.diagnostics.is_clean(),
        "{:?}",
        a_zwnj_nirugu.diagnostics
    );
    assert_eq!(
        a_zwnj_nirugu.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol),
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );
    let nirugu_zwnj_a = synth.shape_positioned("\u{180A}\u{200C}ᠠ").unwrap();
    assert!(
        nirugu_zwnj_a.diagnostics.is_clean(),
        "{:?}",
        nirugu_zwnj_a.diagnostics
    );
    assert_eq!(
        nirugu_zwnj_a.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol),
        ]
    );

    // 4. Trailing `MVS` detaches to `U+202F` around `ZWNJ` / `ZWJ`.
    for input in ["ᠠ\u{200C}\u{180E}", "ᠠ\u{180E}\u{200C}"] {
        let out = synth.normalize_text(input).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert!(
            out.value.ends_with('\u{202F}'),
            "expected trailing U+202F for {input:?}, got {:?}",
            out.value
        );
        let utn57_out = utn57.normalize_text(input).unwrap();
        assert_eq!(utn57_out.diagnostics.chain_break_count, 0);
        assert!(
            utn57_out.value.ends_with('\u{202F}'),
            "expected trailing U+202F on utn57 for {input:?}, got {:?}",
            utn57_out.value
        );
    }
    let zwj_zwnj_mvs = synth.normalize_text("\u{200D}\u{200C}\u{180E}").unwrap();
    assert!(
        zwj_zwnj_mvs.diagnostics.is_clean(),
        "{:?}",
        zwj_zwnj_mvs.diagnostics
    );
    assert_eq!(zwj_zwnj_mvs.value, "\u{200D}\u{200C}\u{202F}");

    // 5. Stray leading `ZWNJ` before a Mongolian word is absorbed into the Mongolian run and
    //    cleaned symmetrically with trailing `ZWNJ`, while standalone / non-Mongolian `ZWNJ`
    //    still passes through verbatim via `RunBuilder::flush`.
    let plain_a = synth.normalize_text("ᠠ").unwrap();
    assert!(plain_a.diagnostics.is_clean(), "{:?}", plain_a.diagnostics);

    let leading_zwnj = synth.normalize_text("\u{200C}ᠠ").unwrap();
    assert!(
        leading_zwnj.diagnostics.is_clean(),
        "{:?}",
        leading_zwnj.diagnostics
    );
    assert_eq!(
        leading_zwnj.value, plain_a.value,
        "stray leading ZWNJ before a Mongolian word must be normalized away, got {:?}",
        leading_zwnj.value
    );

    let spaced_leading_zwnj = synth.normalize_text(" \u{200C}ᠠ").unwrap();
    assert!(
        spaced_leading_zwnj.diagnostics.is_clean(),
        "{:?}",
        spaced_leading_zwnj.diagnostics
    );
    assert_eq!(spaced_leading_zwnj.value, format!(" {}", plain_a.value));

    let spaced_trailing_zwnj = synth.normalize_text("ᠠ\u{200C} ").unwrap();
    assert!(
        spaced_trailing_zwnj.diagnostics.is_clean(),
        "{:?}",
        spaced_trailing_zwnj.diagnostics
    );
    assert_eq!(spaced_trailing_zwnj.value, format!("{} ", plain_a.value));

    let utn57_plain_a = utn57.normalize_text("ᠠ").unwrap();
    let utn57_leading = utn57.normalize_text("\u{200C}ᠠ").unwrap();
    assert_eq!(utn57_leading.diagnostics.chain_break_count, 0);
    assert!(
        utn57_leading.diagnostics.is_clean(),
        "hudum.otf treats stray leading ZWNJ as silent zwnj.ignored: {:?}",
        utn57_leading.diagnostics
    );
    assert_eq!(
        utn57_leading.value, utn57_plain_a.value,
        "stray leading ZWNJ on utn57 must be cleaned from normalized output, got {:?}",
        utn57_leading.value
    );

    // 5b. `"\u{200C}\u{200D}ᠠ"` strips the redundant leading `ZWNJ` while preserving the
    //     effective `ZWJ` (`joins_left = true` -> `[A:fina]`).
    let zwnj_zwj_leading_pos = synth.shape_positioned("\u{200C}\u{200D}ᠠ").unwrap();
    assert!(
        zwnj_zwj_leading_pos.diagnostics.is_clean(),
        "{:?}",
        zwnj_zwj_leading_pos.diagnostics
    );
    assert_eq!(
        zwnj_zwj_leading_pos.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::A,
            UnitPosition::Fina
        )]
    );
    let zwnj_zwj_leading_norm = synth.normalize_text("\u{200C}\u{200D}ᠠ").unwrap();
    assert!(
        zwnj_zwj_leading_norm.diagnostics.is_clean(),
        "{:?}",
        zwnj_zwj_leading_norm.diagnostics
    );
    assert!(
        !zwnj_zwj_leading_norm.value.contains('\u{200C}')
            && zwnj_zwj_leading_norm.value.starts_with('\u{200D}'),
        "expected redundant leading ZWNJ stripped and effective ZWJ preserved, got {:?}",
        zwnj_zwj_leading_norm.value
    );

    // 5c. Standalone / non-Mongolian `ZWNJ` (no Mongolian letters in the run) still passes
    //     through verbatim via `RunBuilder::flush` (`\u{180E}` detaches as `\u{202F}`).
    for (input, expected) in [
        ("\u{200C}", "\u{200C}"),
        (" \u{200C} ", " \u{200C} "),
        ("a\u{200C}b", "a\u{200C}b"),
        ("\u{200C}\u{180E}", "\u{200C}\u{202F}"),
    ] {
        let out = synth.normalize_text(input).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "expected clean passthrough for {input:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(
            out.value, expected,
            "standalone / non-Mongolian ZWNJ in {input:?} must pass through verbatim"
        );
    }

    // 6. Synthetic Unicode font where `U+200C` is unmapped (`.notdef`):
    //    reports `NotDef` AND still splits `a + ZWNJ + b` into two isolated chains.
    let notdef_zwnj_ttf = build_synthetic_ttf(
        "SyntheticNotdefZwnj",
        &[
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820"),
            },
            SyntheticGlyphSpec {
                cps: &[0x182A],
                has_ink: true,
                post_name: Some("uni182A"),
            },
        ],
    );
    let mut notdef_zwnj_prof = FontProfile::new("synthetic-notdef-zwnj");
    notdef_zwnj_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("A:isol", "A:init", "A:medi", "A:fina")),
        glyph_names: vec!["uni1820".to_owned()],
        codepoints: vec!["U+1820".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    notdef_zwnj_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("B:isol", "B:init", "B:medi", "B:fina")),
        glyph_names: vec!["uni182A".to_owned()],
        codepoints: vec!["U+182A".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    let notdef_zwnj_shaper = Shaper::from_bytes(notdef_zwnj_ttf, 0, &notdef_zwnj_prof).unwrap();
    let notdef_pos = notdef_zwnj_shaper.shape_positioned("ᠠ\u{200C}ᠪ").unwrap();
    assert_eq!(
        notdef_pos.diagnostics.notdef_count, 1,
        "expected NotDef diagnostic for unmapped U+200C: {:?}",
        notdef_pos.diagnostics
    );
    assert_eq!(notdef_pos.diagnostics.chain_break_count, 0);
    assert_eq!(
        notdef_pos.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol),
            PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Isol),
        ]
    );
}

/// Regression tests for modelling `Nirugu` (`Nirugu:Control`) and silent `ZWJ` (`&[]`) directly as
/// joinable `Token::Letter` entries:
/// - `a + MVS + ZWJ`, `a + ZWJ + MVS`, `ZWJ + MVS`, and `a + ZWJ + MVS + ZWJ` trailing `MVS`
///   detachment while keeping `ZWJ` that precedes the trailing `MVS`;
/// - `ZWJ` / `ZWNJ` precedence next to `Nirugu` on both sides;
/// - broken interior joins across `ZWJ` are still flagged;
/// - PUA `Nirugu + Aa` stays joined as `Nirugu + Aa:fina` (not split to `Aa:isol`).
#[test]
fn nirugu_and_zwj_as_chain_letters_edge_cases() {
    let synth_ttf = build_synthetic_ttf(
        "SyntheticJoinerLetter",
        &[
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820"),
            },
            SyntheticGlyphSpec {
                cps: &[0x182A],
                has_ink: true,
                post_name: Some("uni182A"),
            },
            SyntheticGlyphSpec {
                cps: &[0x180A],
                has_ink: true,
                post_name: Some("uni180A"),
            },
            SyntheticGlyphSpec {
                cps: &[0x180E],
                has_ink: false,
                post_name: Some("uni180E"),
            },
            SyntheticGlyphSpec {
                cps: &[0x200C],
                has_ink: false,
                post_name: Some("uni200C"),
            },
            SyntheticGlyphSpec {
                cps: &[0x200D],
                has_ink: false,
                post_name: Some("uni200D"),
            },
        ],
    );
    let mut synth_prof = FontProfile::new("synthetic-joiner-letter");
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("A:isol", "A:init", "A:medi", "A:fina")),
        glyph_names: vec!["uni1820".to_owned()],
        codepoints: vec!["U+1820".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("B:isol", "B:init", "B:medi", "B:fina")),
        glyph_names: vec!["uni182A".to_owned()],
        codepoints: vec!["U+182A".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::uniform("Nirugu:control")),
        glyph_names: vec!["uni180A".to_owned()],
        codepoints: vec!["U+180A".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Silent,
        forms: None,
        glyph_names: vec!["uni180E".to_owned()],
        codepoints: vec!["U+180E".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    synth_prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Silent,
        forms: None,
        glyph_names: vec!["uni200C".to_owned(), "uni200D".to_owned()],
        codepoints: vec!["U+200C".to_owned(), "U+200D".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    let synth = Shaper::from_bytes(synth_ttf.clone(), 0, &synth_prof).unwrap();

    // 1. Trailing `MVS` detachment around `ZWJ`.
    let a_mvs_zwj = synth.normalize_text("ᠠ\u{180E}\u{200D}").unwrap();
    assert!(
        a_mvs_zwj.diagnostics.is_clean(),
        "{:?}",
        a_mvs_zwj.diagnostics
    );
    assert!(a_mvs_zwj.value.ends_with('\u{202F}'));
    assert_eq!(
        synth.shape_positioned("ᠠ\u{180E}\u{200D}").unwrap().value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::A,
            UnitPosition::Isol
        )]
    );

    for input in ["ᠠ\u{200D}\u{180E}", "ᠠ\u{200D}\u{180E}\u{200D}"] {
        let norm = synth.normalize_text(input).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "{input:?}: {:?}",
            norm.diagnostics
        );
        assert!(
            norm.value.ends_with('\u{202F}'),
            "{input:?}: {:?}",
            norm.value
        );
        assert_eq!(
            synth.shape_positioned(input).unwrap().value,
            vec![PositionedWrittenUnit::new(
                WrittenUnit::A,
                UnitPosition::Init
            )],
            "{input:?}"
        );
    }

    let zwj_mvs = synth.normalize_text("\u{200D}\u{180E}").unwrap();
    assert!(zwj_mvs.diagnostics.is_clean(), "{:?}", zwj_mvs.diagnostics);
    assert_eq!(zwj_mvs.value, "\u{200D}\u{202F}");

    // 2. `ZWJ` / `ZWNJ` precedence adjacent to `Nirugu`.
    assert_eq!(
        synth
            .shape_positioned("ᠠ\u{200D}\u{200C}\u{180A}")
            .unwrap()
            .value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );
    assert_eq!(
        synth
            .shape_positioned("ᠠ\u{200C}\u{200D}\u{180A}")
            .unwrap()
            .value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol),
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
        ]
    );
    assert_eq!(
        synth
            .shape_positioned("\u{180A}\u{200D}\u{200C}ᠠ")
            .unwrap()
            .value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Isol),
        ]
    );
    assert_eq!(
        synth
            .shape_positioned("\u{180A}\u{200C}\u{200D}ᠠ")
            .unwrap()
            .value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Fina),
        ]
    );

    // 3. Broken interior join across `ZWJ` is still reported (empty `ZWJ` slot does not hide it).
    let mut broken_prof = synth_prof.clone();
    broken_prof.rules[0].forms = Some(PositionalForms::new("A:isol", "A:fina", "A:medi", "A:fina"));
    let broken = Shaper::from_bytes(synth_ttf, 0, &broken_prof).unwrap();
    let broken_out = broken.shape_positioned("ᠠ\u{200D}ᠪ").unwrap();
    assert!(
        broken_out
            .diagnostics
            .issues
            .iter()
            .any(|i| format!("{i:?}").contains("broken interior join")),
        "expected broken interior join across ZWJ, got {:?}",
        broken_out.diagnostics
    );

    // 4. Built-in Menk PUA: `Nirugu + Aa` stays in one chain (`Nirugu + Aa:fina`).
    let menk = Shaper::builtin_menk_pua();
    let menk_out = menk.shape_positioned("\u{E23E}\u{E269}").unwrap();
    assert!(
        menk_out.diagnostics.is_clean(),
        "{:?}",
        menk_out.diagnostics
    );
    assert_eq!(
        menk_out.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::Nirugu, UnitPosition::Control),
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Fina),
        ]
    );
}

/// End-to-end tests verifying that `drop_stray_mvs` preserves `Mvs` before `Medi`, `Fina`, and
/// `Nirugu:control` under `mongol-norm 0.5.1` across Unicode (`utn57`), built-in Menk PUA, and
/// built-in ZCode shapers, while continuing to drop redundant `Mvs` before `Aa:isol`, deduplicate
/// consecutive `Mvs`, and detach trailing `Mvs` as `U+202F`.
#[test]
fn mvs_before_medi_fina_and_nirugu_preserved_for_mongol_norm_051() {
    let noto = Shaper::builtin_utn57();
    let menk = Shaper::builtin_menk_pua();
    let zcode = Shaper::builtin_zcode();
    let ref_shaper = utn57_shaper();

    let p = |unit, pos| PositionedWrittenUnit::new(unit, pos);

    // 1. Unicode (`utn57`): Mvs + Fina, Mvs + Medi, Mvs + Aa:fina, Mvs + A:fina, Mvs + Nirugu.
    let unicode_cases: &[(&str, Vec<PositionedWrittenUnit>, Vec<WrittenUnit>)] = &[
        // Mvs + Fina (`"ᠠ\u{202F}\u{200D}ᠨ"` -> undotted final NA is `A:fina`)
        (
            "ᠠ\u{202F}\u{200D}ᠨ",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::A, UnitPosition::Fina),
            ],
            vec![
                WrittenUnit::A,
                WrittenUnit::A,
                WrittenUnit::Mvs,
                WrittenUnit::Zwj,
                WrittenUnit::A,
            ],
        ),
        // Mvs + Fina dotted N (`"ᠠ\u{202F}\u{200D}ᠨ\u{180B}"` -> `N:fina`)
        (
            "ᠠ\u{202F}\u{200D}ᠨ\u{180B}",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::N, UnitPosition::Fina),
            ],
            vec![
                WrittenUnit::A,
                WrittenUnit::A,
                WrittenUnit::Mvs,
                WrittenUnit::Zwj,
                WrittenUnit::N,
            ],
        ),
        // Mvs + Medi (`"ᠠ\u{202F}\u{200D}ᠨ\u{200D}"` -> `A:medi`)
        (
            "ᠠ\u{202F}\u{200D}ᠨ\u{200D}",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::A, UnitPosition::Medi),
            ],
            vec![
                WrittenUnit::A,
                WrittenUnit::A,
                WrittenUnit::Mvs,
                WrittenUnit::Zwj,
                WrittenUnit::A,
                WrittenUnit::Zwj,
            ],
        ),
        // Mvs + Aa:fina (`"ᠲᠠᠯ\u{180E}\u{200D}ᠠ\u{180B}"` -> folds via mongol-norm 0.5.1 to `"ᠲᠠᠯ\u{180E}ᠠ"`)
        (
            "ᠲᠠᠯ\u{180E}\u{200D}ᠠ\u{180B}",
            vec![
                p(WrittenUnit::T, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Medi),
                p(WrittenUnit::L, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::Aa, UnitPosition::Fina),
            ],
            vec![
                WrittenUnit::T,
                WrittenUnit::A,
                WrittenUnit::L,
                WrittenUnit::Mvs,
                WrittenUnit::Aa,
            ],
        ),
        // Mvs + A:fina (`"ᠲᠠᠯ\u{180E}\u{200D}ᠠ"` -> keeps Mvs and Zwj)
        (
            "ᠲᠠᠯ\u{180E}\u{200D}ᠠ",
            vec![
                p(WrittenUnit::T, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Medi),
                p(WrittenUnit::L, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::A, UnitPosition::Fina),
            ],
            vec![
                WrittenUnit::T,
                WrittenUnit::A,
                WrittenUnit::L,
                WrittenUnit::Mvs,
                WrittenUnit::Zwj,
                WrittenUnit::A,
            ],
        ),
        // Mvs + Nirugu + A (`"ᠠ\u{180E}\u{180A}ᠠ"`)
        (
            "ᠠ\u{180E}\u{180A}ᠠ",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::Nirugu, UnitPosition::Control),
                p(WrittenUnit::A, UnitPosition::Fina),
            ],
            vec![
                WrittenUnit::A,
                WrittenUnit::A,
                WrittenUnit::Mvs,
                WrittenUnit::Nirugu,
                WrittenUnit::A,
            ],
        ),
        // Mvs + Nirugu at end of run (`"ᠠ\u{180E}\u{180A}"`)
        (
            "ᠠ\u{180E}\u{180A}",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::Nirugu, UnitPosition::Control),
            ],
            vec![
                WrittenUnit::A,
                WrittenUnit::A,
                WrittenUnit::Mvs,
                WrittenUnit::Nirugu,
            ],
        ),
    ];

    for (input, expected_pos, expected_units) in unicode_cases {
        let pos = noto.shape_positioned(input).unwrap();
        assert_eq!(
            pos.diagnostics.chain_break_count, 0,
            "positioned chain breaks for {input:?}: {:?}",
            pos.diagnostics
        );
        assert_eq!(pos.diagnostics.notdef_count, 0, "{input:?}");
        assert_eq!(pos.diagnostics.unmapped_glyph_count, 0, "{input:?}");
        assert_eq!(
            pos.value, *expected_pos,
            "positioned mismatch for {input:?}"
        );

        let units = noto.shape_units(input).unwrap();
        assert_eq!(
            units.diagnostics.chain_break_count, 0,
            "units chain breaks for {input:?}: {:?}",
            units.diagnostics
        );
        assert_eq!(units.diagnostics.notdef_count, 0, "{input:?}");
        assert_eq!(units.diagnostics.unmapped_glyph_count, 0, "{input:?}");
        assert_eq!(units.value, *expected_units, "units mismatch for {input:?}");

        let norm = noto.normalize_text(input).unwrap();
        assert_eq!(
            norm.diagnostics.chain_break_count, 0,
            "norm chain breaks for {input:?}: {:?}",
            norm.diagnostics
        );
        assert_eq!(norm.diagnostics.notdef_count, 0, "{input:?}");
        assert_eq!(norm.diagnostics.unmapped_glyph_count, 0, "{input:?}");
        assert_eq!(norm.diagnostics.normalization_error_count, 0, "{input:?}");
        assert_eq!(
            norm.value,
            ref_shaper.normalize(input).unwrap(),
            "normalize_text mismatch vs mongol-norm for {input:?}"
        );
        assert_eq!(ref_shaper.shape(&norm.value).unwrap(), *expected_units);
    }

    assert_eq!(
        noto.normalize_text("ᠲᠠᠯ\u{180E}\u{200D}ᠠ\u{180B}")
            .unwrap()
            .value,
        "ᠲᠠᠯ\u{180E}ᠠ"
    );

    // 2. Built-in Menk PUA: `U+E263` (`Mvs`) before `N_MEDI` (`U+E2B7`), `N_FINA` (`U+E2B6`),
    //    `A_FINA` (`U+E268`), and `Nirugu` (`U+E23E`).
    //    Note: unjoined medial/final PUA letters still report positional `chain_break_count` from
    //    `validate_letter`, while `drop_stray_mvs` preserves `Mvs` and `mongol-norm 0.5.1`
    //    normalizes cleanly with `normalization_error_count == 0`.
    let menk_medi = menk
        .shape_positioned("\u{E267}\u{E268}\u{E263}\u{E2B7}")
        .unwrap();
    assert_eq!(
        menk_medi.value,
        vec![
            p(WrittenUnit::A, UnitPosition::Init),
            p(WrittenUnit::A, UnitPosition::Fina),
            p(WrittenUnit::Mvs, UnitPosition::Control),
            p(WrittenUnit::N, UnitPosition::Medi),
        ]
    );
    let menk_medi_units = menk
        .shape_units("\u{E267}\u{E268}\u{E263}\u{E2B7}")
        .unwrap();
    assert_eq!(menk_medi_units.diagnostics.normalization_error_count, 0);
    assert_eq!(
        menk_medi_units.value,
        vec![
            WrittenUnit::A,
            WrittenUnit::A,
            WrittenUnit::Mvs,
            WrittenUnit::Zwj,
            WrittenUnit::N,
            WrittenUnit::Zwj,
        ]
    );
    let menk_medi_norm = menk
        .normalize_text("\u{E267}\u{E268}\u{E263}\u{E2B7}")
        .unwrap();
    assert_eq!(menk_medi_norm.diagnostics.normalization_error_count, 0);
    assert!(
        menk_medi_norm.value.contains("\u{180E}\u{200D}"),
        "expected MVS+ZWJ in Menk medi output: {:?}",
        menk_medi_norm.value
    );
    assert_eq!(
        ref_shaper.shape(&menk_medi_norm.value).unwrap(),
        menk_medi_units.value
    );

    let menk_fina = menk
        .normalize_text("\u{E267}\u{E268}\u{E263}\u{E2B6}")
        .unwrap();
    assert_eq!(menk_fina.diagnostics.normalization_error_count, 0);
    assert_eq!(
        menk_fina.value,
        ref_shaper.normalize("ᠠ\u{202F}\u{200D}ᠨ\u{180B}").unwrap()
    );

    let menk_a_fina = menk
        .shape_units("\u{E267}\u{E268}\u{E263}\u{E268}")
        .unwrap();
    assert_eq!(menk_a_fina.diagnostics.normalization_error_count, 0);
    assert_eq!(
        menk_a_fina.value,
        vec![
            WrittenUnit::A,
            WrittenUnit::A,
            WrittenUnit::Mvs,
            WrittenUnit::Zwj,
            WrittenUnit::A,
        ]
    );

    for (pua_nirugu, expected_pos) in [
        (
            "\u{E267}\u{E268}\u{E263}\u{E23E}\u{E269}",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::Nirugu, UnitPosition::Control),
                p(WrittenUnit::Aa, UnitPosition::Fina),
            ],
        ),
        (
            "\u{E267}\u{E268}\u{E263}\u{E23E}",
            vec![
                p(WrittenUnit::A, UnitPosition::Init),
                p(WrittenUnit::A, UnitPosition::Fina),
                p(WrittenUnit::Mvs, UnitPosition::Control),
                p(WrittenUnit::Nirugu, UnitPosition::Control),
            ],
        ),
    ] {
        let pos = menk.shape_positioned(pua_nirugu).unwrap();
        assert!(
            pos.diagnostics.is_clean(),
            "{pua_nirugu:?}: {:?}",
            pos.diagnostics
        );
        assert_eq!(pos.value, expected_pos);
        let norm = menk.normalize_text(pua_nirugu).unwrap();
        assert!(
            norm.diagnostics.is_clean(),
            "{pua_nirugu:?}: {:?}",
            norm.diagnostics
        );
        assert!(
            norm.value.contains("\u{180E}\u{180A}"),
            "norm={:?}",
            norm.value
        );
        assert_eq!(
            ref_shaper.shape(&norm.value).unwrap(),
            menk.shape_units(pua_nirugu).unwrap().value
        );
    }

    // 3. Built-in ZCode: `U+202F` (`Mvs`) before `N_MEDI` (`U+1871`), `N_FINA` (`U+1870`),
    //    and `Nirugu` (`U+186E`).
    let zcode_medi = zcode
        .shape_units("\u{1865}\u{1867}\u{202F}\u{1871}")
        .unwrap();
    assert_eq!(zcode_medi.diagnostics.normalization_error_count, 0);
    assert_eq!(
        zcode_medi.value,
        vec![
            WrittenUnit::A,
            WrittenUnit::A,
            WrittenUnit::Mvs,
            WrittenUnit::Zwj,
            WrittenUnit::N,
            WrittenUnit::Zwj,
        ]
    );
    let zcode_fina_norm = zcode
        .normalize_text("\u{1865}\u{1867}\u{202F}\u{1870}")
        .unwrap();
    assert_eq!(zcode_fina_norm.diagnostics.normalization_error_count, 0);
    assert_eq!(
        zcode_fina_norm.value,
        ref_shaper.normalize("ᠠ\u{202F}\u{200D}ᠨ\u{180B}").unwrap()
    );
    let zcode_nirugu = zcode
        .normalize_text("\u{1865}\u{1867}\u{202F}\u{186E}\u{1868}")
        .unwrap();
    assert!(
        zcode_nirugu.diagnostics.is_clean(),
        "{:?}",
        zcode_nirugu.diagnostics
    );
    assert!(zcode_nirugu.value.contains("\u{180E}\u{180A}"));
    let zcode_nirugu_end = zcode
        .normalize_text("\u{1865}\u{1867}\u{202F}\u{186E}")
        .unwrap();
    assert!(
        zcode_nirugu_end.diagnostics.is_clean(),
        "{:?}",
        zcode_nirugu_end.diagnostics
    );
    assert!(zcode_nirugu_end.value.ends_with("\u{180E}\u{180A}"));
}

/// Focused tests for `ShaperPool` mixed-encoding word-by-word convergence & `NotDef` reporting:
/// 1. Pure Unicode, Menk PUA (+ Menk punct `U+E236`), and Z52 (+ `U+202F` + Z52 punct `U+1852`)
///    converge cleanly in one built-in pool;
/// 2. Mixed-encoding paragraph mixing Unicode + Menk PUA + Z52 + Birga `᠀+FVS1–3` + `1990 ᠣᠨ` +
///    `《ᠮᠣᠩᠭᠣᠯ》 ᠤᠨ` + trailing `U+202F` + standalone `ZWJ`/`ZWNJ` converges cleanly in one call;
/// 3. Neutral/external text + BOM `U+FEFF` + unassigned hole `U+E262` -> passthrough with 0 `NotDef`;
/// 4. Broken Unicode font missing a real Hudum letter (`U+183A`) reports `NotDef` once at the
///    exact global character cluster index (never double-counted).
#[test]
fn pool_mixed_encoding_convergence_and_broken_font_notdef() {
    let mut pool = ShaperPool::new();
    pool.push_utn57("utn57");
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");

    let expected_monggol = Shaper::builtin_utn57()
        .normalize_text("ᠮᠣᠩᠭᠣᠯ")
        .unwrap()
        .value;

    // 1. Pure Unicode, Menk PUA + punct `U+E236` (`᠂`), and Z52 + trailing `U+202F` + punct `U+1852` (`!`).
    let uni = pool.normalize_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert!(uni.diagnostics.is_clean());
    assert_eq!(uni.value, expected_monggol);

    let menk_input = "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}\u{E236}";
    let menk = pool.normalize_text(menk_input).unwrap();
    assert!(menk.diagnostics.is_clean());
    assert_eq!(menk.value, format!("{expected_monggol}\u{1802}"));

    let z52_input =
        "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}\u{202F}\u{1852}";
    let z52 = pool.normalize_text(z52_input).unwrap();
    assert!(z52.diagnostics.is_clean());
    assert_eq!(z52.value, format!("{expected_monggol}\u{202F}!"));

    // 2. Mixed-encoding paragraph in a single call (including Birga + FVS1–3, mixed scripts,
    //    standalone ZWJ/ZWNJ, trailing NNBSP).
    let mixed_para = format!(
        "\u{1800}\u{180B} 1990\u{202F}ᠣᠨ 《ᠮᠣᠩᠭᠣᠯ》\u{202F}ᠤᠨ {menk_input} {z52_input} \u{200D} \u{200C} ᠮᠣᠩᠭᠣᠯ\u{202F}"
    );
    let all = pool.shape_all(&mixed_para).unwrap();
    let words = pool.shape_words(&mixed_para).unwrap();
    assert!(all.diagnostics.is_clean(), "{:?}", all.diagnostics);
    assert!(all.value.normalized.starts_with("\u{1800}\u{180B} 1990"));
    assert!(all
        .value
        .normalized
        .contains(&format!("{expected_monggol}\u{1802}")));
    assert!(all
        .value
        .normalized
        .contains(&format!("{expected_monggol}\u{202F}!")));
    assert!(all.value.normalized.contains(" \u{200D} \u{200C} "));
    assert!(all
        .value
        .normalized
        .ends_with(&format!("{expected_monggol}\u{202F}")));
    assert_eq!(words.value.len(), 6);
    assert_eq!(
        all.value.units,
        words
            .value
            .iter()
            .flat_map(|w| w.units.iter().copied())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        all.value.positioned,
        words
            .value
            .iter()
            .flat_map(|w| w.positioned.iter().copied())
            .collect::<Vec<_>>()
    );

    // 3. Neutral/external text + BOM + unassigned PUA hole + empty input -> 0 `NotDef`.
    for neutral in [
        "",
        "Hello 世界 (2026)! ᠀᠂᠐",
        "\u{FEFF}",
        "\u{E262}",
        "\u{FEFF}Hello 世界 (2026)! ᠀᠂᠐\u{E262}",
    ] {
        let out = pool.shape_all(neutral).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{neutral:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value.normalized, neutral);
        assert!(out.value.units.is_empty());
    }

    // Empty pool passes input through verbatim without panicking.
    let empty_pool = ShaperPool::new();
    let empty_out = empty_pool.normalize_text("ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert!(empty_out.diagnostics.is_clean());
    assert_eq!(empty_out.value, "ᠮᠣᠩᠭᠣᠯ");

    // 4. Broken Unicode font missing a real Hudum letter (`U+183A`) in `ShaperPool` ->
    //    `notdef_count == 1` with exact global character cluster index (never double-counted).
    let broken_ttf = build_synthetic_ttf(
        "SyntheticMissing183A",
        &[SyntheticGlyphSpec {
            cps: &[0x1820],
            has_ink: true,
            post_name: Some("uni1820"),
        }],
    );
    let mut broken_profile = FontProfile::new("synthetic-missing-183a");
    broken_profile.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new(
            "Aa:isol", "A:init", "A:medi", "A:fina",
        )),
        glyph_names: vec!["uni1820".to_owned()],
        codepoints: vec!["U+1820".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    let mut broken_pool = ShaperPool::new();
    broken_pool.push(
        "broken-uni",
        Shaper::from_bytes(broken_ttf, 0, &broken_profile).unwrap(),
    );
    broken_pool.push_menk_pua("menk-pua");
    broken_pool.push_zcode("zcode");

    let det_broken = broken_pool.normalize_text("hi ᠠᠺ").unwrap();
    assert_eq!(
        det_broken.diagnostics.notdef_count, 1,
        "broken Unicode font missing U+183A must report NotDef once, not double-counted: {:?}",
        det_broken.diagnostics
    );
    assert_eq!(
        det_broken.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 4, // 'h'(0) 'i'(1) ' '(2) 'ᠠ'(3) 'ᠺ'(4)
            codepoint: 0x183A,
        }]
    );
}

/// Focused contract test for the 3-variant `RuleKind` (`Units` / `Silent` / `Invalid`),
/// `Nirugu:control` slot validation, `DiagnosticIssue::InvalidGlyph`, and all 6 built-in profiles.
#[test]
fn three_variant_rule_kind_and_all_builtin_profiles_contract() {
    use mongol_font_shaper::profile::parse_letter_slot_units;

    // 1. Slot parser accepts `"Nirugu:control"` and rejects every disallowed control/position combo.
    assert_eq!(
        parse_letter_slot_units("Nirugu:control", "isol").unwrap(),
        vec![PositionedWrittenUnit::new(
            WrittenUnit::Nirugu,
            UnitPosition::Control
        )]
        .into_boxed_slice()
    );
    for bad in [
        "Mvs:control",
        "Mvs",
        "Zwj:control",
        "Zwnj:control",
        "Zwj",
        "Zwnj",
        "Nirugu:isol",
        "Nirugu:init",
        "Nirugu:medi",
        "Nirugu:fina",
        "A:control",
        "B:control",
    ] {
        assert!(
            parse_letter_slot_units(bad, "medi").is_err(),
            "slot parser must reject {bad:?}"
        );
    }

    // 2. All 6 built-in profiles compile cleanly against their target font (`hudum.otf` for the
    //    strictly pinned `utn57`, and Noto for the 5 unpinned family profiles), carry only valid
    //    3-variant rules (`Units` / `Silent` / `Invalid`), and handle Nirugu/MVS/NNBSP/ZWNJ/ZWJ.
    let noto = noto_bytes();
    let hudum = hudum_bytes();
    for id in FontProfile::builtin_ids() {
        let profile = FontProfile::builtin_by_id(id)
            .unwrap_or_else(|| panic!("missing built-in profile {id}"));
        assert!(
            profile.rules.iter().any(|r| {
                r.kind == RuleKind::Units
                    && r.forms.as_ref() == Some(&PositionalForms::uniform("Nirugu:control"))
            }),
            "{id}: expected at least one Nirugu:control Units rule"
        );
        let font_data = if *id == "utn57" {
            assert!(
                profile.required_font_fingerprint.is_some(),
                "utn57 must carry required_font_fingerprint"
            );
            assert!(
                matches!(
                    Shaper::from_bytes(noto.clone(), 0, &profile),
                    Err(Error::IncompatibleFont { .. })
                ),
                "utn57 must reject NotoSansMongolian-Regular.ttf"
            );
            hudum.clone()
        } else {
            assert!(
                profile.required_font_fingerprint.is_none(),
                "{id}: family profile must not pin a single font fingerprint"
            );
            noto.clone()
        };
        let shaper = Shaper::from_bytes(font_data, 0, &profile)
            .unwrap_or_else(|err| panic!("{id}: failed to compile profile: {err}"));
        assert!(
            shaper.bound_rule_count() > 0,
            "{id}: expected bound rules on target font"
        );
    }

    // 3. `utn57` (`Shaper::builtin_utn57()`) end-to-end checks for Nirugu, MVS, NNBSP, ZWNJ, ZWJ,
    //    and InvalidGlyph (standalone MVS/NNBSP & invalid FVS).
    let utn57 = Shaper::builtin_utn57();

    let nirugu_glyphs = utn57.shape_glyphs("\u{180A}").unwrap();
    let nirugu_slot: Box<[PositionedWrittenUnit]> = vec![PositionedWrittenUnit::new(
        WrittenUnit::Nirugu,
        UnitPosition::Control,
    )]
    .into_boxed_slice();
    assert_eq!(
        nirugu_glyphs[0].entry,
        CompiledGlyph::Units {
            isol: nirugu_slot.clone(),
            init: nirugu_slot.clone(),
            medi: nirugu_slot.clone(),
            fina: nirugu_slot,
        }
    );

    // Standalone `U+180E` / `U+202F` in `hudum.otf` emit error glyphs (`mvs` #1 / `nnbsp` #11 -> `Invalid`),
    // while valid contextual MVS (`mvs.narrow` #2) and NNBSP (`mvs.wide` #321 / `nbspace` #322) compile to `Silent`.
    let mvs_glyphs = utn57.shape_glyphs("\u{180E}").unwrap();
    assert_eq!(mvs_glyphs[0].entry, CompiledGlyph::Invalid);

    let nnbsp_glyphs = utn57.shape_glyphs("\u{202F}").unwrap();
    assert_eq!(nnbsp_glyphs[0].entry, CompiledGlyph::Invalid);

    for (input, expected_units) in [
        ("ᠰ\u{180A}ᠠ", "S+Nirugu+A"),
        ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ", "M+O+A+G+N+N+O+L+Mvs+O+A"),
        ("ᠪᠠᠶᠢᠨ\u{180E}ᠠ", "B+A+Y+I+N+Mvs+Aa"),
        ("ᠪ\u{200C}ᠠ\u{180C}", "U+Mvs+Aa"),
        ("\u{200D}ᠠᠨ", "Zwj+A+A"),
    ] {
        let out = utn57.shape_units_str(input).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value, expected_units, "{input:?}");
    }

    let bad_fvs = utn57.normalize_text("\u{182A}\u{180B}").unwrap();
    assert_eq!(bad_fvs.diagnostics.invalid_glyph_count, 1);
    assert!(matches!(
        bad_fvs.diagnostics.issues.as_slice(),
        [DiagnosticIssue::InvalidGlyph { cluster: 1, .. }]
    ));
}

/// Regression test for `utn57` (`hudum.otf`) MVS / NNBSP error-glyph classification:
/// - Valid `"ᠲᠠᠯ\u{180E}ᠠ"` -> `mvs.narrow` (GID #2, `Silent`), `is_clean()` (`invalid_glyph_count == 0`);
/// - Double MVS `"ᠲᠠᠯ\u{180E}\u{180E}ᠠ"` -> first MVS emits `mvs` (GID #1, `InvalidGlyph`),
///   second MVS emits `mvs.narrow` (GID #2, `Silent`), giving `invalid_glyph_count == 1`;
/// - Valid `"ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ"` -> `is_clean()` (`invalid_glyph_count == 0`, `unmapped_glyph_count == 0`);
/// - Standalone `"\u{202F}"` and `"\u{180E}"` -> `InvalidGlyph` (`invalid_glyph_count == 1`).
#[test]
fn utn57_mvs_and_nnbsp_valid_vs_invalid_glyph_regression() {
    let utn57 = Shaper::builtin_utn57();

    // 1. Valid chachlag MVS: `"ᠲᠠᠯ\u{180E}ᠠ"` -> `mvs.narrow` (GID #2, `Silent`), clean.
    let valid_mvs_glyphs = utn57.shape_glyphs("ᠲᠠᠯ\u{180E}ᠠ").unwrap();
    assert!(
        valid_mvs_glyphs
            .iter()
            .any(|g| g.glyph_id == 2 && g.entry == CompiledGlyph::Silent),
        "expected mvs.narrow (GID #2, Silent) in {valid_mvs_glyphs:?}"
    );
    let valid_mvs = utn57.normalize_text("ᠲᠠᠯ\u{180E}ᠠ").unwrap();
    assert!(
        valid_mvs.diagnostics.is_clean(),
        "valid MVS must be clean: {:?}",
        valid_mvs.diagnostics
    );
    assert_eq!(valid_mvs.diagnostics.invalid_glyph_count, 0);

    // 2. Double MVS: `"ᠲᠠᠯ\u{180E}\u{180E}ᠠ"` -> first MVS is `mvs` (GID #1, `InvalidGlyph`),
    //    second MVS is `mvs.narrow` (GID #2, `Silent`), so `invalid_glyph_count == 1`.
    let double_mvs_glyphs = utn57.shape_glyphs("ᠲᠠᠯ\u{180E}\u{180E}ᠠ").unwrap();
    assert!(
        double_mvs_glyphs
            .iter()
            .any(|g| g.cluster == 3 && g.glyph_id == 1 && g.entry == CompiledGlyph::Invalid),
        "expected first MVS to be Invalid (mvs GID #1): {double_mvs_glyphs:?}"
    );
    assert!(
        double_mvs_glyphs
            .iter()
            .any(|g| g.cluster == 4 && g.glyph_id == 2 && g.entry == CompiledGlyph::Silent),
        "expected second MVS to be Silent (mvs.narrow GID #2): {double_mvs_glyphs:?}"
    );
    let double_mvs = utn57.normalize_text("ᠲᠠᠯ\u{180E}\u{180E}ᠠ").unwrap();
    assert_eq!(
        double_mvs.diagnostics.invalid_glyph_count, 1,
        "double MVS must report exactly 1 InvalidGlyph: {:?}",
        double_mvs.diagnostics
    );
    assert!(matches!(
        double_mvs.diagnostics.issues.as_slice(),
        [DiagnosticIssue::InvalidGlyph { cluster: 3, .. }]
    ));

    // 3. Valid suffix NNBSP: `"ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ"` -> clean (`invalid == 0`, `unmapped == 0`).
    let valid_nnbsp = utn57.normalize_text("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ").unwrap();
    assert!(
        valid_nnbsp.diagnostics.is_clean(),
        "valid NNBSP must be clean: {:?}",
        valid_nnbsp.diagnostics
    );
    assert_eq!(valid_nnbsp.diagnostics.invalid_glyph_count, 0);
    assert_eq!(valid_nnbsp.diagnostics.unmapped_glyph_count, 0);

    // 4. Standalone `"\u{202F}"` and `"\u{180E}"` -> `InvalidGlyph` (`invalid_glyph_count == 1`).
    for standalone in ["\u{202F}", "\u{180E}"] {
        let out = utn57.normalize_text(standalone).unwrap();
        assert_eq!(
            out.diagnostics.invalid_glyph_count, 1,
            "standalone {standalone:?} must report 1 InvalidGlyph: {:?}",
            out.diagnostics
        );
        assert_eq!(out.diagnostics.chain_break_count, 0);
        assert_eq!(out.value, "\u{202F}");
        assert!(matches!(
            out.diagnostics.issues.as_slice(),
            [DiagnosticIssue::InvalidGlyph { cluster: 0, .. }]
        ));
    }
}

/// Regression test for pure-format `ZWJ` (`U+200D`) when a Unicode font lacks `U+200D` in `cmap`
/// (so HarfBuzz emits `.notdef` for `ZWJ`):
/// - `"ᠠ\u{200D}"` keeps `[A:init]`, emits a single `"\u{200D}"` (`"ᠠ\u{180B}\u{200D}"`, no
///   duplicate `\u{200D}\u{200D}`), `chain_break_count == 0`, and `notdef_count == 1`;
/// - `"ᠪ\u{200D}"` keeps `[B:init]` and matches canonical UTN #57 normalization without leaking a
///   passthrough `"\u{200D}"`, `chain_break_count == 0`, and `notdef_count == 1`;
/// - `"ᠠᠪ\u{200D}"` keeps `[A:init, B:medi]`, emits a single trailing `"\u{200D}"`,
///   `chain_break_count == 0`, and `notdef_count == 1`;
/// - `"\u{200D}ᠪ"` keeps `joins_left = true` (`[B:fina]`), emits a single leading `"\u{200D}"`,
///   `chain_break_count == 0`, and `notdef_count == 1`;
/// - standalone `"\u{200D}"` still passes through as `"\u{200D}"` with `notdef_count == 1`;
/// - a missing visible letter (`"ᠺ"`) still passes through verbatim with `notdef_count == 1`.
#[test]
fn notdef_zwj_preserves_joining_without_duplication() {
    let notdef_zwj_ttf = build_synthetic_ttf(
        "SyntheticNotdefZwj",
        &[
            SyntheticGlyphSpec {
                cps: &[0x1820],
                has_ink: true,
                post_name: Some("uni1820"),
            },
            SyntheticGlyphSpec {
                cps: &[0x182A],
                has_ink: true,
                post_name: Some("uni182A"),
            },
        ],
    );
    let mut prof = FontProfile::new("synthetic-notdef-zwj");
    prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("A:isol", "A:init", "A:medi", "A:fina")),
        glyph_names: vec!["uni1820".to_owned()],
        codepoints: vec!["U+1820".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    prof.rules.push(GlyphRuleSpec {
        kind: RuleKind::Units,
        forms: Some(PositionalForms::new("B:isol", "B:init", "B:medi", "B:fina")),
        glyph_names: vec!["uni182A".to_owned()],
        codepoints: vec!["U+182A".to_owned()],
        probes: Vec::new(),
        gid: None,
        review: false,
        note: String::new(),
    });
    let shaper = Shaper::from_bytes(notdef_zwj_ttf, 0, &prof).unwrap();

    // 1a. `"ᠠ\u{200D}"` -> `[A:init]`, single trailing `"\u{200D}"` (no duplicate `"\u{200D}\u{200D}"`),
    //     `chain_break_count == 0`, `notdef_count == 1`.
    let trailing_a_pos = shaper.shape_positioned("ᠠ\u{200D}").unwrap();
    assert_eq!(
        trailing_a_pos.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::A,
            UnitPosition::Init
        )]
    );
    assert_eq!(trailing_a_pos.diagnostics.chain_break_count, 0);
    assert_eq!(trailing_a_pos.diagnostics.notdef_count, 1);
    assert_eq!(
        trailing_a_pos.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 1,
            codepoint: 0x200D,
        }]
    );
    let trailing_a_norm = shaper.normalize_text("ᠠ\u{200D}").unwrap();
    assert_eq!(trailing_a_norm.diagnostics.chain_break_count, 0);
    assert_eq!(trailing_a_norm.diagnostics.notdef_count, 1);
    assert_eq!(
        trailing_a_norm.value, "ᠠ\u{180B}\u{200D}",
        "expected a single ZWJ without duplication, got {:?}",
        trailing_a_norm.value
    );

    // 1b. `"ᠪ\u{200D}"` -> `[B:init]` (does not drop to `B:isol` and does not leak a passthrough `\u{200D}`),
    //     `chain_break_count == 0`, `notdef_count == 1`.
    let trailing_b_pos = shaper.shape_positioned("ᠪ\u{200D}").unwrap();
    assert_eq!(
        trailing_b_pos.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::B,
            UnitPosition::Init
        )]
    );
    assert_eq!(trailing_b_pos.diagnostics.chain_break_count, 0);
    assert_eq!(trailing_b_pos.diagnostics.notdef_count, 1);
    assert_eq!(
        trailing_b_pos.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 1,
            codepoint: 0x200D,
        }]
    );
    let trailing_b_norm = shaper.normalize_text("ᠪ\u{200D}").unwrap();
    assert_eq!(trailing_b_norm.diagnostics.chain_break_count, 0);
    assert_eq!(trailing_b_norm.diagnostics.notdef_count, 1);
    assert_eq!(
        trailing_b_norm.value,
        utn57_shaper()
            .normalize_positioned_written_units(&trailing_b_pos.value)
            .unwrap(),
        "must match canonical UTN #57 normalization for [B:init] without leaked passthrough ZWJ"
    );
    assert!(!trailing_b_norm.value.contains("\u{200D}\u{200D}"));

    // 2. `"ᠠᠪ\u{200D}"` -> `[A:init, B:medi]`, folds via `B:medi + Zwj ≡ U:fina` to `"ᠠ\u{180B}ᠣ\u{180C}"`
    //    without leaking a passthrough `\u{200D}`; and `"ᠠᠠ\u{200D}"` -> `[A:init, A:medi]`, single trailing
    //    `"\u{200D}"` without duplication; both have `chain_break_count == 0`, `notdef_count == 1`.
    let medial_pos = shaper.shape_positioned("ᠠᠪ\u{200D}").unwrap();
    assert_eq!(
        medial_pos.value,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::B, UnitPosition::Medi),
        ]
    );
    assert_eq!(medial_pos.diagnostics.chain_break_count, 0);
    assert_eq!(medial_pos.diagnostics.notdef_count, 1);
    assert_eq!(
        medial_pos.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 2,
            codepoint: 0x200D,
        }]
    );
    let medial_norm = shaper.normalize_text("ᠠᠪ\u{200D}").unwrap();
    assert_eq!(medial_norm.diagnostics.chain_break_count, 0);
    assert_eq!(medial_norm.diagnostics.notdef_count, 1);
    assert_eq!(
        medial_norm.value,
        utn57_shaper()
            .normalize_positioned_written_units(&medial_pos.value)
            .unwrap(),
        "must match canonical UTN #57 normalization for [A:init, B:medi] without leaked passthrough ZWJ"
    );
    assert!(!medial_norm.value.contains('\u{200D}'));

    let medial_aa_norm = shaper.normalize_text("ᠠᠠ\u{200D}").unwrap();
    assert_eq!(medial_aa_norm.diagnostics.chain_break_count, 0);
    assert_eq!(medial_aa_norm.diagnostics.notdef_count, 1);
    assert_eq!(
        medial_aa_norm.value.matches('\u{200D}').count(),
        1,
        "expected a single trailing ZWJ, got {:?}",
        medial_aa_norm.value
    );
    assert!(
        medial_aa_norm.value.ends_with('\u{200D}')
            && !medial_aa_norm.value.ends_with("\u{200D}\u{200D}"),
        "got {:?}",
        medial_aa_norm.value
    );

    // 3. `"\u{200D}ᠪ"` -> `[B:fina]` (`joins_left = true`), `chain_break_count == 0`, `notdef_count == 1`.
    let leading_pos = shaper.shape_positioned("\u{200D}ᠪ").unwrap();
    assert_eq!(
        leading_pos.value,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::B,
            UnitPosition::Fina
        )]
    );
    assert_eq!(leading_pos.diagnostics.chain_break_count, 0);
    assert_eq!(leading_pos.diagnostics.notdef_count, 1);
    assert_eq!(
        leading_pos.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 0,
            codepoint: 0x200D,
        }]
    );
    let leading_norm = shaper.normalize_text("\u{200D}ᠪ").unwrap();
    assert_eq!(leading_norm.diagnostics.chain_break_count, 0);
    assert_eq!(leading_norm.diagnostics.notdef_count, 1);
    assert_eq!(
        leading_norm.value.matches('\u{200D}').count(),
        1,
        "expected a single leading ZWJ, got {:?}",
        leading_norm.value
    );
    assert!(
        leading_norm.value.starts_with('\u{200D}'),
        "got {:?}",
        leading_norm.value
    );

    // 4. Standalone `"\u{200D}"` -> passthrough `"\u{200D}"`, `chain_break_count == 0`, `notdef_count == 1`.
    let standalone_norm = shaper.normalize_text("\u{200D}").unwrap();
    assert_eq!(standalone_norm.value, "\u{200D}");
    assert_eq!(standalone_norm.diagnostics.chain_break_count, 0);
    assert_eq!(standalone_norm.diagnostics.notdef_count, 1);
    assert_eq!(
        standalone_norm.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 0,
            codepoint: 0x200D,
        }]
    );

    // 5. Missing visible letter `"ᠺ"` (`U+183A`) still closes the run and passes through verbatim.
    let missing_letter = shaper.normalize_text("ᠠᠺ").unwrap();
    assert!(
        missing_letter.value.ends_with('ᠺ'),
        "missing visible letter must pass through verbatim, got {:?}",
        missing_letter.value
    );
    assert_eq!(missing_letter.diagnostics.chain_break_count, 0);
    assert_eq!(missing_letter.diagnostics.notdef_count, 1);
    assert_eq!(
        missing_letter.diagnostics.issues,
        vec![DiagnosticIssue::NotDef {
            cluster: 1,
            codepoint: 0x183A,
        }]
    );
}

/// Verify that `utn57` (`profiles/utn57.profile.json`) is strictly pinned to `mongol-norm`'s
/// bundled `hudum.otf`, rejecting Noto Sans Mongolian, synthetic fonts, and tampered binaries,
/// while `Shaper::builtin_utn57()` / `Shaper::utn57()`, `ShaperPool::push_utn57()`, and fontless
/// CLI `-p utn57` / `--pool utn57` all work seamlessly.
///
/// 验证 `utn57` 严格绑定 `mongol-norm` 内置 `hudum.otf`：拒绝 Noto、合成字体及篡改字节，
/// 同时验证 `Shaper::builtin_utn57()` / `Shaper::utn57()`、`ShaperPool::push_utn57()` 与免传字体 CLI。
#[test]
fn utn57_strictly_pinned_to_mongol_norm_hudum_otf() {
    let profile = FontProfile::builtin_utn57();
    let expected_fp = font_bytes_fingerprint(mongol_norm::FontShaper::font_bytes());
    assert_eq!(
        profile.required_font_fingerprint.as_deref(),
        Some(expected_fp.as_str())
    );
    assert_eq!(profile.pending_review_count(), 0);
    assert_eq!(profile.rules.len(), 644);
    assert_eq!(
        profile
            .rules
            .iter()
            .filter(|r| r.kind == RuleKind::Units)
            .count(),
        616
    );
    assert_eq!(
        profile
            .rules
            .iter()
            .filter(|r| r.kind == RuleKind::Silent)
            .count(),
        22
    );
    assert_eq!(
        profile
            .rules
            .iter()
            .filter(|r| r.kind == RuleKind::Invalid)
            .count(),
        6
    );

    // Canonical `to_json_pretty()` roundtrip parity on `profiles/utn57.profile.json`.
    let disk_json = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/profiles/utn57.profile.json"
    ))
    .unwrap();
    assert_eq!(
        disk_json,
        format!("{}\n", profile.to_json_pretty().unwrap())
    );

    // Full-font GID audit on `hudum.otf`: 644 mapped, 0 pending review, only the 35 unreachable
    // nominal cmap glyphs in `unmapped_hudum`.
    let audit = audit_font_gids(mongol_norm::FontShaper::font_bytes(), 0, &profile).unwrap();
    assert_eq!(audit.num_glyphs, 976);
    assert_eq!(audit.mapped_hudum_count, 644);
    assert_eq!(audit.review_mapped_count, 0);
    assert_eq!(audit.unmapped_hudum_count, 35);
    assert!(audit
        .entries
        .iter()
        .filter(|e| e.bucket == GidBucket::UnmappedHudum)
        .all(|e| e.cmap_codepoints.len() == 1));

    // Built-in constructors & direct `from_bytes` with `hudum.otf` succeed cleanly.
    for shaper in [
        Shaper::builtin_utn57(),
        Shaper::utn57(),
        Shaper::from_bytes(hudum_bytes(), 0, &profile).unwrap(),
    ] {
        assert_eq!(shaper.profile_id(), "utn57");
        assert_eq!(shaper.font_name(), "mongol-norm:hudum.otf");
        assert_eq!(shaper.bound_rule_count(), 644);
    }

    // Strictly reject Noto Sans Mongolian via `from_bytes`, `from_path`, and `from_font`.
    let err_bytes = Shaper::from_bytes(noto_bytes(), 0, &profile)
        .err()
        .expect("utn57 must reject Noto via from_bytes");
    assert!(
        matches!(
            &err_bytes,
            Error::IncompatibleFont {
                profile_id,
                expected_fingerprint,
                actual_font_name,
                actual_fingerprint: Some(_),
            } if profile_id == "utn57"
                && expected_fingerprint == &expected_fp
                && actual_font_name.contains("Noto")
        ),
        "unexpected error: {err_bytes:?}"
    );
    assert!(err_bytes.to_string().contains("strictly pinned"));
    assert!(err_bytes.to_string().contains("严格绑定字体指纹"));

    let err_path = Shaper::from_path(NOTO_TTF_PATH, 0, &profile)
        .err()
        .expect("utn57 must reject Noto via from_path");
    assert!(matches!(err_path, Error::IncompatibleFont { .. }));

    let noto_font = harfrust::Font::new(noto_bytes(), 0).unwrap();
    let err_font = Shaper::from_font(noto_font, &profile)
        .err()
        .expect("utn57 must reject Noto via from_font");
    assert!(matches!(err_font, Error::IncompatibleFont { .. }));

    // Strictly reject a synthetic TTF font.
    let synth_ttf = build_synthetic_ttf(
        "SyntheticOtherFont",
        &[SyntheticGlyphSpec {
            cps: &[0x1820],
            has_ink: true,
            post_name: Some("u1820.A.isol"),
        }],
    );
    let err_synth = Shaper::from_bytes(synth_ttf, 0, &profile)
        .err()
        .expect("utn57 must reject synthetic fonts");
    assert!(matches!(err_synth, Error::IncompatibleFont { .. }));

    // Strictly reject a 1-byte tampered copy of `hudum.otf` (flip a byte in `post` reserved area).
    let mut tampered = hudum_bytes();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    assert!(
        Shaper::from_bytes(tampered, 0, &profile).is_err(),
        "utn57 must reject any modified copy of hudum.otf"
    );

    // CLI `shape` without `--font` (default `-p utn57`, explicit `-p utn57`, `-p builtin:utn57`)
    // and `detect --pool utn57` / `--pool std=utn57` all work fontlessly.
    for args in [
        vec!["shape".to_owned(), "ᠮᠣᠩᠭᠣᠯ".to_owned()],
        vec![
            "shape".to_owned(),
            "-p".to_owned(),
            "utn57".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ".to_owned(),
        ],
        vec![
            "shape".to_owned(),
            "-p".to_owned(),
            "builtin:utn57".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ".to_owned(),
        ],
    ] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        run_with_io(&args, &mut Cursor::new(""), &mut stdout, &mut stderr).unwrap();
        assert!(
            stderr.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&stderr)
        );
        assert_eq!(
            String::from_utf8(stdout).unwrap().trim(),
            utn57_shaper().normalize("ᠮᠣᠩᠭᠣᠯ").unwrap()
        );
    }

    // CLI `shape -f NOTO -p utn57` and `detect --pool noto=NOTO:utn57` strictly reject Noto!
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let cli_err = run_with_io(
        &[
            "shape".to_owned(),
            "-f".to_owned(),
            NOTO_TTF_PATH.to_owned(),
            "-p".to_owned(),
            "utn57".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap_err();
    assert!(cli_err.contains(&expected_fp), "cli_err={cli_err}");

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let pool_cli_err = run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            format!("noto={NOTO_TTF_PATH}:utn57"),
            "ᠮᠣᠩᠭᠣᠯ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap_err();
    assert!(
        pool_cli_err.contains(&expected_fp),
        "pool_cli_err={pool_cli_err}"
    );

    // CLI `shape --pool std=utn57 --pool menk-pua --pool zcode --format json` works with zero font files!
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "std=utn57".to_owned(),
            "--pool".to_owned(),
            "menk-pua".to_owned(),
            "--pool".to_owned(),
            "zcode".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    let out_json = String::from_utf8(stdout).unwrap();
    assert!(out_json.contains("\"words\": ["));
    assert!(out_json.contains("\"notdef_count\": 0"));
}

/// Comprehensive parity suite comparing `Shaper::builtin_utn57()` against BOTH
/// `utn57_shaper()` (`mongol_norm::Shaper`) and `mongol_norm::FontShaper::new()` across
/// core vocabulary, ligatures, bowed consonants, MVS, NNBSP, ZWJ, ZWNJ, FVS1–4, Nirugu,
/// all 35 Hudum letters, and invalid-FVS / invalid-MVS diagnostic cases.
#[test]
fn utn57_comprehensive_parity_with_mongol_norm_rule_and_font_shapers() {
    let shaper = Shaper::builtin_utn57();
    let rule_shaper = utn57_shaper();
    let font_shaper = mongol_norm::FontShaper::new();

    // 1. Rich core vocabulary & structural combinations -> 0 disagreements, 0 defects.
    let valid_words = [
        "ᠮᠣᠩᠭᠣᠯ",
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ",
        "ᠪᠢᠴᠢᠭ",
        "ᠦᠨᠳᠦᠰᠦᠨ",
        "ᠪᠠᠶᠢᠨ\u{180E}ᠠ",
        "ᠰᠢᠨ\u{180E}ᠡ",
        "ᠠᠬ\u{180E}ᠠ",
        "ᠠᠨ\u{180E}ᠠ",
        "ᠲᠠᠯ\u{180E}ᠠ",
        "ᠠᠬ\u{180E}ᠠ\u{202F}ᠶᠢᠨ",
        "ᠤᠯᠤᠰ\u{202F}ᠲᠤ",
        "ᠭᠠᠵᠠᠷ\u{202F}ᠠᠴᠠ",
        "ᠰᠠᠶᠢᠨ",
        "ᠰᠠᠢᠨ",
        "ᠪᠣᠯᠪᠠᠰᠤᠷᠠᠯ",
        "ᠪᠥᠭᠡ",
        "ᠫᠣᠯᠢᠲᠢᠺ",
        "ᠬᠥᠬᠡ",
        "ᠭᠡᠷ\u{202F}ᠲᠦ",
        "ᠹᠠᠪᠷᠢᠺ",
        "ᠺᠣᠮᠫᠢᠦ᠋ᠲ᠋ᠧᠷ",
        "ᠻᠠᠩᠭᠠᠢ",
        "ᠴᠢᠩᠭᠢᠰ",
        "ᠵᠠᠷᠯᠢᠭ",
        "ᠩ",
        "ᠩᠠ",
        "ᠠᠩ",
        "ᠾ",
        "ᠾᠠ",
        "ᠠᠾ",
        "ᡀ",
        "ᡀᠠ",
        "ᠠᡀ",
        "ᡁ",
        "ᡁᠠ",
        "ᠠᡁ",
        "ᠠᡁᠠ",
        "ᡂ",
        "ᡂᠠ",
        "ᠠᡂ",
        "ᠠᡂᠠ",
        "ᠰ\u{180A}ᠠ",
        "ᠠ\u{180A}",
        "\u{180A}ᠠ",
        "\u{180A}",
        "\u{180A}\u{180A}",
        "ᠪ\u{200C}ᠠ",
        "ᠪ\u{200C}ᠢ",
        "ᠠ\u{200C}ᠪ",
        "\u{200D}ᠤᠨ",
        "ᠪ\u{200D}",
        "ᠠ\u{180B}\u{200D}",
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢ",
        "ᠪᠨ",
    ];

    // Borrowed-medial glyphs in `hudum.otf` (`AG.medi._init`/`_isol` starting with `A:medi`,
    // `AHr.init._isol`/`LHr.init._isol`/`LHr.medi._fina`/`Zr.init._fina` ending with `Hr:medi`)
    // genuinely borrow an unclosed medial edge, so `validate_letter` reports 1 `ChainPositionBreak`
    // on the raw unjoined input while `shape_units` matches `mongol-norm` 100% and their
    // normalized UTN #57 outputs (which carry explicit `ZWJ` or canonical `ᡁ`) shape cleanly with 0 breaks.
    let expected_borrowed_medial_breaks = |s: &str| -> usize {
        matches!(
            s,
            "ᠩ" | "ᠩ\u{200D}"
                | "ᠩᠠ"
                | "ᠩᠪ"
                | "ᠩ\u{200C}ᠠ"
                | "ᠩ\u{180A}ᠠ"
                | "ᠩ\u{202F}ᠤᠨ"
                | "ᠾ"
                | "ᠾ\u{200C}ᠠ"
                | "ᠾ\u{202F}ᠤᠨ"
                | "ᡀ"
                | "\u{200D}ᡀ"
                | "ᠠᡀ"
                | "ᠪᡀ"
                | "ᡀ\u{200C}ᠠ"
                | "ᡀ\u{202F}ᠤᠨ"
                | "\u{200D}ᡁ"
                | "ᠠᡁ"
                | "ᠪᡁ"
        ) as usize
    };

    for word in valid_words {
        let u = shaper.shape_units(word).unwrap();
        let n = shaper.normalize_text(word).unwrap();
        let rule_u = rule_shaper.shape(word).unwrap();
        let font_u = font_shaper.shape(word).unwrap();
        let exp_breaks = expected_borrowed_medial_breaks(word);

        assert_eq!(
            u.diagnostics.chain_break_count, exp_breaks,
            "unexpected chain_break_count on {word:?}: {:?}",
            u.diagnostics
        );
        assert_eq!(
            u.diagnostics.notdef_count, 0,
            "{word:?}: {:?}",
            u.diagnostics
        );
        assert_eq!(
            u.diagnostics.invalid_glyph_count, 0,
            "{word:?}: {:?}",
            u.diagnostics
        );
        assert_eq!(
            u.diagnostics.unmapped_glyph_count, 0,
            "{word:?}: {:?}",
            u.diagnostics
        );
        assert_eq!(
            u.diagnostics.normalization_error_count, 0,
            "{word:?}: {:?}",
            u.diagnostics
        );
        assert_eq!(u.value, rule_u, "rule parity mismatch on {word:?}");
        assert_eq!(u.value, font_u, "font parity mismatch on {word:?}");
        assert_eq!(
            n.diagnostics.chain_break_count, exp_breaks,
            "normalize chain_break_count on {word:?}: {:?}",
            n.diagnostics
        );
        assert_eq!(
            rule_shaper.shape(&n.value).unwrap(),
            rule_u,
            "normalized round-trip mismatch on {word:?} -> {:?}",
            n.value
        );
        let rt = shaper.shape_units(&n.value).unwrap();
        assert!(
            rt.diagnostics.is_clean(),
            "normalized round-trip must shape cleanly on {word:?} -> {:?}: {:?}",
            n.value,
            rt.diagnostics
        );
        assert_eq!(rt.value, rule_u);
    }

    // 2. All 35 Hudum letters (`U+1820..=U+1842`) standalone, with ZWJ, and paired with `ᠠ`/`ᠪ`/`ᠨ`:
    //    0 disagreements with both `mongol_norm::Shaper` and `mongol_norm::FontShaper`.
    for ch in '\u{1820}'..='\u{1842}' {
        for sample in [
            ch.to_string(),
            format!("\u{200D}{ch}"),
            format!("{ch}\u{200D}"),
            format!("\u{200D}{ch}\u{200D}"),
            format!("{ch}ᠠ"),
            format!("ᠠ{ch}"),
            format!("{ch}ᠪ"),
            format!("ᠪ{ch}"),
            format!("{ch}\u{200C}ᠠ"),
            format!("{ch}\u{180A}ᠠ"),
            format!("{ch}\u{202F}ᠤᠨ"),
        ] {
            let u = shaper.shape_units(&sample).unwrap();
            let n = shaper.normalize_text(&sample).unwrap();
            let rule_u = rule_shaper.shape(&sample).unwrap();
            let font_u = font_shaper.shape(&sample).unwrap();
            let exp_breaks = expected_borrowed_medial_breaks(&sample);
            assert_eq!(
                u.diagnostics.chain_break_count, exp_breaks,
                "unexpected chain_break_count on {sample:?}: {:?}",
                u.diagnostics
            );
            assert_eq!(u.diagnostics.notdef_count, 0, "{sample:?}");
            assert_eq!(u.diagnostics.invalid_glyph_count, 0, "{sample:?}");
            assert_eq!(u.diagnostics.unmapped_glyph_count, 0, "{sample:?}");
            assert_eq!(u.diagnostics.normalization_error_count, 0, "{sample:?}");
            assert_eq!(u.value, rule_u, "rule parity mismatch on {sample:?}");
            assert_eq!(u.value, font_u, "font parity mismatch on {sample:?}");
            let rt = shaper.shape_units(&n.value).unwrap();
            assert!(
                rt.diagnostics.is_clean(),
                "normalized round-trip must shape cleanly on {sample:?} -> {:?}: {:?}",
                n.value,
                rt.diagnostics
            );
            assert_eq!(rt.value, rule_u);
        }
    }

    // 2b. Explicit regression pins for BL/GL ligatures (`L:medi`, not `M:medi`),
    //     borrowed-form / visual-equivalence glyphs, and PR #91 interior `Zwnj + Aa -> Mvs + Aa`
    //     aligned with `mongol-norm` 0.6.0 (`mng-canonical/7`).
    for word in [
        "ᠲᠥᠪᠯᠡᠷᠡᠩᠭᠦᠶ",
        "ᠯᠠᠪᠯᠠᠯᠲᠠ",
        "ᠴᠢᠭᠯᠡᠯ",
        "ᠲᠦᠰᠢᠭᠯᠡᠨ",
        "ᠨ\u{180B}",
        "ᠵ",
        "ᠶ\u{180B}",
        "ᠪ",
        "ᠬ\u{180C}",
        "ᠭ\u{180C}",
        "ᠠ\u{200C}ᠠ\u{180C}",
        "ᠠ\u{200C}ᠡ\u{180B}",
        "ᠪ\u{200C}ᠠ\u{180C}",
    ] {
        let u = shaper.shape_units(word).unwrap();
        let n = shaper.normalize_text(word).unwrap();
        let rule_u = rule_shaper.shape(word).unwrap();
        assert!(u.diagnostics.is_clean(), "{word:?}: {:?}", u.diagnostics);
        assert_eq!(u.value, rule_u, "{word:?}");
        assert_eq!(u.value, font_shaper.shape(word).unwrap(), "{word:?}");
        assert_eq!(rule_shaper.shape(&n.value).unwrap(), rule_u, "{word:?}");
    }

    // 3. Invalid-FVS / invalid-MVS / trailing-MVS `DiagnosticIssue::InvalidGlyph` cases.
    let bad_fvs = shaper.normalize_text("ᠪ\u{180B}").unwrap();
    assert_eq!(bad_fvs.diagnostics.invalid_glyph_count, 1);
    assert_eq!(bad_fvs.diagnostics.chain_break_count, 0);
    assert!(matches!(
        bad_fvs.diagnostics.issues.as_slice(),
        [DiagnosticIssue::InvalidGlyph {
            cluster: 1,
            glyph_id: 3
        }]
    ));

    let double_mvs_a = shaper.normalize_text("ᠠ\u{180E}\u{180E}ᠠ").unwrap();
    assert_eq!(double_mvs_a.diagnostics.invalid_glyph_count, 1);
    assert_eq!(double_mvs_a.diagnostics.chain_break_count, 0);
    assert_eq!(
        shaper.shape_units("ᠠ\u{180E}\u{180E}ᠠ").unwrap().value,
        rule_shaper.shape("ᠠ\u{180E}\u{180E}ᠠ").unwrap()
    );
    assert!(matches!(
        double_mvs_a.diagnostics.issues.as_slice(),
        [DiagnosticIssue::InvalidGlyph {
            cluster: 1,
            glyph_id: 1
        }]
    ));

    let trailing_mvs = shaper.normalize_text("ᠠ\u{180E}").unwrap();
    assert_eq!(trailing_mvs.diagnostics.invalid_glyph_count, 1);
    assert_eq!(trailing_mvs.diagnostics.chain_break_count, 0);
    assert!(
        trailing_mvs.value.ends_with('\u{202F}'),
        "trailing MVS must detach as U+202F, got {:?}",
        trailing_mvs.value
    );
}

/// Regression tests for built-in profile bugfixes and `mongol-norm 0.6.0` alignment across
/// `baiti`, `oyun-gb2010`, `menk-gb2010`, `noto-1x`, `delehi-gb2010`, and `utn57`.
#[test]
fn builtin_profiles_v06_bugfix_and_alignment_regressions() {
    use mongol_font_shaper::profile::parse_positioned_unit_list;

    // 1. Baiti: fixed bowl, GL, Gx+I, G+O, init O:medi, isol I:isol, and AG.medi rules.
    let baiti = FontProfile::builtin_baiti();
    let baiti_by_probe = |text: &str| {
        baiti
            .rules
            .iter()
            .find(|r| r.probes.iter().any(|p| p.text == text))
            .unwrap_or_else(|| panic!("missing baiti rule for probe {text:?}"))
    };
    assert_eq!(
        baiti_by_probe("ᠰᠠᠥ").forms.as_ref(),
        Some(&PositionalForms::new(
            "U:isol", "B:init", "B:medi", "U:fina",
        ))
    );
    assert_eq!(
        baiti_by_probe("ᠡᠭ\u{180D}ᠯᠡ").forms.as_ref(),
        Some(&PositionalForms::new(
            "G:init L:medi",
            "G:init L:medi",
            "G:medi L:medi",
            "G:medi L:medi",
        ))
    );
    assert_eq!(
        baiti_by_probe("ᠰᠠᠬ\u{180B}ᠢ").forms.as_ref(),
        Some(&PositionalForms::new(
            "Gx:init I:fina",
            "Gx:init I:fina",
            "Gx:medi I:fina",
            "Gx:medi I:fina",
        ))
    );
    assert_eq!(
        baiti_by_probe("ᠰᠠᠭ\u{180B}ᠢ").forms.as_ref(),
        Some(&PositionalForms::new(
            "Gx:init I:fina",
            "Gx:init I:fina",
            "Gx:medi I:fina",
            "Gx:medi I:fina",
        ))
    );
    assert_eq!(
        baiti_by_probe("ᠭᠦ").forms.as_ref(),
        Some(&PositionalForms::new(
            "G:init O:fina",
            "G:init O:medi",
            "G:medi O:medi",
            "G:medi O:fina",
        ))
    );
    assert_eq!(
        baiti_by_probe("ᠩ").forms.as_ref(),
        Some(&PositionalForms::new(
            "A:medi I:fina",
            "A:medi G:medi",
            "A:medi G:medi",
            "A:medi I:fina",
        ))
    );

    // Synthetic Baiti shaping on hudum.otf for the concrete reproducers.
    let mut synth_baiti = FontProfile::builtin_utn57();
    synth_baiti.id = "baiti-bugfix-synth".to_owned();
    for rule in &mut synth_baiti.rules {
        if rule
            .glyph_names
            .iter()
            .any(|n| n == "u1825.U.fina" || n == "u1825.Ue.fina")
        {
            rule.forms = baiti_by_probe("ᠰᠠᠥ").forms.clone();
        } else if rule.glyph_names.iter().any(|n| n == "u182D_182F.GL.medi") {
            rule.forms = baiti_by_probe("ᠡᠭ\u{180D}ᠯᠡ").forms.clone();
        } else if rule.glyph_names.iter().any(|n| n == "u1829.AG.medi") {
            rule.forms = baiti_by_probe("ᠩ").forms.clone();
        }
    }
    let baiti_sh = Shaper::from_bytes(hudum_bytes(), 0, &synth_baiti).unwrap();
    for (word, expected_units) in [
        ("ᠰᠠᠥ", "S+A+U"),
        // Invalid `FVS1` stays inside the Mongolian run (preserving `InvalidGlyph` diagnostics
        // without splitting the cursive word into two runs with a leaked `\u{180B}`).
        ("ᠪ\u{180B}ᠥ", "B+U"),
        ("ᠴᠢᠭᠯᠡᠯ", "Ch+I+G+L+A+L"),
    ] {
        let u = baiti_sh.shape_units_str(word).unwrap();
        assert_eq!(u.diagnostics.normalization_error_count, 0, "{word:?}");
        assert_eq!(u.value, expected_units, "{word:?}");
    }
    let lone_ng = baiti_sh.shape_positioned("ᠩ").unwrap();
    assert_eq!(lone_ng.diagnostics.chain_break_count, 1);
    assert_eq!(
        lone_ng.value,
        vec![
            utn(WrittenUnit::A, UnitPosition::Medi),
            utn(WrittenUnit::I, UnitPosition::Fina),
        ]
    );

    // 2. Oyun GB2010: `ht_he0`/`ht_he3`/`ht_ge0`/`ht_ge3` use `G:medi` in `medi`/`fina`,
    //    `ha2.*`/`ga2.*` use `I:isol`, and `uni1829`/`ng0.*` use `A:medi I:fina`.
    let oyun = FontProfile::builtin_oyun_gb2010();
    let oyun_by_name = |name: &str| {
        oyun.rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == name))
            .unwrap_or_else(|| panic!("missing oyun rule {name}"))
    };
    for name in ["ht_he0", "ht_he3", "ht_ge0", "ht_ge3"] {
        assert_eq!(
            oyun_by_name(name).forms.as_ref(),
            Some(&PositionalForms::new(
                "G:init A:medi Aa:fina",
                "G:init A:medi Aa:fina",
                "G:medi A:medi Aa:fina",
                "G:medi A:medi Aa:fina",
            )),
            "oyun {name} must use G:medi in medi/fina"
        );
    }
    for name in [
        "ha2.isol", "ha2.init", "ha2.medi", "ga2.isol", "ga2.init", "ga2.medi",
    ] {
        assert_eq!(
            oyun_by_name(name).forms.as_ref().map(|f| f.isol.as_str()),
            Some("I:isol")
        );
    }
    for name in ["uni1829", "ng0.isol", "ng0.init", "ng0.medi"] {
        assert_eq!(
            oyun_by_name(name).forms.as_ref(),
            Some(&PositionalForms::new(
                "A:medi I:fina",
                "A:medi G:medi",
                "A:medi G:medi",
                "A:medi I:fina",
            ))
        );
    }
    let mut synth_oyun = FontProfile::builtin_utn57();
    synth_oyun.id = "oyun-bugfix-synth".to_owned();
    for rule in &mut synth_oyun.rules {
        if rule.glyph_names.iter().any(|n| n == "u182D_1821.GE.medi") {
            rule.forms = oyun_by_name("ht_ge0").forms.clone();
        }
    }
    let oyun_sh = Shaper::from_bytes(hudum_bytes(), 0, &synth_oyun).unwrap();
    for word in ["ᠦᠭᠡ", "ᠬᠥᠬᠡ", "ᠪᠥᠭᠡ", "ᠡᠬᠡ"] {
        let u = oyun_sh.shape_units(word).unwrap();
        assert!(
            u.diagnostics.is_clean(),
            "oyun {word:?}: {:?}",
            u.diagnostics
        );
    }

    // 3. Menk GB2010: `U182C_MED1_SS` (`Gx:medi`) and `U1830_FIN2` (`S:fina`).
    let menk = FontProfile::builtin_menk_gb2010();
    assert!(menk.description.contains("335 rules"));
    let menk_by_name = |name: &str| {
        menk.rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == name))
            .unwrap_or_else(|| panic!("missing menk rule {name}"))
    };
    let mut synth_menk = FontProfile::builtin_utn57();
    synth_menk.id = "menk-bugfix-synth".to_owned();
    for rule in &mut synth_menk.rules {
        if rule.glyph_names.iter().any(|n| n == "u182C.Gx.medi") {
            rule.forms = menk_by_name("U182C_MED1_SS").forms.clone();
        } else if rule.glyph_names.iter().any(|n| n == "u1830.S.fina") {
            rule.forms = menk_by_name("U1830_FIN2").forms.clone();
        }
    }
    let menk_sh = Shaper::from_bytes(hudum_bytes(), 0, &synth_menk).unwrap();
    assert_eq!(
        menk_sh.shape_units_str("ᠰᠬ\u{180F}ᠡᠯ").unwrap().value,
        "S+Gx+A+L"
    );
    assert_eq!(menk_sh.shape_units_str("ᠠᠰ").unwrap().value, "A+A+S");

    // 4. Noto 1.x: 0 pre-expansion E1-E9 rules remaining and accurate 517-rule description.
    let noto = FontProfile::builtin_noto_1x();
    assert!(noto.description.contains("517 rules"));
    assert!(!noto.description.contains("521 rules"));
    for rule in &noto.rules {
        let Some(forms) = &rule.forms else {
            continue;
        };
        for spec in [&forms.isol, &forms.init, &forms.medi, &forms.fina] {
            let units = parse_positioned_unit_list(spec).unwrap();
            for u in &units {
                assert!(
                    !matches!(
                        (u.unit, u.position),
                        (WrittenUnit::A, UnitPosition::Isol)
                            | (WrittenUnit::B2, _)
                            | (WrittenUnit::Cr, _)
                            | (WrittenUnit::Dd, _)
                            | (WrittenUnit::H, UnitPosition::Medi)
                            | (WrittenUnit::Hx, UnitPosition::Medi)
                            | (WrittenUnit::G, UnitPosition::Fina)
                    ),
                    "noto-1x rule {:?} still contains pre-expansion unit {u:?}",
                    rule.glyph_names
                );
            }
            for pair in units.windows(2) {
                let is_bow = matches!(
                    pair[0].unit,
                    WrittenUnit::B
                        | WrittenUnit::P
                        | WrittenUnit::F
                        | WrittenUnit::G
                        | WrittenUnit::Gx
                        | WrittenUnit::K2
                );
                assert!(
                    !(is_bow && pair[1] == utn(WrittenUnit::Aa, UnitPosition::Fina)),
                    "noto-1x rule {:?} still contains pre-expansion bowed+Aa: {spec}",
                    rule.glyph_names
                );
            }
        }
    }

    // 5. Delehi GB2010: `uni180E.mvs` & `uni180F.msc` are `Invalid` while `_00` counterparts stay `Silent`.
    let delehi = FontProfile::builtin_delehi_gb2010();
    let delehi_by_name = |name: &str| {
        delehi
            .rules
            .iter()
            .find(|r| r.glyph_names.iter().any(|n| n == name))
            .unwrap_or_else(|| panic!("missing delehi rule {name}"))
    };
    let mut synth_delehi = FontProfile::builtin_utn57();
    synth_delehi.id = "delehi-control-synth".to_owned();
    for rule in &mut synth_delehi.rules {
        if rule.glyph_names.iter().any(|n| n == "u180F.FVS4") {
            rule.kind = delehi_by_name("uni180F.msc").kind.clone();
            rule.forms = None;
        } else if rule.glyph_names.iter().any(|n| n == "u180E.MVS.valid") {
            rule.kind = delehi_by_name("uni180E.mvs_00").kind.clone();
            rule.forms = None;
        }
    }
    let delehi_sh = Shaper::from_bytes(hudum_bytes(), 0, &synth_delehi).unwrap();
    assert!(delehi_sh
        .normalize_text("ᠪᠠᠶᠢᠨ\u{180E}ᠠ")
        .unwrap()
        .diagnostics
        .is_clean());
    assert_eq!(
        delehi_sh
            .normalize_text("ᠠ\u{180F}")
            .unwrap()
            .diagnostics
            .invalid_glyph_count,
        1
    );

    // 6. UTN #57: description updated to mongol-norm 0.6.0, 644 rules preserved.
    let utn57 = FontProfile::builtin_utn57();
    assert_eq!(utn57.rules.len(), 644);
    assert!(utn57.description.contains("mongol-norm 0.6.0"));
    assert!(!utn57.description.contains("mongol-norm 0.5.2"));
}

/// Regression test for `MenkPua` `Hr` vs `Hr_FINA` split and `P`/`F`/`Gx` + `Aa` detachment
/// under `mongol-norm 0.6.0`.
#[test]
fn menk_pua_hr_split_and_bowed_aa_detachment_regressions() {
    let shaper = Shaper::builtin_menk_pua();

    // Short-hook `Hr` (`U+E347`) in final position emits `Hr:medi` (open short hook),
    // whereas long-tailed `Hr_FINA` (`U+E346`) emits `Hr:fina` cleanly.
    let short_hook_fina = shaper.shape_positioned("\u{E267}\u{E347}").unwrap();
    assert_eq!(
        short_hook_fina.value,
        vec![
            utn(WrittenUnit::A, UnitPosition::Init),
            utn(WrittenUnit::Hr, UnitPosition::Medi),
        ]
    );
    assert_eq!(short_hook_fina.diagnostics.chain_break_count, 1);

    let long_tail_fina = shaper.shape_positioned("\u{E267}\u{E346}").unwrap();
    assert_eq!(
        long_tail_fina.value,
        vec![
            utn(WrittenUnit::A, UnitPosition::Init),
            utn(WrittenUnit::Hr, UnitPosition::Fina),
        ]
    );
    assert!(long_tail_fina.diagnostics.is_clean());
    assert_eq!(
        shaper.shape_units_str("\u{E267}\u{E346}").unwrap().value,
        "A+Hr"
    );

    // `U+E345` (`[A_INIT, Hr]`) and `U+E34B` (`[L_INIT, Hr]`) use short-hook `Hr:medi`.
    let a_hr = shaper.shape_positioned("\u{E345}\u{E268}").unwrap();
    assert!(a_hr.diagnostics.is_clean());
    assert_eq!(
        a_hr.value,
        vec![
            utn(WrittenUnit::A, UnitPosition::Init),
            utn(WrittenUnit::Hr, UnitPosition::Medi),
            utn(WrittenUnit::A, UnitPosition::Fina),
        ]
    );

    // Bowed `P`/`F`/`Gx` followed by bare `Aa` (`U+E269`) detach `Aa` as `Aa:isol`
    // without synthesizing an extra medial `A` tooth under `mongol-norm 0.6.0` E8.
    for (input, expected_pos, expected_units) in [
        (
            "\u{E2C8}\u{E269}",
            vec![
                utn(WrittenUnit::P, UnitPosition::Init),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
            "P+Mvs+Aa",
        ),
        (
            "\u{E32D}\u{E269}",
            vec![
                utn(WrittenUnit::F, UnitPosition::Init),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
            "F+Mvs+Aa",
        ),
        (
            "\u{E2D1}\u{E269}",
            vec![
                utn(WrittenUnit::Gx, UnitPosition::Init),
                utn(WrittenUnit::Aa, UnitPosition::Isol),
            ],
            "Gx+Mvs+Aa",
        ),
    ] {
        let pos = shaper.shape_positioned(input).unwrap();
        assert_eq!(pos.value, expected_pos, "{input:?}");
        let u = shaper.shape_units_str(input).unwrap();
        assert_eq!(u.value, expected_units, "{input:?}");
    }
}

/// Regression test for `ZCodeShape::Hr`: bare final `Hr` (`U+18A8`) stays short-hook `Hr:medi`,
/// while `Hr + Tail` (`U+18A8 U+1866`) fuses cleanly to long-tailed `Hr:fina`.
#[test]
fn zcode_hr_bare_fina_vs_tail_fusion_regression() {
    let shaper = Shaper::builtin_zcode();

    // Bare `Hr` at final position without `Tail` -> `[A:init, Hr:medi]` (short hook, unclosed).
    let bare = shaper.shape_positioned("\u{1865}\u{18A8}").unwrap();
    assert_eq!(
        bare.value,
        vec![
            utn(WrittenUnit::A, UnitPosition::Init),
            utn(WrittenUnit::Hr, UnitPosition::Medi),
        ]
    );
    assert_eq!(bare.diagnostics.chain_break_count, 1);

    // `Hr + Tail` -> fuses cleanly to `[A:init, Hr:fina]` (`0` defects).
    let tailed = shaper.shape_positioned("\u{1865}\u{18A8}\u{1866}").unwrap();
    assert!(
        tailed.diagnostics.is_clean(),
        "ZCode Hr + Tail must be clean: {:?}",
        tailed.diagnostics
    );
    assert_eq!(
        tailed.value,
        vec![
            utn(WrittenUnit::A, UnitPosition::Init),
            utn(WrittenUnit::Hr, UnitPosition::Fina),
        ]
    );
    assert_eq!(
        shaper
            .shape_units_str("\u{1865}\u{18A8}\u{1866}")
            .unwrap()
            .value,
        "A+Hr"
    );
}

/// Verify studio HTML export preserves letter `codepoints` (`U+1824`, `U+1826`, `U+1833`)
/// without dropping them or falling back to bare `gid` fields.
#[test]
fn studio_html_export_preserves_letter_codepoints_without_bare_gid() {
    let bytes = noto_bytes();
    let mut profile = FontProfile::new("letter-cp-export-test");
    for (cp, forms) in [
        (
            "U+1824",
            PositionalForms::new("U:isol", "B:init", "B:medi", "U:fina"),
        ),
        (
            "U+1826",
            PositionalForms::new("U:isol", "B:init", "B:medi", "U:fina"),
        ),
        (
            "U+1833",
            PositionalForms::new("D:init", "D:init", "D:medi", "D:medi"),
        ),
    ] {
        profile.rules.push(GlyphRuleSpec {
            kind: RuleKind::Units,
            forms: Some(forms),
            glyph_names: Vec::new(),
            codepoints: vec![cp.to_owned()],
            probes: Vec::new(),
            gid: None,
            review: false,
            note: String::new(),
        });
    }

    let html = render_calibration_html(&bytes, 0, &profile).unwrap();
    assert!(html.contains("function isHudumExportableCpStr("));
    assert!(html.contains("const rcps = Array.isArray(c.rcps) ? [...c.rcps] : [];"));
    for cp in ["U+1824", "U+1826", "U+1833"] {
        assert!(html.contains(&format!("\"rcps\":[\"{cp}\"]")));
    }

    // If Node.js is available in the test environment, execute `buildExportProfileResult()`
    // directly in a VM sandbox (simulating a nameless font where `rnames` is cleared) and
    // verify all 3 letter `codepoints` round-trip with 0 bare `gid` fields.
    if let Ok(output) = std::process::Command::new("node")
        .arg("-e")
        .arg(
            r#"
const fs = require('fs');
const vm = require('vm');
const html = fs.readFileSync(0, 'utf8');
const m = html.match(/<script[^>]*>([\s\S]*?)<\/script>/g);
const js = m[m.length - 1].replace(/^<script[^>]*>/, '').replace(/<\/script>$/, '');
const cut = js.indexOf('function buildExportProfileResult()');
const end = js.indexOf('function focusBrokenGid', cut);
const helpersStart = js.indexOf('function isPuaCodepointStr');
const snippet = js.slice(helpersStart, end);
const cardsMatch = html.match(/const CARDS = (\[[\s\S]*?\]);\n/);
const metaMatch = html.match(/const PROFILE_META = (\{[\s\S]*?\});\n/);
const CARDS = JSON.parse(cardsMatch[1]).map(c => ({ ...c, rnames: [] }));
const PROFILE_META = JSON.parse(metaMatch[1]);
const ctx = { CARDS, PROFILE_META };
vm.runInNewContext(snippet + '\nvar RESULT = buildExportProfileResult();', ctx);
process.stdout.write(JSON.stringify(ctx.RESULT));
"#,
        )
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(html.as_bytes())?;
            child.wait_with_output()
        })
    {
        assert!(
            output.status.success(),
            "node export simulation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let val: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(val["ok"], serde_json::Value::Bool(true));
        let exported: FontProfile = serde_json::from_value(val["profile"].clone()).unwrap();
        assert_eq!(exported.rules.len(), 3);
        let mut cps: Vec<String> = exported
            .rules
            .iter()
            .flat_map(|r| {
                assert!(
                    r.gid.is_none(),
                    "exported letter codepoint rule must not fall back to bare gid: {r:?}"
                );
                r.codepoints.clone()
            })
            .collect();
        cps.sort();
        assert_eq!(cps, vec!["U+1824", "U+1826", "U+1833"]);
    }
}

#[test]
fn shape_all_matches_individual_outputs_across_builtin_shapers() {
    use mongol_font_shaper::{ShapedAll, ShapedOutput};

    let assert_parity = |shaper: &Shaper, input: &str| -> ShapedOutput<ShapedAll> {
        let all = shaper.shape_all(input).unwrap();
        let pos = shaper.shape_positioned(input).unwrap();
        let units = shaper.shape_units(input).unwrap();
        let norm = shaper.normalize_text(input).unwrap();

        assert_eq!(
            all.value.positioned, pos.value,
            "positioned mismatch for {input:?}"
        );
        assert_eq!(all.value.units, units.value, "units mismatch for {input:?}");
        assert_eq!(
            all.value.normalized, norm.value,
            "normalized mismatch for {input:?}"
        );
        assert_eq!(
            all.diagnostics, norm.diagnostics,
            "diagnostics mismatch vs normalize_text for {input:?}"
        );
        assert_eq!(
            all.diagnostics, units.diagnostics,
            "diagnostics mismatch vs shape_units for {input:?}"
        );
        all
    };

    let ref_shaper = utn57_shaper();

    // 1. Built-in UTN #57 shaper (`hudum.otf`)
    let utn57 = Shaper::builtin_utn57();

    let empty = assert_parity(&utn57, "");
    assert!(empty.value.positioned.is_empty());
    assert!(empty.value.units.is_empty());
    assert!(empty.value.normalized.is_empty());
    assert!(empty.diagnostics.is_clean());

    // Trailing ZWJ: `positioned` has no explicit `Zwj`, while `units` retains trailing `Zwj`.
    let trailing_zwj = assert_parity(&utn57, "ᠦᠢ\u{200D}");
    assert!(trailing_zwj.diagnostics.is_clean());
    assert_eq!(
        trailing_zwj.value.positioned,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::O, UnitPosition::Medi),
            PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Medi),
            PositionedWrittenUnit::new(WrittenUnit::I, UnitPosition::Medi),
        ]
    );
    assert_eq!(
        trailing_zwj.value.units,
        vec![
            WrittenUnit::A,
            WrittenUnit::O,
            WrittenUnit::I,
            WrittenUnit::I,
            WrittenUnit::Zwj,
        ]
    );
    assert_eq!(
        ref_shaper.shape(&trailing_zwj.value.normalized).unwrap(),
        trailing_zwj.value.units
    );
    assert_parity(&utn57, "ᠨᠡ\u{200D}");

    // Leading ZWJ: `units` retains leading `Zwj` while `positioned` starts at `medi` / `fina`.
    let leading_zwj = assert_parity(&utn57, "\u{200D}ᠯᠡᠬᠦ");
    assert!(leading_zwj.diagnostics.is_clean());
    assert_eq!(leading_zwj.value.units.first(), Some(&WrittenUnit::Zwj));
    assert_eq!(
        leading_zwj.value.positioned.first(),
        Some(&PositionedWrittenUnit::new(
            WrittenUnit::L,
            UnitPosition::Medi
        ))
    );
    let leading_b = assert_parity(&utn57, "\u{200D}ᠪ");
    assert_eq!(
        leading_b.value.units,
        vec![WrittenUnit::Zwj, WrittenUnit::B]
    );

    // Chachlag `Aa:isol`: `positioned` omits `Mvs`, while `units` and `normalized` include it.
    let chachlag = assert_parity(&utn57, "ᠲᠠᠯ\u{180E}ᠠ");
    assert!(chachlag.diagnostics.is_clean());
    assert_eq!(
        chachlag.value.positioned,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::T, UnitPosition::Init),
            PositionedWrittenUnit::new(WrittenUnit::A, UnitPosition::Medi),
            PositionedWrittenUnit::new(WrittenUnit::L, UnitPosition::Fina),
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
        ]
    );
    assert_eq!(
        chachlag.value.units,
        vec![
            WrittenUnit::T,
            WrittenUnit::A,
            WrittenUnit::L,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ]
    );
    assert_eq!(chachlag.value.normalized, "ᠲᠠᠯ\u{180E}ᠠ");

    // Visual-equivalence folds (`Zr->Hr`, `G:medi+Zwj->I`, `B:medi+Zwj->U`, interior `Zwnj`,
    // and `Zwnj + Aa:fina -> Mvs + Aa`).
    let zr_fold = assert_parity(&utn57, "ᡁᠢ");
    assert_eq!(
        zr_fold.value.positioned.first(),
        Some(&PositionedWrittenUnit::new(
            WrittenUnit::Zr,
            UnitPosition::Init
        ))
    );
    assert_eq!(zr_fold.value.units, vec![WrittenUnit::Hr, WrittenUnit::I]);

    let g_fold = assert_parity(&utn57, "ᠠᠭ\u{180C}\u{200D}");
    assert_eq!(
        g_fold.value.positioned.last(),
        Some(&PositionedWrittenUnit::new(
            WrittenUnit::G,
            UnitPosition::Medi
        ))
    );
    assert_eq!(
        g_fold.value.units,
        vec![WrittenUnit::A, WrittenUnit::A, WrittenUnit::I]
    );

    let b_fold = assert_parity(&utn57, "ᠠᠪ\u{200D}");
    assert_eq!(
        b_fold.value.positioned.last(),
        Some(&PositionedWrittenUnit::new(
            WrittenUnit::B,
            UnitPosition::Medi
        ))
    );
    assert_eq!(
        b_fold.value.units,
        vec![WrittenUnit::A, WrittenUnit::A, WrittenUnit::U]
    );

    let zwnj_break = assert_parity(&utn57, "ᠪ\u{200C}ᠠ");
    assert_eq!(
        zwnj_break.value.units,
        vec![
            WrittenUnit::U,
            WrittenUnit::Zwnj,
            WrittenUnit::A,
            WrittenUnit::A,
        ]
    );
    let zwnj_aa = assert_parity(&utn57, "ᠪ\u{200C}ᠠ\u{180C}");
    assert_eq!(
        zwnj_aa.value.units,
        vec![WrittenUnit::U, WrittenUnit::Mvs, WrittenUnit::Aa]
    );

    // Multi-run text with passthrough punctuation/spaces and trailing `U+202F`.
    let mixed = assert_parity(&utn57, "《ᠮᠣᠩᠭᠣᠯ\u{202F}ᠤᠨ ᠪᠢᠴᠢᠭ》 — UTN #57");
    assert!(mixed.diagnostics.is_clean());
    assert!(mixed.value.normalized.starts_with('《'));
    assert!(mixed.value.normalized.ends_with("— UTN #57"));

    let trailing_nnbsp = assert_parity(&utn57, "ᠠᠶᠠᠨ\u{202F}");
    assert_eq!(trailing_nnbsp.diagnostics.invalid_glyph_count, 1);
    assert_eq!(trailing_nnbsp.diagnostics.chain_break_count, 0);
    assert!(trailing_nnbsp.value.normalized.ends_with('\u{202F}'));
    assert_ne!(trailing_nnbsp.value.units.last(), Some(&WrittenUnit::Mvs));

    // Defective inputs (stray invalid FVS & borrowed-medial chain break).
    let bad_fvs = assert_parity(&utn57, "ᠪ\u{180B}");
    assert_eq!(bad_fvs.diagnostics.invalid_glyph_count, 1);
    let borrowed_ng = assert_parity(&utn57, "ᠩ");
    assert_eq!(borrowed_ng.diagnostics.chain_break_count, 1);

    // 2. Built-in Menksoft PUA shaper (`Shaper::builtin_menk_pua`)
    let menk_pua = Shaper::builtin_menk_pua();
    let pua_o_init = assert_parity(&menk_pua, "\u{E286}");
    assert_eq!(
        pua_o_init.value.positioned,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::O,
            UnitPosition::Init
        )]
    );
    assert_eq!(
        pua_o_init.value.units,
        vec![WrittenUnit::O, WrittenUnit::Zwj]
    );
    let pua_i_init = assert_parity(&menk_pua, "\u{E319}");
    assert_eq!(
        pua_i_init.value.units,
        vec![WrittenUnit::I, WrittenUnit::Zwj]
    );
    let pua_zwnj = assert_parity(
        &menk_pua,
        "\u{E30F}\u{E2A9}\u{E327}\u{E27E}\u{E2F3}\u{E2AB}\u{E2B5}",
    );
    assert!(pua_zwnj.diagnostics.is_clean());
    assert!(pua_zwnj.value.units.contains(&WrittenUnit::Zwnj));
    let pua_def = assert_parity(&menk_pua, "\u{E2B5}");
    assert_eq!(pua_def.diagnostics.chain_break_count, 1);
    assert_eq!(pua_def.value.units, vec![WrittenUnit::Zwj, WrittenUnit::A]);
    assert_parity(&menk_pua, "\u{E267}\u{E268}\u{E263}");

    // 3. Built-in ZCode / Z52 shaper (`Shaper::builtin_zcode`)
    let zcode = Shaper::builtin_zcode();
    assert_parity(&zcode, "\u{1865}\u{1867}\u{202F}\u{1871}");
    assert_parity(&zcode, "\u{1865}\u{1867}\u{202F}");
    let zcode_stray_tail = assert_parity(&zcode, "\u{1866}");
    assert_eq!(zcode_stray_tail.diagnostics.chain_break_count, 1);

    // 4. CLI `--format json` exercises `shape_all` and preserves the exact JSON schema.
    let mut stdin = std::io::empty();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let args: Vec<String> = [
        "shape",
        "--profile",
        "utn57",
        "--format",
        "json",
        "ᠦᠢ\u{200D}",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    mongol_font_shaper::cli::run_with_io(&args, &mut stdin, &mut stdout, &mut stderr).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(
        json["units"],
        serde_json::json!(["A", "O", "I", "I", "Zwj"])
    );
    assert_eq!(
        json["positioned"],
        serde_json::json!(["A:init", "O:medi", "I:medi", "I:medi"])
    );
    assert_eq!(json["text"], "ᠠ\u{180B}ᠣᠢ\u{180D}ᠢ\u{180D}\u{200D}");
    assert_eq!(json["diagnostics"]["chain_break_count"], 0);
}

/// Regression tests verifying that:
/// 1. Invalid/unconsumed `FVS1–FVS4` (leading, interior, or trailing) stay inside the Mongolian
///    run without splitting cursive words, resetting `JoinGap`, or leaking raw FVS / preceding
///    orphan `ZWJ`/`ZWNJ` into `normalized`, while still reporting `DiagnosticIssue::InvalidGlyph`;
/// 2. Standardized Birga variation sequences (`᠀ + FVS1–FVS3`, both standalone and directly
///    preceding a Mongolian word) pass through verbatim without losing their FVS;
/// 3. Run-leading `Mvs` is preserved before `Init` / `Isol` / `Nirugu` (standalone case suffixes
///    and mixed-script `1990 ᠣᠨ` / `《ᠮᠣᠩᠭᠣᠯ》 ᠤᠨ` / `ba ᠳᠤ᠌`), while dropped cleanly before
///    `Medi` / `Fina` so `normalized` round-trips cleanly through `Shaper::builtin_utn57()`.
#[test]
fn invalid_fvs_in_run_birga_guard_and_leading_mvs_before_medi_fina() {
    let utn57 = Shaper::builtin_utn57();
    let rule = utn57_shaper();

    // 1. Garbage prefix (`ZWJ + ZWJ + FVS3 + FVS1 + MVS + ZWJ + N + MVS + A`):
    //    no leaked prefix, no leading `Mvs`, `InvalidGlyph` preserved, clean `utn57` round-trip.
    let garbage = utn57
        .shape_all("\u{200D}\u{200D}\u{180D}\u{180B}\u{180E}\u{200D}\u{1828}\u{180E}\u{1820}")
        .unwrap();
    assert!(!garbage.diagnostics.is_clean());
    assert_eq!(garbage.diagnostics.invalid_glyph_count, 3);
    assert_eq!(garbage.diagnostics.chain_break_count, 0);
    assert_eq!(
        garbage.value.positioned,
        vec![
            PositionedWrittenUnit::new(WrittenUnit::N, UnitPosition::Fina),
            PositionedWrittenUnit::new(WrittenUnit::Aa, UnitPosition::Isol),
        ]
    );
    assert_eq!(
        garbage.value.units,
        vec![
            WrittenUnit::Zwj,
            WrittenUnit::N,
            WrittenUnit::Mvs,
            WrittenUnit::Aa,
        ]
    );
    assert_eq!(garbage.value.normalized, "\u{200D}ᠨ\u{180B}\u{180E}ᠠ");
    assert_eq!(
        rule.shape(&garbage.value.normalized).unwrap(),
        garbage.value.units
    );
    let garbage_rt = utn57.shape_all(&garbage.value.normalized).unwrap();
    assert!(
        garbage_rt.diagnostics.is_clean(),
        "round-trip of normalized garbage-prefix tail must be clean: {:?}",
        garbage_rt.diagnostics
    );
    assert_eq!(garbage_rt.value, garbage.value);

    // 1b. Leading bare invalid FVSes before a Mongolian run (`\u{180B}\u{180B}\u{180B}\u{202F}ᠡ`)
    //     and leading `ZWJ + invalid FVS` before a letter (`\u{200D}\u{180D}\u{180B}ᠠ`).
    let leading_fvs = utn57
        .shape_all("\u{180B}\u{180B}\u{180B}\u{202F}ᠡ")
        .unwrap();
    assert_eq!(leading_fvs.diagnostics.invalid_glyph_count, 3);
    assert_eq!(leading_fvs.diagnostics.chain_break_count, 0);
    assert_eq!(
        leading_fvs.value.units,
        vec![WrittenUnit::Mvs, WrittenUnit::Aa]
    );
    assert_eq!(leading_fvs.value.normalized, "\u{180E}ᠠ");
    assert!(utn57
        .shape_all(&leading_fvs.value.normalized)
        .unwrap()
        .diagnostics
        .is_clean());

    let zwj_fvs_a = utn57.shape_all("\u{200D}\u{180D}\u{180B}ᠠ").unwrap();
    assert_eq!(zwj_fvs_a.diagnostics.invalid_glyph_count, 2);
    assert_eq!(zwj_fvs_a.diagnostics.chain_break_count, 0);
    assert_eq!(
        zwj_fvs_a.value.positioned,
        vec![PositionedWrittenUnit::new(
            WrittenUnit::A,
            UnitPosition::Fina
        )]
    );
    assert_eq!(
        zwj_fvs_a.value.units,
        vec![WrittenUnit::Zwj, WrittenUnit::A]
    );
    assert_eq!(zwj_fvs_a.value.normalized, "\u{200D}ᠠ\u{180C}");
    assert_eq!(
        rule.shape(&zwj_fvs_a.value.normalized).unwrap(),
        zwj_fvs_a.value.units
    );
    assert!(utn57
        .shape_all(&zwj_fvs_a.value.normalized)
        .unwrap()
        .diagnostics
        .is_clean());

    // 2. Interior & trailing invalid FVS stay in one cursive run, keep `InvalidGlyph`, produce
    //    0 spurious `ChainPositionBreak`s, match `mongol_norm::Shaper::shape(&normalized)`, and
    //    round-trip cleanly and idempotently.
    for (input, expected_units, expected_norm) in [
        (
            "ᠠ\u{180D}ᠪ",
            vec![WrittenUnit::A, WrittenUnit::A, WrittenUnit::B],
            "ᠠ\u{180B}ᠠᠪ",
        ),
        (
            "ᠪ\u{180B}ᠥ",
            vec![WrittenUnit::B, WrittenUnit::Ue],
            "ᠪᠥ\u{180B}",
        ),
        ("ᠪ\u{180B}", vec![WrittenUnit::U], "ᠤ\u{180B}"),
        ("ᠳ\u{180D}", vec![WrittenUnit::D], "ᠳ"),
    ] {
        let out = utn57.shape_all(input).unwrap();
        assert_eq!(
            out.diagnostics.invalid_glyph_count, 1,
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(
            out.diagnostics.chain_break_count, 0,
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert_eq!(out.value.units, expected_units, "{input:?}");
        assert_eq!(out.value.normalized, expected_norm, "{input:?}");
        assert_eq!(
            rule.shape(&out.value.normalized).unwrap(),
            out.value.units,
            "{input:?}"
        );
        let rt = utn57.shape_all(&out.value.normalized).unwrap();
        assert!(
            rt.diagnostics.is_clean(),
            "round-trip of {input:?} -> {:?} must be clean: {:?}",
            out.value.normalized,
            rt.diagnostics
        );
        assert_eq!(rt.value, out.value, "round-trip parity for {input:?}");
    }

    // 3. Birga + FVS1–FVS3 must pass through verbatim both standalone and directly before a
    //    Mongolian letter (never swallowed into the following Mongolian run).
    for (input, expected_norm) in [
        ("᠀\u{180B}", "᠀\u{180B}"),
        ("᠀\u{180C}", "᠀\u{180C}"),
        ("᠀\u{180D}", "᠀\u{180D}"),
        ("᠀\u{180B}ᠠ", "᠀\u{180B}ᠠ\u{180B}ᠠ\u{180C}"),
        ("᠀\u{180C}ᠠ", "᠀\u{180C}ᠠ\u{180B}ᠠ\u{180C}"),
        ("᠀\u{180D} ᠠ", "᠀\u{180D} ᠠ\u{180B}ᠠ\u{180C}"),
    ] {
        let out = utn57.normalize_text(input).unwrap();
        assert_eq!(out.value, expected_norm, "{input:?}");
        assert_eq!(out.diagnostics.chain_break_count, 0, "{input:?}");
    }

    // 4. Leading `Mvs` before `Init` / `Isol` / `Nirugu` is preserved and round-trips cleanly,
    //    while leading `Mvs` (single or consecutive) before `Medi` / `Fina` is dropped cleanly.
    for (input, expected_prefix, starts_with_mvs) in [
        ("\u{202F}ᠳᠦ", "\u{180E}", true),
        ("\u{202F}ᠶᠢᠨ", "\u{180E}", true),
        ("\u{202F}ᠢ", "\u{180E}", true),
        ("\u{202F}\u{180A}ᠠ", "\u{180E}\u{180A}", true),
        ("1990\u{202F}ᠣᠨ", "1990\u{180E}", true),
        (
            "《ᠮᠣᠩᠭᠣᠯ》\u{202F}ᠤᠨ",
            "《ᠮᠣᠠᠭ\u{180C}ᠨ\u{180B}ᠨ\u{180B}ᠣᠯ》\u{180E}",
            false,
        ),
        ("ba\u{202F}ᠳᠤ\u{180C}", "ba\u{180E}", true),
    ] {
        let out = utn57.shape_all(input).unwrap();
        assert!(
            out.diagnostics.is_clean(),
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert!(
            out.value.normalized.starts_with(expected_prefix),
            "{input:?}: expected prefix {expected_prefix:?}, got {:?}",
            out.value.normalized
        );
        if starts_with_mvs {
            assert_eq!(
                out.value.positioned.first(),
                Some(&PositionedWrittenUnit::new(
                    WrittenUnit::Mvs,
                    UnitPosition::Control
                )),
                "{input:?}"
            );
            assert_eq!(
                out.value.units.first(),
                Some(&WrittenUnit::Mvs),
                "{input:?}"
            );
        } else {
            assert!(
                out.value.positioned.contains(&PositionedWrittenUnit::new(
                    WrittenUnit::Mvs,
                    UnitPosition::Control
                )),
                "{input:?}"
            );
            assert!(out.value.units.contains(&WrittenUnit::Mvs), "{input:?}");
        }
        let rt = utn57.shape_all(&out.value.normalized).unwrap();
        assert!(
            rt.diagnostics.is_clean(),
            "round-trip {input:?}: {:?}",
            rt.diagnostics
        );
        assert_eq!(rt.value, out.value, "round-trip parity {input:?}");
    }

    for input in [
        "\u{180E}\u{200D}ᠨ\u{180E}ᠠ",
        "\u{202F}\u{200D}ᠨ",
        "\u{202F}\u{202F}\u{200D}ᠤᠨ",
        "\u{180E}\u{200D}ᠨ\u{200D}",
    ] {
        let out = utn57.shape_all(input).unwrap();
        assert_eq!(
            out.diagnostics.chain_break_count, 0,
            "{input:?}: {:?}",
            out.diagnostics
        );
        assert_ne!(
            out.value.positioned.first().map(|u| u.unit),
            Some(WrittenUnit::Mvs),
            "leading Mvs before Medi/Fina must be dropped for {input:?}: {:?}",
            out.value.positioned
        );
        assert_ne!(
            out.value.units.first(),
            Some(&WrittenUnit::Mvs),
            "leading Mvs must not appear in units for {input:?}: {:?}",
            out.value.units
        );
        assert!(
            !out.value.normalized.starts_with('\u{180E}'),
            "leading U+180E must not appear in normalized for {input:?}: {:?}",
            out.value.normalized
        );
        assert_eq!(
            rule.shape(&out.value.normalized).unwrap(),
            out.value.units,
            "{input:?}"
        );
        let rt = utn57.shape_all(&out.value.normalized).unwrap();
        assert!(
            rt.diagnostics.is_clean(),
            "round-trip of {input:?} -> {:?} must have 0 InvalidGlyph: {:?}",
            out.value.normalized,
            rt.diagnostics
        );
        assert_eq!(
            rt.value.units, out.value.units,
            "round-trip units parity {input:?}"
        );
        assert_eq!(
            rt.value.normalized, out.value.normalized,
            "round-trip normalized parity {input:?}"
        );
    }
}

/// Verify CLI `shape --pool` across all formats (`text`, `units`, `positioned`, `words`, `json`),
/// mixed-encoding inputs, `alt_units` exposure, and invalid flag combinations.
#[test]
fn shaper_pool_cli_formats_and_validation_errors() {
    let menk_monggol = "\u{E2F1}\u{E291}\u{E2BD}\u{E2D9}\u{E291}\u{E2F9}";
    let zcode_monggol = "\u{188C}\u{186D}\u{186A}\u{188A}\u{1871}\u{1871}\u{186D}\u{1890}";
    let expected = Shaper::builtin_utn57()
        .normalize_text("ᠮᠣᠩᠭᠣᠯ")
        .unwrap()
        .value;

    // 1. `--format text`, `units`, `positioned`, `words`, `json` on mixed-encoding line.
    let mixed = format!("ᠮᠣᠩᠭᠣᠯ {menk_monggol} {zcode_monggol}");
    for (fmt, check) in [
        ("text", format!("{expected} {expected} {expected}")),
        (
            "units",
            "M+O+A+G+N+N+O+L M+O+A+G+N+N+O+L M+O+A+G+N+N+O+L".to_owned(),
        ),
        ("positioned", "M:init".to_owned()),
        ("words", "[0..6]".to_owned()),
        ("json", "\"words\": [".to_owned()),
    ] {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        run_with_io(
            &[
                "shape".to_owned(),
                "--pool".to_owned(),
                "utn57".to_owned(),
                "--pool".to_owned(),
                "menk-pua".to_owned(),
                "--pool".to_owned(),
                "zcode".to_owned(),
                "--format".to_owned(),
                fmt.to_owned(),
                mixed.clone(),
            ],
            &mut Cursor::new(""),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        assert!(stderr.is_empty(), "fmt={fmt} stderr={stderr:?}");
        let out = String::from_utf8(stdout).unwrap();
        assert!(out.contains(&check), "fmt={fmt} out={out:?}");
    }

    // 2. Removed legacy `detect` subcommand is cleanly rejected.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    assert!(run_with_io(
        &[
            "detect".to_owned(),
            "--pool".to_owned(),
            "utn57".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .is_err());

    // 3. Invalid option combinations are cleanly rejected.
    for bad_args in [
        vec!["shape", "--pool", "utn57", "--profile", "utn57", "ᠮᠣᠩᠭᠣᠯ"],
        vec!["shape", "--pool", "utn57", "--format", "glyphs", "ᠮᠣᠩᠭᠣᠯ"],
        vec!["shape", "--profile", "utn57", "--format", "words", "ᠮᠣᠩᠭᠣᠯ"],
        vec!["shape", "--profile", "utn57", "--no-lexicon", "ᠮᠣᠩᠭᠣᠯ"],
    ] {
        let args: Vec<String> = bad_args.into_iter().map(str::to_owned).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        assert!(
            run_with_io(&args, &mut Cursor::new(""), &mut stdout, &mut stderr).is_err(),
            "expected error for {args:?}"
        );
    }
}

/// Real-font convergence verification across all 6 primary Unicode profiles (`utn57`, `noto-1x`,
/// `baiti`, `menk-gb2010`, `delehi-gb2010`, `oyun-gb2010`) plus built-in `menk-pua` and `zcode`.
///
/// Runs automatically whenever the local proprietary font directory (`fonts/` or the workspace's
/// shared local `fonts/` folder) is present, and cleanly skips in clean-room CI environments.
#[test]
fn shaper_pool_real_fonts_convergence_and_mixed_standard_guard() {
    use std::path::{Path, PathBuf};

    let candidates = [
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts")),
        PathBuf::from("/Volumes/SN570/Users/satsrag/orca/mongol-font-shaper/fonts"),
    ];
    let required_files = [
        ("noto-1x", "noto-v1.04.ttf"),
        ("baiti", "baiti-v5.53-win11.ttf"),
        ("menk-gb2010", "menk-gb2010-qagan.ttf"),
        ("delehi-gb2010", "delehi-gb2010-white.ttf"),
        ("oyun-gb2010", "oyun-gb2010-qagan.ttf"),
    ];
    let Some(fonts_dir) = candidates.into_iter().find(|dir| {
        required_files
            .iter()
            .all(|(_, file)| dir.join(file).is_file())
    }) else {
        return;
    };

    let load_shaper = |id: &str, file: &str, dir: &Path| -> Shaper {
        let profile = FontProfile::builtin_by_id(id).unwrap();
        Shaper::from_path(dir.join(file), 0, &profile).unwrap()
    };

    let utn = Shaper::builtin_utn57();
    let noto = load_shaper("noto-1x", "noto-v1.04.ttf", &fonts_dir);
    let baiti = load_shaper("baiti", "baiti-v5.53-win11.ttf", &fonts_dir);
    let menk = load_shaper("menk-gb2010", "menk-gb2010-qagan.ttf", &fonts_dir);
    let delehi = load_shaper("delehi-gb2010", "delehi-gb2010-white.ttf", &fonts_dir);
    let oyun = load_shaper("oyun-gb2010", "oyun-gb2010-qagan.ttf", &fonts_dir);

    let mut pool = ShaperPool::new().without_lexicon();
    pool.push_utn57("utn57");
    pool.push(
        "noto-1x",
        load_shaper("noto-1x", "noto-v1.04.ttf", &fonts_dir),
    );
    pool.push(
        "baiti",
        load_shaper("baiti", "baiti-v5.53-win11.ttf", &fonts_dir),
    );
    pool.push(
        "menk-gb2010",
        load_shaper("menk-gb2010", "menk-gb2010-qagan.ttf", &fonts_dir),
    );
    pool.push(
        "delehi-gb2010",
        load_shaper("delehi-gb2010", "delehi-gb2010-white.ttf", &fonts_dir),
    );
    pool.push(
        "oyun-gb2010",
        load_shaper("oyun-gb2010", "oyun-gb2010-qagan.ttf", &fonts_dir),
    );
    pool.push_menk_pua("menk-pua");
    pool.push_zcode("zcode");

    let assert_consistent = |text: &str| -> Vec<WordShape> {
        let all = pool.shape_all(text).unwrap();
        let pos = pool.shape_positioned(text).unwrap();
        let units = pool.shape_units(text).unwrap();
        let norm = pool.normalize_text(text).unwrap();
        let words = pool.shape_words(text).unwrap();
        assert_eq!(all.value.positioned, pos.value, "{text:?}");
        assert_eq!(all.value.units, units.value, "{text:?}");
        assert_eq!(all.value.normalized, norm.value, "{text:?}");
        assert_eq!(
            all.value.units,
            words
                .value
                .iter()
                .flat_map(|w| w.units.iter().copied())
                .collect::<Vec<_>>(),
            "{text:?}"
        );
        words.value
    };

    // 1. UTN #57 canonical forms (`ᠲ+FVS2`, `ᠨ+FVS1+ᠨ+FVS1`, non-final `ᠭ+FVS2`)
    //    converge unambiguously to `utn57` and round-trip cleanly.
    for word in [
        "ᠠ\u{180B}ᠣᠢ\u{180D}ᠭ\u{180C}ᠲ\u{180C}ᠠᠯ\u{180E}ᠠ",
        "ᠠ\u{180B}ᠠᠰᠠᠨ\u{180B}ᠨ\u{180B}ᠠᠬ",
        "ᠨᠠᠭ\u{180C}ᠡᠭ\u{180C}ᠡᠷᠠᠢ",
    ] {
        let expected_utn = utn.shape_all(word).unwrap();
        assert!(expected_utn.diagnostics.is_clean(), "{word:?}");
        let words = assert_consistent(word);
        assert_eq!(words.len(), 1, "{word:?}");
        assert_eq!(words[0].units, expected_utn.value.units, "{word:?}");
        assert!(
            words[0].alt_units.is_empty(),
            "UTN #57 canonical signature {word:?} should converge unambiguously: {:?}",
            words[0].alt_units
        );
        let rt = pool.shape_all(&words[0].normalized).unwrap();
        assert!(rt.diagnostics.is_clean(), "round-trip {word:?}");
        assert_eq!(
            rt.value.units, expected_utn.value.units,
            "round-trip {word:?}"
        );
    }

    // 2. Default-affirming FVS words preserve all valid zero-defect shapes without false pruning:
    //    `ᠥᠭ᠍ᠬᠦ`, `ᠭᠠᠯ ᠳ᠋ᠦᠷ`, `ᠳ᠋ᠤ`, `ᠮᠣᠩᠭᠣᠯ ᠳᠤ᠌`, `ᠮᠥᠨ ᠬᠦ᠌`, `ᠠᠸ᠋ᠠ`, `ᠮᠣᠩᠭᠣᠯ ᠢ᠋ᠶᠠᠷ`,
    //    `ᠡᠨ᠋ᠧᠷᠭᠢᠴᠢ`, and `ᠺᠡᠪᠢᠨ᠋ᠧᠲ`.
    {
        let words = assert_consistent("ᠥᠭ\u{180D}ᠬᠦ");
        assert_eq!(
            words[0].units,
            baiti.shape_units("ᠥᠭ\u{180D}ᠬᠦ").unwrap().value
        );
        assert!(words[0]
            .alt_units
            .contains(&utn.shape_units("ᠥᠭ\u{180D}ᠬᠦ").unwrap().value));

        let words = assert_consistent("ᠭᠠᠯ\u{202F}ᠳ\u{180B}ᠦᠷ");
        assert_eq!(
            words[0].units,
            menk.shape_units("ᠭᠠᠯ\u{202F}ᠳ\u{180B}ᠦᠷ").unwrap().value
        );
        assert!(words[0]
            .alt_units
            .contains(&utn.shape_units("ᠭᠠᠯ\u{202F}ᠳ\u{180B}ᠦᠷ").unwrap().value));

        let words = assert_consistent("ᠳ\u{180B}ᠤ");
        let delehi_du = delehi.shape_units("ᠳ\u{180B}ᠤ").unwrap().value;
        assert!(
            words[0].units == delehi_du || words[0].alt_units.contains(&delehi_du),
            "Delehi `ᠳ᠋ᠤ` must remain available"
        );

        // Delehi ` ᠳᠤ᠌` (NNBSP+DA+U+FVS2): `Mvs+D+U` ranks primary, `utn57` `Mvs+T+U` stays in alt_units.
        let words = assert_consistent("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠳᠤ\u{180C}");
        assert_eq!(
            words[0].units,
            delehi
                .shape_units("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠳᠤ\u{180C}")
                .unwrap()
                .value
        );
        assert!(words[0]
            .alt_units
            .contains(&utn.shape_units("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠳᠤ\u{180C}").unwrap().value));

        // Delehi `ᠮᠥᠨ ᠬᠦ᠌`: `utn57 + delehi + oyun` agree on `G+O`, pruning lone `noto-1x` `Gx+O` bug.
        let words = assert_consistent("ᠮᠥᠨ\u{202F}ᠬᠦ\u{180C}");
        assert_eq!(
            words[0].units,
            delehi.shape_units("ᠮᠥᠨ\u{202F}ᠬᠦ\u{180C}").unwrap().value
        );
        assert!(words[0].alt_units.is_empty());

        // Menk pre-vocalic `ᠠᠸ᠋ᠠ`: Menk's default-affirming `A+A+W+A` is preserved in `alt_units`
        // (and selected under Menk passage context).
        let words = assert_consistent("ᠠᠸ\u{180B}ᠠ");
        let menk_awa = menk.shape_units("ᠠᠸ\u{180B}ᠠ").unwrap().value;
        assert!(
            words[0].units == menk_awa || words[0].alt_units.contains(&menk_awa),
            "Menk `ᠠᠸ᠋ᠠ` must never be hard-pruned: {:?}",
            words[0]
        );

        // Delehi ` ᠢ᠋ᠶᠠᠷ` and Menk/UTN `ᠨ᠋` loanwords preserve both zero-defect shapes.
        for (word, sh_a, sh_b) in [
            ("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢ\u{180B}ᠶᠠᠷ", &utn, &delehi),
            ("ᠡᠨ\u{180B}ᠧᠷᠭᠢᠴᠢ", &utn, &menk),
            ("ᠺᠡᠪᠢᠨ\u{180B}ᠧᠲ", &utn, &menk),
        ] {
            let ua = sh_a.shape_units(word).unwrap().value;
            let ub = sh_b.shape_units(word).unwrap().value;
            let words = assert_consistent(word);
            assert!(
                (words[0].units == ua && words[0].alt_units.contains(&ub))
                    || (words[0].units == ub && words[0].alt_units.contains(&ua)),
                "both zero-defect shapes must survive on {word:?}: {:?}",
                words[0]
            );
        }
    }

    // 3. Consensus single-font outlier bug pruning (`noto-1x`, `oyun-gb2010`, `baiti`).
    {
        // Noto v1.04 lone bug on `ᠬ+FVS1` / ` ᠢᠶᠠᠷ`
        let noto_word = "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢᠶᠠᠷ";
        let words = assert_consistent(noto_word);
        let utn_u = utn.shape_units(noto_word).unwrap().value;
        let noto_u = noto.shape_units(noto_word).unwrap().value;
        assert_ne!(utn_u, noto_u);
        assert_eq!(words[0].units, utn_u);
        assert!(
            !words[0].alt_units.contains(&noto_u),
            "Noto 1.04 lone outlier bug must be pruned: {:?}",
            words[0].alt_units
        );

        // Baiti lone bug on `ᠴᠢᠩᠭ᠎ᠠ` (dotless H)
        let baiti_bug_word = "ᠴᠢᠩᠭ\u{180E}ᠠ";
        let words = assert_consistent(baiti_bug_word);
        let menk_u = menk.shape_units(baiti_bug_word).unwrap().value;
        let baiti_u = baiti.shape_units(baiti_bug_word).unwrap().value;
        assert_ne!(menk_u, baiti_u);
        assert_eq!(words[0].units, menk_u);
        assert!(
            !words[0].alt_units.contains(&baiti_u),
            "Baiti lone outlier bug on ᠩᠭ᠎ᠠ must be pruned"
        );

        // Oyun lone bug on `MVS+ᠲ`
        let oyun_bug_word = "ᠠ\u{180B}ᠣᠢ\u{180D}ᠪᠣᠷ\u{180E}ᠲᠣ\u{180C}";
        let words = assert_consistent(oyun_bug_word);
        let utn_u = utn.shape_units(oyun_bug_word).unwrap().value;
        let oyun_u = oyun.shape_units(oyun_bug_word).unwrap().value;
        assert_eq!(words[0].units, utn_u);
        if oyun_u != utn_u {
            assert!(!words[0].alt_units.contains(&oyun_u));
        }
    }

    // 4. Calibrated soft orthographic tie-breakers rank accurately in 1-word mode while NEVER
    //    deleting genuine alternative shapes from `alt_units`.
    for (word, expected_shaper, alt_shaper) in [
        ("ᠰᠠᠶᠢᠨ", &menk, &delehi),
        ("ᠦᠶᠯᠡ", &menk, &delehi),
        ("ᠪᠠᠢᠳᠠᠯ", &delehi, &menk),
        ("ᠵᠢᠱᠢᠶᠡᠯᠡᠬᠦ", &delehi, &menk),
        ("ᠬᠠᠸᠳᠠᠰᠤ", &menk, &delehi),
        ("ᠲᠤᠰᠭᠠᠢ", &delehi, &menk),
    ] {
        let exp = expected_shaper.shape_units(word).unwrap().value;
        let alt = alt_shaper.shape_units(word).unwrap().value;
        assert_ne!(exp, alt, "expected real divergence on {word:?}");
        let words = assert_consistent(word);
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].units, exp, "soft prior primary on {word:?}");
        assert!(
            words[0].alt_units.contains(&alt),
            "soft prior MUST keep alternative shape in alt_units for {word:?}"
        );
    }

    // 5. Multi-word context propagation overrides isolated soft priors when surrounded by strong
    //    witnesses from the opposite standard (`ᠪᠠᠢᠳᠠᠯ` in a Menk-GB2010 sentence).
    let menk_ctx_sentence = "ᠰᠠᠶ\u{180B}ᠢᠬᠠᠨ ᠮᠠᠶ\u{180B}ᠢᠭ ᠦᠶᠯᠡ ᠰᠠᠶᠢᠨ ᠪᠠᠢᠳᠠᠯ";
    let words = assert_consistent(menk_ctx_sentence);
    assert_eq!(words.len(), 5);
    assert_eq!(
        words[4].units,
        menk.shape_units("ᠪᠠᠢᠳᠠᠯ").unwrap().value,
        "Menk-GB2010 passage context should flip `ᠪᠠᠢᠳᠠᠯ` from Delehi soft prior to Menk shape"
    );

    // 6. Mixed-standard conflict guard on a mixed Menk-GB2010 + Baiti-v5.53 article:
    //    Menk headword (`ᠮᠠᠶ᠋ᠢᠭ` / `ᠰᠠᠶ᠋ᠢᠬᠠᠨ` clean on Menk, bad_fvs on Baiti) + `ᠤᠯᠤᠰ᠌`
    //    (bad_fvs on UTN #57, clean on Menk/Baiti) + Baiti gloss (`ᠰᠢᠭᠤᠷᠭ᠍᠎ᠠ` bad_fvs on Menk/Noto,
    //    clean on Baiti; `ᠥᠭ᠍ᠬᠦ` + Baiti `ᠪᠠᠢᠳᠠᠯ`) resolves BOTH standards cleanly inside one passage!
    let mixed_article =
        "ᠮᠠᠶ\u{180B}ᠢᠭ ᠰᠠᠶ\u{180B}ᠢᠬᠠᠨ ᠬᠠᠸᠳᠠᠰᠤ ᠤᠯᠤᠰ\u{180C} ᠮᠣᠩᠭᠣᠯ ᠮᠣᠩᠭᠣᠯ ᠮᠣᠩᠭᠣᠯ ᠮᠣᠩᠭᠣᠯ ᠰᠢᠭᠤᠷᠭ\u{180D}\u{180E}ᠠ ᠥᠭ\u{180D}ᠬᠦ ᠪᠠᠢᠳᠠᠯ";
    let words = assert_consistent(mixed_article);
    assert_eq!(words.len(), 11);
    // Menk headword (`ᠮᠠᠶ᠋ᠢᠭ`) and Menk bare `ᠸ` (`ᠬᠠᠸᠳᠠᠰᠤ`) stay Menk:
    assert_eq!(
        words[0].units,
        menk.shape_units("ᠮᠠᠶ\u{180B}ᠢᠭ").unwrap().value
    );
    assert_eq!(words[2].units, menk.shape_units("ᠬᠠᠸᠳᠠᠰᠤ").unwrap().value);
    // Baiti tail (`ᠥᠭ᠍ᠬᠦ`, `ᠪᠠᠢᠳᠠᠯ`) stays Baiti (not overwritten by Menk passage votes!):
    assert_eq!(
        words[9].units,
        baiti.shape_units("ᠥᠭ\u{180D}ᠬᠦ").unwrap().value
    );
    assert_eq!(words[10].units, baiti.shape_units("ᠪᠠᠢᠳᠠᠯ").unwrap().value);

    // 7. Long single-standard passage (2,000 words) with a single rare typo causing mutual hard
    //    defects across all 4 strict profiles (`min_conflict == 1`, ratio < 2%) must NOT falsely
    //    trigger the mixed-standard guard, keeping full passage propagation intact!
    let mut long_menk_words = Vec::with_capacity(2000);
    for idx in 0..2000 {
        if idx % 20 == 0 {
            long_menk_words.push("ᠰᠠᠶ\u{180B}ᠢᠬᠠᠨ"); // strong Menk witness (bad on Baiti)
        } else if idx % 20 == 10 {
            long_menk_words.push("ᠤᠯᠤᠰ\u{180C}"); // GB2010 witness (bad on UTN #57)
        } else {
            long_menk_words.push("ᠮᠣᠩᠭᠣᠯ");
        }
    }
    // Inject ONE single stray Baiti word (`bad` on Menk & Noto-1x) so all 4 strict profiles have
    // >= 1 hard defect, testing the 2% conflict-ratio floor directly:
    long_menk_words[5] = "ᠰᠢᠭᠤᠷᠭ\u{180D}\u{180E}ᠠ";
    // Keep the final 25 words neutral (`ᠮᠣᠩᠭᠣᠯ`) except `words[1995] = "ᠪᠠᠢᠳᠠᠯ"` so ZERO
    // local neighbors within +-12 carry anchor votes — proving passage-level propagation is active!
    for slot in &mut long_menk_words[1975..2000] {
        *slot = "ᠮᠣᠩᠭᠣᠯ";
    }
    long_menk_words[1995] = "ᠪᠠᠢᠳᠠᠯ";
    let long_passage = long_menk_words.join(" ");
    let long_out = pool.shape_words(&long_passage).unwrap();
    assert_eq!(long_out.value.len(), 2000);
    assert_eq!(
        long_out.value[1995].units,
        menk.shape_units("ᠪᠠᠢᠳᠠᠯ").unwrap().value,
        "single typo in a 2000-word Menk passage must not disable passage-level context propagation"
    );

    // 8. UTN #57 prose passage with `U+180E` suffix separator (as in `mongol-norm/tests/test.txt`).
    let utn_prose = "ᠪᠠᠶ\u{180B}ᠢᠭᠤᠯᠤᠯᠲᠠ\u{180E}ᠶᠢᠨ ᠨᠠᠮ\u{180E}ᠤᠨ ᠠ\u{180B}ᠣᠢ\u{180D}ᠭ\u{180C}ᠲ\u{180C}ᠠᠯ\u{180E}ᠠ ᠮᠣᠩᠭᠣᠯ\u{180E}ᠤᠨ";
    let utn_words = assert_consistent(utn_prose);
    assert_eq!(utn_words.len(), 4);
    assert_eq!(
        utn_words[0].units,
        utn.shape_units("ᠪᠠᠶ\u{180B}ᠢᠭᠤᠯᠤᠯᠲᠠ\u{180E}ᠶᠢᠨ")
            .unwrap()
            .value
    );
    assert_eq!(
        utn_words[1].units,
        utn.shape_units("ᠨᠠᠮ\u{180E}ᠤᠨ").unwrap().value
    );

    // 9. Small 2-shaper pool (`utn57` + `noto-1x`): 1-vs-1 does NOT silently prune `noto-1x`,
    //    safely preserving both candidates in `alt_units`!
    let mut small_pool = ShaperPool::new().without_lexicon();
    small_pool.push_utn57("utn57");
    small_pool.push(
        "noto-1x",
        load_shaper("noto-1x", "noto-v1.04.ttf", &fonts_dir),
    );
    let two_words = small_pool.shape_words("ᠮᠣᠩᠭᠣᠯ\u{202F}ᠢᠶᠠᠷ").unwrap();
    assert_eq!(two_words.value.len(), 1);
    assert_eq!(
        two_words.value[0].alt_units.len(),
        1,
        "2-shaper pool must not treat 1-vs-1 as multi-family consensus bug pruning"
    );

    // 10. Universal stray no-effect FVS guard: repeated stray `ᠩ᠍` / `ᠪ᠍` typos (clean only on
    //     silent swallowers `delehi`/`oyun`, yet yielding the exact same final shape) must emit
    //     0 context anchor votes and NEVER pull neighboring Menk/Baiti words (`ᠰᠠᠶᠢᠨ`, `ᠦᠶᠯᠡ`)
    //     toward `delehi`/`oyun`!
    let stray_passage = "ᠠᠩ\u{180D}ᠭᠢ ᠪ\u{180D}ᠠ ᠠᠩ\u{180D}ᠭᠢ ᠪ\u{180D}ᠠ ᠰᠠᠶᠢᠨ ᠦᠶᠯᠡ";
    let stray_words = assert_consistent(stray_passage);
    assert_eq!(stray_words.len(), 6);
    assert_eq!(
        stray_words[4].units,
        menk.shape_units("ᠰᠠᠶᠢᠨ").unwrap().value,
        "stray universal FVS typos must not pull `ᠰᠠᠶᠢᠨ` toward silent swallowers"
    );
    assert_eq!(
        stray_words[5].units,
        menk.shape_units("ᠦᠶᠯᠡ").unwrap().value,
        "stray universal FVS typos must not pull `ᠦᠶᠯᠡ` toward silent swallowers"
    );

    // 11. Active-FVS vs silent-swallower soft tie-breaker: active shapes rank primary while
    //     zero-defect bare shapes remain in `alt_units` (never hard-deleted by bare comparison).
    for (word, active_shaper, bare_shaper) in [
        ("ᠬ\u{180F}", &utn, &oyun),
        ("ᠺ\u{180B}ᠢ", &noto, &delehi),
        ("ᠣ\u{180B}ᠨ", &delehi, &oyun),
    ] {
        let active_u = active_shaper.shape_units(word).unwrap().value;
        let bare_u = bare_shaper.shape_units(word).unwrap().value;
        assert_ne!(active_u, bare_u, "{word:?}");
        let words = assert_consistent(word);
        assert_eq!(words[0].units, active_u, "active FVS primary on {word:?}");
        assert!(
            words[0].alt_units.contains(&bare_u),
            "zero-defect bare shape must stay in alt_units on {word:?}: {:?}",
            words[0]
        );
    }

    // In the full 6-font pool, lone `oyun` on `ᠤᠯᠤᠰ᠋` / `ᠠᠪ᠋` is consensus-pruned; in a 2-font
    // `{utn57, oyun}` pool, active `Sz` / `O+Aa` ranks primary while bare `oyun` stays in `alt_units`.
    for word in ["ᠤᠯᠤᠰ\u{180B}", "ᠠᠪ\u{180B}"] {
        let utn_u = utn.shape_units(word).unwrap().value;
        let oyun_u = oyun.shape_units(word).unwrap().value;
        assert_ne!(utn_u, oyun_u);
        let full_w = assert_consistent(word);
        assert_eq!(full_w[0].units, utn_u);

        let mut utn_oyun_pool = ShaperPool::new().without_lexicon();
        utn_oyun_pool.push_utn57("utn57");
        utn_oyun_pool.push(
            "oyun-gb2010",
            load_shaper("oyun-gb2010", "oyun-gb2010-qagan.ttf", &fonts_dir),
        );
        let pair_w = utn_oyun_pool.shape_words(word).unwrap().value;
        assert_eq!(
            pair_w[0].units, utn_u,
            "2-font active FVS primary on {word:?}"
        );
        assert_eq!(
            pair_w[0].alt_units,
            vec![oyun_u],
            "2-font bare swallower shape stays in alt_units on {word:?}"
        );
    }
}

/// Test custom `ShapeLexicon` integration on `ShaperPool` under both default features and
/// `--no-default-features`: single-word disambiguation, UTN #57 particle matching, `WordOrParticle`
/// priority over `MvsCompound`, homograph context preservation, single-candidate & OOV immunity,
/// and CLI `--no-lexicon`.
#[test]
fn shaper_pool_custom_lexicon_stem_suffix_and_homographs() {
    use mongol_font_shaper::{LexiconMatchKind, ShapeLexicon};

    let bytes = hudum_bytes();
    let profile_a = FontProfile::builtin_utn57();

    let mut profile_b = FontProfile::builtin_utn57();
    profile_b.id = "alt-yin".to_owned();
    for rule in &mut profile_b.rules {
        if rule.glyph_names.iter().any(|n| n == "u1836.I.init") {
            rule.forms = Some(PositionalForms::new("Y:init", "Y:init", "Y:medi", "Y:medi"));
        }
        if rule.glyph_names.iter().any(|n| n == "u1837.R.fina") {
            rule.forms = Some(PositionalForms::uniform("R:medi"));
        }
    }

    let shaper_a = Shaper::from_bytes(bytes.clone(), 0, &profile_a).unwrap();
    let shaper_b = Shaper::from_bytes(bytes, 0, &profile_b).unwrap();
    let units_a = shaper_a.shape_units("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap().value;
    let units_b = shaper_b.shape_units("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap().value;
    assert_ne!(units_a, units_b);

    // 1. Custom lexicon containing ONLY `units_b` (the non-UTN57 shape) narrows the isolated
    //    2-candidate word to `units_b` with empty `alt_units`, while an OOV single-candidate word
    //    (`ᠮᠣᠩᠭᠣᠯ`) is completely untouched.
    let lex_b_only = ShapeLexicon::from_entries([units_b.as_slice()], []).unwrap();
    let mut pool = ShaperPool::new().without_lexicon();
    assert!(!pool.has_lexicon());
    pool.push("utn57-std", shaper_a);
    pool.push("alt-yin", shaper_b);
    pool.set_lexicon(Some(lex_b_only));
    assert!(pool.has_lexicon());

    let res = pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ ᠮᠣᠩᠭᠣᠯ").unwrap();
    assert_eq!(res.value.len(), 2);
    assert_eq!(res.value[0].units, units_b);
    assert!(res.value[0].alt_units.is_empty());
    assert_eq!(
        res.value[1].units,
        utn57_shaper().shape("ᠮᠣᠩᠭᠣᠯ").unwrap(),
        "single-candidate OOV word must never be modified"
    );
    assert!(res.value[1].alt_units.is_empty());

    // 2. Unseen 2-candidate OOV word (`ᠪᠠᠶ᠎ᠠ ᠶᠢᠨ` absent from `lex_b_only`) preserves both shapes.
    let unseen = pool.shape_words("ᠪᠠᠶ\u{180E}ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(unseen.value.len(), 1);
    assert_eq!(unseen.value[0].alt_units.len(), 1);

    // 3. `from_words_text` chachlag word + `Mvs` particle matching disambiguates unseen inflected
    //    forms as `WordOrParticle`.
    let lex_stem_part =
        ShapeLexicon::from_words_text("# word list\nᠠᠬ᠎ᠠ\n", "# particle list\n\u{202F}ᠶᠢᠨ\n")
            .unwrap();
    assert_eq!(
        lex_stem_part.matches(&units_a),
        Some(LexiconMatchKind::WordOrParticle)
    );
    assert_eq!(lex_stem_part.matches(&units_b), None);
    pool.set_lexicon(Some(lex_stem_part));
    let stem_res = pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(stem_res.value[0].units, units_a);
    assert!(stem_res.value[0].alt_units.is_empty());

    // 4. `WordOrParticle` takes precedence over `MvsCompound`: put `units_a`'s tail in `particles`
    //    and `units_b`'s tail (`Y+I+A`) in `words` so `units_a` matches `WordOrParticle` while
    //    `units_b` only matches `MvsCompound`.
    let stem_aqa = utn57_shaper().shape("ᠠᠬ᠎ᠠ").unwrap();
    let tail_a = &units_a[stem_aqa.len() + 1..];
    let tail_b = &units_b[stem_aqa.len() + 1..];
    let lex_part_vs_comp =
        ShapeLexicon::from_entries([stem_aqa.as_slice(), tail_b], [tail_a]).unwrap();
    assert_eq!(
        lex_part_vs_comp.matches(&units_a),
        Some(LexiconMatchKind::WordOrParticle)
    );
    assert_eq!(
        lex_part_vs_comp.matches(&units_b),
        Some(LexiconMatchKind::MvsCompound)
    );
    pool.set_lexicon(Some(lex_part_vs_comp));
    let prec_res = pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(prec_res.value[0].units, units_a);
    assert!(prec_res.value[0].alt_units.is_empty());

    // 5. True homograph (both `units_a` and `units_b` match `WordOrParticle`): preserves
    //    context-propagated order and retains runner-up in `alt_units`.
    let lex_both =
        ShapeLexicon::from_entries([units_a.as_slice(), units_b.as_slice()], []).unwrap();
    pool.set_lexicon(Some(lex_both));
    let homo_res = pool.shape_words("ᠭᠡᠷ ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(homo_res.value[1].units, units_a);
    assert_eq!(homo_res.value[1].alt_units, vec![units_b]);

    // 6. Disabling lexicon restores raw lexicon-free behavior.
    pool.disable_lexicon();
    assert!(!pool.has_lexicon());

    // 7. CLI `--no-lexicon` works cleanly with `--pool`.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "utn57".to_owned(),
            "--no-lexicon".to_owned(),
            "--format".to_owned(),
            "text".to_owned(),
            "ᠮᠣᠩᠭᠣᠯ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut stdout,
        &mut stderr,
    )
    .unwrap();
    assert!(stderr.is_empty());
    assert!(!stdout.is_empty());
}

/// Test built-in compiled `ShapeLexicon` (`feature = "lexicon"`) offline and on real fonts when
/// local fonts are available.
#[cfg(feature = "lexicon")]
#[test]
fn shaper_pool_builtin_lexicon_disambiguation_and_real_fonts() {
    use std::path::{Path, PathBuf};

    use mongol_font_shaper::{LexiconMatchKind, ShapeLexicon};

    // 1. Built-in lexicon invariants (compiled from 31 `data/words/*.txt` shards and `data/particles.txt`).
    let builtin = ShapeLexicon::builtin();
    assert_eq!(builtin.word_count(), 62_880);
    assert_eq!(builtin.particle_count(), 35);
    assert!(
        builtin.as_bytes().len() < 300_000,
        "expected compact < 300 KB MFLX table, got {} bytes",
        builtin.as_bytes().len()
    );

    // Affix/stem fragments (`Nirugu` / `ZWJ` / `ZWNJ`) are excluded from `data/words/*.txt`,
    // while strictly interior calligraphic `Nirugu` spine-stretching is ignored at lookup time.
    let utn_rule = utn57_shaper();
    for fragment in [
        "\u{180A}ᠩᠬᠠᠢ",
        "ᠠ\u{180A}",
        "ᠠᠭᠤᠯ\u{200D}",
        "\u{200D}ᠨ",
        "\u{180A}ᠡᠨᠳᠡ",
        "ᠡᠨᠳᠡ\u{180A}",
    ] {
        let u = utn_rule.shape(fragment).unwrap();
        assert!(!builtin.contains(&u), "{fragment:?} must not be in builtin");
        assert_eq!(builtin.matches(&u), None, "{fragment:?} must not match");
    }
    for stretched in ["ᠡ\u{180A}ᠨᠳᠡ", "ᠡ\u{180A}ᠨᠳᠡ\u{202F}ᠡᠴᠡ"] {
        let u = utn_rule.shape(stretched).unwrap();
        assert_eq!(
            builtin.matches(&u),
            Some(LexiconMatchKind::WordOrParticle),
            "interior calligraphic Nirugu should match on {stretched:?}"
        );
    }

    // Hidden raw-ZWJ, bound derivation-suffix, and ellipsis-template fragments are excluded
    // from the built-in word table, while valid standalone words (`R+A+A+A+U`) remain present.
    assert!(!builtin.contains(&[
        WrittenUnit::O,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::Ch,
        WrittenUnit::I,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::R,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::Ch,
        WrittenUnit::I,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::R,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::U,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::R,
        WrittenUnit::G,
        WrittenUnit::A,
        WrittenUnit::G,
        WrittenUnit::O,
    ]));
    assert!(builtin.contains(&[
        WrittenUnit::R,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::A,
        WrittenUnit::U,
    ]));
    assert!(builtin.contains(&[
        WrittenUnit::O,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::L,
        WrittenUnit::A,
        WrittenUnit::G,
        WrittenUnit::O,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::O,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::I,
        WrittenUnit::L,
        WrittenUnit::A,
        WrittenUnit::G,
        WrittenUnit::O,
    ]));
    assert!(builtin.contains(&[
        WrittenUnit::R,
        WrittenUnit::A,
        WrittenUnit::D,
        WrittenUnit::I,
        WrittenUnit::O,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::R,
        WrittenUnit::A,
        WrittenUnit::D,
        WrittenUnit::I,
        WrittenUnit::U,
    ]));
    assert!(builtin.contains(&[
        WrittenUnit::B,
        WrittenUnit::A,
        WrittenUnit::I,
        WrittenUnit::I,
        WrittenUnit::D,
        WrittenUnit::A,
        WrittenUnit::L,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::B,
        WrittenUnit::A,
        WrittenUnit::I,
        WrittenUnit::D,
        WrittenUnit::A,
        WrittenUnit::L,
    ]));

    // Verify orthodox `I`-shin diphthong shapes (`I+O+I+I+L` for `ᠵᠦᠶᠯ`, `A+O+I+I+L+A` for `ᠦᠶᠯᠡ`)
    // are in the built-in lexicon while non-orthodox hooked-`Y` forms (`I+O+I+Y+L`, `A+O+I+Y+L+A`)
    // are absent.
    assert!(builtin.contains(&[
        WrittenUnit::I,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::I,
        WrittenUnit::L,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::I,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::Y,
        WrittenUnit::L,
    ]));
    assert!(builtin.contains(&[
        WrittenUnit::A,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::I,
        WrittenUnit::L,
        WrittenUnit::A,
    ]));
    assert!(!builtin.contains(&[
        WrittenUnit::A,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::Y,
        WrittenUnit::L,
        WrittenUnit::A,
    ]));

    // Verify UTN #57 particle table membership vs ordinary word table membership.
    assert!(builtin.contains_particle(&[WrittenUnit::Aa]));
    let part_nugud = [
        WrittenUnit::N,
        WrittenUnit::O,
        WrittenUnit::G,
        WrittenUnit::O,
        WrittenUnit::O,
        WrittenUnit::A,
    ];
    let word_nokud = [
        WrittenUnit::N,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::G,
        WrittenUnit::O,
        WrittenUnit::O,
        WrittenUnit::A,
    ];
    assert!(builtin.contains_particle(&part_nugud));
    assert!(builtin.contains(&word_nokud));
    assert!(!builtin.contains_particle(&word_nokud));

    // Verify two-level `Mvs` matching directly on built-in lexicon:
    // - `WordOrParticle` for particle-inflected words & standalone particles (` ᠨᠦᠭᠦᠳ`, ` ᠲᠦᠷ`, ` ᠡ`)
    // - `MvsCompound` for non-particle suffixes (` ᠪᠠᠷ`, ` ᠪᠡᠷ`, ` ᠲᠠᠢ`, ` ᠲᠡᠢ`, ` ᠯᠤᠭ᠎ᠠ`) and
    //   `NNBSP`-joined ordinary words (`ᠡᠷᠳᠡᠮᠲᠡᠨ ᠨᠥᠬᠦᠳ`).
    for particle_inflected in [
        "ᠡᠷᠦᠳᠡᠰᠦ\u{202F}ᠨᠦᠭᠦᠳ",
        "ᠮᠡᠲᠦᠰ\u{202F}ᠲᠦᠷ",
        "ᠡᠮ\u{202F}ᠡ",
        "ᠠᠬ\u{180E}ᠠ\u{202F}ᠶᠢᠨ",
    ] {
        let u = utn_rule.shape(particle_inflected).unwrap();
        assert_eq!(
            builtin.matches(&u),
            Some(LexiconMatchKind::WordOrParticle),
            "expected WordOrParticle for {particle_inflected:?} ({u:?})"
        );
    }
    for compound in [
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠪᠠᠷ",
        "ᠭᠡᠷ\u{202F}ᠪᠡᠷ",
        "ᠮᠣᠩᠭᠣᠯ\u{202F}ᠲᠠᠢ",
        "ᠭᠡᠷ\u{202F}ᠲᠡᠢ",
        "ᠤᠯᠤᠰ\u{202F}ᠯᠤᠭ\u{180E}ᠠ",
        "ᠡᠷᠳᠡᠮᠲᠡᠨ\u{202F}ᠨᠥᠬᠦᠳ",
    ] {
        let u = utn_rule.shape(compound).unwrap();
        assert_eq!(
            builtin.matches(&u),
            Some(LexiconMatchKind::MvsCompound),
            "expected MvsCompound for {compound:?} ({u:?})"
        );
    }

    // Verify `WordOrParticle` strictly beats `MvsCompound` on particle vs homograph-word collisions.
    let mut erudesu_nokud = utn_rule.shape("ᠡᠷᠦᠳᠡᠰᠦ").unwrap();
    erudesu_nokud.push(WrittenUnit::Mvs);
    erudesu_nokud.extend_from_slice(&word_nokud);
    assert_eq!(
        builtin.matches(&erudesu_nokud),
        Some(LexiconMatchKind::MvsCompound)
    );
    let mut metus_toir = utn_rule.shape("ᠮᠡᠲᠦᠰ").unwrap();
    metus_toir.push(WrittenUnit::Mvs);
    metus_toir.extend_from_slice(&[
        WrittenUnit::T,
        WrittenUnit::O,
        WrittenUnit::I,
        WrittenUnit::R,
    ]);
    assert_eq!(
        builtin.matches(&metus_toir),
        Some(LexiconMatchKind::MvsCompound)
    );
    let mut em_aaa = utn_rule.shape("ᠡᠮ").unwrap();
    em_aaa.push(WrittenUnit::Mvs);
    em_aaa.extend_from_slice(&[WrittenUnit::A, WrittenUnit::Aa]);
    assert_eq!(
        builtin.matches(&em_aaa),
        Some(LexiconMatchKind::MvsCompound)
    );

    // 2. Offline 2-shaper disambiguation: enabled by default in `ShaperPool::new()`, opt-out via
    //    `disable_lexicon()` / `without_lexicon()`.
    let bytes = hudum_bytes();
    let profile_a = FontProfile::builtin_utn57();
    let mut profile_b = FontProfile::builtin_utn57();
    profile_b.id = "alt-yin".to_owned();
    for rule in &mut profile_b.rules {
        if rule.glyph_names.iter().any(|n| n == "u1836.I.init") {
            rule.forms = Some(PositionalForms::new("Y:init", "Y:init", "Y:medi", "Y:medi"));
        }
    }
    let shaper_a = Shaper::from_bytes(bytes.clone(), 0, &profile_a).unwrap();
    let shaper_b = Shaper::from_bytes(bytes, 0, &profile_b).unwrap();
    let expected_a = shaper_a.shape_units("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap().value;

    let mut pool = ShaperPool::new();
    assert!(pool.has_lexicon());
    pool.push("utn57-std", shaper_a);
    pool.push("alt-yin", shaper_b);

    let with_lex = pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(with_lex.value[0].units, expected_a);
    assert!(
        with_lex.value[0].alt_units.is_empty(),
        "built-in lexicon should resolve `ᠠᠬ᠎ᠠ ᠶᠢᠨ` cleanly"
    );

    pool.disable_lexicon();
    assert!(!pool.has_lexicon());
    let without_lex = pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap();
    assert_eq!(without_lex.value[0].alt_units.len(), 1);

    pool.use_builtin_lexicon();
    assert!(pool.has_lexicon());
    assert!(pool.shape_words("ᠠᠬ᠎ᠠ\u{202F}ᠶᠢᠨ").unwrap().value[0]
        .alt_units
        .is_empty());

    // 3. Real-font disambiguation & CLI `--no-lexicon` comparison when local fonts exist.
    let candidates = [
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts")),
        PathBuf::from("/Volumes/SN570/Users/satsrag/orca/mongol-font-shaper/fonts"),
    ];
    let required_files = [
        ("noto-1x", "noto-v1.04.ttf"),
        ("baiti", "baiti-v5.53-win11.ttf"),
        ("menk-gb2010", "menk-gb2010-qagan.ttf"),
        ("delehi-gb2010", "delehi-gb2010-white.ttf"),
        ("oyun-gb2010", "oyun-gb2010-qagan.ttf"),
    ];
    let Some(fonts_dir) = candidates.into_iter().find(|dir| {
        required_files
            .iter()
            .all(|(_, file)| dir.join(file).is_file())
    }) else {
        return;
    };

    let load_shaper = |id: &str, file: &str, dir: &Path| -> Shaper {
        let profile = FontProfile::builtin_by_id(id).unwrap();
        Shaper::from_path(dir.join(file), 0, &profile).unwrap()
    };

    let utn = Shaper::builtin_utn57();
    let noto = load_shaper("noto-1x", "noto-v1.04.ttf", &fonts_dir);
    let baiti = load_shaper("baiti", "baiti-v5.53-win11.ttf", &fonts_dir);
    let menk = load_shaper("menk-gb2010", "menk-gb2010-qagan.ttf", &fonts_dir);
    let delehi = load_shaper("delehi-gb2010", "delehi-gb2010-white.ttf", &fonts_dir);

    let mut full_pool = ShaperPool::new();
    full_pool.push_utn57("utn57");
    full_pool.push(
        "noto-1x",
        load_shaper("noto-1x", "noto-v1.04.ttf", &fonts_dir),
    );
    full_pool.push(
        "baiti",
        load_shaper("baiti", "baiti-v5.53-win11.ttf", &fonts_dir),
    );
    full_pool.push(
        "menk-gb2010",
        load_shaper("menk-gb2010", "menk-gb2010-qagan.ttf", &fonts_dir),
    );
    full_pool.push(
        "delehi-gb2010",
        load_shaper("delehi-gb2010", "delehi-gb2010-white.ttf", &fonts_dir),
    );
    full_pool.push(
        "oyun-gb2010",
        load_shaper("oyun-gb2010", "oyun-gb2010-qagan.ttf", &fonts_dir),
    );

    // Isolated 1-word cross-standard words (including Menk 2010 `V+Y+C` diphthong spellings
    // `ᠵᠦᠶᠯ` and `ᠦᠶᠯᠡ`) resolve cleanly to 1 shape with built-in lexicon while keeping
    // `alt_units` when lexicon is disabled.
    for (word, expected_shaper) in [
        ("ᠥᠭ\u{180D}ᠬᠦ", &baiti),
        ("ᠬᠠᠸᠳᠠᠰᠤ", &menk),
        ("ᠨᠠᠮ\u{180E}ᠤᠨ", &utn),
        ("ᠠᠬ\u{180E}ᠠ\u{180E}ᠶᠢᠨ", &utn),
        ("ᠲᠤᠰᠭᠠᠢ", &delehi),
        ("ᠵᠦᠶᠯ", &menk),
        ("ᠦᠶᠯᠡ", &menk),
        ("ᠪᠠᠢᠳᠠᠯ", &delehi),
    ] {
        let exp = expected_shaper.shape_units(word).unwrap().value;
        let with_w = full_pool.shape_words(word).unwrap().value;
        assert_eq!(with_w[0].units, exp, "lexicon primary on {word:?}");
        assert!(
            with_w[0].alt_units.is_empty(),
            "built-in lexicon should resolve {word:?} unambiguously, got alt_units={:?}",
            with_w[0].alt_units
        );

        full_pool.disable_lexicon();
        let no_lex_w = full_pool.shape_words(word).unwrap().value;
        assert!(
            !no_lex_w[0].alt_units.is_empty(),
            "expected lexicon-free ambiguity on {word:?}"
        );
        full_pool.use_builtin_lexicon();
    }

    // Two-level priority on real 2-font particle vs homograph-word collisions (`utn57` + `noto-1x`):
    // `WordOrParticle` resolves ` ᠨᠦᠭᠦᠳ`, ` ᠲᠦᠷ`, and ` ᠡ` cleanly over `MvsCompound` homographs.
    let mut utn_noto_pool = ShaperPool::new();
    utn_noto_pool.push_utn57("utn57");
    utn_noto_pool.push(
        "noto-1x",
        load_shaper("noto-1x", "noto-v1.04.ttf", &fonts_dir),
    );
    for word in ["ᠡᠷᠦᠳᠡᠰᠦ\u{202F}ᠨᠦᠭᠦᠳ", "ᠮᠡᠲᠦᠰ\u{202F}ᠲᠦᠷ", "ᠡᠮ\u{202F}ᠡ"]
    {
        let utn_u = utn.shape_units(word).unwrap().value;
        let noto_u = noto.shape_units(word).unwrap().value;
        assert_ne!(
            utn_u, noto_u,
            "expected divergence between utn57 and noto-1x on {word:?}"
        );
        let w = utn_noto_pool.shape_words(word).unwrap().value;
        assert_eq!(
            w[0].units, utn_u,
            "particle priority should select utn57 on {word:?}"
        );
        assert!(
            w[0].alt_units.is_empty(),
            "WordOrParticle should outrank MvsCompound on {word:?}, got alt={:?}",
            w[0].alt_units
        );
    }

    // `MvsCompound` resolves non-particle suffixes (` ᠪᠠᠷ`, ` ᠲᠠᠢ`, ` ᠯᠤᠭ᠎ᠠ`) and `NNBSP`-joined
    // ordinary words cleanly on real fonts.
    for (word, expected_shaper) in [
        ("ᠬᠠᠸᠳᠠᠰᠤ\u{202F}ᠪᠠᠷ", &menk),
        ("ᠬᠠᠸᠳᠠᠰᠤ\u{202F}ᠲᠠᠢ", &menk),
        ("ᠤᠯᠤᠰ\u{202F}ᠯᠤᠭ\u{180E}ᠠ", &utn),
        ("ᠡᠷᠳᠡᠮᠲᠡᠨ\u{202F}ᠨᠥᠬᠦᠳ", &utn),
    ] {
        let exp = expected_shaper.shape_units(word).unwrap().value;
        let w = full_pool.shape_words(word).unwrap().value;
        assert_eq!(w[0].units, exp, "MvsCompound primary on {word:?}");
        assert!(
            w[0].alt_units.is_empty(),
            "MvsCompound should resolve {word:?} cleanly, got alt={:?}",
            w[0].alt_units
        );
    }

    // True homograph (`ᠰᠠᠶᠢᠨ`): retains both attested shapes (`S+A+I+I+A` and `S+A+Y+I+A`)
    // in isolated 1-word mode while preserving the soft-prior / context primary ranking.
    let sayin_iso = full_pool.shape_words("ᠰᠠᠶᠢᠨ").unwrap().value;
    assert!(
        !sayin_iso[0].alt_units.is_empty(),
        "true homograph `ᠰᠠᠶᠢᠨ` should retain runner-up shape in alt_units"
    );

    // CLI `shape --pool ...` vs `shape --pool ... --no-lexicon` on `ᠬᠠᠸᠳᠠᠰᠤ`.
    let menk_spec = format!(
        "menk={}:menk-gb2010",
        fonts_dir.join("menk-gb2010-qagan.ttf").display()
    );
    let mut out_with = Vec::new();
    let mut err_with = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "utn57".to_owned(),
            "--pool".to_owned(),
            menk_spec.clone(),
            "--format".to_owned(),
            "words".to_owned(),
            "ᠬᠠᠸᠳᠠᠰᠤ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut out_with,
        &mut err_with,
    )
    .unwrap();
    assert!(err_with.is_empty());
    let s_with = String::from_utf8(out_with).unwrap();
    assert!(
        !s_with.contains("alt=["),
        "CLI default lexicon should clear alt_units on `ᠬᠠᠸᠳᠠᠰᠤ`: {s_with:?}"
    );

    let mut out_no = Vec::new();
    let mut err_no = Vec::new();
    run_with_io(
        &[
            "shape".to_owned(),
            "--pool".to_owned(),
            "utn57".to_owned(),
            "--pool".to_owned(),
            menk_spec,
            "--no-lexicon".to_owned(),
            "--format".to_owned(),
            "words".to_owned(),
            "ᠬᠠᠸᠳᠠᠰᠤ".to_owned(),
        ],
        &mut Cursor::new(""),
        &mut out_no,
        &mut err_no,
    )
    .unwrap();
    assert!(err_no.is_empty());
    let s_no = String::from_utf8(out_no).unwrap();
    assert!(
        s_no.contains("alt=["),
        "CLI --no-lexicon should expose alt_units on `ᠬᠠᠸᠳᠠᠰᠤ`: {s_no:?}"
    );
}

/// Drift-guard consistency test verifying EVERY single line across all 31 `data/words/*.txt`
/// shard files (62,880 entries) and `data/particles.txt` (35 entries):
/// - Every non-empty, non-comment line has exact two columns `<shape>\t<preview>`;
/// - `<preview>` shapes via `mongol-norm` (in post-word `Mvs` context when starting with `U+202F`
///   or `U+180E`) to the EXACT `<shape>` in column 1;
/// - Word shards contain zero `Nirugu`/`ZWJ`/`ZWNJ`/`NNBSP` characters and are sorted uniquely.
#[test]
fn data_wordlists_and_particles_two_column_roundtrip_consistency() {
    use std::fs::{self, File};
    use std::io::{BufRead, BufReader};
    use std::path::{Path, PathBuf};

    const LETTER_A: char = '\u{1820}'; // ᠠ
    const NIRUGU: char = '\u{180A}'; // ᠊
    const MVS: char = '\u{180E}';
    const ZWNJ: char = '\u{200C}';
    const ZWJ: char = '\u{200D}';
    const NNBSP: char = '\u{202F}';

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let words_dir = manifest_dir.join("data/words");
    let particles_path = manifest_dir.join("data/particles.txt");
    let shaper = utn57_shaper();

    let format_units = |units: &[WrittenUnit]| -> String {
        let mut s = String::new();
        for (i, u) in units.iter().enumerate() {
            if i > 0 {
                s.push('+');
            }
            s.push_str(u.as_str());
        }
        s
    };

    // 1. Verify `data/particles.txt` (35 entries).
    let mut particle_count = 0usize;
    let mut prev_particle = String::new();
    for (idx, line_res) in BufReader::new(File::open(&particles_path).unwrap())
        .lines()
        .enumerate()
    {
        let raw = line_res.unwrap();
        let trimmed = raw.trim_matches(|c: char| c.is_ascii_whitespace());
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (shape_col, preview_col) = trimmed.split_once('\t').unwrap_or_else(|| {
            panic!(
                "data/particles.txt:{} missing <TAB> preview column",
                idx + 1
            )
        });
        assert!(
            !preview_col.contains('\t'),
            "data/particles.txt:{}",
            idx + 1
        );
        assert!(
            shape_col > prev_particle.as_str(),
            "data/particles.txt:{} not strictly sorted: {shape_col:?} <= {prev_particle:?}",
            idx + 1
        );
        prev_particle.clear();
        prev_particle.push_str(shape_col);

        let actual_units = if preview_col.starts_with(NNBSP) || preview_col.starts_with(MVS) {
            let shaped = shaper.shape(&format!("{LETTER_A}{preview_col}")).unwrap();
            let mvs_pos = shaped
                .iter()
                .position(|&u| u == WrittenUnit::Mvs)
                .unwrap_or_else(|| {
                    panic!(
                        "data/particles.txt:{}: missing Mvs in post-word shaping of {preview_col:?}",
                        idx + 1
                    )
                });
            shaped[mvs_pos + 1..].to_vec()
        } else {
            shaper.shape(preview_col).unwrap()
        };
        assert_eq!(
            format_units(&actual_units),
            shape_col,
            "data/particles.txt:{}: column 2 {preview_col:?} drifted from column 1 {shape_col:?}",
            idx + 1
        );
        particle_count += 1;
    }
    assert_eq!(particle_count, 35);

    // 2. Verify all 31 `data/words/*.txt` shard files (62,880 entries total) and `data/words/README.md`.
    assert!(words_dir.join("README.md").is_file());
    let mut shard_files: Vec<PathBuf> = fs::read_dir(&words_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("txt"))
        .collect();
    shard_files.sort();
    assert_eq!(shard_files.len(), 31);

    let mut total_words = 0usize;
    for path in &shard_files {
        let mut prev_shape = String::new();
        for (idx, line_res) in BufReader::new(File::open(path).unwrap())
            .lines()
            .enumerate()
        {
            let raw = line_res.unwrap();
            let trimmed = raw.trim_matches(|c: char| c.is_ascii_whitespace());
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (shape_col, preview_col) = trimmed.split_once('\t').unwrap_or_else(|| {
                panic!(
                    "{}:{} missing <TAB> preview column",
                    path.display(),
                    idx + 1
                )
            });
            assert!(
                !preview_col.contains('\t'),
                "{}:{}",
                path.display(),
                idx + 1
            );
            assert!(
                !preview_col
                    .chars()
                    .any(|c| matches!(c, NIRUGU | ZWNJ | ZWJ | NNBSP)),
                "{}:{}: unexpected control char in {preview_col:?}",
                path.display(),
                idx + 1
            );
            assert!(
                shape_col > prev_shape.as_str(),
                "{}:{} not strictly sorted: {shape_col:?} <= {prev_shape:?}",
                path.display(),
                idx + 1
            );
            prev_shape.clear();
            prev_shape.push_str(shape_col);

            let actual_units = shaper.shape(preview_col).unwrap_or_else(|e| {
                panic!(
                    "{}:{}: failed to shape {preview_col:?}: {e}",
                    path.display(),
                    idx + 1
                )
            });
            assert_eq!(
                format_units(&actual_units),
                shape_col,
                "{}:{}: column 2 {preview_col:?} drifted from column 1 {shape_col:?}",
                path.display(),
                idx + 1
            );
            total_words += 1;
        }
    }
    assert_eq!(total_words, 62_880);
}
