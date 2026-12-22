# Downloads the two models of "Tách nền chất lượng cao" and of the face effects into
# app\Assets\Models and checks their SHA-256 (docs/third-party-models.md says what they are).
#
#   powershell -ExecutionPolicy Bypass -File scripts\fetch-models.ps1 [-Force]
#
# They are NOT in git (36 MB of binary would stay in the history for good). package-release.ps1 -Rust
# calls this; run it once in a fresh clone to try the effects in a dev build.
param([switch]$Force)
$ErrorActionPreference = 'Stop'
$dir = Join-Path (Split-Path -Parent $PSScriptRoot) 'app\Assets\Models'
New-Item -ItemType Directory -Force $dir | Out-Null

$models = @(
    @{ Name = 'ppmattingv2_human.onnx'
       # Someone's ONNX export: every weight was compared with PaddleSeg's own file (ADR-013).
       Url = 'https://huggingface.co/t04glovern/ppmattingv2-human-onnx/resolve/main/model.onnx'
       Sha256 = 'dd92d01d9696352ad5036f7f9a4c8515cb7de552f2580e29b3556cf5b9f04cc5' },
    @{ Name = 'face_detection_yunet_2026may.onnx'
       # Git LFS file of opencv_zoo: the media host serves the real bytes (raw.githubusercontent gives a pointer).
       Url = 'https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/face_detection_yunet/face_detection_yunet_2026may.onnx'
       Sha256 = 'ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0' }
)

foreach ($m in $models) {
    $path = Join-Path $dir $m.Name
    if ((Test-Path $path) -and -not $Force -and ((Get-FileHash $path -Algorithm SHA256).Hash.ToLower() -eq $m.Sha256)) {
        Write-Host "ok      $($m.Name)"
        continue
    }
    $tmp = "$path.download"
    Write-Host "fetch   $($m.Name)"
    Invoke-WebRequest -Uri $m.Url -OutFile $tmp -UseBasicParsing -TimeoutSec 600
    $hash = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $m.Sha256) {
        Remove-Item $tmp -Force
        throw "$($m.Name): SHA-256 is $hash, expected $($m.Sha256). Not installed."
    }
    Move-Item $tmp $path -Force
    Write-Host "        $($m.Name) verified"
}
