use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use engine_media::{
    compute_sha256_bytes, import_fonts_batch, import_fonts_batch_with_limit, inspect_font_bytes,
    parse_assets_manifest, parse_title_templates_json, serialize_title_templates_json,
    starter_font_catalog, starter_sticker_catalog, starter_title_templates,
    verify_downloaded_asset, AssetKind, AssetStoreCache, FontCategory, MediaError,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("kadr_content_{prefix}_{nanos}_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Builds a minimal standards-compliant SFNT TrueType font parseable by `ttf-parser`
/// with UTF-16BE `name` records and a format-4 `cmap` covering optional Latin & Cyrillic ranges.
fn build_minimal_ttf(family: &str, style: &str, include_latin: bool, include_cyrillic: bool) -> Vec<u8> {
    let head = build_head_table();
    let hhea = build_hhea_table();
    let maxp = build_maxp_table(128);
    let name = build_name_table(family, style);
    let cmap = build_cmap_format4(include_latin, include_cyrillic);

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"head", head),
        (b"hhea", hhea),
        (b"maxp", maxp),
        (b"name", name),
    ];
    tables.sort_by_key(|(tag, _)| **tag);

    let num_tables = tables.len() as u16;
    let search_range = (1u16 << (15 - num_tables.leading_zeros())) * 16;
    let entry_selector = (15 - num_tables.leading_zeros()) as u16;
    let range_shift = num_tables * 16 - search_range;

    let mut out = Vec::new();
    // SFNT offset table (12 bytes)
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&num_tables.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let mut data_offset = 12usize + (tables.len() * 16);
    for (tag, data) in &tables {
        let len = data.len() as u32;
        out.extend_from_slice(*tag);
        out.extend_from_slice(&0u32.to_be_bytes()); // checksum placeholder
        out.extend_from_slice(&(data_offset as u32).to_be_bytes());
        out.extend_from_slice(&len.to_be_bytes());
        data_offset += (data.len() + 3) & !3;
    }

    for (_, data) in &tables {
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    out
}

fn build_head_table() -> Vec<u8> {
    let mut t = vec![0u8; 54];
    t[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // major/minor version 1.0
    t[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // fontRevision
    t[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    t[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
    t[40..42].copy_from_slice(&1000i16.to_be_bytes()); // xMax
    t[42..44].copy_from_slice(&1000i16.to_be_bytes()); // yMax
    t[50..52].copy_from_slice(&0i16.to_be_bytes()); // indexToLocFormat (short)
    t
}

fn build_hhea_table() -> Vec<u8> {
    let mut t = vec![0u8; 36];
    t[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // major/minor version 1.0
    t[4..6].copy_from_slice(&800i16.to_be_bytes()); // ascender
    t[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
    t[34..36].copy_from_slice(&1u16.to_be_bytes()); // numberOfHMetrics
    t
}

fn build_maxp_table(num_glyphs: u16) -> Vec<u8> {
    let mut t = vec![0u8; 6];
    t[0..4].copy_from_slice(&0x0000_5000u32.to_be_bytes()); // version 0.5
    t[4..6].copy_from_slice(&num_glyphs.to_be_bytes());
    t
}

fn build_name_table(family: &str, style: &str) -> Vec<u8> {
    let fam_utf16: Vec<u8> = family
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let sty_utf16: Vec<u8> = style
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();

    let count = 2u16;
    let string_offset = 6u16 + count * 12;
    let mut t = Vec::new();
    t.extend_from_slice(&0u16.to_be_bytes()); // format 0
    t.extend_from_slice(&count.to_be_bytes());
    t.extend_from_slice(&string_offset.to_be_bytes());

    // Record 1: Family (nameID = 1)
    t.extend_from_slice(&3u16.to_be_bytes()); // platformID Windows
    t.extend_from_slice(&1u16.to_be_bytes()); // encodingID Unicode BMP
    t.extend_from_slice(&0x0409u16.to_be_bytes()); // en-US
    t.extend_from_slice(&1u16.to_be_bytes()); // nameID FAMILY
    t.extend_from_slice(&(fam_utf16.len() as u16).to_be_bytes());
    t.extend_from_slice(&0u16.to_be_bytes()); // offset

    // Record 2: Subfamily (nameID = 2)
    t.extend_from_slice(&3u16.to_be_bytes());
    t.extend_from_slice(&1u16.to_be_bytes());
    t.extend_from_slice(&0x0409u16.to_be_bytes());
    t.extend_from_slice(&2u16.to_be_bytes()); // nameID SUBFAMILY
    t.extend_from_slice(&(sty_utf16.len() as u16).to_be_bytes());
    t.extend_from_slice(&(fam_utf16.len() as u16).to_be_bytes());

    t.extend_from_slice(&fam_utf16);
    t.extend_from_slice(&sty_utf16);
    t
}

fn build_cmap_format4(include_latin: bool, include_cyrillic: bool) -> Vec<u8> {
    let mut ranges: Vec<(u16, u16, i16)> = Vec::new();
    if include_latin {
        ranges.push((0x0041, 0x005A, -(0x0041i16 - 1))); // A-Z -> glyph 1..
    }
    if include_cyrillic {
        ranges.push((0x0410, 0x044F, -(0x0410i16 - 2))); // А-я -> glyph 2..
    }
    ranges.push((0xFFFF, 0xFFFF, 1)); // sentinel

    let seg_count = ranges.len() as u16;
    let seg_count_x2 = seg_count * 2;
    let search_range = 2 * (1u16 << (15 - seg_count.leading_zeros()));
    let entry_selector = (15 - seg_count.leading_zeros()) as u16;
    let range_shift = seg_count_x2 - search_range;

    let mut sub = Vec::new();
    let length = 16u16 + seg_count * 8;
    sub.extend_from_slice(&4u16.to_be_bytes()); // format
    sub.extend_from_slice(&length.to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes()); // language
    sub.extend_from_slice(&seg_count_x2.to_be_bytes());
    sub.extend_from_slice(&search_range.to_be_bytes());
    sub.extend_from_slice(&entry_selector.to_be_bytes());
    sub.extend_from_slice(&range_shift.to_be_bytes());

    for &(_, end, _) in &ranges {
        sub.extend_from_slice(&end.to_be_bytes());
    }
    sub.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    for &(start, _, _) in &ranges {
        sub.extend_from_slice(&start.to_be_bytes());
    }
    for &(_, _, delta) in &ranges {
        sub.extend_from_slice(&delta.to_be_bytes());
    }
    for _ in &ranges {
        sub.extend_from_slice(&0u16.to_be_bytes()); // idRangeOffset
    }

    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID Windows
    cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID Unicode BMP
    cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
    cmap.extend_from_slice(&sub);
    cmap
}

#[test]
fn starter_catalogs_cover_required_fonts_and_stickers() {
    let fonts = starter_font_catalog();
    assert_eq!(fonts.len(), 7);
    assert!(fonts.iter().all(|f| f.supports_cyrillic && f.supports_latin));
    assert!(fonts.iter().any(|f| f.category == FontCategory::Basic && f.family == "Inter"));
    assert!(fonts.iter().any(|f| f.category == FontCategory::BoldHeadline && f.family == "Montserrat"));
    assert!(fonts.iter().any(|f| f.category == FontCategory::CyrillicDisplay && f.family == "Bebas Neue"));
    assert!(fonts.iter().any(|f| f.category == FontCategory::Handwritten && f.family == "Caveat"));
    assert!(fonts.iter().any(|f| f.category == FontCategory::Monospace && f.family == "JetBrains Mono"));

    let stickers = starter_sticker_catalog();
    assert_eq!(stickers.len(), 12);
    assert!(stickers.iter().all(|s| s.asset_path.ends_with(".svg")));
}

#[test]
fn font_metadata_detects_cyrillic_and_latin_coverage() {
    let both = build_minimal_ttf("Kadr Display", "Bold", true, true);
    let meta_both = inspect_font_bytes(&both).unwrap();
    assert_eq!(meta_both.family, "Kadr Display");
    assert_eq!(meta_both.style, "Bold");
    assert!(meta_both.supports_cyrillic);
    assert!(meta_both.supports_latin);

    let latin_only = build_minimal_ttf("Latin Sans", "Regular", true, false);
    let meta_latin = inspect_font_bytes(&latin_only).unwrap();
    assert_eq!(meta_latin.family, "Latin Sans");
    assert!(!meta_latin.supports_cyrillic);
    assert!(meta_latin.supports_latin);
}

#[test]
fn batch_font_import_handles_zip_slip_corrupt_and_size_limit() {
    let dir = unique_temp_dir("zip_import");
    let user_fonts = dir.join("user_fonts");
    let zip_path = dir.join("pack.zip");

    let valid_ttf = build_minimal_ttf("Pack Sans", "Bold", true, true);
    {
        let f = File::create(&zip_path).unwrap();
        let mut zip = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        // Valid font inside nested folder
        zip.start_file("fonts/PackSans-Bold.ttf", opts).unwrap();
        zip.write_all(&valid_ttf).unwrap();

        // Zip-slip attack entry (MUST be rejected)
        zip.start_file("../evil.ttf", opts).unwrap();
        zip.write_all(&valid_ttf).unwrap();

        // Corrupt font entry (MUST be skipped)
        zip.start_file("fonts/broken.otf", opts).unwrap();
        zip.write_all(b"not-a-valid-font-file").unwrap();

        // Non-font entry (MUST be skipped)
        zip.start_file("LICENSE.txt", opts).unwrap();
        zip.write_all(b"SIL OFL 1.1").unwrap();

        zip.finish().unwrap();
    }

    let report = import_fonts_batch(std::slice::from_ref(&zip_path), &user_fonts).unwrap();
    assert_eq!(report.imported.len(), 1);
    assert_eq!(report.imported[0].family, "Pack Sans");
    assert!(report.imported[0].supports_cyrillic);
    assert!(report.imported[0].is_user_imported);
    assert!(user_fonts.join("PackSans-Bold.ttf").exists());
    assert!(!dir.join("evil.ttf").exists());
    assert_eq!(report.skipped.len(), 3);
    assert!(report.skipped.iter().any(|s| s.contains("evil.ttf")));
    assert!(report.skipped.iter().any(|s| s.contains("broken.otf")));

    // Enforce tiny size cap to confirm zip-bomb guard triggers cleanly.
    let cap_report = import_fonts_batch_with_limit(&[zip_path], &user_fonts, 32).unwrap();
    assert!(cap_report.imported.is_empty());
    assert!(cap_report.skipped.iter().any(|s| s.contains("cap") || s.contains("limit")));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn title_templates_15_json_roundtrip() {
    let templates = starter_title_templates();
    assert_eq!(templates.len(), 15);
    assert!(templates.iter().all(|t| !t.name_ru.is_empty() && !t.name_en.is_empty()));

    let json = serialize_title_templates_json(&templates).unwrap();
    let parsed = parse_title_templates_json(&json).unwrap();
    assert_eq!(parsed, templates);
}

#[test]
fn assets_manifest_parse_diff_and_sha256_verify() {
    let dir = unique_temp_dir("manifest");
    let sample_bytes = b"sample-lut-cube-pack-bytes";
    let sample_hash = compute_sha256_bytes(sample_bytes);
    let sample_file = dir.join("pack.zip");
    fs::write(&sample_file, sample_bytes).unwrap();

    verify_downloaded_asset(&sample_file, &sample_hash).unwrap();
    assert!(matches!(
        verify_downloaded_asset(&sample_file, &"a".repeat(64)),
        Err(MediaError::ChecksumMismatch { .. })
    ));

    let json = format!(
        r#"{{
  "schema_version": 1,
  "updated_at": "2026-12-23T00:00:00Z",
  "items": [
    {{
      "id": "lut-cinema-v1",
      "kind": "LutCube",
      "name_ru": "Кино LUTы",
      "name_en": "Cinema LUTs",
      "version": "1.2.0",
      "size_bytes": 1024,
      "url": "https://example.com/lut.zip",
      "sha256": "{sample_hash}",
      "license": "MIT",
      "category": "Cinematic"
    }},
    {{
      "id": "stickers-core",
      "kind": "StickerPack",
      "name_ru": "Стикеры",
      "name_en": "Stickers",
      "version": "1.0.0",
      "size_bytes": 512,
      "url": "https://example.com/stickers.zip",
      "sha256": "",
      "license": "CC0",
      "category": "Core"
    }}
  ]
}}"#
    );

    let manifest = parse_assets_manifest(&json).unwrap();
    assert_eq!(manifest.items.len(), 2);
    assert_eq!(manifest.items[0].kind, AssetKind::LutCube);

    // Invalid schema version rejected
    assert!(parse_assets_manifest(r#"{"schema_version":0,"updated_at":"","items":[]}"#).is_err());

    let mut store = AssetStoreCache::new();
    assert_eq!(store.available_updates(&manifest).len(), 2);

    store.mark_installed("stickers-core", "1.0.0", dir.join("stickers"));
    store.mark_installed("lut-cinema-v1", "1.0.0", dir.join("luts"));
    let updates = store.available_updates(&manifest);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].item.id, "lut-cinema-v1");
    assert_eq!(updates[0].installed_version.as_deref(), Some("1.0.0"));

    // Save/load roundtrip
    let cache_path = dir.join("store_cache.json");
    store.save(&cache_path).unwrap();
    let loaded = AssetStoreCache::load(&cache_path).unwrap();
    assert_eq!(loaded.installed_version("stickers-core"), Some("1.0.0"));

    let _ = fs::remove_dir_all(&dir);
}
