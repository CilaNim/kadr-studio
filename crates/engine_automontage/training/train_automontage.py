#!/usr/bin/env python3
"""Train a compact Kadr Studio Auto-Montage segment scorer and export INT8 ONNX (opset 17).

Target model size: ~0.5–8 MB (well below the 5–15 MB mobile budget).
No weights are committed to git; upload the resulting .onnx file to GitHub Releases
as `automontage_scorer_int8.onnx` matching `engine_ml::default_model_registry()`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from typing import Tuple

import numpy as np
import torch
import torch.nn as nn
from torch.utils.data import DataLoader, Dataset

FEATURE_VECTOR_LEN = 12
STYLE_ONE_HOT_LEN = 5
MODEL_INPUT_DIM = FEATURE_VECTOR_LEN + STYLE_ONE_HOT_LEN


class AutoMontageDataset(Dataset):
    """Loads JSONL training records matching training/dataset_schema.json."""

    def __init__(self, jsonl_path: Path) -> None:
        xs = []
        ys = []
        with jsonl_path.open("r", encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                rec = json.loads(line)
                feats = rec["features"]
                if len(feats) != FEATURE_VECTOR_LEN:
                    raise ValueError(f"Expected {FEATURE_VECTOR_LEN} features, got {len(feats)}")
                style_idx = int(rec["style_index"])
                if not (0 <= style_idx < STYLE_ONE_HOT_LEN):
                    raise ValueError(f"style_index out of range: {style_idx}")
                one_hot = [0.0] * STYLE_ONE_HOT_LEN
                one_hot[style_idx] = 1.0
                xs.append(feats + one_hot)
                ys.append([float(rec["target_score"])])
        if not xs:
            raise ValueError(f"Empty dataset: {jsonl_path}")
        self.x = torch.tensor(xs, dtype=torch.float32)
        self.y = torch.tensor(ys, dtype=torch.float32).clamp(0.0, 1.0)

    def __len__(self) -> int:
        return self.x.shape[0]

    def __getitem__(self, idx: int) -> Tuple[torch.Tensor, torch.Tensor]:
        return self.x[idx], self.y[idx]


class AutoMontageScorerNet(nn.Module):
    """Compact residual 1D-Conv + MLP scorer for mobile CPU/NNAPI/CoreML inference."""

    def __init__(self, input_dim: int = MODEL_INPUT_DIM, hidden: int = 128) -> None:
        super().__init__()
        self.conv = nn.Sequential(
            nn.Conv1d(1, 16, kernel_size=3, padding=1),
            nn.GELU(),
            nn.Conv1d(16, 16, kernel_size=3, padding=1),
            nn.GELU(),
        )
        flat_dim = input_dim * 16 + input_dim
        self.head = nn.Sequential(
            nn.Linear(flat_dim, hidden),
            nn.LayerNorm(hidden),
            nn.GELU(),
            nn.Dropout(0.1),
            nn.Linear(hidden, hidden // 2),
            nn.GELU(),
            nn.Linear(hidden // 2, 1),
            nn.Sigmoid(),
        )

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        # x: [B, 17]
        c = self.conv(x.unsqueeze(1)).flatten(1)
        merged = torch.cat([c, x], dim=1)
        return self.head(merged)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def make_synthetic_dataset(num_samples: int = 4096, seed: int = 42) -> Tuple[torch.Tensor, torch.Tensor]:
    rng = np.random.default_rng(seed)
    feats = rng.uniform(0.0, 1.0, size=(num_samples, FEATURE_VECTOR_LEN)).astype(np.float32)
    style_idx = rng.integers(0, STYLE_ONE_HOT_LEN, size=num_samples)
    one_hot = np.zeros((num_samples, STYLE_ONE_HOT_LEN), dtype=np.float32)
    one_hot[np.arange(num_samples), style_idx] = 1.0

    # Simple style-conditioned synthetic teacher matching HeuristicScorer logic.
    sharp = feats[:, 0]
    motion = feats[:, 1]
    exposure = feats[:, 3]
    shake_pen = feats[:, 4]
    subject = feats[:, 5]
    speech = feats[:, 6]
    defect = np.maximum(feats[:, 9], feats[:, 10])

    scores = (
        0.28 * sharp
        + 0.22 * (1.0 - np.abs(motion - 0.4))
        + 0.20 * exposure
        + 0.20 * subject
        + 0.10 * speech
    ) * (1.0 - 0.65 * shake_pen)
    scores = np.where(defect > 0.5, 0.0, scores)
    scores = np.clip(scores, 0.0, 1.0).astype(np.float32)[:, None]

    x = torch.from_numpy(np.concatenate([feats, one_hot], axis=1))
    y = torch.from_numpy(scores)
    return x, y


def export_and_quantize(model: nn.Module, out_path: Path) -> None:
    model.eval()
    fp32_path = out_path.with_suffix(".fp32.onnx")
    dummy = torch.zeros(1, MODEL_INPUT_DIM, dtype=torch.float32)
    torch.onnx.export(
        model,
        dummy,
        str(fp32_path),
        opset_version=17,
        input_names=["segment_features"],
        output_names=["scores"],
        dynamic_axes={
            "segment_features": {0: "batch"},
            "scores": {0: "batch"},
        },
    )

    from onnxruntime.quantization import QuantType, quantize_dynamic

    quantize_dynamic(
        model_input=str(fp32_path),
        model_output=str(out_path),
        weight_type=QuantType.QInt8,
    )
    fp32_path.unlink(missing_ok=True)


def main() -> None:
    parser = argparse.ArgumentParser(description="Train and export automontage_scorer_int8.onnx")
    parser.add_argument("--data", type=Path, default=None, help="Path to JSONL training dataset")
    parser.add_argument("--out", type=Path, default=Path("automontage_scorer_int8.onnx"))
    parser.add_argument("--epochs", type=int, default=12)
    parser.add_argument("--batch-size", type=int, default=64)
    parser.add_argument("--lr", type=float, default=1e-3)
    args = parser.parse_args()

    if args.data is not None:
        ds = AutoMontageDataset(args.data)
        loader = DataLoader(ds, batch_size=args.batch_size, shuffle=True)
    else:
        x, y = make_synthetic_dataset()
        loader = DataLoader(torch.utils.data.TensorDataset(x, y), batch_size=args.batch_size, shuffle=True)

    model = AutoMontageScorerNet()
    opt = torch.optim.AdamW(model.parameters(), lr=args.lr)
    loss_fn = nn.MSELoss()

    for epoch in range(1, args.epochs + 1):
        model.train()
        total_loss = 0.0
        for bx, by in loader:
            opt.zero_grad()
            pred = model(bx)
            loss = loss_fn(pred, by)
            loss.backward()
            opt.step()
            total_loss += float(loss.item()) * bx.shape[0]
        mean_loss = total_loss / max(len(loader.dataset), 1)
        print(f"epoch {epoch:02d}/{args.epochs} mse={mean_loss:.6f}")

    args.out.parent.mkdir(parents=True, exist_ok=True)
    export_and_quantize(model, args.out)
    size_mb = args.out.stat().st_size / (1024 * 1024)
    print(f"exported: {args.out} ({size_mb:.2f} MB) sha256={sha256_file(args.out)}")


if __name__ == "__main__":
    main()
