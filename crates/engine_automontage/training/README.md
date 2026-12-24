# Auto-Montage Scorer Training

This directory contains the offline training and quantization pipeline for
`automontage_scorer_int8.onnx` (registered as `"automontage-scorer-int8"` in
`engine_ml::default_model_registry()`).

## Architecture

- Input tensor: `segment_features` of shape `[batch, 17]` (`float32`):
  - `0..12`: `CandidateSegment::to_feature_vector()` (sharpness, motion, avg_luma,
    exposure_quality, shake_penalty, subject_score, speech_ratio, duration_norm,
    luma_center_dist, exposure_defect, blur_or_shake, is_silent)
  - `12..17`: one-hot `AutoMontageStyle` (`dynamic_reels`, `vlog_talking`,
    `cinematic_travel`, `beat_sync`, `custom`)
- Backbone: compact 1D-Conv + residual MLP head outputting `scores` of shape `[batch, 1]`
  in `[0.0, 1.0]`.
- Export: ONNX opset 17 followed by dynamic INT8 quantization (well under 5–15 MB target).

## Usage

```bash
python -m pip install torch onnx onnxruntime numpy
python training/train_automontage.py --data /path/to/samples.jsonl --out automontage_scorer_int8.onnx --epochs 20
```

Omitting `--data` runs a smoke test on synthetic samples matching `dataset_schema.json`.
Do **not** commit `.onnx` weights into git — upload the quantized artifact to GitHub Releases
and optionally populate its SHA-256 checksum inside `engine_ml/src/model_manager.rs`.
