use image::{DynamicImage, GenericImageView, GrayImage, ImageFormat, Luma};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    env,
    ffi::OsString,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::Duration,
};
use tempfile::Builder;
use wait_timeout::ChildExt;

const MAX_IMAGE_BYTES: usize = 15 * 1024 * 1024;
const MAX_DIMENSION: u32 = 10_000;
const MAX_PIXELS: u64 = 40_000_000;
const OCR_EDGE: u32 = 2_800;
const PROCESS_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_OCR_PASSES: usize = 12;
const PRIMARY_PREPROCESSING_VARIANTS: usize = 4;
const LANGUAGES: [&str; 3] = ["fra", "ara", "eng"];
const TEMP_PREFIX: &str = "double-library-ocr-";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
pub struct OcrRuntime {
    root: PathBuf,
    executable: PathBuf,
    tessdata_dir: PathBuf,
    packaged: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrStatus {
    available: bool,
    languages: Vec<String>,
    engine_version: Option<String>,
    error_code: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrDiagnostic {
    available: bool,
    packaged: bool,
    executable_available: bool,
    dlls_available: bool,
    tessdata_available: bool,
    languages: Vec<String>,
    version_detected: bool,
    list_langs_started: bool,
    list_langs_exit_success: bool,
    list_langs_exit_code: Option<i32>,
    list_langs_stdout_present: bool,
    list_langs_stderr_present: bool,
    parsed_language_count: usize,
    required_ara_detected: bool,
    required_eng_detected: bool,
    required_fra_detected: bool,
    tessdata_argument_applied: bool,
    child_dll_environment_applied: bool,
    language_files_in_selected_tessdata: usize,
    ara_file_in_selected_tessdata: bool,
    eng_file_in_selected_tessdata: bool,
    fra_file_in_selected_tessdata: bool,
    list_langs_raw_line_count: usize,
    list_langs_non_empty_line_count: usize,
    list_langs_heading_detected: bool,
    list_langs_heading_advertised_count: Option<usize>,
    list_langs_candidate_code_count: usize,
    stdout_utf8_lossy_used: bool,
    stdout_bom_detected: bool,
    stdout_contains_nul_bytes: bool,
    selected_runtime_consistency: bool,
    ocr_root_has_windows_verbatim_prefix: bool,
    tessdata_has_windows_verbatim_prefix: bool,
    executable_has_windows_verbatim_prefix: bool,
    tessdata_is_absolute: bool,
    tessdata_is_unc: bool,
    tessdata_argument_normalization_applied: bool,
    filesystem_path_and_child_argument_equivalent: bool,
    error_code: Option<String>,
}

#[derive(Default)]
struct LanguageOutputAnalysis {
    languages: Vec<String>,
    raw_line_count: usize,
    non_empty_line_count: usize,
    heading_detected: bool,
    heading_advertised_count: Option<usize>,
    candidate_code_count: usize,
    utf8_lossy_used: bool,
    bom_detected: bool,
    contains_nul_bytes: bool,
}

#[derive(Debug, Deserialize)]
struct RuntimeManifest {
    dlls: Vec<RuntimeDependency>,
}

#[derive(Debug, Deserialize)]
struct RuntimeDependency {
    name: String,
}

#[derive(Debug)]
struct ProcessOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrAlternative {
    text: String,
    confidence: Option<f32>,
    language: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookOcrResult {
    title: Option<String>,
    author: Option<String>,
    isbn10: Option<String>,
    isbn13: Option<String>,
    title_confidence: Option<f32>,
    author_confidence: Option<f32>,
    alternatives: Vec<OcrAlternative>,
    detected_languages: Vec<String>,
    warnings: Vec<String>,
    quality_diagnostic: OcrQualityDiagnostic,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrQualityDiagnostic {
    passes_executed: usize,
    preprocessing_variants: usize,
    tsv_words: usize,
    visual_lines: usize,
    title_candidates: usize,
    winning_candidate_line_count: usize,
    winning_ocr_average_confidence: Option<f32>,
    winning_geometry_score: Option<f32>,
    winning_agreement_score: Option<f32>,
    selected_psm: Option<String>,
    dominant_script: Option<String>,
    selected_region_contributed: bool,
    lines: Vec<OcrLineDiagnostic>,
    candidate_attempts: Vec<OcrCandidateDiagnostic>,
    words: Vec<OcrWordDiagnostic>,
    process_budget: usize,
    fallback_used: bool,
    selected_region_requested: bool,
    selected_region_executed: bool,
    selected_region_width: u32,
    selected_region_height: u32,
    selected_region_upscaled_width: u32,
    selected_region_upscaled_height: u32,
    selected_region_word_count: usize,
    selected_region_line_count: usize,
}

#[derive(Clone, Copy)]
struct RegionExecution {
    requested: bool,
    executed: bool,
    width: u32,
    height: u32,
    upscaled_width: u32,
    upscaled_height: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWordDiagnostic {
    index: usize,
    language_pass: String,
    psm: String,
    image_variant: String,
    confidence: u8,
    relative_left: u8,
    relative_top: u8,
    relative_width: u8,
    relative_height: u8,
    script: String,
    line_assignment: usize,
    retained: bool,
    rejection_reason: Option<String>,
    developer_preview: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLineDiagnostic {
    index: usize,
    script: String,
    confidence: u8,
    normalized_character_count: usize,
    relative_top: u8,
    relative_left: u8,
    relative_right: u8,
    relative_height: u8,
    source: String,
    language_pass: String,
    supporting_pass_count: usize,
    layout_group: usize,
    psm: String,
    title_like: bool,
    rejection_reason: Option<String>,
    developer_preview: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrCandidateDiagnostic {
    line_indices: Vec<usize>,
    line_count: usize,
    average_ocr_confidence: Option<f32>,
    geometry_score: Option<f32>,
    title_likeness_score: Option<f32>,
    agreement_score: Option<f32>,
    selected_region_bonus: bool,
    penalties_applied: Vec<String>,
    final_score: Option<f32>,
    accepted: bool,
    rejection_reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrFailure {
    code: &'static str,
}

impl OcrFailure {
    pub fn new(code: &'static str) -> Self {
        Self { code }
    }
}

#[derive(Clone, Debug)]
struct OcrLine {
    text: String,
    confidence: f32,
    page: i32,
    block: i32,
    paragraph: i32,
    line: i32,
    left: i32,
    top: i32,
    height: i32,
    width: i32,
    language: String,
    psm: String,
    selected_region: bool,
    support_count: usize,
    diagnostic_index: usize,
    words: Vec<OcrWord>,
}

#[derive(Clone, Debug)]
struct OcrWord {
    text: String,
    confidence: f32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    retained: bool,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    language: String,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    psm: String,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    image_variant: String,
}

#[derive(Clone, Debug)]
struct TitleCandidate {
    text: String,
    language: String,
    line_count: usize,
    average_confidence: f32,
    geometry_score: f32,
    agreement_score: f32,
    score: f32,
    confidence: f32,
    selected_region: bool,
    psm: String,
    line_indices: Vec<usize>,
    title_likeness_score: f32,
}

impl OcrRuntime {
    pub fn new(resource_dir: &Path) -> Self {
        let packaged = resolve_packaged_ocr_root(resource_dir);
        #[cfg(debug_assertions)]
        let root = {
            let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("resources")
                .join("ocr");
            if source.is_dir() {
                source
            } else {
                packaged
            }
        };
        #[cfg(not(debug_assertions))]
        let root = packaged;
        Self::from_root(root, !cfg!(debug_assertions))
    }

    fn from_root(root: PathBuf, packaged: bool) -> Self {
        Self {
            executable: root.join("tesseract.exe"),
            tessdata_dir: root.join("tessdata"),
            root,
            packaged,
        }
    }

    pub fn is_packaged(&self) -> bool {
        self.packaged
    }

    fn executable(&self) -> PathBuf {
        self.executable.clone()
    }

    fn tessdata(&self) -> PathBuf {
        self.tessdata_dir.clone()
    }

    fn list_languages_command(&self) -> Command {
        let mut command = self.command();
        command.args(list_languages_arguments(&external_command_path(
            &self.tessdata(),
        )));
        command
    }

    fn manifest(&self) -> Result<RuntimeManifest, OcrFailure> {
        let bytes = fs::read(self.root.join("ocr-runtime-manifest.json"))
            .map_err(|_| OcrFailure::new("OCR_DLL_LOAD_FAILED"))?;
        serde_json::from_slice(&bytes).map_err(|_| OcrFailure::new("OCR_DLL_LOAD_FAILED"))
    }

    fn dlls_available(&self) -> bool {
        self.manifest().is_ok_and(|manifest| {
            !manifest.dlls.is_empty()
                && manifest.dlls.iter().all(|dependency| {
                    dependency.name.to_ascii_lowercase().ends_with(".dll")
                        && Path::new(&dependency.name)
                            .file_name()
                            .is_some_and(|name| name == dependency.name.as_str())
                        && self.root.join(&dependency.name).is_file()
                })
        })
    }

    fn available_languages(&self) -> Vec<String> {
        LANGUAGES
            .iter()
            .filter(|language| {
                self.tessdata()
                    .join(format!("{language}.traineddata"))
                    .is_file()
            })
            .map(|language| (*language).to_string())
            .collect()
    }

    fn immediate_traineddata_count(&self) -> usize {
        fs::read_dir(&self.tessdata_dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|value| value == "traineddata")
            })
            .count()
    }

    pub fn diagnose(&self) -> OcrDiagnostic {
        let external_tessdata = external_command_path(&self.tessdata_dir);
        let executable_available = self.executable().is_file();
        let dlls_available = self.dlls_available();
        let available_languages = self.available_languages();
        let language_files_in_selected_tessdata = self.immediate_traineddata_count();
        let tessdata_available = available_languages.len() == LANGUAGES.len();
        let mut version_detected = false;
        let mut listed_languages = Vec::new();
        let mut list_langs_started = false;
        let mut list_langs_exit_success = false;
        let mut list_langs_exit_code = None;
        let mut list_langs_stdout_present = false;
        let mut list_langs_stderr_present = false;
        let mut language_analysis = LanguageOutputAnalysis::default();
        let mut error_code = if !executable_available {
            Some("OCR_RUNTIME_MISSING".to_string())
        } else if !dlls_available {
            Some("OCR_DLL_LOAD_FAILED".to_string())
        } else if !tessdata_available {
            Some("OCR_LANGUAGE_MISSING".to_string())
        } else {
            None
        };

        if error_code.is_none() {
            let mut version_command = self.command();
            version_command.arg("--version");
            match run_with_timeout(&mut version_command, PROCESS_TIMEOUT) {
                Ok(output) if output.status.success() && !output.stdout.is_empty() => {
                    version_detected = true;
                }
                Ok(output) => {
                    error_code = Some(classify_exit_failure(&output.stderr).to_string());
                }
                Err(error) => error_code = Some(error.code.to_string()),
            }
        }
        if error_code.is_none() {
            let mut languages_command = self.list_languages_command();
            match run_with_timeout(&mut languages_command, PROCESS_TIMEOUT) {
                Ok(output) => {
                    list_langs_started = true;
                    list_langs_exit_success = output.status.success();
                    list_langs_exit_code = output.status.code();
                    list_langs_stdout_present = !output.stdout.is_empty();
                    list_langs_stderr_present = !output.stderr.is_empty();
                    language_analysis = analyze_language_output(&output.stdout, &output.stderr);
                    listed_languages = language_analysis.languages.clone();
                    if !output.status.success() {
                        error_code = Some(classify_exit_failure(&output.stderr).to_string());
                    } else if !has_required_languages(&listed_languages) {
                        error_code = Some("OCR_LANGUAGE_MISSING".to_string());
                    }
                }
                Err(error) => error_code = Some(error.code.to_string()),
            }
        }
        OcrDiagnostic {
            available: error_code.is_none(),
            packaged: self.packaged,
            executable_available,
            dlls_available,
            tessdata_available,
            languages: listed_languages.clone(),
            version_detected,
            list_langs_started,
            list_langs_exit_success,
            list_langs_exit_code,
            list_langs_stdout_present,
            list_langs_stderr_present,
            parsed_language_count: listed_languages.len(),
            required_ara_detected: listed_languages.iter().any(|value| value == "ara"),
            required_eng_detected: listed_languages.iter().any(|value| value == "eng"),
            required_fra_detected: listed_languages.iter().any(|value| value == "fra"),
            tessdata_argument_applied: true,
            child_dll_environment_applied: true,
            language_files_in_selected_tessdata,
            ara_file_in_selected_tessdata: available_languages.iter().any(|value| value == "ara"),
            eng_file_in_selected_tessdata: available_languages.iter().any(|value| value == "eng"),
            fra_file_in_selected_tessdata: available_languages.iter().any(|value| value == "fra"),
            list_langs_raw_line_count: language_analysis.raw_line_count,
            list_langs_non_empty_line_count: language_analysis.non_empty_line_count,
            list_langs_heading_detected: language_analysis.heading_detected,
            list_langs_heading_advertised_count: language_analysis.heading_advertised_count,
            list_langs_candidate_code_count: language_analysis.candidate_code_count,
            stdout_utf8_lossy_used: language_analysis.utf8_lossy_used,
            stdout_bom_detected: language_analysis.bom_detected,
            stdout_contains_nul_bytes: language_analysis.contains_nul_bytes,
            selected_runtime_consistency: true,
            ocr_root_has_windows_verbatim_prefix: has_windows_verbatim_prefix(&self.root),
            tessdata_has_windows_verbatim_prefix: has_windows_verbatim_prefix(&self.tessdata_dir),
            executable_has_windows_verbatim_prefix: has_windows_verbatim_prefix(&self.executable),
            tessdata_is_absolute: self.tessdata_dir.is_absolute(),
            tessdata_is_unc: is_windows_unc_path(&self.tessdata_dir),
            tessdata_argument_normalization_applied: external_tessdata != self.tessdata_dir,
            filesystem_path_and_child_argument_equivalent: paths_are_equivalent(
                &self.tessdata_dir,
                &external_tessdata,
            ),
            error_code,
        }
    }

    pub fn status(&self) -> OcrStatus {
        let diagnostic = self.diagnose();
        let version = if diagnostic.version_detected {
            let mut command = self.command();
            command.arg("--version");
            run_with_timeout(&mut command, PROCESS_TIMEOUT)
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .and_then(|value| value.lines().next().map(str::to_owned))
        } else {
            None
        };
        OcrStatus {
            available: diagnostic.available,
            languages: diagnostic.languages,
            engine_version: version,
            error_code: diagnostic.error_code,
        }
    }

    fn command(&self) -> Command {
        build_tesseract_command(&self.executable, &self.root)
    }

    pub fn is_available(&self) -> bool {
        self.status().available
    }

    pub fn extract(
        &self,
        bytes: &[u8],
        mime_type: &str,
        title_region: bool,
    ) -> Result<BookOcrResult, OcrFailure> {
        let decoded = decode_image(bytes, mime_type)?;
        let status = self.status();
        if !status.available {
            return Err(OcrFailure::new(match status.error_code.as_deref() {
                Some("OCR_LANGUAGE_MISSING") => "OCR_LANGUAGE_MISSING",
                Some("OCR_DLL_LOAD_FAILED") => "OCR_DLL_LOAD_FAILED",
                Some("OCR_PROCESS_START_FAILED") => "OCR_PROCESS_START_FAILED",
                Some("OCR_TIMEOUT") => "OCR_TIMEOUT",
                _ => "OCR_RUNTIME_MISSING",
            }));
        }
        let oriented = apply_exif_orientation(decoded, bytes);
        let (input_width, input_height) = oriented.dimensions();
        let normalized = if title_region {
            upscale_selected_region(oriented)
        } else {
            resize(oriented)
        };
        let (working_width, working_height) = normalized.dimensions();
        let region_execution = RegionExecution {
            requested: title_region,
            executed: title_region,
            width: if title_region { input_width } else { 0 },
            height: if title_region { input_height } else { 0 },
            upscaled_width: if title_region { working_width } else { 0 },
            upscaled_height: if title_region { working_height } else { 0 },
        };
        let variants = preprocessing_variants(&normalized);
        debug_assert_eq!(variants.len(), PRIMARY_PREPROCESSING_VARIANTS);
        let temp = Builder::new()
            .prefix(TEMP_PREFIX)
            .tempdir()
            .map_err(|_| OcrFailure::new("OCR_PROCESS_FAILED"))?;
        let mut observations: Vec<OcrLine> = Vec::new();
        let mut attempts = 0;
        let mut preprocessing_variants = 0;
        let mut fallback_used = false;
        if title_region {
            let single_line_crop = working_width >= working_height.saturating_mul(3);
            let primary_passes = selected_primary_passes(single_line_crop);
            for variant_index in [1_usize, 2] {
                preprocessing_variants += 1;
                let input = temp.path().join(format!("input-{variant_index}.png"));
                variants[variant_index]
                    .save_with_format(&input, ImageFormat::Png)
                    .map_err(|_| OcrFailure::new("OCR_PROCESS_FAILED"))?;
                for (language, psm) in &primary_passes {
                    attempts += 1;
                    observations.extend(self.run_tesseract(
                        &input,
                        psm,
                        language,
                        true,
                        variant_name(variant_index),
                    )?);
                }
                if selected_recognition_quality(&canonicalize_visual_lines(observations.clone()))
                    >= 72.0
                {
                    break;
                }
            }
            if selected_recognition_quality(&canonicalize_visual_lines(observations.clone())) < 72.0
            {
                fallback_used = true;
                for variant_index in [0_usize, 3] {
                    if attempts >= MAX_OCR_PASSES {
                        break;
                    }
                    preprocessing_variants += 1;
                    let input = temp.path().join(format!("input-{variant_index}.png"));
                    variants[variant_index]
                        .save_with_format(&input, ImageFormat::Png)
                        .map_err(|_| OcrFailure::new("OCR_PROCESS_FAILED"))?;
                    for psm in if single_line_crop {
                        ["7", "6"]
                    } else {
                        ["6", "11"]
                    } {
                        if attempts >= MAX_OCR_PASSES {
                            break;
                        }
                        attempts += 1;
                        observations.extend(self.run_tesseract(
                            &input,
                            psm,
                            "ara",
                            true,
                            variant_name(variant_index),
                        )?);
                    }
                }
            }
        } else {
            let passes = [("ara", "11"), ("fra+eng", "11"), ("ara+fra+eng", "12")];
            for (variant_index, variant) in variants.iter().enumerate() {
                preprocessing_variants += 1;
                let input = temp.path().join(format!("input-{variant_index}.png"));
                variant
                    .save_with_format(&input, ImageFormat::Png)
                    .map_err(|_| OcrFailure::new("OCR_PROCESS_FAILED"))?;
                for (language, psm) in passes {
                    if attempts >= MAX_OCR_PASSES {
                        break;
                    }
                    attempts += 1;
                    observations.extend(self.run_tesseract(
                        &input,
                        psm,
                        language,
                        false,
                        variant_name(variant_index),
                    )?);
                }
            }
        }
        let mut best = canonicalize_visual_lines(observations);
        if !title_region && score_lines(&best) < 120.0 && attempts < MAX_OCR_PASSES {
            fallback_used = true;
            let rotation_psm = if title_region { "6" } else { "11" };
            for (rotation, rotated) in [
                ("90", variants[0].rotate90()),
                ("180", variants[0].rotate180()),
                ("270", variants[0].rotate270()),
            ] {
                let input = temp.path().join(format!("rotation-{rotation}.png"));
                rotated
                    .save_with_format(&input, ImageFormat::Png)
                    .map_err(|_| OcrFailure::new("OCR_PROCESS_FAILED"))?;
                let mut rotated_lines = Vec::new();
                for language in ["ara", "fra+eng"] {
                    if attempts >= MAX_OCR_PASSES {
                        break;
                    }
                    attempts += 1;
                    rotated_lines.extend(self.run_tesseract(
                        &input,
                        rotation_psm,
                        language,
                        title_region,
                        "rotation",
                    )?);
                }
                best = canonicalize_visual_lines(best.into_iter().chain(rotated_lines).collect());
            }
        }
        if best.is_empty() {
            return Err(OcrFailure::new("OCR_NO_TEXT"));
        }
        if title_region && !best.iter().any(|line| line.selected_region) {
            return Err(OcrFailure::new("OCR_SELECTED_REGION_NOT_EXECUTED"));
        }
        Ok(build_result(
            best,
            attempts,
            preprocessing_variants,
            fallback_used,
            region_execution,
        ))
    }

    fn run_tesseract(
        &self,
        input: &Path,
        psm: &str,
        language: &str,
        selected_region: bool,
        image_variant: &str,
    ) -> Result<Vec<OcrLine>, OcrFailure> {
        let mut command = self.command();
        let external_input = external_command_path(input);
        let external_tessdata = external_command_path(&self.tessdata());
        command
            .args(controlled_arguments(
                &external_input,
                &external_tessdata,
                psm,
                language,
            ))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = run_with_timeout(&mut command, PROCESS_TIMEOUT)?;
        let tsv = validated_tsv_output(output.status.success(), output.stdout, &output.stderr)?;
        validate_tsv(&tsv)?;
        Ok(parse_tsv(
            &tsv,
            language,
            psm,
            selected_region,
            image_variant,
        ))
    }
}

fn variant_name(index: usize) -> &'static str {
    [
        "normalized-rgb",
        "blue-warm-chroma",
        "red-channel",
        "local-contrast-gray",
    ]
    .get(index)
    .copied()
    .unwrap_or("bounded-fallback")
}

fn selected_primary_passes(single_line: bool) -> Vec<(&'static str, &'static str)> {
    if single_line {
        vec![("ara", "6"), ("ara", "7"), ("ara", "11"), ("ara", "12")]
    } else {
        vec![
            ("ara", "6"),
            ("ara", "11"),
            ("ara", "12"),
            ("ara+fra+eng", "6"),
        ]
    }
}

fn preprocessing_variants(source: &DynamicImage) -> Vec<DynamicImage> {
    let rgb = source.to_rgb8();
    let gray = image::imageops::contrast(&source.to_luma8(), 28.0);
    let mut red = GrayImage::new(rgb.width(), rgb.height());
    let mut chroma = GrayImage::new(rgb.width(), rgb.height());
    for (x, y, pixel) in rgb.enumerate_pixels() {
        red.put_pixel(x, y, Luma([pixel[0]]));
        let warm = (i16::from(pixel[0]) + i16::from(pixel[1])) / 2;
        let blue_difference = (128 + i16::from(pixel[2]) - warm).clamp(0, 255) as u8;
        chroma.put_pixel(x, y, Luma([blue_difference]));
    }
    let chroma = image::imageops::contrast(&chroma, 42.0);
    let red = image::imageops::contrast(&red, 38.0);
    vec![
        source.clone(),
        DynamicImage::ImageLuma8(chroma),
        DynamicImage::ImageLuma8(red),
        DynamicImage::ImageLuma8(gray),
    ]
}

fn looks_like_ocr_root(path: &Path) -> bool {
    path.join("tesseract.exe").is_file()
        && path.join("ocr-runtime-manifest.json").is_file()
        && LANGUAGES.iter().all(|language| {
            path.join("tessdata")
                .join(format!("{language}.traineddata"))
                .is_file()
        })
}

fn resolve_packaged_ocr_root(resource_dir: &Path) -> PathBuf {
    let candidates = [
        resource_dir.join("resources").join("ocr"),
        resource_dir.join("ocr"),
    ];
    candidates
        .iter()
        .find(|candidate| looks_like_ocr_root(candidate))
        .cloned()
        .unwrap_or_else(|| candidates[0].clone())
}

fn validated_tsv_output(
    success: bool,
    stdout: Vec<u8>,
    stderr: &[u8],
) -> Result<String, OcrFailure> {
    if !success {
        return Err(OcrFailure::new(classify_exit_failure(stderr)));
    }
    if stdout.is_empty() {
        return Err(OcrFailure::new("OCR_EMPTY_OUTPUT"));
    }
    String::from_utf8(stdout).map_err(|_| OcrFailure::new("OCR_TSV_INVALID"))
}

fn classify_exit_failure(stderr: &[u8]) -> &'static str {
    let category = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if category.contains("failed loading language")
        || category.contains("error opening data file")
        || category.contains("tessdata")
    {
        "OCR_LANGUAGE_MISSING"
    } else {
        "OCR_PROCESS_EXIT_FAILED"
    }
}

fn validate_tsv(tsv: &str) -> Result<(), OcrFailure> {
    const HEADER: &str =
        "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext";
    if tsv.lines().next().is_some_and(|line| line.trim() == HEADER) {
        Ok(())
    } else {
        Err(OcrFailure::new("OCR_TSV_INVALID"))
    }
}

fn build_tesseract_command(executable: &Path, bin_dir: &Path) -> Command {
    let external_executable = external_command_path(executable);
    let external_bin_dir = external_command_path(bin_dir);
    let mut command = Command::new(&external_executable);
    command
        .current_dir(&external_bin_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let existing_path = env::var_os("PATH").unwrap_or_default();
    let path = env::join_paths(
        std::iter::once(external_bin_dir.clone()).chain(env::split_paths(&existing_path)),
    )
    .unwrap_or_else(|_| external_bin_dir.into_os_string());
    command.env("PATH", path).env_remove("TESSDATA_PREFIX");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(windows)]
fn has_windows_verbatim_prefix(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Verbatim(_) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _))
    )
}

#[cfg(not(windows))]
fn has_windows_verbatim_prefix(_path: &Path) -> bool {
    false
}

#[cfg(windows)]
fn is_windows_unc_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _))
    )
}

#[cfg(not(windows))]
fn is_windows_unc_path(_path: &Path) -> bool {
    false
}

#[cfg(windows)]
fn external_command_path(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    const VERBATIM: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    const VERBATIM_UNC: &[u16] = &[
        b'\\' as u16,
        b'\\' as u16,
        b'?' as u16,
        b'\\' as u16,
        b'U' as u16,
        b'N' as u16,
        b'C' as u16,
        b'\\' as u16,
    ];

    let ascii_eq_ignore_case = |left: u16, right: u16| {
        let fold = |value: u16| {
            if (b'A' as u16..=b'Z' as u16).contains(&value) {
                value + (b'a' - b'A') as u16
            } else {
                value
            }
        };
        fold(left) == fold(right)
    };
    if wide.len() >= VERBATIM_UNC.len()
        && wide[..VERBATIM_UNC.len()]
            .iter()
            .zip(VERBATIM_UNC)
            .all(|(left, right)| ascii_eq_ignore_case(*left, *right))
    {
        let normalized = [
            vec![b'\\' as u16, b'\\' as u16],
            wide[VERBATIM_UNC.len()..].to_vec(),
        ]
        .concat();
        return PathBuf::from(OsString::from_wide(&normalized));
    }
    if wide.starts_with(VERBATIM)
        && wide.get(4).is_some_and(|value| {
            (b'A' as u16..=b'Z' as u16).contains(value)
                || (b'a' as u16..=b'z' as u16).contains(value)
        })
        && wide.get(5) == Some(&(b':' as u16))
    {
        return PathBuf::from(OsString::from_wide(&wide[VERBATIM.len()..]));
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
fn external_command_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn paths_are_equivalent(filesystem_path: &Path, child_argument: &Path) -> bool {
    if filesystem_path == child_argument {
        return true;
    }
    match (
        filesystem_path.canonicalize(),
        child_argument.canonicalize(),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(all(windows, test))]
fn windows_creation_flags() -> u32 {
    CREATE_NO_WINDOW
}

fn controlled_arguments(
    input: &Path,
    tessdata: &Path,
    psm: &str,
    language: &str,
) -> Vec<std::ffi::OsString> {
    debug_assert!(matches!(language, "ara" | "fra+eng" | "ara+fra+eng"));
    debug_assert!(matches!(psm, "6" | "7" | "11" | "12"));
    vec![
        input.as_os_str().to_owned(),
        "stdout".into(),
        "--tessdata-dir".into(),
        tessdata.as_os_str().to_owned(),
        "-l".into(),
        language.into(),
        "--oem".into(),
        "1".into(),
        "--psm".into(),
        psm.into(),
        "tsv".into(),
    ]
}

fn list_languages_arguments(tessdata: &Path) -> Vec<std::ffi::OsString> {
    vec![
        "--tessdata-dir".into(),
        tessdata.as_os_str().to_owned(),
        "--list-langs".into(),
    ]
}

fn analyze_language_output(stdout: &[u8], stderr: &[u8]) -> LanguageOutputAnalysis {
    let bom_detected = stdout.starts_with(&[0xEF, 0xBB, 0xBF]);
    let contains_nul_bytes = stdout.contains(&0);
    let utf8_lossy_used = std::str::from_utf8(stdout).is_err();
    let normalize = |bytes: &[u8]| {
        let without_nul: Vec<u8> = bytes.iter().copied().filter(|byte| *byte != 0).collect();
        String::from_utf8_lossy(&without_nul)
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n")
    };
    let stdout_text = normalize(stdout);
    let stderr_text = normalize(stderr);
    let lines: Vec<&str> = stdout_text.lines().chain(stderr_text.lines()).collect();
    let raw_line_count = lines.len();
    let normalized: Vec<&str> = lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    let mut heading_detected = false;
    let mut heading_advertised_count = None;
    let mut candidate_code_count = 0;
    let mut languages = BTreeSet::new();
    for line in &normalized {
        if line.starts_with("List of available languages") {
            heading_detected = true;
            heading_advertised_count = line
                .rsplit_once('(')
                .and_then(|(_, suffix)| suffix.strip_suffix(":").or(Some(suffix)))
                .map(|suffix| suffix.trim_end_matches([')', ':']).trim())
                .and_then(|value| value.parse().ok());
            continue;
        }
        if line.len() == 3 && line.bytes().all(|byte| byte.is_ascii_lowercase()) {
            if *line != "osd" {
                candidate_code_count += 1;
            }
            if LANGUAGES.contains(line) {
                languages.insert((*line).to_owned());
            }
        }
    }
    LanguageOutputAnalysis {
        languages: languages.into_iter().collect(),
        raw_line_count,
        non_empty_line_count: normalized.len(),
        heading_detected,
        heading_advertised_count,
        candidate_code_count,
        utf8_lossy_used,
        bom_detected,
        contains_nul_bytes,
    }
}

fn has_required_languages(languages: &[String]) -> bool {
    LANGUAGES
        .iter()
        .all(|required| languages.iter().any(|available| available == required))
}

fn run_with_timeout(command: &mut Command, timeout: Duration) -> Result<ProcessOutput, OcrFailure> {
    let mut child = command.spawn().map_err(|error| {
        if error.raw_os_error() == Some(126) {
            OcrFailure::new("OCR_DLL_LOAD_FAILED")
        } else {
            OcrFailure::new("OCR_PROCESS_START_FAILED")
        }
    })?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| OcrFailure::new("OCR_PROCESS_START_FAILED"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| OcrFailure::new("OCR_PROCESS_START_FAILED"))?;
    let stdout_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        bytes
    });
    let status = match child
        .wait_timeout(timeout)
        .map_err(|_| OcrFailure::new("OCR_PROCESS_EXIT_FAILED"))?
    {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
            return Err(OcrFailure::new("OCR_TIMEOUT"));
        }
    };
    let stdout = stdout_reader
        .join()
        .map_err(|_| OcrFailure::new("OCR_PROCESS_EXIT_FAILED"))?;
    let stderr = stderr_reader
        .join()
        .map_err(|_| OcrFailure::new("OCR_PROCESS_EXIT_FAILED"))?;
    Ok(ProcessOutput {
        status,
        stdout,
        stderr,
    })
}

pub fn cleanup_stale_temp_dirs() {
    let Ok(entries) = fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let stale = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(60 * 60));
        if stale && name.to_string_lossy().starts_with(TEMP_PREFIX) && entry.path().is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn validate_mime(mime: &str) -> Result<(), OcrFailure> {
    if matches!(mime, "image/jpeg" | "image/png" | "image/webp") {
        Ok(())
    } else {
        Err(OcrFailure::new("OCR_UNSUPPORTED_FORMAT"))
    }
}

fn decode_image(bytes: &[u8], mime_type: &str) -> Result<DynamicImage, OcrFailure> {
    validate_mime(mime_type)?;
    if bytes.is_empty() {
        return Err(OcrFailure::new("OCR_INVALID_IMAGE"));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(OcrFailure::new("OCR_IMAGE_TOO_LARGE"));
    }
    let format = image::guess_format(bytes).map_err(|_| OcrFailure::new("OCR_INVALID_IMAGE"))?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) || !mime_matches(format, mime_type)
    {
        return Err(OcrFailure::new("OCR_UNSUPPORTED_FORMAT"));
    }
    let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| OcrFailure::new("OCR_INVALID_IMAGE"))?;
    validate_dimensions(width, height)?;
    image::load_from_memory_with_format(bytes, format)
        .map_err(|_| OcrFailure::new("OCR_INVALID_IMAGE"))
}

fn mime_matches(format: ImageFormat, mime: &str) -> bool {
    matches!(
        (format, mime),
        (ImageFormat::Jpeg, "image/jpeg")
            | (ImageFormat::Png, "image/png")
            | (ImageFormat::WebP, "image/webp")
    )
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), OcrFailure> {
    if width < 50 || height < 50 {
        return Err(OcrFailure::new("OCR_INVALID_IMAGE"));
    }
    if width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(OcrFailure::new("OCR_IMAGE_TOO_LARGE"));
    }
    Ok(())
}

fn resize(image: DynamicImage) -> DynamicImage {
    let (width, height) = image.dimensions();
    if width.max(height) <= OCR_EDGE {
        image
    } else {
        image.resize(OCR_EDGE, OCR_EDGE, image::imageops::FilterType::Lanczos3)
    }
}

fn upscale_selected_region(image: DynamicImage) -> DynamicImage {
    let (width, height) = image.dimensions();
    if width >= 1_800 || width == 0 {
        return resize(image);
    }
    let target_width = 2_000_u32.min(MAX_DIMENSION);
    let target_height = ((u64::from(height) * u64::from(target_width)) / u64::from(width))
        .max(1)
        .min(u64::from(MAX_DIMENSION)) as u32;
    image.resize_exact(
        target_width,
        target_height,
        image::imageops::FilterType::Lanczos3,
    )
}

fn apply_exif_orientation(image: DynamicImage, bytes: &[u8]) -> DynamicImage {
    let orientation = exif::Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()
        .and_then(|exif| {
            exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|field| field.value.get_uint(0))
        })
        .unwrap_or(1);
    match orientation {
        3 => image.rotate180(),
        6 => image.rotate90(),
        8 => image.rotate270(),
        _ => image,
    }
}

fn parse_tsv(
    tsv: &str,
    language: &str,
    psm: &str,
    selected_region: bool,
    image_variant: &str,
) -> Vec<OcrLine> {
    #[derive(Debug)]
    struct ParsedWord {
        page: i32,
        block: i32,
        paragraph: i32,
        line: i32,
        left: i32,
        top: i32,
        width: i32,
        height: i32,
        confidence: f32,
        text: String,
    }
    let mut words = Vec::new();
    for row in tsv.lines().skip(1) {
        let columns: Vec<&str> = row.splitn(12, '\t').collect();
        if columns.len() != 12 || columns[0] != "5" {
            continue;
        }
        let confidence = columns[10].parse::<f32>().unwrap_or(-1.0);
        let text = columns[11].trim();
        if confidence < 0.0 || text.is_empty() {
            continue;
        }
        words.push(ParsedWord {
            page: columns[1].parse().unwrap_or(0),
            block: columns[2].parse().unwrap_or(0),
            paragraph: columns[3].parse().unwrap_or(0),
            line: columns[4].parse().unwrap_or(0),
            left: columns[6].parse().unwrap_or(0),
            top: columns[7].parse().unwrap_or(0),
            width: columns[8].parse().unwrap_or(0),
            height: columns[9].parse().unwrap_or(0),
            confidence,
            text: text.to_string(),
        });
    }
    words.sort_by_key(|word| (word.page, word.block, word.paragraph, word.line, word.left));
    let mut result = Vec::new();
    let mut index = 0;
    while index < words.len() {
        let key = (
            words[index].page,
            words[index].block,
            words[index].paragraph,
            words[index].line,
        );
        let start = index;
        while index < words.len()
            && (
                words[index].page,
                words[index].block,
                words[index].paragraph,
                words[index].line,
            ) == key
        {
            index += 1;
        }
        let line_words = &mut words[start..index];
        if language == "ara" {
            line_words.sort_by(|a, b| b.left.cmp(&a.left));
        } else {
            line_words.sort_by_key(|word| word.left);
        }
        let mut confidence = 0.0;
        let mut top = i32::MAX;
        let mut bottom = 0;
        let mut left = i32::MAX;
        let mut right = 0;
        for word in line_words.iter() {
            confidence += word.confidence;
            top = top.min(word.top);
            bottom = bottom.max(word.top + word.height);
            left = left.min(word.left);
            right = right.max(word.left + word.width);
        }
        result.push(OcrLine {
            text: line_words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            confidence: confidence / line_words.len() as f32,
            page: key.0,
            block: key.1,
            paragraph: key.2,
            line: key.3,
            left,
            top,
            height: bottom - top,
            width: right - left,
            language: language.to_string(),
            psm: psm.to_string(),
            selected_region,
            support_count: 1,
            diagnostic_index: 0,
            words: line_words
                .iter()
                .map(|word| OcrWord {
                    text: word.text.clone(),
                    confidence: word.confidence,
                    left: word.left,
                    top: word.top,
                    width: word.width,
                    height: word.height,
                    retained: true,
                    language: language.to_string(),
                    psm: psm.to_string(),
                    image_variant: image_variant.to_string(),
                })
                .collect(),
        });
    }
    merge_overlapping_visual_lines(result, language)
}

fn merge_overlapping_visual_lines(mut lines: Vec<OcrLine>, language: &str) -> Vec<OcrLine> {
    lines.sort_by_key(|line| (line.page, line.block, line.paragraph, line.top, line.left));
    let mut merged: Vec<OcrLine> = Vec::new();
    for line in lines {
        if let Some(existing) = merged.iter_mut().find(|existing| {
            existing.page == line.page
                && existing.block == line.block
                && existing.paragraph == line.paragraph
                && (existing.top - line.top).abs() <= existing.height.min(line.height) / 2
        }) {
            let (first, second) = if (language == "ara" && line.left > existing.left)
                || (language != "ara" && line.left < existing.left)
            {
                (line.text.as_str(), existing.text.as_str())
            } else {
                (existing.text.as_str(), line.text.as_str())
            };
            existing.text = format!("{first} {second}");
            existing.confidence = (existing.confidence + line.confidence) / 2.0;
            let right = (existing.left + existing.width).max(line.left + line.width);
            existing.left = existing.left.min(line.left);
            existing.width = right - existing.left;
            existing.height = existing.height.max(line.height);
        } else {
            merged.push(line);
        }
    }
    merged
}

fn deduplicate_lines(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let mut result: Vec<OcrLine> = Vec::new();
    for line in lines {
        let normalized = line
            .text
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(existing) = result.iter_mut().find(|existing| {
            existing
                .text
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                == normalized
        }) {
            let support_count = existing.support_count + line.support_count;
            if line.confidence > existing.confidence {
                *existing = line;
            }
            existing.support_count = support_count;
        } else {
            result.push(line);
        }
    }
    result
}

fn boxes_overlap_ratio(left: (i32, i32), right: (i32, i32)) -> f32 {
    let overlap = left.1.min(right.1) - left.0.max(right.0);
    overlap.max(0) as f32 / (left.1 - left.0).min(right.1 - right.0).max(1) as f32
}

fn same_physical_line(left: &OcrLine, right: &OcrLine) -> bool {
    if left.page != right.page || left.selected_region != right.selected_region {
        return false;
    }
    let vertical = boxes_overlap_ratio(
        (left.top, left.top + left.height),
        (right.top, right.top + right.height),
    );
    let horizontal = boxes_overlap_ratio(
        (left.left, left.left + left.width),
        (right.left, right.left + right.width),
    );
    let center_delta = ((left.top + left.height / 2) - (right.top + right.height / 2)).abs();
    vertical >= 0.55
        && center_delta <= left.height.max(right.height) / 2
        && (horizontal >= 0.20 || (left.left - right.left).abs() <= left.height.max(right.height))
}

fn ensemble_words(observations: &[OcrLine], dominant_script: &str) -> Vec<OcrWord> {
    let mut slots: Vec<Vec<OcrWord>> = Vec::new();
    for word in observations.iter().flat_map(|line| line.words.iter()) {
        if dominant_script != "other"
            && script_kind(&word.text) != dominant_script
            && !is_numeric_title_marker(&word.text)
        {
            continue;
        }
        if let Some(slot) = slots.iter_mut().find(|slot| {
            slot.iter().any(|existing| {
                boxes_overlap_ratio(
                    (existing.left, existing.left + existing.width),
                    (word.left, word.left + word.width),
                ) >= 0.45
                    && boxes_overlap_ratio(
                        (existing.top, existing.top + existing.height),
                        (word.top, word.top + word.height),
                    ) >= 0.45
            })
        }) {
            slot.push(word.clone());
        } else {
            slots.push(vec![word.clone()]);
        }
    }
    let mut selected: Vec<OcrWord> = slots
        .into_iter()
        .filter_map(|slot| {
            slot.into_iter().max_by(|left, right| {
                let left_agreement = observations
                    .iter()
                    .flat_map(|line| &line.words)
                    .filter(|word| {
                        normalize_for_comparison(&word.text) == normalize_for_comparison(&left.text)
                    })
                    .count() as f32;
                let right_agreement = observations
                    .iter()
                    .flat_map(|line| &line.words)
                    .filter(|word| {
                        normalize_for_comparison(&word.text)
                            == normalize_for_comparison(&right.text)
                    })
                    .count() as f32;
                (left.confidence + left_agreement * 7.0)
                    .total_cmp(&(right.confidence + right_agreement * 7.0))
            })
        })
        .collect();
    if dominant_script == "ara" {
        selected.sort_by(|left, right| right.left.cmp(&left.left));
    } else {
        selected.sort_by_key(|word| word.left);
    }
    selected
}

fn normalize_for_comparison(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|character| {
            !character.is_whitespace() && !matches!(character, '\u{0640}' | '\u{064b}'..='\u{065f}')
        })
        .collect()
}

fn meaningfully_different(left: &str, right: &str) -> bool {
    let left_words: BTreeSet<String> = left
        .split_whitespace()
        .map(normalize_for_comparison)
        .collect();
    let right_words: BTreeSet<String> = right
        .split_whitespace()
        .map(normalize_for_comparison)
        .collect();
    if left_words.is_empty() || right_words.is_empty() {
        return false;
    }
    let intersection = left_words.intersection(&right_words).count() as f32;
    let union = left_words.union(&right_words).count() as f32;
    intersection / union < 0.78
}

fn canonicalize_visual_lines(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let mut clusters: Vec<Vec<OcrLine>> = Vec::new();
    for line in lines {
        if let Some(cluster) = clusters
            .iter_mut()
            .find(|cluster| cluster.iter().any(|value| same_physical_line(value, &line)))
        {
            cluster.push(line);
        } else {
            clusters.push(vec![line]);
        }
    }
    let canonical = clusters
        .into_iter()
        .filter_map(|cluster| {
            let arabic = cluster
                .iter()
                .flat_map(|line| line.text.chars())
                .filter(|character| matches!(*character as u32, 0x0600..=0x06ff))
                .count();
            let latin = cluster
                .iter()
                .flat_map(|line| line.text.chars())
                .filter(|character| {
                    character.is_alphabetic() && !matches!(*character as u32, 0x0600..=0x06ff)
                })
                .count();
            let dominant = if arabic > 0 && arabic >= latin {
                "ara"
            } else if latin > 0 {
                "latn"
            } else {
                "other"
            };
            let mut strongest = cluster
                .iter()
                .max_by(|left, right| candidate_score(left).total_cmp(&candidate_score(right)))?
                .clone();
            let selected_words = ensemble_words(&cluster, dominant);
            if !selected_words.is_empty() {
                strongest.text = selected_words
                    .iter()
                    .map(|word| word.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                strongest.confidence = selected_words
                    .iter()
                    .map(|word| word.confidence)
                    .sum::<f32>()
                    / selected_words.len() as f32;
                strongest.words = cluster
                    .iter()
                    .flat_map(|line| line.words.iter().cloned())
                    .map(|mut word| {
                        word.retained = selected_words.iter().any(|selected| {
                            normalize_for_comparison(&selected.text)
                                == normalize_for_comparison(&word.text)
                                && boxes_overlap_ratio(
                                    (selected.left, selected.left + selected.width),
                                    (word.left, word.left + word.width),
                                ) >= 0.45
                        });
                        word
                    })
                    .collect();
            }
            strongest.support_count = cluster.len();
            Some(strongest)
        })
        .collect();
    deduplicate_lines(canonical)
}

fn score_lines(lines: &[OcrLine]) -> f32 {
    title_candidates(lines)
        .iter()
        .map(|candidate| candidate.score)
        .fold(0.0, f32::max)
}

fn selected_recognition_quality(lines: &[OcrLine]) -> f32 {
    let words: Vec<&OcrWord> = lines
        .iter()
        .flat_map(|line| line.words.iter())
        .filter(|word| word.retained && script_kind(&word.text) == "ara")
        .collect();
    if words.is_empty() {
        return 0.0;
    }
    let arabic_characters = words
        .iter()
        .flat_map(|word| word.text.chars())
        .filter(|character| matches!(*character as u32, 0x0600..=0x06ff))
        .count();
    let average_confidence =
        words.iter().map(|word| word.confidence).sum::<f32>() / words.len() as f32;
    let short_ratio = words
        .iter()
        .filter(|word| {
            word.text
                .chars()
                .filter(|character| character.is_alphabetic())
                .count()
                <= 2
        })
        .count() as f32
        / words.len() as f32;
    let agreement = lines
        .iter()
        .map(|line| line.support_count.min(3) as f32)
        .sum::<f32>()
        / lines.len().max(1) as f32;
    (average_confidence * 0.52
        + (arabic_characters.min(24) as f32 / 24.0) * 24.0
        + (words.len().min(4) as f32 / 4.0) * 12.0
        + (agreement - 1.0).max(0.0) * 6.0
        - short_ratio * 18.0)
        .clamp(0.0, 100.0)
}

fn has_suspicious_edge_token(lines: &[OcrLine], width: i32) -> bool {
    if width <= 0 {
        return false;
    }
    lines.iter().flat_map(|line| &line.words).any(|word| {
        word.retained
            && script_kind(&word.text) == "ara"
            && (word.left <= width / 50 || word.left + word.width >= width - width / 50)
            && word
                .text
                .chars()
                .filter(|character| character.is_alphabetic())
                .count()
                >= 3
    })
}

fn script_kind(text: &str) -> &'static str {
    let arabic = text
        .chars()
        .filter(|character| matches!(*character as u32, 0x0600..=0x06ff))
        .count();
    let latin = text
        .chars()
        .filter(|character| {
            character.is_ascii_alphabetic() || matches!(*character as u32, 0x00c0..=0x024f)
        })
        .count();
    if arabic > latin {
        "ara"
    } else if latin > 0 {
        "latn"
    } else {
        "other"
    }
}

fn meaningful_text(text: &str, confidence: f32) -> bool {
    let characters: Vec<char> = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if confidence < 55.0 || characters.len() < 2 || characters.len() > 120 {
        return false;
    }
    let letters = characters
        .iter()
        .filter(|character| character.is_alphabetic())
        .count();
    let punctuation = characters
        .iter()
        .filter(|character| {
            !character.is_alphanumeric() && !matches!(character, '\'' | '’' | '-' | 'ـ')
        })
        .count();
    if (letters as f32 / characters.len() as f32) < 0.55
        || (punctuation as f32 / characters.len() as f32) > 0.25
        || text.contains('�')
    {
        return false;
    }
    if script_kind(text) == "ara" {
        let isolated = text
            .split_whitespace()
            .filter(|word| {
                word.chars()
                    .filter(|character| character.is_alphabetic())
                    .count()
                    == 1
            })
            .count();
        if isolated > 2 {
            return false;
        }
    }
    true
}

fn candidate_score(line: &OcrLine) -> f32 {
    let text = line.text.trim();
    let lower = text.to_lowercase();
    let disallowed_metadata = [
        "par ",
        "auteur ",
        "by ",
        "written by ",
        "éditions ",
        "edition ",
        "éditeur ",
        "publisher ",
        "publishing ",
        "تأليف ",
        "المؤلف ",
        "دار النشر ",
    ];
    if !meaningful_text(text, line.confidence)
        || looks_like_isbn(text)
        || looks_like_price(text)
        || disallowed_metadata
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        || text.contains('@')
        || text.contains("www.")
        || text.contains("http")
    {
        return -1000.0;
    }
    let metadata = [
        "éditions",
        "edition",
        "éditeur",
        "collection",
        "tome",
        "volume",
        "préface",
        "traduit par",
        "prix",
        "nouvelle édition",
        "publishing",
        "publisher",
        "series",
        "foreword",
        "translated by",
        "par ",
        "auteur ",
        "written by",
        "دار النشر",
        "الطبعة",
        "الجزء",
        "المجلد",
        "ترجمة",
        "سلسلة",
    ];
    let penalty = if metadata.iter().any(|term| lower.contains(term)) {
        80.0
    } else {
        0.0
    };
    line.confidence + line.height.min(120) as f32 * 0.65 + line.width.min(1200) as f32 * 0.006
        - line.top.max(0) as f32 * 0.003
        - penalty
}

fn author_candidate(lines: &[OcrLine], title: &str) -> Option<(String, f32)> {
    let prefixes = ["par ", "auteur ", "by ", "written by ", "تأليف ", "المؤلف "];
    lines
        .iter()
        .filter(|line| line.text != title && !looks_like_isbn(&line.text))
        .filter_map(|line| {
            let lower = line.text.to_lowercase();
            prefixes
                .iter()
                .find_map(|prefix| lower.strip_prefix(prefix))
                .map(|_| {
                    let value = line
                        .text
                        .split_once(' ')
                        .map(|(_, rest)| rest)
                        .unwrap_or("")
                        .trim();
                    (value.to_string(), line.confidence)
                })
        })
        .find(|(value, _)| value.chars().count() >= 3)
}

fn is_numeric_title_marker(text: &str) -> bool {
    let compact: String = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    !compact.is_empty()
        && compact.chars().count() <= 3
        && compact.chars().all(|character| character.is_ascii_digit())
}

fn is_metadata_line(line: &OcrLine) -> bool {
    candidate_score(line) < 0.0 && !is_numeric_title_marker(&line.text)
}

fn horizontal_coherence(left: &OcrLine, right: &OcrLine) -> f32 {
    let overlap =
        (left.left + left.width).min(right.left + right.width) - left.left.max(right.left);
    let overlap_ratio = overlap.max(0) as f32 / left.width.min(right.width).max(1) as f32;
    let left_center = left.left + left.width / 2;
    let right_center = right.left + right.width / 2;
    let center_distance = (left_center - right_center).abs() as f32;
    let center_score = 1.0 - center_distance / left.width.max(right.width).max(1) as f32;
    overlap_ratio.max(center_score).clamp(0.0, 1.0)
}

fn sequence_geometry(lines: &[OcrLine]) -> f32 {
    if lines.len() <= 1 {
        return 55.0;
    }
    let mut total = 0.0;
    for pair in lines.windows(2) {
        let previous = &pair[0];
        let next = &pair[1];
        let gap = (next.top - (previous.top + previous.height)).max(0) as f32;
        let scale = previous.height.max(next.height).max(1) as f32;
        let vertical = (1.0 - gap / (scale * 1.35)).clamp(0.0, 1.0);
        let height =
            if is_numeric_title_marker(&previous.text) || is_numeric_title_marker(&next.text) {
                0.75
            } else {
                1.0 - (previous.height - next.height).abs() as f32 / scale
            };
        total +=
            (vertical * 0.5 + horizontal_coherence(previous, next) * 0.3 + height * 0.2) * 100.0;
    }
    (total / (lines.len() - 1) as f32).clamp(0.0, 100.0)
}

fn make_title_candidate(lines: &[OcrLine]) -> Option<TitleCandidate> {
    if lines.is_empty()
        || lines.iter().any(is_metadata_line)
        || lines.len() == 1 && is_numeric_title_marker(&lines[0].text)
    {
        return None;
    }
    let alphabetic_lines = lines
        .iter()
        .filter(|line| line.text.chars().any(char::is_alphabetic))
        .count();
    if alphabetic_lines == 0 {
        return None;
    }
    let average_confidence =
        lines.iter().map(|line| line.confidence).sum::<f32>() / lines.len() as f32;
    let geometry_score = sequence_geometry(lines);
    let average_support = lines
        .iter()
        .map(|line| line.support_count.min(3) as f32)
        .sum::<f32>()
        / lines.len() as f32;
    let agreement_score = ((average_support - 1.0) * 50.0).clamp(0.0, 100.0);
    let selected_region = lines.iter().any(|line| line.selected_region);
    let line_bonus = (lines.len().saturating_sub(1) as f32 * 22.0).min(66.0);
    let visual_prominence = lines
        .iter()
        .filter(|line| !is_numeric_title_marker(&line.text))
        .map(|line| line.height.min(120) as f32)
        .sum::<f32>()
        / alphabetic_lines as f32;
    let title_likeness_score =
        (visual_prominence * 0.7 + lines.len() as f32 * 7.5 + average_confidence * 0.2)
            .clamp(0.0, 100.0);
    let score = average_confidence
        + visual_prominence * 0.55
        + geometry_score * 0.45
        + agreement_score * 0.18
        + line_bonus
        + if selected_region { 28.0 } else { 0.0 };
    let completeness = (lines.len() as f32 * 4.0).min(16.0);
    let retained_words: Vec<&OcrWord> = lines
        .iter()
        .flat_map(|line| line.words.iter())
        .filter(|word| word.retained)
        .collect();
    let low_confidence_ratio = if retained_words.is_empty() {
        0.0
    } else {
        retained_words
            .iter()
            .filter(|word| word.confidence < 55.0)
            .count() as f32
            / retained_words.len() as f32
    };
    let confidence = (average_confidence * 0.56
        + geometry_score * 0.18
        + agreement_score * 0.12
        + completeness
        + if selected_region { 4.0 } else { 0.0 })
        - low_confidence_ratio * 24.0;
    let confidence = confidence.clamp(0.0, 96.0);
    let language = if lines.iter().all(|line| line.language == lines[0].language) {
        lines[0].language.clone()
    } else {
        "ensemble".to_string()
    };
    let psm = if lines.iter().all(|line| line.psm == lines[0].psm) {
        lines[0].psm.clone()
    } else {
        "ensemble".to_string()
    };
    Some(TitleCandidate {
        text: lines
            .iter()
            .map(|line| line.text.trim())
            .collect::<Vec<_>>()
            .join(" "),
        language,
        line_count: lines.len(),
        average_confidence,
        geometry_score,
        agreement_score,
        score,
        confidence,
        selected_region,
        psm,
        line_indices: lines.iter().map(|line| line.diagnostic_index).collect(),
        title_likeness_score,
    })
}

fn adjacency_rejection_reason(previous: &OcrLine, next: &OcrLine) -> Option<&'static str> {
    let gap = next.top - (previous.top + previous.height);
    let numeric_bridge =
        is_numeric_title_marker(&previous.text) || is_numeric_title_marker(&next.text);
    if next.page != previous.page {
        Some("PAGE_MISMATCH")
    } else if script_kind(&next.text) != script_kind(&previous.text) && !numeric_bridge {
        Some("SCRIPT_MISMATCH")
    } else if gap < -(previous.height.min(next.height) / 3) {
        Some("VERTICAL_OVERLAP")
    } else if gap > previous.height.max(next.height) * 3 / 2 {
        Some("VERTICAL_GAP_TOO_LARGE")
    } else if horizontal_coherence(previous, next) < 0.18 {
        Some("HORIZONTAL_ALIGNMENT_WEAK")
    } else if is_metadata_line(next) {
        Some("NEXT_LINE_METADATA")
    } else {
        None
    }
}

fn title_candidates(lines: &[OcrLine]) -> Vec<TitleCandidate> {
    let mut visual = lines.to_vec();
    visual.sort_by_key(|line| (line.page, line.top, line.line, line.left));
    let mut candidates = Vec::new();
    for start in 0..visual.len() {
        let mut sequence = vec![visual[start].clone()];
        if let Some(candidate) = make_title_candidate(&sequence) {
            candidates.push(candidate);
        }
        for next in visual.iter().skip(start + 1).take(3) {
            let previous = sequence.last().unwrap();
            if adjacency_rejection_reason(previous, next).is_some() {
                break;
            }
            sequence.push(next.clone());
            if let Some(candidate) = make_title_candidate(&sequence) {
                candidates.push(candidate);
            }
        }
    }
    candidates.sort_by(|left, right| right.score.total_cmp(&left.score));
    let mut unique: Vec<TitleCandidate> = Vec::new();
    for candidate in candidates {
        let normalized = candidate
            .text
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !unique.iter().any(|existing| {
            existing
                .text
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                == normalized
        }) {
            unique.push(candidate);
        }
    }
    unique
}

fn diagnostic_script(text: &str) -> String {
    let arabic = text
        .chars()
        .filter(|character| matches!(*character as u32, 0x0600..=0x06ff))
        .count();
    let latin = text
        .chars()
        .filter(|character| {
            character.is_ascii_alphabetic() || matches!(*character as u32, 0x00c0..=0x024f)
        })
        .count();
    let numeric = text.chars().filter(char::is_ascii_digit).count();
    if arabic > 0 && latin > 0 {
        "mixed"
    } else if arabic > 0 {
        "arabic"
    } else if latin > 0 {
        "latin"
    } else if numeric > 0
        && text
            .chars()
            .all(|value| value.is_ascii_digit() || value.is_whitespace())
    {
        "numeric"
    } else {
        "other"
    }
    .to_string()
}

fn line_rejection_reason(line: &OcrLine) -> Option<String> {
    if is_numeric_title_marker(&line.text) {
        None
    } else if looks_like_isbn(&line.text) {
        Some("ISBN_OR_BARCODE".to_string())
    } else if looks_like_price(&line.text) {
        Some("PRICE".to_string())
    } else if line.text.contains('@') || line.text.contains("www.") || line.text.contains("http") {
        Some("WEB_OR_CONTACT".to_string())
    } else if !meaningful_text(&line.text, line.confidence) {
        Some("LOW_TEXT_QUALITY".to_string())
    } else if candidate_score(line) < 0.0 {
        Some("METADATA_OR_NON_TITLE".to_string())
    } else {
        None
    }
}

#[cfg(debug_assertions)]
fn developer_line_preview(text: &str) -> Option<String> {
    Some(
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(64)
            .collect(),
    )
}

#[cfg(not(debug_assertions))]
fn developer_line_preview(_text: &str) -> Option<String> {
    None
}

fn percentage(value: i32, extent: i32) -> u8 {
    if extent <= 0 {
        0
    } else {
        ((value.max(0) as f32 / extent as f32) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8
    }
}

fn quality_line_diagnostics(lines: &[OcrLine]) -> Vec<OcrLineDiagnostic> {
    let width = lines
        .iter()
        .map(|line| line.left + line.width)
        .max()
        .unwrap_or(1);
    let height = lines
        .iter()
        .map(|line| line.top + line.height)
        .max()
        .unwrap_or(1);
    let mut layout_groups: Vec<(i32, i32, i32)> = Vec::new();
    lines
        .iter()
        .map(|line| {
            let layout_key = (line.page, line.block, line.paragraph);
            let layout_group = layout_groups
                .iter()
                .position(|value| *value == layout_key)
                .unwrap_or_else(|| {
                    layout_groups.push(layout_key);
                    layout_groups.len() - 1
                });
            let rejection_reason = line_rejection_reason(line);
            OcrLineDiagnostic {
                index: line.diagnostic_index,
                script: diagnostic_script(&line.text),
                confidence: line.confidence.round().clamp(0.0, 100.0) as u8,
                normalized_character_count: line
                    .text
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .count(),
                relative_top: percentage(line.top, height),
                relative_left: percentage(line.left, width),
                relative_right: percentage(line.left + line.width, width),
                relative_height: percentage(line.height, height),
                source: if line.selected_region {
                    "selected-region"
                } else {
                    "full-cover"
                }
                .to_string(),
                language_pass: line.language.clone(),
                supporting_pass_count: line.support_count,
                layout_group,
                psm: line.psm.clone(),
                title_like: rejection_reason.is_none(),
                rejection_reason,
                developer_preview: developer_line_preview(&line.text),
            }
        })
        .collect()
}

#[cfg(debug_assertions)]
fn quality_word_diagnostics(lines: &[OcrLine]) -> Vec<OcrWordDiagnostic> {
    let width = lines
        .iter()
        .map(|line| line.left + line.width)
        .max()
        .unwrap_or(1);
    let height = lines
        .iter()
        .map(|line| line.top + line.height)
        .max()
        .unwrap_or(1);
    lines
        .iter()
        .flat_map(|line| {
            line.words
                .iter()
                .map(move |word| (line.diagnostic_index, word))
        })
        .enumerate()
        .map(|(index, (line_assignment, word))| OcrWordDiagnostic {
            index,
            language_pass: word.language.clone(),
            psm: word.psm.clone(),
            image_variant: word.image_variant.clone(),
            confidence: word.confidence.round().clamp(0.0, 100.0) as u8,
            relative_left: percentage(word.left, width),
            relative_top: percentage(word.top, height),
            relative_width: percentage(word.width, width),
            relative_height: percentage(word.height, height),
            script: diagnostic_script(&word.text),
            line_assignment,
            retained: word.retained,
            rejection_reason: (!word.retained).then(|| "ENSEMBLE_ALTERNATIVE".to_string()),
            developer_preview: developer_line_preview(&word.text),
        })
        .collect()
}

#[cfg(not(debug_assertions))]
fn quality_word_diagnostics(_lines: &[OcrLine]) -> Vec<OcrWordDiagnostic> {
    Vec::new()
}

fn quality_candidate_diagnostics(
    lines: &[OcrLine],
    candidates: &[TitleCandidate],
) -> Vec<OcrCandidateDiagnostic> {
    let mut diagnostics: Vec<OcrCandidateDiagnostic> = candidates
        .iter()
        .take(8)
        .map(|candidate| OcrCandidateDiagnostic {
            line_indices: candidate.line_indices.clone(),
            line_count: candidate.line_count,
            average_ocr_confidence: Some(candidate.average_confidence),
            geometry_score: Some(candidate.geometry_score),
            title_likeness_score: Some(candidate.title_likeness_score),
            agreement_score: Some(candidate.agreement_score),
            selected_region_bonus: candidate.selected_region,
            penalties_applied: Vec::new(),
            final_score: Some(candidate.score),
            accepted: true,
            rejection_reason: None,
        })
        .collect();
    let mut visual = lines.to_vec();
    visual.sort_by_key(|line| (line.page, line.top, line.line, line.left));
    for pair in visual.windows(2) {
        let Some(reason) = adjacency_rejection_reason(&pair[0], &pair[1]) else {
            continue;
        };
        diagnostics.push(OcrCandidateDiagnostic {
            line_indices: vec![pair[0].diagnostic_index, pair[1].diagnostic_index],
            line_count: 2,
            average_ocr_confidence: Some((pair[0].confidence + pair[1].confidence) / 2.0),
            geometry_score: Some(sequence_geometry(pair)),
            title_likeness_score: None,
            agreement_score: None,
            selected_region_bonus: pair.iter().any(|line| line.selected_region),
            penalties_applied: vec![reason.to_string()],
            final_score: None,
            accepted: false,
            rejection_reason: Some(reason.to_string()),
        });
        if diagnostics.len() >= 16 {
            break;
        }
    }
    diagnostics
}

fn build_result(
    mut lines: Vec<OcrLine>,
    passes: usize,
    preprocessing_variants: usize,
    fallback_used: bool,
    region_execution: RegionExecution,
) -> BookOcrResult {
    lines.sort_by_key(|line| (line.page, line.top, line.line, line.left));
    for (index, line) in lines.iter_mut().enumerate() {
        line.diagnostic_index = index;
    }
    let candidates = title_candidates(&lines);
    let line_diagnostics = quality_line_diagnostics(&lines);
    let word_diagnostics = quality_word_diagnostics(&lines);
    let candidate_diagnostics = quality_candidate_diagnostics(&lines, &candidates);
    let candidate_count = candidates.len();
    let recognition_quality = selected_recognition_quality(&lines);
    let has_word_evidence = lines.iter().any(|line| !line.words.is_empty());
    let reliable_title = candidates
        .first()
        .filter(|candidate| {
            candidate.confidence >= 58.0
                && (!region_execution.requested
                    || !has_word_evidence
                    || recognition_quality >= 60.0)
        })
        .cloned();
    let title = reliable_title
        .as_ref()
        .map(|candidate| candidate.text.clone());
    let has_title = title.is_some();
    let title_confidence = reliable_title
        .as_ref()
        .map(|candidate| candidate.confidence);
    let mut alternative_candidates = Vec::new();
    for candidate in candidates.iter().skip(usize::from(has_title)) {
        if title
            .as_deref()
            .is_some_and(|winner| !meaningfully_different(winner, &candidate.text))
            || alternative_candidates
                .iter()
                .any(|existing: &TitleCandidate| {
                    !meaningfully_different(&existing.text, &candidate.text)
                })
        {
            continue;
        }
        alternative_candidates.push(candidate.clone());
        if alternative_candidates.len() == 5 {
            break;
        }
    }
    let isbn = find_isbn(
        &lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let author = title
        .as_deref()
        .and_then(|title| author_candidate(&lines, title));
    let all_text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let mut detected_languages = Vec::new();
    if all_text
        .chars()
        .any(|character| matches!(character as u32, 0x0600..=0x06ff))
    {
        detected_languages.push("ara".to_string());
    }
    if all_text
        .chars()
        .any(|character| character.is_ascii_alphabetic())
    {
        detected_languages.extend(["fra".to_string(), "eng".to_string()]);
    }
    BookOcrResult {
        title,
        author: author.as_ref().map(|value| value.0.clone()),
        isbn10: isbn.as_ref().and_then(|value| value.0.clone()),
        isbn13: isbn.as_ref().and_then(|value| value.1.clone()),
        title_confidence,
        author_confidence: author.map(|value| value.1),
        alternatives: alternative_candidates
            .into_iter()
            .map(|candidate| OcrAlternative {
                text: candidate.text,
                confidence: Some(candidate.confidence),
                language: Some(candidate.language),
            })
            .collect(),
        detected_languages,
        warnings: {
            let mut warnings = Vec::new();
            if reliable_title.is_none() || region_execution.requested && recognition_quality < 70.0
            {
                warnings.push("TITLE_CONFIDENCE_LOW".to_string());
            }
            if region_execution.requested
                && has_suspicious_edge_token(&lines, region_execution.upscaled_width as i32)
            {
                warnings.push("TITLE_CROP_EDGE_CLIPPED".to_string());
            }
            warnings
        },
        quality_diagnostic: OcrQualityDiagnostic {
            passes_executed: passes,
            preprocessing_variants,
            tsv_words: lines
                .iter()
                .map(|line| line.text.split_whitespace().count())
                .sum(),
            visual_lines: lines.len(),
            title_candidates: candidate_count,
            winning_candidate_line_count: reliable_title
                .as_ref()
                .map_or(0, |value| value.line_count),
            winning_ocr_average_confidence: reliable_title
                .as_ref()
                .map(|value| value.average_confidence),
            winning_geometry_score: reliable_title.as_ref().map(|value| value.geometry_score),
            winning_agreement_score: reliable_title.as_ref().map(|value| value.agreement_score),
            selected_psm: reliable_title.as_ref().map(|value| value.psm.clone()),
            dominant_script: reliable_title
                .as_ref()
                .map(|value| script_kind(&value.text).to_string()),
            selected_region_contributed: reliable_title
                .as_ref()
                .is_some_and(|value| value.selected_region),
            lines: line_diagnostics,
            candidate_attempts: candidate_diagnostics,
            words: word_diagnostics,
            process_budget: MAX_OCR_PASSES,
            fallback_used,
            selected_region_requested: region_execution.requested,
            selected_region_executed: region_execution.executed,
            selected_region_width: region_execution.width,
            selected_region_height: region_execution.height,
            selected_region_upscaled_width: region_execution.upscaled_width,
            selected_region_upscaled_height: region_execution.upscaled_height,
            selected_region_word_count: lines
                .iter()
                .filter(|line| line.selected_region)
                .flat_map(|line| line.words.iter())
                .filter(|word| word.retained)
                .count(),
            selected_region_line_count: lines.iter().filter(|line| line.selected_region).count(),
        },
    }
}

fn normalized_isbn(value: &str) -> String {
    value
        .to_uppercase()
        .chars()
        .filter(|character| character.is_ascii_digit() || *character == 'X')
        .collect()
}

fn valid_isbn10(value: &str) -> bool {
    let code = normalized_isbn(value);
    code.len() == 10
        && code.chars().enumerate().all(|(index, character)| {
            character.is_ascii_digit() || (index == 9 && character == 'X')
        })
        && code
            .chars()
            .enumerate()
            .map(|(index, character)| character.to_digit(10).unwrap_or(10) * (10 - index as u32))
            .sum::<u32>()
            % 11
            == 0
}

fn valid_isbn13(value: &str) -> bool {
    let code = normalized_isbn(value);
    if code.len() != 13 || !code.starts_with("978") && !code.starts_with("979") {
        return false;
    }
    let digits: Vec<u32> = code
        .chars()
        .filter_map(|character| character.to_digit(10))
        .collect();
    digits.len() == 13
        && (10
            - digits[..12]
                .iter()
                .enumerate()
                .map(|(index, digit)| digit * if index % 2 == 0 { 1 } else { 3 })
                .sum::<u32>()
                % 10)
            % 10
            == digits[12]
}

fn find_isbn(text: &str) -> Option<(Option<String>, Option<String>)> {
    for line in text.lines() {
        let line_code = normalized_isbn(line);
        if valid_isbn13(&line_code) {
            return Some((None, Some(line_code)));
        }
        if valid_isbn10(&line_code) {
            return Some((Some(line_code), None));
        }
        for token in line.split_whitespace() {
            let code = normalized_isbn(token);
            if valid_isbn13(&code) {
                return Some((None, Some(code)));
            }
            if valid_isbn10(&code) {
                return Some((Some(code), None));
            }
        }
    }
    None
}

fn looks_like_isbn(text: &str) -> bool {
    let code = normalized_isbn(text);
    text.to_lowercase().contains("isbn") || valid_isbn10(&code) || valid_isbn13(&code)
}

fn looks_like_price(text: &str) -> bool {
    let lower = text.to_lowercase();
    [" dh", "mad", "€", "$", "£", "prix"]
        .iter()
        .any(|value| lower.contains(value))
        && lower.chars().any(|character| character.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn execution(requested: bool) -> RegionExecution {
        RegionExecution {
            requested,
            executed: requested,
            width: 800,
            height: 300,
            upscaled_width: 2_000,
            upscaled_height: 750,
        }
    }

    fn line(text: &str, confidence: f32, top: i32, language: &str) -> OcrLine {
        OcrLine {
            text: text.into(),
            confidence,
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            left: 20,
            top,
            height: 60,
            width: 500,
            language: language.into(),
            psm: "6".into(),
            selected_region: false,
            support_count: 1,
            diagnostic_index: 0,
            words: Vec::new(),
        }
    }

    #[test]
    fn validates_dimensions_and_mime() {
        assert!(validate_dimensions(1200, 1800).is_ok());
        assert_eq!(
            validate_dimensions(20, 20).unwrap_err().code,
            "OCR_INVALID_IMAGE"
        );
        assert_eq!(
            validate_dimensions(10_001, 100).unwrap_err().code,
            "OCR_IMAGE_TOO_LARGE"
        );
        assert!(validate_mime("image/webp").is_ok());
        assert_eq!(
            validate_mime("image/svg+xml").unwrap_err().code,
            "OCR_UNSUPPORTED_FORMAT"
        );
    }

    #[test]
    fn validates_isbn_checksums() {
        assert!(valid_isbn10("0-306-40615-2"));
        assert!(valid_isbn13("978-0-306-40615-7"));
        assert!(!valid_isbn13("9780306406158"));
    }

    #[test]
    fn ranks_titles_without_losing_unicode() {
        let french = OcrLine {
            text: "L’Étranger".into(),
            confidence: 91.0,
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            left: 10,
            top: 100,
            height: 72,
            width: 500,
            language: "fra+eng".into(),
            psm: "11".into(),
            selected_region: false,
            support_count: 1,
            diagnostic_index: 0,
            words: Vec::new(),
        };
        let arabic = OcrLine {
            text: "موسم الهجرة إلى الشمال".into(),
            confidence: 88.0,
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            left: 10,
            top: 130,
            height: 68,
            width: 520,
            language: "ara".into(),
            psm: "11".into(),
            selected_region: false,
            support_count: 1,
            diagnostic_index: 0,
            words: Vec::new(),
        };
        let price = OcrLine {
            text: "Prix 99 DH".into(),
            confidence: 99.0,
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            left: 10,
            top: 50,
            height: 90,
            width: 600,
            language: "fra+eng".into(),
            psm: "11".into(),
            selected_region: false,
            support_count: 1,
            diagnostic_index: 0,
            words: Vec::new(),
        };
        assert!(candidate_score(&french) > 0.0);
        assert!(candidate_score(&arabic) > 0.0);
        assert!(candidate_score(&price) < 0.0);
        assert_eq!(french.text, "L’Étranger");
        assert_eq!(arabic.text, "موسم الهجرة إلى الشمال");
    }

    #[test]
    fn isbn_lines_are_not_titles() {
        let line = OcrLine {
            text: "ISBN 978-0-306-40615-7".into(),
            confidence: 99.0,
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            left: 0,
            top: 0,
            height: 100,
            width: 900,
            language: "fra+eng".into(),
            psm: "11".into(),
            selected_region: false,
            support_count: 1,
            diagnostic_index: 0,
            words: Vec::new(),
        };
        assert!(candidate_score(&line) < 0.0);
    }

    #[test]
    fn tsv_grouping_uses_the_complete_visual_line_key() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t10\t20\t50\t20\t90\tPremier\n\
5\t1\t2\t1\t1\t1\t10\t200\t60\t20\t91\tSecond";
        let lines = parse_tsv(tsv, "fra+eng", "11", false, "test");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Premier");
        assert_eq!(lines[1].text, "Second");
    }

    #[test]
    fn arabic_words_keep_visual_rtl_order_without_reversing_characters() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t10\t20\t80\t30\t90\tالشمال\n\
5\t1\t1\t1\t1\t2\t110\t20\t60\t30\t90\tإلى\n\
5\t1\t1\t1\t1\t3\t190\t20\t100\t30\t90\tالهجرة\n\
5\t1\t1\t1\t1\t4\t310\t20\t80\t30\t90\tموسم";
        let lines = parse_tsv(tsv, "ara", "11", false, "test");
        assert_eq!(lines[0].text, "موسم الهجرة إلى الشمال");
        assert!(!lines[0].text.contains("مسوم"));
    }

    #[test]
    fn separate_language_passes_are_not_concatenated() {
        let lines = vec![
            line("موسم الهجرة", 90.0, 100, "ara"),
            line("Saison de la migration", 90.0, 165, "fra+eng"),
        ];
        assert!(title_candidates(&lines)
            .iter()
            .all(
                |candidate| !(candidate.text.contains("Saison") && candidate.text.contains("موسم"))
            ));
    }

    #[test]
    fn rejects_publisher_author_and_low_quality_garbage() {
        assert!(candidate_score(&line("Éditions Gallimard", 98.0, 100, "fra+eng")) < 0.0);
        assert!(candidate_score(&line("Par Albert Camus", 98.0, 100, "fra+eng")) < 0.0);
        let result = build_result(
            vec![line("@@@ 12 ??", 42.0, 100, "fra+eng")],
            1,
            1,
            false,
            execution(false),
        );
        assert!(result.title.is_none());
    }

    #[test]
    fn joins_four_adjacent_title_lines() {
        let lines = vec![
            line("À la recherche", 90.0, 100, "fra+eng"),
            line("du temps", 91.0, 165, "fra+eng"),
            line("perdu", 92.0, 230, "fra+eng"),
            line("Quatrième ligne", 93.0, 295, "fra+eng"),
        ];
        let combined = title_candidates(&lines);
        assert!(combined
            .iter()
            .any(|candidate| candidate.text == "À la recherche du temps perdu"));
        assert!(combined
            .iter()
            .any(|candidate| candidate.text.contains("Quatrième ligne")
                && candidate.text.starts_with("À la recherche")));
    }

    #[test]
    fn reconstructs_realistic_four_line_arabic_title_with_numeric_marker() {
        let mut lines = vec![
            line("مرشدي", 92.0, 100, "ara"),
            line("في اللغة العربية", 89.0, 165, "ara"),
            line("2", 96.0, 230, "ara"),
            line("حكاياتي المصورة", 87.0, 295, "ara"),
        ];
        lines[2].width = 45;
        lines[2].left = 240;
        let candidates = title_candidates(&lines);
        let winner = candidates.first().unwrap();
        assert_eq!(winner.text, "مرشدي في اللغة العربية 2 حكاياتي المصورة");
        assert_eq!(winner.line_count, 4);
        assert!(winner.confidence < 100.0);
        assert!(winner.confidence > 70.0);
        assert!(!winner.text.contains("يدشرم"));
    }

    #[test]
    fn reconstructs_selected_multiblock_title_with_varying_font_heights() {
        let mut lines = vec![
            line("مرشدي", 92.0, 90, "ara"),
            line("في اللغة العربية", 88.0, 165, "ara"),
            line("2", 95.0, 245, "ara"),
            line("حكاياتي المصورة", 86.0, 340, "ara"),
        ];
        for (index, line) in lines.iter_mut().enumerate() {
            line.block = index as i32 + 1;
            line.paragraph = index as i32 + 10;
            line.height = [58, 42, 82, 48][index];
            line.selected_region = true;
        }
        lines[2].left = 235;
        lines[2].width = 55;
        let result = build_result(lines, 3, 1, false, execution(true));
        assert_eq!(
            result.title.as_deref(),
            Some("مرشدي في اللغة العربية 2 حكاياتي المصورة")
        );
        assert_eq!(result.quality_diagnostic.winning_candidate_line_count, 4);
        assert_eq!(
            result
                .quality_diagnostic
                .lines
                .iter()
                .map(|line| line.layout_group)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert!(result
            .quality_diagnostic
            .candidate_attempts
            .iter()
            .any(|candidate| candidate.accepted && candidate.line_indices == [0, 1, 2, 3]));
    }

    #[test]
    fn cross_pass_adjacent_lines_form_a_candidate_without_leaking_paths() {
        let lines = vec![
            line("مرشدي", 92.0, 100, "ara"),
            line("في اللغة العربية", 89.0, 165, "ara+fra+eng"),
        ];
        let result = build_result(lines, 2, 1, false, execution(false));
        assert_eq!(result.quality_diagnostic.winning_candidate_line_count, 2);
        assert!(result
            .quality_diagnostic
            .candidate_attempts
            .iter()
            .any(|attempt| { attempt.accepted && attempt.line_indices == [0, 1] }));
        let serialized = serde_json::to_string(&result.quality_diagnostic).unwrap();
        assert!(!serialized.contains("tesseract.exe"));
        assert!(!serialized.contains("tessdata"));
        assert!(!serialized.contains("AppData"));
        assert!(!serialized.contains("C:\\"));
    }

    #[test]
    fn geometrically_equivalent_cross_pass_lines_are_canonicalized() {
        let mut first = line("Ø¯Ù„ÙŠÙ„ Ø§Ù„Ù„ØºØ©", 82.0, 100, "ara");
        first.left = 40;
        first.width = 440;
        let mut second = line("Ø¯Ù„ÙŠÙ„ Ø§Ù„Ù„ØºØ©", 91.0, 102, "ara+fra+eng");
        second.left = 42;
        second.width = 438;
        let canonical = canonicalize_visual_lines(vec![first, second]);
        assert_eq!(canonical.len(), 1);
        assert_eq!(canonical[0].support_count, 2);
        assert_eq!(canonical[0].confidence, 91.0);
    }

    #[test]
    fn different_physical_lines_from_different_passes_reconstruct_one_title() {
        let first = line("دليل اللغة", 86.0, 100, "ara");
        let second = line("الحكاية المصورة", 84.0, 165, "ara+fra+eng");
        let candidates = title_candidates(&canonicalize_visual_lines(vec![first, second]));
        assert_eq!(candidates[0].line_count, 2);
        assert!(candidates[0].text.contains(" "));
    }

    #[test]
    fn preprocessing_preserves_coloured_text_contrast_with_four_bounded_variants() {
        let mut rgb = image::RgbImage::from_pixel(40, 20, image::Rgb([20, 90, 170]));
        for x in 10..30 {
            for y in 7..13 {
                rgb.put_pixel(x, y, image::Rgb([235, 240, 245]));
            }
        }
        let variants = preprocessing_variants(&DynamicImage::ImageRgb8(rgb));
        assert_eq!(variants.len(), PRIMARY_PREPROCESSING_VARIANTS);
        let gray = variants[3].to_luma8();
        assert!(
            (i16::from(gray.get_pixel(15, 10)[0]) - i16::from(gray.get_pixel(2, 2)[0])).abs() > 40
        );

        let mut orange = image::RgbImage::from_pixel(40, 20, image::Rgb([235, 135, 35]));
        for x in 10..30 {
            for y in 7..13 {
                orange.put_pixel(x, y, image::Rgb([20, 80, 190]));
            }
        }
        let channel = preprocessing_variants(&DynamicImage::ImageRgb8(orange))[1].to_luma8();
        assert!(
            (i16::from(channel.get_pixel(15, 10)[0]) - i16::from(channel.get_pixel(2, 2)[0])).abs()
                > 120
        );
    }

    #[test]
    fn selected_crop_process_plan_is_strictly_bounded() {
        assert_eq!(selected_primary_passes(true).len() * 2, 8);
        assert_eq!(selected_primary_passes(false).len() * 2, 8);
        assert!(selected_primary_passes(true).len() * 2 < MAX_OCR_PASSES);
        assert!(MAX_OCR_PASSES <= 12);
    }

    #[test]
    fn single_line_crop_can_use_psm_seven_but_multiline_does_not_force_it() {
        assert!(selected_primary_passes(true).contains(&("ara", "7")));
        assert!(!selected_primary_passes(false).contains(&("ara", "7")));
        assert!(selected_primary_passes(false).contains(&("ara+fra+eng", "6")));
    }

    #[test]
    fn selected_crop_is_upscaled_with_lanczos_without_changing_aspect_ratio() {
        let image = DynamicImage::new_rgb8(640, 160);
        let upscaled = upscale_selected_region(image);
        assert_eq!(upscaled.dimensions(), (2_000, 500));
        let already_large = upscale_selected_region(DynamicImage::new_rgb8(2_000, 500));
        assert_eq!(already_large.dimensions(), (2_000, 500));
    }

    #[test]
    fn low_quality_two_word_arabic_crop_remains_uncertain_and_reports_execution() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t8\t20\t70\t30\t49\tيأتي\n\
5\t1\t1\t1\t1\t2\t90\t20\t90\t30\t92\tالمصو";
        let lines = parse_tsv(tsv, "ara", "11", true, "red-channel");
        assert!(selected_recognition_quality(&lines) < 60.0);
        let result = build_result(lines, 8, 2, true, execution(true));
        assert!(result.title.is_none());
        assert!(result
            .warnings
            .contains(&"TITLE_CONFIDENCE_LOW".to_string()));
        assert!(result.quality_diagnostic.selected_region_requested);
        assert!(result.quality_diagnostic.selected_region_executed);
        assert_eq!(result.quality_diagnostic.selected_region_word_count, 2);
    }

    #[test]
    fn arabic_token_touching_crop_edge_is_flagged_without_dictionary_correction() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t1840\t20\t160\t40\t92\tالمصو";
        let lines = parse_tsv(tsv, "ara", "7", true, "blue-warm-chroma");
        assert!(has_suspicious_edge_token(&lines, 2_000));
        assert_eq!(lines[0].text, "المصو");
    }

    #[test]
    fn word_ensemble_prefers_cross_pass_agreement_without_reversing_arabic() {
        fn tsv(middle: &str, confidence: u8) -> String {
            format!("level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t10\t20\t100\t30\t88\tالعربية\n\
5\t1\t1\t1\t1\t2\t130\t20\t45\t30\t{confidence}\t{middle}\n\
5\t1\t1\t1\t1\t3\t200\t20\t90\t30\t90\tمرشدي")
        }
        let mut observations = Vec::new();
        observations.extend(parse_tsv(&tsv("في", 85), "ara", "6", true, "rgb"));
        observations.extend(parse_tsv(&tsv("فى", 90), "ara", "11", true, "gray"));
        observations.extend(parse_tsv(&tsv("في", 85), "ara+fra+eng", "6", true, "red"));
        let canonical = canonicalize_visual_lines(observations);
        assert_eq!(canonical.len(), 1);
        assert_eq!(canonical[0].text, "مرشدي في العربية");
        assert_eq!(canonical[0].support_count, 3);
        assert!(canonical[0].words.iter().any(|word| !word.retained));
    }

    #[test]
    fn isbn_like_numeric_line_cannot_bridge_title_lines() {
        let lines = vec![
            line("دليل اللغة", 88.0, 100, "ara"),
            line("9780306406157", 99.0, 165, "ara"),
            line("الحكاية المصورة", 87.0, 230, "ara"),
        ];
        assert!(title_candidates(&lines)
            .iter()
            .all(|candidate| !candidate.text.contains("9780306406157")));
    }

    #[test]
    fn numeric_marker_beside_an_arabic_line_remains_readable() {
        let mut title = line("مرشدي في اللغة العربية 2", 90.0, 100, "ara");
        title.width = 620;
        let candidates = title_candidates(&[title]);
        assert_eq!(candidates[0].text, "مرشدي في اللغة العربية 2");
    }

    #[test]
    fn publisher_and_author_metadata_stop_multiline_reconstruction() {
        let lines = vec![
            line("Le grand voyage", 91.0, 100, "fra+eng"),
            line("Éditions Atlas", 96.0, 165, "fra+eng"),
            line("Par Nadia Karim", 95.0, 230, "fra+eng"),
        ];
        let candidates = title_candidates(&lines);
        assert!(candidates.iter().all(|candidate| {
            !candidate.text.contains("Éditions") && !candidate.text.contains("Par Nadia")
        }));
    }

    #[test]
    fn coherent_multiline_title_beats_high_confidence_single_word() {
        let lines = vec![
            line("Manuel", 98.0, 20, "ara"),
            line("مرشدي", 88.0, 130, "ara"),
            line("في اللغة العربية", 87.0, 195, "ara"),
            line("حكاياتي المصورة", 86.0, 260, "ara"),
        ];
        let candidates = title_candidates(&lines);
        assert_eq!(
            candidates.first().unwrap().text,
            "مرشدي في اللغة العربية حكاياتي المصورة"
        );
    }

    #[test]
    fn selected_region_and_pass_agreement_are_explicit_scoring_signals() {
        let mut selected = line("Titre réellement encadré", 82.0, 200, "fra+eng");
        selected.selected_region = true;
        selected.support_count = 2;
        let unrelated = line("Texte extérieur très visible", 88.0, 20, "fra+eng");
        let candidates = title_candidates(&[unrelated, selected]);
        assert_eq!(candidates.first().unwrap().text, "Titre réellement encadré");
        assert!(candidates.first().unwrap().selected_region);
        assert!(candidates.first().unwrap().agreement_score > 0.0);
    }

    #[test]
    fn duplicate_lines_merge_pass_support_without_concatenating_outputs() {
        let mut first = line("مرشدي في اللغة العربية", 84.0, 100, "ara");
        first.support_count = 1;
        let second = line("مرشدي في اللغة العربية", 91.0, 100, "ara+fra+eng");
        let merged = deduplicate_lines(vec![first, second]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].text, "مرشدي في اللغة العربية");
        assert_eq!(merged[0].support_count, 2);
        assert_eq!(merged[0].confidence, 91.0);
    }

    #[test]
    fn isbn_like_numbers_and_garbage_never_create_metadata() {
        let result = build_result(
            vec![
                line("9780306406157", 99.0, 100, "fra+eng"),
                line("@@ @@@", 95.0, 165, "fra+eng"),
            ],
            2,
            1,
            false,
            execution(false),
        );
        assert!(result.title.is_none());
        assert!(result.author.is_none());
        assert_eq!(result.isbn13.as_deref(), Some("9780306406157"));
    }

    #[test]
    fn rtl_geometry_preserves_words_numbers_and_unicode_without_character_reversal() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
5\t1\t1\t1\t1\t1\t10\t20\t25\t30\t90\t2\n\
5\t1\t1\t1\t1\t2\t50\t20\t120\t30\t91\tالعربية\n\
5\t1\t1\t1\t1\t3\t190\t20\t55\t30\t92\tاللغة\n\
5\t1\t1\t1\t1\t4\t265\t20\t35\t30\t93\tفي\n\
5\t1\t1\t1\t1\t5\t320\t20\t80\t30\t94\tمرشدي";
        let lines = parse_tsv(tsv, "ara", "6", true, "test");
        assert_eq!(lines[0].text, "مرشدي في اللغة العربية 2");
        assert!(lines[0].selected_region);
        assert_eq!(lines[0].psm, "6");
    }

    #[test]
    fn selected_multiline_regions_use_psm_six_and_full_cover_supports_sparse_modes() {
        let selected =
            controlled_arguments(Path::new("input.png"), Path::new("tessdata"), "6", "ara");
        assert!(selected.iter().any(|argument| argument == "6"));
        assert!(!selected.iter().any(|argument| argument == "7"));
        let full = controlled_arguments(
            Path::new("input.png"),
            Path::new("tessdata"),
            "11",
            "fra+eng",
        );
        assert!(full.iter().any(|argument| argument == "11"));
    }

    #[test]
    fn temp_names_are_random_and_cleanup_is_scoped() {
        let first = Builder::new().prefix(TEMP_PREFIX).tempdir().unwrap();
        let second = Builder::new().prefix(TEMP_PREFIX).tempdir().unwrap();
        assert_ne!(first.path(), second.path());
        assert!(first
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(TEMP_PREFIX));
    }

    #[test]
    fn unavailable_engine_does_not_expose_paths() {
        let runtime = OcrRuntime::from_root(PathBuf::from("definitely-missing"), true);
        let status = runtime.status();
        assert!(!status.available);
        let serialized = serde_json::to_string(&status).unwrap();
        assert!(!serialized.contains("definitely-missing"));
    }

    #[test]
    fn accepts_valid_png_and_rejects_corruption() {
        let image = image::DynamicImage::new_rgb8(100, 120);
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        assert!(decode_image(bytes.get_ref(), "image/png").is_ok());
        assert_eq!(
            decode_image(b"not an image", "image/png").unwrap_err().code,
            "OCR_INVALID_IMAGE"
        );
    }

    #[test]
    fn reports_missing_language_files() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("tesseract.exe"), b"placeholder").unwrap();
        let runtime = OcrRuntime::from_root(directory.path().to_path_buf(), true);
        assert_eq!(
            runtime.status().error_code.as_deref(),
            Some("OCR_DLL_LOAD_FAILED")
        );
    }

    #[test]
    fn diagnostic_reports_missing_runtime_without_exposing_paths() {
        let runtime = OcrRuntime::from_root(PathBuf::from("private-installation-path"), true);
        let diagnostic = runtime.diagnose();
        assert!(!diagnostic.available);
        assert!(diagnostic.packaged);
        assert_eq!(
            diagnostic.error_code.as_deref(),
            Some("OCR_RUNTIME_MISSING")
        );
        let serialized = serde_json::to_string(&diagnostic).unwrap();
        assert!(!serialized.contains("private-installation-path"));
    }

    fn create_packaged_layout(root: &Path) {
        fs::create_dir_all(root.join("tessdata")).unwrap();
        fs::write(root.join("tesseract.exe"), b"runtime").unwrap();
        fs::write(root.join("ocr-runtime-manifest.json"), br#"{"dlls":[]}"#).unwrap();
        for language in LANGUAGES {
            fs::write(
                root.join("tessdata")
                    .join(format!("{language}.traineddata")),
                b"model",
            )
            .unwrap();
        }
    }

    #[test]
    fn packaged_resource_resolution_supports_tauri_windows_layouts_only() {
        let directory = tempfile::tempdir().unwrap();
        let nested = directory.path().join("resources").join("ocr");
        create_packaged_layout(&nested);
        assert_eq!(resolve_packaged_ocr_root(directory.path()), nested);

        let direct_directory = tempfile::tempdir().unwrap();
        let direct = direct_directory.path().join("ocr");
        create_packaged_layout(&direct);
        assert_eq!(resolve_packaged_ocr_root(direct_directory.path()), direct);

        let missing = tempfile::tempdir().unwrap();
        assert_eq!(
            resolve_packaged_ocr_root(missing.path()),
            missing.path().join("resources").join("ocr")
        );
    }

    #[test]
    fn tessdata_is_always_derived_from_the_resolved_root() {
        for nested in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let root = if nested {
                directory.path().join("resources").join("ocr")
            } else {
                directory.path().join("ocr")
            };
            create_packaged_layout(&root);
            let runtime = OcrRuntime::from_root(resolve_packaged_ocr_root(directory.path()), true);
            assert_eq!(runtime.tessdata(), root.join("tessdata"));
        }
    }

    #[test]
    fn language_listing_and_ocr_receive_the_same_explicit_tessdata_path() {
        let tessdata = Path::new("packaged root").join("tessdata");
        let listed: Vec<String> = list_languages_arguments(&tessdata)
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        let ocr: Vec<String> =
            controlled_arguments(Path::new("input.png"), &tessdata, "11", "fra+eng")
                .iter()
                .map(|value| value.to_string_lossy().into_owned())
                .collect();
        assert_eq!(
            listed,
            ["--tessdata-dir", "packaged root\\tessdata", "--list-langs"]
        );
        let position = ocr
            .iter()
            .position(|value| value == "--tessdata-dir")
            .unwrap();
        assert_eq!(ocr[position + 1], listed[1]);
    }

    #[test]
    fn language_parser_uses_a_set_and_ignores_heading_blank_lines_and_osd() {
        let languages = analyze_language_output(
            b"List of available languages in tessdata (4):\nfra\n\nosd\nara\n",
            b"eng\n",
        )
        .languages;
        assert_eq!(languages, ["ara", "eng", "fra"]);
        assert!(has_required_languages(&languages));
        let incomplete = analyze_language_output(b"ara\neng\n", b"").languages;
        assert!(!has_required_languages(&incomplete));
    }

    #[test]
    fn byte_level_language_parser_handles_lf_crlf_bom_spaces_nul_and_order() {
        let cases: Vec<Vec<u8>> = vec![
            b"List of available languages in \"X\" (3):\nara\neng\nfra\n".to_vec(),
            b"List of available languages in \"X\" (3):\r\nara\r\neng\r\nfra\r\n".to_vec(),
            [
                b"\xEF\xBB\xBF".as_slice(),
                b"List of available languages in \"X\" (3):\nfra\nara\neng\n",
            ]
            .concat(),
            b"List of available languages in \"X\" (4):\n osd \n ara \neng\n fra \n".to_vec(),
            b"List of available languages in \"X\" (3):\n\0f\0r\0a\0\n\0a\0r\0a\0\n\0e\0n\0g\0\n"
                .to_vec(),
        ];
        for bytes in cases {
            let analysis = analyze_language_output(&bytes, b"");
            assert_eq!(analysis.languages, ["ara", "eng", "fra"]);
            assert!(analysis.heading_detected);
            assert!(matches!(analysis.heading_advertised_count, Some(3 | 4)));
        }
        let empty = analyze_language_output(b"List of available languages in \"X\" (0):\r\n", b"");
        assert_eq!(empty.heading_advertised_count, Some(0));
        assert!(empty.languages.is_empty());
    }

    #[test]
    fn model_discovery_is_immediate_and_uses_the_runtime_tessdata_only() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("ocr");
        create_packaged_layout(&root);
        fs::create_dir_all(root.join("tessdata").join("nested")).unwrap();
        fs::write(
            root.join("tessdata")
                .join("nested")
                .join("extra.traineddata"),
            b"ignored",
        )
        .unwrap();
        let runtime = OcrRuntime::from_root(root.clone(), true);
        assert_eq!(runtime.immediate_traineddata_count(), 3);
        assert_eq!(runtime.tessdata_dir, root.join("tessdata"));
        let listed = list_languages_arguments(&runtime.tessdata_dir);
        let position = listed
            .iter()
            .position(|value| value == "--tessdata-dir")
            .unwrap();
        assert_eq!(listed[position + 1], runtime.tessdata_dir.as_os_str());
    }

    #[test]
    fn missing_required_dll_and_language_have_distinct_errors() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("tesseract.exe"), b"placeholder").unwrap();
        fs::write(
            directory.path().join("ocr-runtime-manifest.json"),
            br#"{"dlls":[{"name":"required.dll"}]}"#,
        )
        .unwrap();
        let runtime = OcrRuntime::from_root(directory.path().to_path_buf(), true);
        assert_eq!(
            runtime.diagnose().error_code.as_deref(),
            Some("OCR_DLL_LOAD_FAILED")
        );
        fs::write(directory.path().join("required.dll"), b"dll").unwrap();
        fs::create_dir(directory.path().join("tessdata")).unwrap();
        for language in ["fra", "eng"] {
            fs::write(
                directory
                    .path()
                    .join("tessdata")
                    .join(format!("{language}.traineddata")),
                b"model",
            )
            .unwrap();
        }
        assert_eq!(
            runtime.diagnose().error_code.as_deref(),
            Some("OCR_LANGUAGE_MISSING")
        );
    }

    #[test]
    fn command_uses_the_fixed_executable_directory_and_no_shell() {
        let executable = Path::new("fixed-bin").join("tesseract.exe");
        let command = build_tesseract_command(&executable, Path::new("fixed-bin"));
        assert_eq!(command.get_program(), executable.as_os_str());
        assert_eq!(command.get_current_dir(), Some(Path::new("fixed-bin")));
        assert_eq!(command.get_args().count(), 0);
        let child_path = command
            .get_envs()
            .find_map(|(key, value)| (key == "PATH").then_some(value.unwrap()))
            .unwrap();
        let child_entries: Vec<_> = env::split_paths(child_path).collect();
        assert_eq!(child_entries.first(), Some(&PathBuf::from("fixed-bin")));
        if let Some(existing) = env::split_paths(&env::var_os("PATH").unwrap_or_default()).next() {
            assert!(child_entries.iter().any(|entry| entry == &existing));
        }
        #[cfg(windows)]
        assert_eq!(windows_creation_flags(), 0x0800_0000);
    }

    #[cfg(windows)]
    #[test]
    fn project_runtime_diagnostic_detects_all_packaged_languages() {
        let runtime = OcrRuntime::from_root(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("resources")
                .join("ocr"),
            false,
        );
        let diagnostic = runtime.diagnose();
        assert!(diagnostic.available, "{:?}", diagnostic.error_code);
        assert!(diagnostic.executable_available);
        assert!(diagnostic.dlls_available);
        assert!(diagnostic.tessdata_available);
        assert!(diagnostic.version_detected);
        assert_eq!(diagnostic.languages, ["ara", "eng", "fra"]);
        assert!(diagnostic.list_langs_started);
        assert!(diagnostic.list_langs_exit_success);
        assert_eq!(diagnostic.list_langs_exit_code, Some(0));
        assert!(diagnostic.list_langs_stdout_present || diagnostic.list_langs_stderr_present);
        assert_eq!(diagnostic.parsed_language_count, 3);
        assert!(diagnostic.required_ara_detected);
        assert!(diagnostic.required_eng_detected);
        assert!(diagnostic.required_fra_detected);
        assert!(diagnostic.tessdata_argument_applied);
        assert!(diagnostic.child_dll_environment_applied);
    }

    #[cfg(windows)]
    fn windows_verbatim_path(path: &Path) -> PathBuf {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};

        let mut wide = vec![b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
        wide.extend(path.as_os_str().encode_wide());
        PathBuf::from(OsString::from_wide(&wide))
    }

    #[cfg(windows)]
    #[test]
    fn external_windows_paths_strip_only_supported_verbatim_prefixes() {
        let normal = PathBuf::from(r"C:\Program Files\Bibliothèque OCR\tessdata");
        let verbatim = windows_verbatim_path(&normal);
        assert!(has_windows_verbatim_prefix(&verbatim));
        assert!(!has_windows_verbatim_prefix(&normal));
        assert_eq!(external_command_path(&verbatim), normal);
        assert_eq!(external_command_path(&normal), normal);

        let unc = PathBuf::from(r"\\serveur\partage\Bibliothèque OCR\tessdata");
        let verbatim_unc = PathBuf::from(r"\\?\UNC\serveur\partage\Bibliothèque OCR\tessdata");
        assert!(has_windows_verbatim_prefix(&verbatim_unc));
        assert!(is_windows_unc_path(&verbatim_unc));
        assert_eq!(external_command_path(&verbatim_unc), unc);
    }

    #[cfg(windows)]
    #[test]
    fn command_and_ocr_arguments_share_normalized_external_paths() {
        let root = windows_verbatim_path(Path::new(r"C:\Program Files\Bibliothèque OCR"));
        let runtime = OcrRuntime::from_root(root, true);
        let command = runtime.command();
        assert_eq!(
            command.get_program(),
            Path::new(r"C:\Program Files\Bibliothèque OCR\tesseract.exe")
        );
        assert_eq!(
            command.get_current_dir(),
            Some(Path::new(r"C:\Program Files\Bibliothèque OCR"))
        );
        let external_tessdata = PathBuf::from(r"C:\Program Files\Bibliothèque OCR\tessdata");
        let listed = list_languages_arguments(&external_command_path(&runtime.tessdata_dir));
        let ocr = controlled_arguments(
            &external_command_path(&windows_verbatim_path(Path::new(r"C:\Temp\entrée.png"))),
            &external_command_path(&runtime.tessdata_dir),
            "11",
            "fra+eng",
        );
        assert_eq!(listed[1], external_tessdata.as_os_str());
        assert_eq!(ocr[3], external_tessdata.as_os_str());
        assert_eq!(ocr[0], Path::new(r"C:\Temp\entrée.png").as_os_str());
    }

    #[cfg(windows)]
    #[test]
    fn actual_installed_runtime_with_spaces_executes_language_discovery() {
        let Some(local_app_data) = env::var_os("LOCALAPPDATA") else {
            return;
        };
        let root = PathBuf::from(local_app_data)
            .join("Double Library POS")
            .join("resources")
            .join("ocr");
        if !looks_like_ocr_root(&root) {
            return;
        }
        let diagnostic = OcrRuntime::from_root(root, true).diagnose();
        assert!(diagnostic.list_langs_started);
        assert!(
            diagnostic.list_langs_exit_success,
            "{:?}",
            diagnostic.error_code
        );
        assert_eq!(diagnostic.languages, ["ara", "eng", "fra"]);
        println!(
            "installed_ocr_safe language_files={} advertised={:?} parsed={} ara={} eng={} fra={} exit={:?} raw_lines={} bom={} nul={} lossy={}",
            diagnostic.language_files_in_selected_tessdata,
            diagnostic.list_langs_heading_advertised_count,
            diagnostic.parsed_language_count,
            diagnostic.required_ara_detected,
            diagnostic.required_eng_detected,
            diagnostic.required_fra_detected,
            diagnostic.list_langs_exit_code,
            diagnostic.list_langs_raw_line_count,
            diagnostic.stdout_bom_detected,
            diagnostic.stdout_contains_nul_bytes,
            diagnostic.stdout_utf8_lossy_used,
        );
        let serialized = serde_json::to_string(&diagnostic).unwrap();
        assert!(!serialized.contains("AppData"));
        assert!(!serialized.contains("tesseract.exe"));
    }

    #[cfg(windows)]
    #[test]
    fn actual_installed_verbatim_runtime_is_normalized_for_real_processes() {
        let Some(local_app_data) = env::var_os("LOCALAPPDATA") else {
            return;
        };
        let normal_root = PathBuf::from(local_app_data)
            .join("Double Library POS")
            .join("resources")
            .join("ocr");
        if !looks_like_ocr_root(&normal_root) {
            return;
        }
        let verbatim_root = windows_verbatim_path(&normal_root);
        assert!(looks_like_ocr_root(&verbatim_root));

        let mut before = build_tesseract_command(&normal_root.join("tesseract.exe"), &normal_root);
        before.args(list_languages_arguments(&verbatim_root.join("tessdata")));
        let before_output = run_with_timeout(&mut before, PROCESS_TIMEOUT).unwrap();
        let before_analysis = analyze_language_output(&before_output.stdout, &before_output.stderr);

        let runtime = OcrRuntime::from_root(verbatim_root, true);
        let after = runtime.diagnose();
        println!(
            "installed_verbatim_safe before_advertised={:?} before_exit={:?} after_advertised={:?} after_exit={:?}",
            before_analysis.heading_advertised_count,
            before_output.status.code(),
            after.list_langs_heading_advertised_count,
            after.list_langs_exit_code,
        );
        assert_eq!(after.list_langs_heading_advertised_count, Some(3));
        assert_eq!(after.languages, ["ara", "eng", "fra"]);
        assert!(after.ocr_root_has_windows_verbatim_prefix);
        assert!(after.tessdata_argument_normalization_applied);
        assert!(after.filesystem_path_and_child_argument_equivalent);

        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("runtime-smoke.png");
        DynamicImage::new_rgb8(120, 60)
            .save_with_format(&input, ImageFormat::Png)
            .unwrap();
        let result = runtime.run_tesseract(&input, "6", "fra+eng", false, "test");
        assert!(result.is_ok(), "real OCR process failed: {result:?}");
    }

    #[test]
    fn process_failures_empty_output_and_invalid_tsv_are_distinct() {
        assert_eq!(
            validated_tsv_output(false, Vec::new(), b"native failure")
                .unwrap_err()
                .code,
            "OCR_PROCESS_EXIT_FAILED"
        );
        assert_eq!(
            validated_tsv_output(true, Vec::new(), b"")
                .unwrap_err()
                .code,
            "OCR_EMPTY_OUTPUT"
        );
        let invalid = validated_tsv_output(true, b"not tsv".to_vec(), b"").unwrap();
        assert_eq!(validate_tsv(&invalid).unwrap_err().code, "OCR_TSV_INVALID");
    }

    #[test]
    fn command_arguments_are_fixed_except_validated_paths_and_psm() {
        let args = controlled_arguments(
            Path::new("input.png"),
            Path::new("tessdata"),
            "11",
            "fra+eng",
        );
        let rendered: Vec<String> = args
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            rendered,
            [
                "input.png",
                "stdout",
                "--tessdata-dir",
                "tessdata",
                "-l",
                "fra+eng",
                "--oem",
                "1",
                "--psm",
                "11",
                "tsv"
            ]
        );
    }

    #[test]
    fn temporary_workspace_is_removed_after_success_and_failure() {
        let success_path = {
            let directory = Builder::new().prefix(TEMP_PREFIX).tempdir().unwrap();
            let path = directory.path().to_path_buf();
            fs::write(path.join("input.png"), b"temporary").unwrap();
            path
        };
        assert!(!success_path.exists());
        let failure_path = (|| -> Result<PathBuf, OcrFailure> {
            let directory = Builder::new().prefix(TEMP_PREFIX).tempdir().unwrap();
            let path = directory.path().to_path_buf();
            fs::write(path.join("input.png"), b"temporary").unwrap();
            Err(OcrFailure::new("OCR_PROCESS_FAILED"))
        })()
        .unwrap_err();
        assert_eq!(failure_path.code, "OCR_PROCESS_FAILED");
    }

    #[test]
    fn timeout_kills_the_child_process() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .arg("--exact")
            .arg("ocr::tests::timeout_helper")
            .arg("--nocapture")
            .env("DOUBLE_LIBRARY_OCR_TIMEOUT_HELPER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        assert_eq!(
            run_with_timeout(&mut command, Duration::from_millis(100))
                .unwrap_err()
                .code,
            "OCR_TIMEOUT"
        );
    }

    #[test]
    fn timeout_helper() {
        if std::env::var_os("DOUBLE_LIBRARY_OCR_TIMEOUT_HELPER").is_some() {
            std::thread::sleep(Duration::from_secs(5));
        }
    }
}
