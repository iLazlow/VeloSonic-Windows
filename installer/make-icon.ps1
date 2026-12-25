# Builds crates/app/assets/velosonic.ico from the logo of the iOS app:
#   powershell -File installer/make-icon.ps1 <path to velosonic.png>
param([Parameter(Mandatory)][string]$Logo)
Add-Type -AssemblyName System.Drawing
$source = [System.Drawing.Image]::FromFile((Resolve-Path $Logo))
# The V and its bars, as parts of the logo's width; the wide margin would leave them tiny.
$part = New-Object System.Drawing.RectangleF (0.19 * $source.Width), (0.17 * $source.Width), (0.66 * $source.Width), (0.66 * $source.Width)

$images = foreach ($size in 16, 20, 24, 32, 40, 48, 64, 256) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.InterpolationMode = 'HighQualityBicubic'
    $g.PixelOffsetMode = 'HighQuality'
    # A brush, not a clip region, so the rounded corners get smooth edges.
    $scaled = New-Object System.Drawing.Bitmap $size, $size
    $s = [System.Drawing.Graphics]::FromImage($scaled)
    $s.InterpolationMode = 'HighQualityBicubic'
    $s.PixelOffsetMode = 'HighQuality'
    $s.DrawImage($source, (New-Object System.Drawing.RectangleF 0, 0, $size, $size), $part, 'Pixel')
    $d = [single]($size * 0.44)
    $far = [single]($size - $d)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc(0, 0, $d, $d, 180, 90)
    $path.AddArc($far, 0, $d, $d, 270, 90)
    $path.AddArc($far, $far, $d, $d, 0, 90)
    $path.AddArc(0, $far, $d, $d, 90, 90)
    $path.CloseFigure()
    $g.FillPath((New-Object System.Drawing.TextureBrush $scaled), $path)
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    [pscustomobject]@{ Size = $size; Bytes = $stream.ToArray() }
}

# An .ico file: a directory followed by the PNG pictures.
$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($i in $images) {
    $w.Write([byte]($i.Size % 256)); $w.Write([byte]($i.Size % 256)); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$i.Bytes.Length); $w.Write([uint32]$offset)
    $offset += $i.Bytes.Length
}
foreach ($i in $images) { $w.Write($i.Bytes) }
$target = Join-Path $PSScriptRoot '..\crates\app\assets\velosonic.ico'
[System.IO.File]::WriteAllBytes($target, $out.ToArray())
"$target $($out.Length) bytes"
