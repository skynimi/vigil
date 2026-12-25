param([string]$Cache = "$PSScriptRoot\.cache")
$ErrorActionPreference = "Stop"
$dest = Join-Path $PSScriptRoot "runtime"
New-Item -Force -ItemType Directory $dest,$Cache | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
function Get-VerifiedAsset($name,$url,$hash) {
    $file = Join-Path $Cache $name
    if (!(Test-Path $file) -or (Get-FileHash $file).Hash -ne $hash) {
        Write-Host "Downloading $name"
        curl.exe -fLSs --retry 3 $url -o "$file.part"
        if ($LASTEXITCODE -or (Get-FileHash "$file.part").Hash -ne $hash) { throw "Download or SHA256 failed for $name" }
        Move-Item -Force -LiteralPath "$file.part" -Destination $file
    }
    return $file
}
function Expand-Asset($file,$entries) {
    $zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $file).Path)
    try {
        foreach($item in $entries.GetEnumerator()){
            [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($item.Key),(Join-Path $dest $item.Value),$true)
        }
    } finally { $zip.Dispose() }
}
$model = Get-VerifiedAsset "yolo.onnx" "https://huggingface.co/unileon-robotics/YOLO8-ONNX/resolve/66e5888954d3454da709847e77b36df31f756aa9/dynamic/yolov8n.onnx" "01D7AA04E4F6A21784EC5DEE4B8377D4BD83BEC2B85078C99815EC3D3093D49E"
Copy-Item $model "$dest\yolo.onnx" -Force
$ort = Get-VerifiedAsset "ort.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.22.0/microsoft.ml.onnxruntime.directml.1.22.0.nupkg" "29F9872D786236B79AA83F94482F3A17C14297E4833768D6D0ED4883EE732E60"
Expand-Asset $ort @{
 "runtimes/win-x64/native/onnxruntime.dll"="onnxruntime.dll"
 "runtimes/win-x64/native/onnxruntime_providers_shared.dll"="onnxruntime_providers_shared.dll"
 "LICENSE"="ORT-LICENSE.txt"
 "ThirdPartyNotices.txt"="ORT-Notices.txt"
}
$dml = Get-VerifiedAsset "dml.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.ai.directml/1.15.4/microsoft.ai.directml.1.15.4.nupkg" "4E7CB7DDCE8CF837A7A75DC029209B520CA0101470FCDF275C1F49736A3615B9"
Expand-Asset $dml @{
 "bin/x64-win/DirectML.dll"="DirectML.dll"
 "LICENSE.txt"="DirectML-LICENSE.txt"
 "ThirdPartyNotices.txt"="DirectML-Notices.txt"
}
$ff = Get-VerifiedAsset "ffwheel.zip" "https://files.pythonhosted.org/packages/2c/c6/fa760e12a2483469e2bf5058c5faff664acf66cadb4df2ad6205b016a73d/imageio_ffmpeg-0.6.0-py3-none-win_amd64.whl" "02fa47c83703c37df6bfe4896aab339013f62bf02c5ebf2dce6da56af04ffc0a"
Expand-Asset $ff @{
 "imageio_ffmpeg/binaries/ffmpeg-win-x86_64-v7.1.exe"="ffmpeg.exe"
 "imageio_ffmpeg-0.6.0.dist-info/LICENSE"="imageio-LICENSE.txt"
}
Write-Host "Vigil assets installed in $dest"
