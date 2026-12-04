#Requires -Version 7
# Regenerates the icons, all monochrome: a flat dark squircle with a white mark (no gradient, frame or colour).
# featherkey = a feather (the input method itself: profile icon, settings app, tiles), chinese = 中 and english = A
# (mode switch) in bold sans. Needs the Noto Sans TC font for 中/A; glyphs are rasterized, no font is shipped.
param([string]$Font = 'Noto Sans TC', [switch]$ModesOnly)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$out = Join-Path (Split-Path $PSScriptRoot -Parent) 'assets/mode'
if (!(New-Object System.Drawing.Text.InstalledFontCollection).Families.Name.Contains($Font)) { throw "Font not installed: $Font" }

function New-RoundedPath([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $path = [Drawing.Drawing2D.GraphicsPath]::new()
    $d = 2 * $r
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $path.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $path.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

# The brand mark on the 64-unit grid, shared with the SVG below: a vane split once on its lower edge, cut by the
# shaft in the tile colour, with the quill tip left white below the vane.
$featherVane = 'M51 11 C34 12 20 25 17 44 L20 47 L27 45.5 L24.5 43.2 L30.5 43.4 C43 39 51 27 51 11 Z'
function Add-Feather([Drawing.Graphics]$g, [Drawing.Color]$fill) {
    $vane = [Drawing.Drawing2D.GraphicsPath]::new()
    $vane.StartFigure()
    $vane.AddBezier(51, 11, 34, 12, 20, 25, 17, 44)
    $vane.AddLines([Drawing.PointF[]]@([Drawing.PointF]::new(17, 44), [Drawing.PointF]::new(20, 47), [Drawing.PointF]::new(27, 45.5),
        [Drawing.PointF]::new(24.5, 43.2), [Drawing.PointF]::new(30.5, 43.4)))
    $vane.AddBezier(30.5, 43.4, 43, 39, 51, 27, 51, 11)
    $vane.CloseFigure()
    $g.FillPath([Drawing.Brushes]::White, $vane)
    $shaft = [Drawing.Pen]::new($fill, 3)
    $shaft.StartCap = 'Round'; $shaft.EndCap = 'Round'
    $g.DrawLine($shaft, 13, 53, 45, 21)
    $tip = [Drawing.Pen]::new([Drawing.Color]::White, 3)
    $tip.StartCap = 'Round'; $tip.EndCap = 'Round'
    $g.DrawLine($tip, 12.5, 53.5, 18.5, 47.5)
}

function New-Icon([int]$size, [string]$glyph, [Drawing.Color]$fill) {
    $bitmap = [Drawing.Bitmap]::new($size, $size, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([Drawing.Color]::Transparent)
    $g.ScaleTransform($size / 64.0, $size / 64.0)
    # Flat solid tile with generous rounding; no gradient, frame or serif.
    $tile = New-RoundedPath 2 2 60 60 16
    $g.FillPath([Drawing.SolidBrush]::new($fill), $tile)
    if ($glyph -eq 'feather') {
        Add-Feather $g $fill
        $g.Dispose()
        return $bitmap
    }
    $text = [Drawing.Drawing2D.GraphicsPath]::new([Drawing.Drawing2D.FillMode]::Winding)
    $family = [Drawing.FontFamily]::new($Font)
    $em = if ($glyph -eq 'A') { 40 } else { 37 }
    $text.AddString($glyph, $family, [int][Drawing.FontStyle]::Bold, $em, [Drawing.PointF]::new(0, 0), [Drawing.StringFormat]::GenericTypographic)
    $bounds = $text.GetBounds()
    if ($glyph -in @('中', 'A') -and ($size -le 24 -or $size -eq 128)) {
        # Size the visible outline, not the font's em box: the glyphs share one size in the small tray icon.
        $scale = 44.0 / [Math]::Max($bounds.Width, $bounds.Height)
        $resize = [Drawing.Drawing2D.Matrix]::new()
        $resize.Scale($scale, $scale)
        $text.Transform($resize)
        $bounds = $text.GetBounds()
    }
    $move = [Drawing.Drawing2D.Matrix]::new()
    $move.Translate(32 - ($bounds.X + $bounds.Width / 2), 32 - ($bounds.Y + $bounds.Height / 2))
    $text.Transform($move)
    $g.FillPath([Drawing.Brushes]::White, $text)
    $g.Dispose()
    return $bitmap
}

function Save-Ico([string]$path, $bitmaps) {
    $images = foreach ($b in $bitmaps) { $m = [IO.MemoryStream]::new(); $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); ,$m.ToArray() }
    $file = [IO.MemoryStream]::new()
    $w = [IO.BinaryWriter]::new($file)
    $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$bitmaps.Count)
    $offset = 6 + 16 * $bitmaps.Count
    for ($i = 0; $i -lt $bitmaps.Count; $i++) {
        $s = $bitmaps[$i].Width
        $w.Write([byte]($s -band 255)); $w.Write([byte]($s -band 255)); $w.Write([byte]0); $w.Write([byte]0)
        $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$images[$i].Length); $w.Write([uint32]$offset)
        $offset += $images[$i].Length
    }
    foreach ($image in $images) { $w.Write($image) }
    $w.Flush()
    [IO.File]::WriteAllBytes($path, $file.ToArray())
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 256
$modes = @(
    @{ Name = 'chinese'; Glyph = '中'; Fill = [Drawing.Color]::FromArgb(0x2B, 0x2B, 0x2B) },
    @{ Name = 'english'; Glyph = 'A'; Fill = [Drawing.Color]::FromArgb(0x2B, 0x2B, 0x2B) },
    @{ Name = 'featherkey'; Glyph = 'feather'; Fill = [Drawing.Color]::FromArgb(0x2B, 0x2B, 0x2B) })
foreach ($mode in $modes) {
    if ($ModesOnly -and $mode.Name -eq 'featherkey') { continue }
    $bitmaps = @(foreach ($s in $sizes) { New-Icon $s $mode.Glyph $mode.Fill })
    Save-Ico (Join-Path $out "$($mode.Name).ico") $bitmaps
    # 128 px master for the cursor-side hint, which scales it to the actual DPI.
    (New-Icon 128 $mode.Glyph $mode.Fill).Save((Join-Path $out "$($mode.Name).png"), [Drawing.Imaging.ImageFormat]::Png)
    $hex = '#{0:X2}{1:X2}{2:X2}' -f $mode.Fill.R, $mode.Fill.G, $mode.Fill.B
    $svg = if ($mode.Glyph -eq 'feather') { @"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="2" y="2" width="60" height="60" rx="16" fill="$hex"/><path d="$featherVane" fill="#fff"/><path d="M13 53 L45 21" stroke="$hex" stroke-width="3" stroke-linecap="round"/><path d="M12.5 53.5 L18.5 47.5" stroke="#fff" stroke-width="3" stroke-linecap="round"/></svg>
"@ } else {
        $svgSize = if ($mode.Name -eq 'chinese') { 51 } else { 61 }
        @"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="2" y="2" width="60" height="60" rx="16" fill="$hex"/><text x="32" y="32" text-anchor="middle" dominant-baseline="central" font-family="'Noto Sans TC','Microsoft JhengHei UI',sans-serif" font-weight="700" font-size="$svgSize" fill="#fff">$($mode.Glyph)</text></svg>
"@ }
    Set-Content (Join-Path $out "$($mode.Name).svg") $svg.Trim() -Encoding utf8NoBOM
}
if ($ModesOnly) { return }

# The settings app, Installed Apps entry and tile assets use the same feather as the input method.
$ui = Join-Path (Split-Path $PSScriptRoot -Parent) 'ui/Assets'
$brand = $modes[2]
Copy-Item (Join-Path $out 'featherkey.ico') (Join-Path $ui 'AppIcon.ico') -Force
function Save-Canvas([string]$name, [int]$width, [int]$height, [double]$fraction) {
    $canvas = [Drawing.Bitmap]::new($width, $height, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($canvas)
    $g.InterpolationMode = 'HighQualityBicubic'
    $side = [int]([Math]::Min($width, $height) * $fraction)
    $g.DrawImage((New-Icon 256 $brand.Glyph $brand.Fill), [int](($width - $side) / 2), [int](($height - $side) / 2), $side, $side)
    $g.Dispose()
    $canvas.Save((Join-Path $ui $name), [Drawing.Imaging.ImageFormat]::Png)
}
Save-Canvas 'LockScreenLogo.scale-200.png' 48 48 1
Save-Canvas 'SplashScreen.scale-200.png' 1240 600 0.5
Save-Canvas 'Square150x150Logo.scale-200.png' 300 300 1
Save-Canvas 'Square44x44Logo.scale-200.png' 88 88 1
Save-Canvas 'Square44x44Logo.targetsize-24_altform-unplated.png' 24 24 1
Save-Canvas 'Square44x44Logo.targetsize-48_altform-lightunplated.png' 48 48 1
Save-Canvas 'StoreLogo.png' 50 50 1
Save-Canvas 'Wide310x150Logo.scale-200.png' 620 300 0.8
