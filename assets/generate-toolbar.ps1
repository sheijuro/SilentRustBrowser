# Rebuild the toolbar alpha atlas from 24-unit SVG path geometry.
Add-Type -AssemblyName PresentationCore, WindowsBase
$paths = @(
 'M15 5 L8 12 15 19',
 'M9 5 L16 12 9 19',
 'M20 10 A8.2 8.2 0 1 0 19 17 M20 4 V10 H14',
 'M3 10.5 L12 3 21 10.5 M5 9 V20 H10 V14 H14 V20 H19 V9',
 'M12 2.8 L14.85 8.95 21.6 9.8 16.65 14.45 17.95 21.15 12 17.8 6.05 21.15 7.35 14.45 2.4 9.8 9.15 8.95 Z',
 'M12 2.8 L14.85 8.95 21.6 9.8 16.65 14.45 17.95 21.15 12 17.8 6.05 21.15 7.35 14.45 2.4 9.8 9.15 8.95 Z',
 'M20.5 14.4 A9 9 0 0 1 9.6 3.5 A9 9 0 1 0 20.5 14.4 Z',
 'M4 6 H20 M4 12 H20 M4 18 H20',
 'M5 12 H19','M5 5 H19 V19 H5 Z','M6 6 L18 18 M18 6 L6 18','M5 12 H19 M12 5 V19'
)
$alpha = [Collections.Generic.List[byte]]::new()
foreach ($path in $paths) {
 $pen = [Windows.Media.Pen]::new([Windows.Media.Brushes]::White,1.75)
 $pen.StartLineCap=$pen.EndLineCap=[Windows.Media.PenLineCap]::Round
 $pen.LineJoin=[Windows.Media.PenLineJoin]::Round
 $v=[Windows.Media.DrawingVisual]::new()
 $d=$v.RenderOpen()
 $d.PushTransform([Windows.Media.ScaleTransform]::new(6,6))
 $fill=if ($alpha.Count -eq 5*72*72){[Windows.Media.Brushes]::White}
 $d.DrawGeometry($fill,$pen,[Windows.Media.Geometry]::Parse($path))
 $d.Pop()
 $d.Close()
 $bmp=[Windows.Media.Imaging.RenderTargetBitmap]::new(144,144,96,96,[Windows.Media.PixelFormats]::Pbgra32)
 $bmp.Render($v)
 $raw=[byte[]]::new(144*144*4)
 $bmp.CopyPixels($raw,576,0)
 for ($y=0;$y -lt 72;$y++){for ($x=0;$x -lt 72;$x++){
  $i=($y*288+$x*2)*4+3
  $alpha.Add([byte](($raw[$i]+[int]$raw[$i+4]+$raw[$i+576]+$raw[$i+580])/4))
 }}
}
[IO.File]::WriteAllBytes((Join-Path $PSScriptRoot 'toolbar.alpha'),$alpha.ToArray())
