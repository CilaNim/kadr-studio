use std::path::{Path, PathBuf};

use engine_ml::ModelManager;
use serde::{Deserialize, Serialize};

use crate::config::{AutoMontageConfig, AutoMontageStyle};
use crate::features::{CandidateSegment, FEATURE_VECTOR_LEN};

/// Model registry ID matching `engine_ml::default_model_registry()`.
pub const AUTOMONTAGE_MODEL_ID: &str = "automontage-scorer-int8";

/// One-hot style vector length appended to segment features for ONNX scoring.
pub const STYLE_ONE_HOT_LEN: usize = 5;

/// Total input dimension expected by `automontage_scorer_int8.onnx` (`12 + 5 = 17`).
pub const MODEL_INPUT_DIM: usize = FEATURE_VECTOR_LEN + STYLE_ONE_HOT_LEN;

/// Candidate segment annotated with its final normalized quality score in `[0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoredSegment {
    pub candidate: CandidateSegment,
    pub score: f32,
}

/// Output of scoring all candidate segments, recording whether ONNX weights were used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoringOutput {
    pub segments: Vec<ScoredSegment>,
    pub used_onnx: bool,
}

/// Encodes `[segment_features(12), style_one_hot(5)]` for ML inference.
pub fn encode_model_input(candidate: &CandidateSegment, style: AutoMontageStyle) -> [f32; MODEL_INPUT_DIM] {
    let mut out = [0.0_f32; MODEL_INPUT_DIM];
    let feats = candidate.to_feature_vector();
    out[..FEATURE_VECTOR_LEN].copy_from_slice(&feats);
    out[FEATURE_VECTOR_LEN + style.as_index()] = 1.0;
    out
}

/// Trait implemented by segment scoring backends.
pub trait SegmentScorer {
    /// Scores a single candidate segment in `[0.0, 1.0]`.
    fn score_segment(&self, candidate: &CandidateSegment, config: &AutoMontageConfig) -> f32;

    /// Scores a batch of candidate segments and reports whether ONNX inference executed.
    fn score_all(&self, candidates: &[CandidateSegment], config: &AutoMontageConfig) -> ScoringOutput {
        let segments = candidates
            .iter()
            .cloned()
            .map(|candidate| {
                let raw = self.score_segment(&candidate, config);
                let score = if raw.is_finite() {
                    raw.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ScoredSegment { candidate, score }
            })
            .collect();
        ScoringOutput {
            segments,
            used_onnx: false,
        }
    }
}

/// Style-aware deterministic heuristic scorer used offline and as fallback when ONNX weights are absent.
#[derive(Debug, Default, Clone, Copy)]
pub struct HeuristicScorer;

impl HeuristicScorer {
    /// Creates a new heuristic scorer.
    pub const fn new() -> Self {
        Self
    }
}

impl SegmentScorer for HeuristicScorer {
    fn score_segment(&self, candidate: &CandidateSegment, config: &AutoMontageConfig) -> f32 {
        if candidate.is_rejected
            || candidate.is_black
            || candidate.is_overexposed
            || candidate.is_blurry
            || candidate.is_shaky
            || (config.trim_silence && candidate.is_silent)
        {
            return 0.0;
        }

        let sharp = candidate.sharpness.clamp(0.0, 1.0);
        let motion = candidate.motion.clamp(0.0, 1.0);
        let exposure = candidate.exposure_quality.clamp(0.0, 1.0);
        let subject = candidate.subject_score.clamp(0.0, 1.0);
        let speech = candidate.speech_ratio.clamp(0.0, 1.0);
        let shake_pen = candidate.shake_penalty.clamp(0.0, 1.0);

        // Ideal motion curves differ across styles: calm shots shine for travel, punchy motion for reels/beat-sync.
        let motion_sweet = match config.style {
            AutoMontageStyle::DynamicReels => 1.0 - ((motion - 0.48).abs() * 1.6).clamp(0.0, 1.0),
            AutoMontageStyle::VlogTalking => 1.0 - ((motion - 0.22).abs() * 1.8).clamp(0.0, 1.0),
            AutoMontageStyle::CinematicTravel => 1.0 - ((motion - 0.28).abs() * 1.5).clamp(0.0, 1.0),
            AutoMontageStyle::BeatSync => motion.clamp(0.0, 1.0),
            AutoMontageStyle::Custom => {
                let target_motion = 0.2 + 0.55 * config.cut_pace.clamp(0.0, 1.0);
                1.0 - ((motion - target_motion).abs() * 1.6).clamp(0.0, 1.0)
            }
        };

        let raw = match config.style {
            AutoMontageStyle::DynamicReels => {
                0.28 * sharp + 0.26 * motion_sweet + 0.20 * exposure + 0.20 * subject + 0.06 * speech
            }
            AutoMontageStyle::VlogTalking => {
                0.20 * sharp + 0.12 * motion_sweet + 0.18 * exposure + 0.22 * subject + 0.28 * speech
            }
            AutoMontageStyle::CinematicTravel => {
                0.34 * sharp + 0.18 * motion_sweet + 0.28 * exposure + 0.18 * subject + 0.02 * speech
            }
            AutoMontageStyle::BeatSync => {
                0.24 * sharp + 0.36 * motion_sweet + 0.22 * exposure + 0.18 * subject
            }
            AutoMontageStyle::Custom => {
                let speech_w = if config.trim_silence { 0.18 } else { 0.06 };
                let motion_w = 0.15 + 0.15 * config.cut_pace.clamp(0.0, 1.0);
                let rem = (1.0 - speech_w - motion_w).max(0.1);
                rem * 0.42 * sharp
                    + motion_w * motion_sweet
                    + rem * 0.33 * exposure
                    + rem * 0.25 * subject
                    + speech_w * speech
            }
        };

        let penalized = raw * (1.0 - 0.65 * shake_pen);
        let dur_bonus = if candidate.duration_us() >= config.min_clip_duration_us {
            0.04
        } else {
            -0.08
        };

        (penalized + dur_bonus).clamp(0.0, 1.0)
    }
}

/// Optional ONNX Runtime scorer with automatic fallback to [`HeuristicScorer`].
#[derive(Debug, Default, Clone)]
pub struct OnnxScorer {
    model_path: Option<PathBuf>,
    fallback: HeuristicScorer,
}

impl OnnxScorer {
    /// Creates an ONNX scorer without loaded weights (always falls back to [`HeuristicScorer`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// Probes `manager` for `"automontage-scorer-int8"` weights on disk.
    pub fn from_model_manager(manager: &ModelManager) -> Self {
        let model_path = manager.installed_model_path(AUTOMONTAGE_MODEL_ID).ok();
        Self {
            model_path,
            fallback: HeuristicScorer::new(),
        }
    }

    /// Configures an explicit path to an ONNX weights file.
    pub fn from_model_path(path: impl Into<PathBuf>) -> Self {
        let p = path.into();
        let model_path = if p.is_file() { Some(p) } else { None };
        Self {
            model_path,
            fallback: HeuristicScorer::new(),
        }
    }

    /// Returns `true` if a model weight file exists on disk.
    pub fn has_weights(&self) -> bool {
        self.model_path.as_ref().is_some_and(|p| p.is_file())
    }

    /// Returns the configured model path, if any.
    pub fn model_path(&self) -> Option<&Path> {
        self.model_path.as_deref()
    }

    /// Runs ONNX inference when compiled with `ort-native` and weights exist; otherwise falls
    /// back cleanly to [`HeuristicScorer`].
    pub fn score_batch(
        &self,
        candidates: &[CandidateSegment],
        config: &AutoMontageConfig,
    ) -> ScoringOutput {
        if candidates.is_empty() {
            return ScoringOutput {
                segments: Vec::new(),
                used_onnx: false,
            };
        }

        if let Some(path) = self.model_path.as_deref().filter(|p| p.is_file()) {
            match run_onnx_inference(path, candidates, config) {
                Ok(scores) if scores.len() == candidates.len() => {
                    let segments = candidates
                        .iter()
                        .cloned()
                        .zip(scores)
                        .map(|(candidate, raw_score)| {
                            let score = if candidate.is_rejected
                                || (config.trim_silence && candidate.is_silent)
                                || !raw_score.is_finite()
                            {
                                0.0
                            } else {
                                raw_score.clamp(0.0, 1.0)
                            };
                            ScoredSegment { candidate, score }
                        })
                        .collect();
                    return ScoringOutput {
                        segments,
                        used_onnx: true,
                    };
                }
                Ok(_) => {
                    tracing::warn!(
                        model_id = AUTOMONTAGE_MODEL_ID,
                        "ONNX scorer output length mismatch; falling back to heuristic scorer"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        model_id = AUTOMONTAGE_MODEL_ID,
                        error = %err,
                        "ONNX scorer unavailable; falling back to heuristic scorer"
                    );
                }
            }
        }

        self.fallback.score_all(candidates, config)
    }
}

impl SegmentScorer for OnnxScorer {
    fn score_segment(&self, candidate: &CandidateSegment, config: &AutoMontageConfig) -> f32 {
        self.fallback.score_segment(candidate, config)
    }

    fn score_all(&self, candidates: &[CandidateSegment], config: &AutoMontageConfig) -> ScoringOutput {
        self.score_batch(candidates, config)
    }
}

#[cfg(feature = "ort-native")]
fn run_onnx_inference(
    model_path: &Path,
    candidates: &[CandidateSegment],
    config: &AutoMontageConfig,
) -> Result<Vec<f32>, String> {
    use ort::{session::Session, value::Tensor};

    let mut session = Session::builder()
        .map_err(|e| format!("failed to create ORT session builder: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("failed to load ONNX scorer model: {e}"))?;

    let batch = candidates.len();
    let mut flat = Vec::with_capacity(batch * MODEL_INPUT_DIM);
    for cand in candidates {
        flat.extend_from_slice(&encode_model_input(cand, config.style));
    }

    let input_tensor = Tensor::from_array(([batch, MODEL_INPUT_DIM], flat.into_boxed_slice()))
        .map_err(|e| format!("failed to build ORT input tensor: {e}"))?;

    let outputs = session
        .run(ort::inputs![input_tensor].map_err(|e| format!("failed to bind ORT input: {e}"))?)
        .map_err(|e| format!("ORT inference failed: {e}"))?;

    #[allow(clippy::len_zero)]
    if outputs.len() == 0 {
        return Err("ONNX scorer returned zero outputs".to_string());
    }

    let (_shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("failed to extract ORT score tensor: {e}"))?;

    Ok(data.iter().copied().take(batch).collect())
}

#[cfg(not(feature = "ort-native"))]
fn run_onnx_inference(
    _model_path: &Path,
    _candidates: &[CandidateSegment],
    _config: &AutoMontageConfig,
) -> Result<Vec<f32>, String> {
    Err("compiled without ort-native feature".to_string())
}
