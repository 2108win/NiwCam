# Models used by the picture effects

All in `app/Assets/Models`, with their licences next to them (the installer carries the whole folder).

| Model | File | Used for | Licence | Source | In git |
|---|---|---|---|---|---|
| PP-MattingV2 (human) | `ppmattingv2_human.onnx` (36 MB) | "Nền", "Tách nền chất lượng cao": a soft matte | Apache-2.0, `ppmattingv2-LICENSE.txt` | PaddlePaddle/PaddleSeg `Matting`; ONNX export: huggingface.co/t04glovern/ppmattingv2-human-onnx | no: `scripts/fetch-models.ps1` |
| PP-HumanSeg 2023mar | `pphumanseg.onnx` (6 MB) | "Nền" with that switch off, and the C++ engine | Apache-2.0, `pphumanseg-LICENSE.txt` | OpenCV Zoo | yes |
| YuNet 2026may | `face_detection_yunet_2026may.onnx` (230 KB) | "Mặt nạ"; in high quality also "Tự căn khung" and "Làm mịn da" | MIT, `yunet-LICENSE.txt` | opencv/opencv_zoo `models/face_detection_yunet` | no: `scripts/fetch-models.ps1` |

`package-release.ps1 -Rust` runs `fetch-models.ps1` (SHA-256 checked). Without the files: the matte falls back to PP-HumanSeg with
the guided filter, framing and skin smoothing to Windows' own face tracker, and face masks do not run (a hiding mask then hides the whole picture).

The PP-MattingV2 ONNX is a third party's export. Its weights were compared with the official Paddle file on 2026-12-22: every tensor byte-identical.

**Looked at and not used** (numbers in rust/DECISIONS.md, ADR-013): RobustVideoMatting (GPL-3.0: would bind the whole app),
MODNet (used until 0.1.16: flickers and keeps the chair), MediaPipe selfie multiclass (rougher edge), Google Face Mesh (the ONNX conversion gave wrong points).

The masks and backgrounds (`app/Assets/Masks`, `app/Assets/Backgrounds`) are our own drawings: `tools/make_effect_art.py`.
