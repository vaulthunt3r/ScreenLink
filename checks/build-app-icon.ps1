# Author the native icon on its pixel grid. Each size is a separate ICO frame.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot -Parent
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$ink = [Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#70F3A3'))
$tile = [Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#040605'))

function New-IconFrame([int]$size, [bool]$paused) {
    $image = [Drawing.Bitmap]::new($size, $size, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($image)
    $path = [Drawing.Drawing2D.GraphicsPath]::new()
    $stream = [IO.MemoryStream]::new()
    try {
        $diameter = [Math]::Max(3, [Math]::Round($size * 0.17))
        $far = $size - $diameter
        $path.AddArc(0, 0, $diameter, $diameter, 180, 90)
        $path.AddArc($far, 0, $diameter, $diameter, 270, 90)
        $path.AddArc($far, $far, $diameter, $diameter, 0, 90)
        $path.AddArc(0, $far, $diameter, $diameter, 90, 90)
        $path.CloseFigure()
        $g.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.FillPath($tile, $path)
        $g.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::None
        function Rect([int]$x, [int]$y, [int]$w, [int]$h) {
            $g.FillRectangle($ink, $x, $y, $w, $h)
        }
        if ($size -le 40) {
            # At notification-area sizes the rails are continuous and the prompts are hinted.
            $pad = [Math]::Max(1, [Math]::Floor($size / 18))
            $width = [int][Math]::Floor(($size * 0.80 - 2 * $pad) / 2)
            $top = [int][Math]::Round($size * 0.27)
            $bottom = [int][Math]::Round($size * 0.61)
            $foot = $bottom + [int][Math]::Max(2, [Math]::Round($size * 0.10))
            $mid = [int][Math]::Floor(($top + $bottom) / 2)
            foreach ($x in $pad, ($size - $pad - $width)) {
                Rect $x $top $width 1
                Rect $x $bottom $width 1
                Rect $x $top 1 ($bottom - $top)
                Rect ($x + $width - 1) $top 1 ($bottom - $top)
                $center = $x + [int][Math]::Floor(($width - 1) / 2)
                Rect $center ($bottom + 1) 1 ($foot - $bottom)
                $base = [int][Math]::Floor($width / 4)
                Rect ($center - $base) $foot (2 * $base + 1) 1
                $prompt = $x + [int][Math]::Max(1, [Math]::Floor($width / 4))
                Rect $prompt ($mid - 1) 1 1
                Rect ($prompt + 1) $mid 1 1
                Rect $prompt ($mid + 1) 1 1
                if ($width -ge 8) { Rect ($prompt + 3) ($mid + 1) 2 1 }
            }
            $link = $pad + $width + 1
            Rect $link ($mid - 1) ($size - 2 * $link) 1
            Rect $link ($mid + 1) ($size - 2 * $link) 1
        } else {
            # Coordinates in a 100-unit tile, with each stroke snapped to device pixels.
            function Bar([double]$x, [double]$y, [double]$w, [double]$h) {
                $left = [Math]::Round($size * $x / 100)
                $top = [Math]::Round($size * $y / 100)
                Rect $left $top ([Math]::Max(1, [Math]::Round($size * ($x + $w) / 100) - $left)) ([Math]::Max(1, [Math]::Round($size * ($y + $h) / 100) - $top))
            }
            foreach ($x in 11, 63) {
                foreach ($y in 36, 59) {
                    foreach ($side in $x, ($x + 26)) {
                        Bar ($side - 2.5) ($y - 0.8) 5 1.6
                        Bar ($side - 0.8) ($y - 2.5) 1.6 5
                    }
                    foreach ($dash in 3.5, 10, 16.5) { Bar ($x + $dash) ($y - 0.8) 5.4 1.6 }
                }
                foreach ($side in $x, ($x + 26)) { Bar ($side - 0.8) 40 1.6 15 }
                for ($i = 0; $i -le 3; $i++) {
                    Bar ($x + 5 + $i) (43 + $i * 0.7) 1.6 1.6
                    Bar ($x + 5 + $i) (47.2 - $i * 0.7) 1.6 1.6
                }
                Bar ($x + 11.5) 49 5.5 1.6
                Bar ($x + 12.2) 62 1.6 5.5
                Bar ($x + 7) 70 12 1.6
            }
            foreach ($y in 45.4, 48.2) {
                Bar 44.5 $y 4.8 1.6
                Bar 50.7 $y 4.8 1.6
            }
        }
        if ($paused) {
            $bar = [int][Math]::Max(2, [Math]::Round($size / 9))
            $gap = [int][Math]::Max(1, [Math]::Round($size / 16))
            $height = [int][Math]::Round($size * 0.40)
            $left = $size - 2 * $bar - 2 * $gap
            $top = $size - $height - $gap
            $g.FillRectangle($tile, $left - $gap, $top - $gap, 2 * $bar + 3 * $gap, $height + 2 * $gap)
            foreach ($x in $left, ($left + $bar + $gap)) {
                $g.FillRectangle($gold, $x, $top, $bar, $height)
            }
        }
        $image.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
        return ,$stream.ToArray()
    } finally {
        $stream.Dispose()
        $path.Dispose()
        $g.Dispose()
        $image.Dispose()
    }
}

$gold = [Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#FFCD68'))
function Write-AppIcon([string]$file, [bool]$paused) {
    $output = [IO.MemoryStream]::new()
    $writer = [IO.BinaryWriter]::new($output)
    try {
        $frames = foreach ($size in $sizes) { New-IconFrame $size $paused }
        $writer.Write([uint16]0)
        $writer.Write([uint16]1)
        $writer.Write([uint16]$sizes.Count)
        $offset = 6 + 16 * $sizes.Count
        for ($i = 0; $i -lt $sizes.Count; $i++) {
            $dimension = [byte]($sizes[$i] % 256)
            $writer.Write([byte[]]@($dimension, $dimension, 0, 0))
            $writer.Write([uint16]1)
            $writer.Write([uint16]32)
            $writer.Write([uint32]$frames[$i].Length)
            $writer.Write([uint32]$offset)
            $offset += $frames[$i].Length
        }
        foreach ($frame in $frames) { $writer.Write([byte[]]$frame) }
        [IO.File]::WriteAllBytes((Join-Path $root $file), $output.ToArray())
    } finally {
        $writer.Dispose()
        $output.Dispose()
    }
}
try {
    Write-AppIcon 'app.ico' $false
    Write-AppIcon 'app-paused.ico' $true
} finally {
    $gold.Dispose()
    $ink.Dispose()
    $tile.Dispose()
}
