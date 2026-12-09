param(
    [string]$Class = 'DeepSeekHarnessWindow.t21',
    [string]$Out = '',
    [switch]$List
)
# 不抢焦点、不动鼠标：用 PrintWindow 把指定类名的窗口画到图片里（只给隔离测试用）
$ErrorActionPreference = 'Stop'
if (-not ('Shot.Native' -as [type])) {
    Add-Type -Namespace Shot -Name Native -UsingNamespace System.Text -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
public struct RECT { public int Left, Top, Right, Bottom; }
'@
}
Add-Type -AssemblyName System.Drawing
[void][Shot.Native]::SetThreadDpiAwarenessContext([IntPtr](-4))

$found = @()
$h = [IntPtr]::Zero
while ($true) {
    $h = [Shot.Native]::FindWindowEx([IntPtr]::Zero, $h, $Class, [NullString]::Value)
    if ($h -eq [IntPtr]::Zero) { break }
    $r = New-Object Shot.Native+RECT
    [void][Shot.Native]::GetWindowRect($h, [ref]$r)
    $sb = New-Object System.Text.StringBuilder 256
    [void][Shot.Native]::GetWindowText($h, $sb, 256)
    $procId = [uint32]0
    [void][Shot.Native]::GetWindowThreadProcessId($h, [ref]$procId)
    $found += [pscustomobject]@{ Handle = $h; Visible = [Shot.Native]::IsWindowVisible($h); Rect = "$($r.Left),$($r.Top) $($r.Right - $r.Left)x$($r.Bottom - $r.Top)"; Title = $sb.ToString(); Pid = $procId; R = $r }
}
if ($List -or -not $Out) {
    $found | Select-Object Handle, Visible, Rect, Title, Pid | Format-Table -AutoSize | Out-String -Width 200
    if (-not $Out) { return }
}
$target = $found | Where-Object Visible | Select-Object -First 1
if (-not $target) { "没有找到可见的 $Class 窗口"; return }
$r = $target.R
$w = $r.Right - $r.Left; $hgt = $r.Bottom - $r.Top
$bmp = New-Object System.Drawing.Bitmap $w, $hgt
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
$ok = [Shot.Native]::PrintWindow($target.Handle, $hdc, 2)
$g.ReleaseHdc($hdc); $g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
"已保存 $Out（$($w)x$($hgt)，PrintWindow=$ok）"
