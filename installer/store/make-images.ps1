# Builds the pictures of the Store package from the logo of the iOS app:
#   powershell -File installer/store/make-images.ps1 <path to velosonic.png>
param([Parameter(Mandatory)][string]$Logo)
Add-Type -AssemblyName System.Drawing
$source = [System.Drawing.Image]::FromFile((Resolve-Path $Logo))
# The same part as in ..\make-icon.ps1.
$part = New-Object System.Drawing.RectangleF (0.19 * $source.Width), (0.17 * $source.Width), (0.66 * $source.Width), (0.66 * $source.Width)

# A tile with the rounded logo in its middle; $share is how much of the height it takes.
function Save-Picture($name, $width, $height, $share) {
    $size = [int][math]::Round($height * $share)
    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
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
    $g.TranslateTransform([single][math]::Floor(($width - $size) / 2), [single][math]::Floor(($height - $size) / 2))
    $g.FillPath((New-Object System.Drawing.TextureBrush $scaled), $path)
    $bitmap.Save("$PSScriptRoot\images\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
}

foreach ($scale in 100, 200, 400) {
    $f = $scale / 100
    Save-Picture "Square44x44Logo.scale-$scale" (44 * $f) (44 * $f) 1
    Save-Picture "StoreLogo.scale-$scale" (50 * $f) (50 * $f) 1
    Save-Picture "Square150x150Logo.scale-$scale" (150 * $f) (150 * $f) 0.6
    Save-Picture "Wide310x150Logo.scale-$scale" (310 * $f) (150 * $f) 0.6
}
# For the taskbar, in dark and light mode without a plate behind.
foreach ($size in 16, 24, 32, 48, 256) {
    Save-Picture "Square44x44Logo.targetsize-$size" $size $size 1
    Save-Picture "Square44x44Logo.targetsize-${size}_altform-unplated" $size $size 1
    Save-Picture "Square44x44Logo.targetsize-${size}_altform-lightunplated" $size $size 1
}
