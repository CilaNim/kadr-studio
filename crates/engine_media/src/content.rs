use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use ttf_parser::{name_id, Face};
use zip::ZipArchive;

use crate::error::{MediaError, MediaResult};
use crate::models::verify_model_file;

/// Maximum allowed uncompressed byte size when importing fonts from a `.zip` archive (64 MiB).
pub const MAX_FONT_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// VN-style typography category with bilingual RU/EN labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FontCategory {
    Basic,
    BoldHeadline,
    CyrillicDisplay,
    Handwritten,
    Monospace,
}

impl FontCategory {
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Basic => "Базовые",
            Self::BoldHeadline => "Жирные заголовки",
            Self::CyrillicDisplay => "Кириллица",
            Self::Handwritten => "Рукописные",
            Self::Monospace => "Моноширинные",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::BoldHeadline => "Bold Headlines",
            Self::CyrillicDisplay => "Cyrillic Display",
            Self::Handwritten => "Handwritten",
            Self::Monospace => "Monospace",
        }
    }
}

/// Catalog entry for a built-in starter font or user-imported font file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontEntry {
    pub id: String,
    pub family: String,
    pub style: String,
    pub category: FontCategory,
    pub license: String,
    pub relative_path: String,
    pub download_url: String,
    pub sha256: String,
    pub supports_cyrillic: bool,
    pub supports_latin: bool,
    pub is_user_imported: bool,
}

/// Parsed metadata extracted directly from `.ttf` / `.otf` font bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontMetadata {
    pub family: String,
    pub style: String,
    pub supports_cyrillic: bool,
    pub supports_latin: bool,
}

/// Result summary produced by [`import_fonts_batch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchFontImportReport {
    pub imported: Vec<FontEntry>,
    pub skipped: Vec<String>,
}

/// Starter catalog of 7 open-source SIL OFL 1.1 Cyrillic+Latin fonts.
pub fn starter_font_catalog() -> Vec<FontEntry> {
    vec![
        FontEntry {
            id: "inter".into(),
            family: "Inter".into(),
            style: "Regular".into(),
            category: FontCategory::Basic,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/Inter.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/inter/Inter%5Bopsz%2Cwght%5D.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
        FontEntry {
            id: "montserrat".into(),
            family: "Montserrat".into(),
            style: "Bold".into(),
            category: FontCategory::BoldHeadline,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/Montserrat.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/montserrat/Montserrat%5Bwght%5D.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
        FontEntry {
            id: "oswald".into(),
            family: "Oswald".into(),
            style: "Bold".into(),
            category: FontCategory::BoldHeadline,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/Oswald.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/oswald/Oswald%5Bwght%5D.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
        FontEntry {
            id: "bebas-neue".into(),
            family: "Bebas Neue".into(),
            style: "Regular".into(),
            category: FontCategory::CyrillicDisplay,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/BebasNeue-Regular.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/bebasneue/BebasNeue-Regular.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
        FontEntry {
            id: "playfair-display".into(),
            family: "Playfair Display".into(),
            style: "Regular".into(),
            category: FontCategory::CyrillicDisplay,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/PlayfairDisplay.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/playfairdisplay/PlayfairDisplay%5Bwght%5D.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
        FontEntry {
            id: "caveat".into(),
            family: "Caveat".into(),
            style: "Regular".into(),
            category: FontCategory::Handwritten,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/Caveat.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/caveat/Caveat%5Bwght%5D.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
        FontEntry {
            id: "jetbrains-mono".into(),
            family: "JetBrains Mono".into(),
            style: "Regular".into(),
            category: FontCategory::Monospace,
            license: "SIL OFL 1.1".into(),
            relative_path: "assets/fonts/JetBrainsMono.ttf".into(),
            download_url: "https://github.com/google/fonts/raw/main/ofl/jetbrainsmono/JetBrainsMono%5Bwght%5D.ttf".into(),
            sha256: String::new(),
            supports_cyrillic: true,
            supports_latin: true,
            is_user_imported: false,
        },
    ]
}

/// Parses and validates `.ttf`/`.otf` bytes via `ttf-parser`, extracting family/style names
/// and Cyrillic (`U+0410..=U+044F`) + Latin (`U+0041..=U+007A`) glyph coverage.
pub fn inspect_font_bytes(bytes: &[u8]) -> MediaResult<FontMetadata> {
    let face = Face::parse(bytes, 0)
        .map_err(|e| MediaError::InvalidFormat(format!("invalid TTF/OTF font: {e}")))?;

    let mut typographic_family = None;
    let mut legacy_family = None;
    let mut typographic_style = None;
    let mut legacy_style = None;

    for record in face.names() {
        let Some(text) = record.to_string() else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        match record.name_id {
            name_id::TYPOGRAPHIC_FAMILY if typographic_family.is_none() => {
                typographic_family = Some(trimmed.to_string());
            }
            name_id::FAMILY if legacy_family.is_none() => {
                legacy_family = Some(trimmed.to_string());
            }
            name_id::TYPOGRAPHIC_SUBFAMILY if typographic_style.is_none() => {
                typographic_style = Some(trimmed.to_string());
            }
            name_id::SUBFAMILY if legacy_style.is_none() => {
                legacy_style = Some(trimmed.to_string());
            }
            _ => {}
        }
    }

    let family = typographic_family
        .or(legacy_family)
        .unwrap_or_else(|| "Custom Font".to_string());
    let style = typographic_style
        .or(legacy_style)
        .unwrap_or_else(|| "Regular".to_string());

    let supports_cyrillic = ('\u{0410}'..='\u{044F}').any(|ch| face.glyph_index(ch).is_some());
    let supports_latin = ('\u{0041}'..='\u{005A}').any(|ch| face.glyph_index(ch).is_some())
        || ('\u{0061}'..='\u{007A}').any(|ch| face.glyph_index(ch).is_some());

    Ok(FontMetadata {
        family,
        style,
        supports_cyrillic,
        supports_latin,
    })
}

/// Batch imports `.ttf`, `.otf`, and `.zip` font archives into `user_fonts_dir`.
///
/// Enforces strict zip-slip path traversal protection, a 64 MiB uncompressed size cap
/// across archives, and `ttf-parser` validation before installing fonts atomically.
pub fn import_fonts_batch(
    input_paths: &[PathBuf],
    user_fonts_dir: &Path,
) -> MediaResult<BatchFontImportReport> {
    import_fonts_batch_with_limit(input_paths, user_fonts_dir, MAX_FONT_UNCOMPRESSED_BYTES)
}

/// Same as [`import_fonts_batch`] with a configurable maximum uncompressed byte cap.
pub fn import_fonts_batch_with_limit(
    input_paths: &[PathBuf],
    user_fonts_dir: &Path,
    max_uncompressed_bytes: u64,
) -> MediaResult<BatchFontImportReport> {
    fs::create_dir_all(user_fonts_dir)?;
    let mut imported = Vec::new();
    let mut skipped = Vec::new();

    for path in input_paths {
        if let Err(err) = validate_input_path(path) {
            skipped.push(format!("{}: {err}", path.display()));
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        match ext.as_str() {
            "ttf" | "otf" => match fs::read(path) {
                Ok(bytes) => {
                    let filename = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("font.ttf");
                    if bytes.len() as u64 > max_uncompressed_bytes {
                        skipped.push(format!(
                            "{filename}: exceeds max font size cap ({max_uncompressed_bytes} bytes)"
                        ));
                        continue;
                    }
                    match install_validated_font(&bytes, filename, user_fonts_dir) {
                        Ok(entry) => imported.push(entry),
                        Err(err) => skipped.push(format!("{filename}: {err}")),
                    }
                }
                Err(err) => skipped.push(format!("{}: {err}", path.display())),
            },
            "zip" => match import_fonts_from_zip(path, user_fonts_dir, max_uncompressed_bytes) {
                Ok(mut zip_report) => {
                    imported.append(&mut zip_report.imported);
                    skipped.append(&mut zip_report.skipped);
                }
                Err(err) => skipped.push(format!("{}: {err}", path.display())),
            },
            other => {
                skipped.push(format!(
                    "{}: unsupported extension '.{other}' (expected .ttf, .otf, or .zip)",
                    path.display()
                ));
            }
        }
    }

    Ok(BatchFontImportReport { imported, skipped })
}

fn import_fonts_from_zip(
    zip_path: &Path,
    user_fonts_dir: &Path,
    max_uncompressed_bytes: u64,
) -> MediaResult<BatchFontImportReport> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| MediaError::InvalidFormat(format!("invalid ZIP archive: {e}")))?;

    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    let mut total_uncompressed: u64 = 0;

    for idx in 0..archive.len() {
        let mut entry = match archive.by_index(idx) {
            Ok(e) => e,
            Err(err) => {
                skipped.push(format!("zip entry #{idx}: {err}"));
                continue;
            }
        };

        let raw_name = entry.name().to_string();
        if entry.is_dir() || raw_name.starts_with("__MACOSX/") {
            continue;
        }

        // Defense-in-depth zip-slip rejection before touching any data.
        let safe_rel = match validate_zip_entry_path(&raw_name, entry.enclosed_name()) {
            Ok(p) => p,
            Err(err) => {
                skipped.push(format!("{raw_name}: {err}"));
                continue;
            }
        };

        let ext = safe_rel
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if ext != "ttf" && ext != "otf" {
            skipped.push(format!("{raw_name}: skipped non-font entry"));
            continue;
        }

        let remaining = max_uncompressed_bytes.saturating_sub(total_uncompressed);
        if entry.size() > remaining {
            skipped.push(format!(
                "{raw_name}: exceeds max uncompressed limit ({max_uncompressed_bytes} bytes)"
            ));
            continue;
        }

        let mut bytes = Vec::new();
        let read_res = (&mut entry)
            .take(remaining.saturating_add(1))
            .read_to_end(&mut bytes);
        if let Err(err) = read_res {
            skipped.push(format!("{raw_name}: read failed ({err})"));
            continue;
        }
        if bytes.len() as u64 > remaining {
            skipped.push(format!(
                "{raw_name}: decompressed stream exceeded {max_uncompressed_bytes}-byte cap"
            ));
            continue;
        }
        total_uncompressed = total_uncompressed.saturating_add(bytes.len() as u64);

        let filename = safe_rel
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("font.ttf");
        match install_validated_font(&bytes, filename, user_fonts_dir) {
            Ok(font_entry) => imported.push(font_entry),
            Err(err) => skipped.push(format!("{raw_name}: {err}")),
        }
    }

    Ok(BatchFontImportReport { imported, skipped })
}

fn install_validated_font(
    bytes: &[u8],
    original_filename: &str,
    user_fonts_dir: &Path,
) -> MediaResult<FontEntry> {
    let meta = inspect_font_bytes(bytes)?;
    let safe_filename = sanitize_font_filename(original_filename)?;
    let sha256 = crate::models::compute_sha256_bytes(bytes);

    let dest = user_fonts_dir.join(&safe_filename);
    let tmp_dest = user_fonts_dir.join(format!("{safe_filename}.tmp"));
    let mut f = File::create(&tmp_dest)?;
    f.write_all(bytes)?;
    f.flush()?;
    drop(f);
    fs::rename(&tmp_dest, &dest)?;

    let stem = Path::new(&safe_filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("font");
    let id = format!("user-{}-{}", slugify(stem), &sha256[..8]);
    let category = infer_font_category(&meta);

    Ok(FontEntry {
        id,
        family: meta.family,
        style: meta.style,
        category,
        license: "User Imported".to_string(),
        relative_path: safe_filename,
        download_url: String::new(),
        sha256,
        supports_cyrillic: meta.supports_cyrillic,
        supports_latin: meta.supports_latin,
        is_user_imported: true,
    })
}

fn infer_font_category(meta: &FontMetadata) -> FontCategory {
    let lower = meta.family.to_ascii_lowercase();
    if lower.contains("mono") || lower.contains("code") || lower.contains("consolas") {
        FontCategory::Monospace
    } else if lower.contains("script") || lower.contains("caveat") || lower.contains("hand") {
        FontCategory::Handwritten
    } else if meta.style.to_ascii_lowercase().contains("bold")
        || meta.style.to_ascii_lowercase().contains("black")
    {
        FontCategory::BoldHeadline
    } else if meta.supports_cyrillic {
        FontCategory::CyrillicDisplay
    } else {
        FontCategory::Basic
    }
}

fn validate_input_path(path: &Path) -> MediaResult<()> {
    let raw = path.to_string_lossy();
    if raw.is_empty() || raw.contains('\0') {
        return Err(MediaError::InvalidPath("empty or null-containing path".into()));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(MediaError::InvalidPath(format!(
            "path traversal ('..') rejected: {}",
            path.display()
        )));
    }
    Ok(())
}

fn validate_zip_entry_path(raw_name: &str, enclosed: Option<PathBuf>) -> MediaResult<PathBuf> {
    if raw_name.is_empty()
        || raw_name.contains('\0')
        || raw_name.starts_with('/')
        || raw_name.starts_with('\\')
        || raw_name.contains("..")
        || raw_name.contains(':')
    {
        return Err(MediaError::InvalidPath(format!(
            "zip-slip path traversal rejected: '{raw_name}'"
        )));
    }
    let Some(path) = enclosed else {
        return Err(MediaError::InvalidPath(format!(
            "unsafe zip entry path rejected: '{raw_name}'"
        )));
    };
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err(MediaError::InvalidPath(format!(
            "unsafe zip path component rejected: '{raw_name}'"
        )));
    }
    Ok(path)
}

fn sanitize_font_filename(name: &str) -> MediaResult<String> {
    let clean_name = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| MediaError::InvalidPath(format!("invalid font filename: '{name}'")))?;

    if clean_name.contains('\0') || clean_name.contains("..") {
        return Err(MediaError::InvalidPath(format!(
            "unsafe font filename: '{name}'"
        )));
    }
    let out: String = clean_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        return Err(MediaError::InvalidPath("sanitized font filename is empty".into()));
    }
    Ok(out)
}

fn slugify(s: &str) -> String {
    let slug: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if slug.is_empty() {
        "custom".to_string()
    } else {
        slug
    }
}

/// Parametric animated title template shared with the Flutter editor UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleTemplate {
    pub id: String,
    pub name_ru: String,
    pub name_en: String,
    pub category: String,
    pub default_text_ru: String,
    pub default_text_en: String,
    pub font_id: String,
    pub font_size: f32,
    pub color_hex: String,
    pub gradient_end_hex: Option<String>,
    pub stroke_hex: Option<String>,
    pub stroke_width: f32,
    pub shadow: bool,
    pub bg_pill_hex: Option<String>,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub anim_in: String,
    pub anim_out: String,
    pub anim_loop: String,
    pub duration_ms: u64,
}

/// Returns the 15 built-in parametric animated title templates.
pub fn starter_title_templates() -> Vec<TitleTemplate> {
    vec![
        TitleTemplate {
            id: "cine-opener".into(),
            name_ru: "Кино-заставка".into(),
            name_en: "Cinema Opener".into(),
            category: "Cinematic".into(),
            default_text_ru: "НАЗВАНИЕ ФИЛЬМА".into(),
            default_text_en: "FILM TITLE".into(),
            font_id: "bebas-neue".into(),
            font_size: 72.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: Some("#D8DCE3".into()),
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 6.0,
            line_height: 1.05,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 3000,
        },
        TitleTemplate {
            id: "minimal-lower-third".into(),
            name_ru: "Минимал титр".into(),
            name_en: "Minimal Lower Third".into(),
            category: "Minimal".into(),
            default_text_ru: "Имя Спикера".into(),
            default_text_en: "Speaker Name".into(),
            font_id: "inter".into(),
            font_size: 36.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: false,
            bg_pill_hex: Some("#1A1A1CE6".into()),
            letter_spacing: 0.5,
            line_height: 1.2,
            anim_in: "Slide".into(),
            anim_out: "Slide".into(),
            anim_loop: "None".into(),
            duration_ms: 3500,
        },
        TitleTemplate {
            id: "bold-reel-hook".into(),
            name_ru: "Хук для Reels".into(),
            name_en: "Bold Reel Hook".into(),
            category: "Social".into(),
            default_text_ru: "СМОТРИ ДО КОНЦА".into(),
            default_text_en: "WATCH TILL END".into(),
            font_id: "montserrat".into(),
            font_size: 56.0,
            color_hex: "#F5C518".into(),
            gradient_end_hex: Some("#FF9F1C".into()),
            stroke_hex: Some("#0D0D0E".into()),
            stroke_width: 4.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 1.2,
            line_height: 1.08,
            anim_in: "Pop".into(),
            anim_out: "Fade".into(),
            anim_loop: "Pulse".into(),
            duration_ms: 2500,
        },
        TitleTemplate {
            id: "neon-cyan".into(),
            name_ru: "Неон Циан".into(),
            name_en: "Neon Cyan".into(),
            category: "Neon".into(),
            default_text_ru: "НОЧНОЙ ГОРОД".into(),
            default_text_en: "NIGHT CITY".into(),
            font_id: "oswald".into(),
            font_size: 62.0,
            color_hex: "#00D1FF".into(),
            gradient_end_hex: Some("#7C4DFF".into()),
            stroke_hex: Some("#E0F7FF".into()),
            stroke_width: 1.5,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 3.0,
            line_height: 1.1,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "Pulse".into(),
            duration_ms: 2800,
        },
        TitleTemplate {
            id: "editorial-serif".into(),
            name_ru: "Журнальный стиль".into(),
            name_en: "Editorial Serif".into(),
            category: "Editorial".into(),
            default_text_ru: "История одного дня".into(),
            default_text_en: "A Day to Remember".into(),
            font_id: "playfair-display".into(),
            font_size: 54.0,
            color_hex: "#F8F3E6".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 1.0,
            line_height: 1.15,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 4000,
        },
        TitleTemplate {
            id: "handwritten-note".into(),
            name_ru: "От руки".into(),
            name_en: "Handwritten Note".into(),
            category: "Vlog".into(),
            default_text_ru: "Лучший момент".into(),
            default_text_en: "Best moment".into(),
            font_id: "caveat".into(),
            font_size: 64.0,
            color_hex: "#FFE082".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 0.2,
            line_height: 1.12,
            anim_in: "Typewriter".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 3000,
        },
        TitleTemplate {
            id: "code-caption".into(),
            name_ru: "Код / Терминал".into(),
            name_en: "Code Caption".into(),
            category: "Tech".into(),
            default_text_ru: "> ЗАПУСК СЦЕНЫ 01".into(),
            default_text_en: "> SCENE_01.RENDER()".into(),
            font_id: "jetbrains-mono".into(),
            font_size: 32.0,
            color_hex: "#4ADE80".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: false,
            bg_pill_hex: Some("#0D1117E6".into()),
            letter_spacing: 1.0,
            line_height: 1.25,
            anim_in: "Typewriter".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 3200,
        },
        TitleTemplate {
            id: "news-breaking".into(),
            name_ru: "Срочная плашка".into(),
            name_en: "Breaking Banner".into(),
            category: "News".into(),
            default_text_ru: "ВАЖНОЕ СОБЫТИЕ".into(),
            default_text_en: "BREAKING NEWS".into(),
            font_id: "oswald".into(),
            font_size: 40.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: false,
            bg_pill_hex: Some("#E53935F2".into()),
            letter_spacing: 2.0,
            line_height: 1.15,
            anim_in: "Slide".into(),
            anim_out: "Slide".into(),
            anim_loop: "None".into(),
            duration_ms: 3000,
        },
        TitleTemplate {
            id: "travel-location".into(),
            name_ru: "Геотег / Локация".into(),
            name_en: "Travel Location".into(),
            category: "Vlog".into(),
            default_text_ru: "АЛМАТЫ • КАЗАХСТАН".into(),
            default_text_en: "TOKYO • JAPAN".into(),
            font_id: "inter".into(),
            font_size: 28.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: Some("#262629CC".into()),
            letter_spacing: 3.5,
            line_height: 1.2,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 3000,
        },
        TitleTemplate {
            id: "caption-pill".into(),
            name_ru: "Субтитр в плашке".into(),
            name_en: "Pill Subtitle".into(),
            category: "Subtitles".into(),
            default_text_ru: "Короткий субтитр".into(),
            default_text_en: "Clean subtitle".into(),
            font_id: "montserrat".into(),
            font_size: 38.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: false,
            bg_pill_hex: Some("#0D0D0ED9".into()),
            letter_spacing: 0.3,
            line_height: 1.22,
            anim_in: "Pop".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 2000,
        },
        TitleTemplate {
            id: "outline-punch".into(),
            name_ru: "Контурный удар".into(),
            name_en: "Outline Punch".into(),
            category: "Bold".into(),
            default_text_ru: "ЭНЕРГИЯ".into(),
            default_text_en: "ENERGY".into(),
            font_id: "bebas-neue".into(),
            font_size: 84.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: None,
            stroke_hex: Some("#F5C518".into()),
            stroke_width: 5.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 4.0,
            line_height: 1.0,
            anim_in: "Bounce".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 1800,
        },
        TitleTemplate {
            id: "gradient-sunset".into(),
            name_ru: "Градиент Закат".into(),
            name_en: "Sunset Gradient".into(),
            category: "Aesthetic".into(),
            default_text_ru: "ЗОЛОТОЙ ЧАС".into(),
            default_text_en: "GOLDEN HOUR".into(),
            font_id: "montserrat".into(),
            font_size: 58.0,
            color_hex: "#FF7E5F".into(),
            gradient_end_hex: Some("#FEB47B".into()),
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 2.2,
            line_height: 1.1,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 3000,
        },
        TitleTemplate {
            id: "chapter-number".into(),
            name_ru: "Номер главы".into(),
            name_en: "Chapter Number".into(),
            category: "Cinematic".into(),
            default_text_ru: "ЧАСТЬ I".into(),
            default_text_en: "CHAPTER I".into(),
            font_id: "playfair-display".into(),
            font_size: 46.0,
            color_hex: "#E5C07B".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: None,
            letter_spacing: 5.0,
            line_height: 1.15,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "None".into(),
            duration_ms: 2500,
        },
        TitleTemplate {
            id: "cta-subscribe".into(),
            name_ru: "Подписка CTA".into(),
            name_en: "Subscribe CTA".into(),
            category: "Social".into(),
            default_text_ru: "ПОДПИШИСЬ".into(),
            default_text_en: "SUBSCRIBE".into(),
            font_id: "montserrat".into(),
            font_size: 38.0,
            color_hex: "#0D0D0E".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: Some("#F5C518FF".into()),
            letter_spacing: 1.8,
            line_height: 1.15,
            anim_in: "Bounce".into(),
            anim_out: "Fade".into(),
            anim_loop: "Pulse".into(),
            duration_ms: 2400,
        },
        TitleTemplate {
            id: "timestamp-rec".into(),
            name_ru: "Таймкод камеры".into(),
            name_en: "Camera Timecode".into(),
            category: "Tech".into(),
            default_text_ru: "REC 00:12:48".into(),
            default_text_en: "REC 00:12:48".into(),
            font_id: "jetbrains-mono".into(),
            font_size: 26.0,
            color_hex: "#FFFFFF".into(),
            gradient_end_hex: None,
            stroke_hex: None,
            stroke_width: 0.0,
            shadow: true,
            bg_pill_hex: Some("#1A1A1CCC".into()),
            letter_spacing: 2.0,
            line_height: 1.1,
            anim_in: "Fade".into(),
            anim_out: "Fade".into(),
            anim_loop: "Pulse".into(),
            duration_ms: 4000,
        },
    ]
}

/// Parses a JSON array of [`TitleTemplate`] definitions.
pub fn parse_title_templates_json(json: &str) -> MediaResult<Vec<TitleTemplate>> {
    let templates: Vec<TitleTemplate> = serde_json::from_str(json)?;
    Ok(templates)
}

/// Serializes title templates to pretty JSON.
pub fn serialize_title_templates_json(templates: &[TitleTemplate]) -> MediaResult<String> {
    Ok(serde_json::to_string_pretty(templates)?)
}

/// Built-in SVG sticker metadata entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickerEntry {
    pub id: String,
    pub name_ru: String,
    pub name_en: String,
    pub category: String,
    pub asset_path: String,
}

/// Returns the 12 built-in crisp SVG stickers bundled under `app/assets/stickers/`.
pub fn starter_sticker_catalog() -> Vec<StickerEntry> {
    vec![
        StickerEntry {
            id: "arrow-curve".into(),
            name_ru: "Изогнутая стрелка".into(),
            name_en: "Curved Arrow".into(),
            category: "Arrows".into(),
            asset_path: "assets/stickers/arrow_curve.svg".into(),
        },
        StickerEntry {
            id: "arrow-bold".into(),
            name_ru: "Жирная стрелка".into(),
            name_en: "Bold Arrow".into(),
            category: "Arrows".into(),
            asset_path: "assets/stickers/arrow_bold.svg".into(),
        },
        StickerEntry {
            id: "badge-new".into(),
            name_ru: "Бейдж NEW".into(),
            name_en: "NEW Badge".into(),
            category: "Badges".into(),
            asset_path: "assets/stickers/badge_new.svg".into(),
        },
        StickerEntry {
            id: "badge-pro".into(),
            name_ru: "Бейдж PRO".into(),
            name_en: "PRO Badge".into(),
            category: "Badges".into(),
            asset_path: "assets/stickers/badge_pro.svg".into(),
        },
        StickerEntry {
            id: "frame-cinema".into(),
            name_ru: "Рамка Кино".into(),
            name_en: "Cinema Frame".into(),
            category: "Frames".into(),
            asset_path: "assets/stickers/frame_cinema.svg".into(),
        },
        StickerEntry {
            id: "frame-polaroid".into(),
            name_ru: "Рамка Полароид".into(),
            name_en: "Polaroid Frame".into(),
            category: "Frames".into(),
            asset_path: "assets/stickers/frame_polaroid.svg".into(),
        },
        StickerEntry {
            id: "rec-dot".into(),
            name_ru: "Индикатор REC".into(),
            name_en: "REC Indicator".into(),
            category: "Camera".into(),
            asset_path: "assets/stickers/rec_dot.svg".into(),
        },
        StickerEntry {
            id: "star-burst".into(),
            name_ru: "Вспышка-звезда".into(),
            name_en: "Star Burst".into(),
            category: "Shapes".into(),
            asset_path: "assets/stickers/star_burst.svg".into(),
        },
        StickerEntry {
            id: "sparkle".into(),
            name_ru: "Блик".into(),
            name_en: "Sparkle".into(),
            category: "Shapes".into(),
            asset_path: "assets/stickers/sparkle.svg".into(),
        },
        StickerEntry {
            id: "speech-bubble".into(),
            name_ru: "Облако речи".into(),
            name_en: "Speech Bubble".into(),
            category: "Icons".into(),
            asset_path: "assets/stickers/speech_bubble.svg".into(),
        },
        StickerEntry {
            id: "location-pin".into(),
            name_ru: "Метка на карте".into(),
            name_en: "Location Pin".into(),
            category: "Icons".into(),
            asset_path: "assets/stickers/location_pin.svg".into(),
        },
        StickerEntry {
            id: "subscribe-pill".into(),
            name_ru: "Кнопка Подписка".into(),
            name_en: "Subscribe Pill".into(),
            category: "Social".into(),
            asset_path: "assets/stickers/subscribe_pill.svg".into(),
        },
    ]
}

/// Asset pack type distributed through `assets_manifest.json` without rebuilding APK/IPA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssetKind {
    Font,
    LutCube,
    StickerPack,
    SfxPack,
    TitlePack,
}

/// Remote downloadable pack item described in `assets_manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetPackItem {
    pub id: String,
    pub kind: AssetKind,
    pub name_ru: String,
    pub name_en: String,
    pub version: String,
    pub size_bytes: u64,
    pub url: String,
    pub sha256: String,
    pub license: String,
    pub category: String,
}

/// Root document schema for `assets_manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetsManifest {
    pub schema_version: u32,
    pub updated_at: String,
    pub items: Vec<AssetPackItem>,
}

/// Parses and validates an `assets_manifest.json` document.
pub fn parse_assets_manifest(json: &str) -> MediaResult<AssetsManifest> {
    let manifest: AssetsManifest = serde_json::from_str(json)?;
    if manifest.schema_version == 0 {
        return Err(MediaError::InvalidFormat(
            "assets_manifest schema_version must be >= 1".into(),
        ));
    }

    let mut seen_ids = HashSet::new();
    for item in &manifest.items {
        if item.id.trim().is_empty() {
            return Err(MediaError::InvalidFormat(
                "asset pack item id cannot be empty".into(),
            ));
        }
        if !seen_ids.insert(item.id.as_str()) {
            return Err(MediaError::InvalidFormat(format!(
                "duplicate asset pack id '{}' in manifest",
                item.id
            )));
        }
        if !item.sha256.is_empty()
            && (item.sha256.len() != 64 || !item.sha256.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(MediaError::InvalidFormat(format!(
                "asset pack '{}' has invalid sha256 digest",
                item.id
            )));
        }
    }

    Ok(manifest)
}

/// Verifies a downloaded asset file against its expected SHA-256 hex digest.
pub fn verify_downloaded_asset(path: &Path, expected_sha256: &str) -> MediaResult<String> {
    verify_model_file(path, expected_sha256)
}

/// Locally installed asset pack record persisted by [`AssetStoreCache`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAssetPack {
    pub id: String,
    pub version: String,
    pub local_path: PathBuf,
}

/// Pack reported as new or outdated when diffing a manifest against [`AssetStoreCache`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetUpdateInfo {
    pub item: AssetPackItem,
    pub installed_version: Option<String>,
}

/// Tracks installed Asset Store pack versions and diffs available manifest updates
/// without requiring an app rebuild.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetStoreCache {
    installed: HashMap<String, InstalledAssetPack>,
}

impl AssetStoreCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads persisted cache state from JSON file (returns empty cache if file does not exist).
    pub fn load(path: &Path) -> MediaResult<Self> {
        if !path.exists() {
            return Ok(Self::new());
        }
        let content = fs::read_to_string(path)?;
        let cache: Self = serde_json::from_str(&content)?;
        Ok(cache)
    }

    /// Persists cache state atomically to disk.
    pub fn save(&self, path: &Path) -> MediaResult<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Records an installed pack version and local path.
    pub fn mark_installed(
        &mut self,
        id: impl Into<String>,
        version: impl Into<String>,
        local_path: impl Into<PathBuf>,
    ) {
        let key = id.into();
        self.installed.insert(
            key.clone(),
            InstalledAssetPack {
                id: key,
                version: version.into(),
                local_path: local_path.into(),
            },
        );
    }

    /// Removes a pack record from the local index.
    pub fn remove_installed(&mut self, id: &str) -> Option<InstalledAssetPack> {
        self.installed.remove(id)
    }

    /// Returns the locally installed version of a pack, if any.
    pub fn installed_version(&self, id: &str) -> Option<&str> {
        self.installed.get(id).map(|p| p.version.as_str())
    }

    /// Returns all manifest items that are either not installed or have a different version.
    pub fn available_updates(&self, manifest: &AssetsManifest) -> Vec<AssetUpdateInfo> {
        let mut updates = Vec::new();
        for item in &manifest.items {
            match self.installed.get(&item.id) {
                None => updates.push(AssetUpdateInfo {
                    item: item.clone(),
                    installed_version: None,
                }),
                Some(inst) if inst.version != item.version => updates.push(AssetUpdateInfo {
                    item: item.clone(),
                    installed_version: Some(inst.version.clone()),
                }),
                Some(_) => {}
            }
        }
        updates
    }
}
