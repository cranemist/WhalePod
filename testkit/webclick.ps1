param(
    [int]$X = 0,
    [int]$Y = 0,
    [switch]$List,
    [string]$Class = 'DeepSeekHarnessWindow.t21'
)
# 只给隔离测试用：往测试窗口里的网页（WebView2 子窗口）投递一次鼠标点击，不动真鼠标。
# X、Y 是截图里的坐标（相对主窗口左上角）。
$ErrorActionPreference = 'Stop'
Add-Type -Namespace Web -Name Native -MemberDefinition @'
public delegate bool EnumProc(IntPtr h, IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc f, IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref POINT p);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
public struct RECT { public int Left, Top, Right, Bottom; }
public struct POINT { public int X, Y; }
'@
[void][Web.Native]::SetThreadDpiAwarenessContext([IntPtr](-4))

$main = [IntPtr]::Zero
$h = [IntPtr]::Zero
while ($true) {
    $h = [Web.Native]::FindWindowEx([IntPtr]::Zero, $h, $Class, [NullString]::Value)
    if ($h -eq [IntPtr]::Zero) { break }
    if ([Web.Native]::IsWindowVisible($h)) { $main = $h; break }
}
if ($main -eq [IntPtr]::Zero) { "没有找到可见的 $Class 窗口"; return }
$mr = New-Object Web.Native+RECT
[void][Web.Native]::GetWindowRect($main, [ref]$mr)
$sx = $mr.Left + $X; $sy = $mr.Top + $Y

$kids = New-Object System.Collections.Generic.List[object]
$cb = [Web.Native+EnumProc]{
    param($w, $l)
    $sb = New-Object System.Text.StringBuilder 256
    [void][Web.Native]::GetClassName($w, $sb, 256)
    $r = New-Object Web.Native+RECT
    [void][Web.Native]::GetWindowRect($w, [ref]$r)
    $kids.Add([pscustomobject]@{ Handle = $w; Class = $sb.ToString(); Visible = [Web.Native]::IsWindowVisible($w); R = $r; Area = [int64]($r.Right - $r.Left) * ($r.Bottom - $r.Top) })
    $true
}
[void][Web.Native]::EnumChildWindows($main, $cb, [IntPtr]::Zero)
if ($List) {
    $kids | ForEach-Object { "$($_.Handle) $($_.Class) visible=$($_.Visible) $($_.R.Left),$($_.R.Top) $($_.R.Right - $_.R.Left)x$($_.R.Bottom - $_.R.Top)" }
    return
}
$target = $kids | Where-Object { $_.Visible -and $sx -ge $_.R.Left -and $sx -lt $_.R.Right -and $sy -ge $_.R.Top -and $sy -lt $_.R.Bottom } | Sort-Object @{ Expression = { $_.Class -ne 'Chrome_RenderWidgetHostHWND' } }, Area | Select-Object -First 1
if (-not $target) { "这个位置没有网页子窗口"; return }
$p = New-Object Web.Native+POINT
$p.X = $sx; $p.Y = $sy
[void][Web.Native]::ScreenToClient($target.Handle, [ref]$p)
$l = [IntPtr](($p.Y -shl 16) -bor ($p.X -band 0xffff))
[void][Web.Native]::PostMessage($target.Handle, 0x0200, [IntPtr]::Zero, $l)
Start-Sleep -Milliseconds 60
[void][Web.Native]::PostMessage($target.Handle, 0x0201, [IntPtr]1, $l)
Start-Sleep -Milliseconds 60
[void][Web.Native]::PostMessage($target.Handle, 0x0202, [IntPtr]::Zero, $l)
"已向 $($target.Class) 的 ($($p.X), $($p.Y)) 投递点击"
