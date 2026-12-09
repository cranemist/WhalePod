param(
    [ValidateSet('click', 'middle', 'right', 'wheel', 'pick', 'key', 'close')] [string]$Do = 'click',
    [int]$X = 0,
    [int]$Y = 0,
    [int]$Id = 0,
    [string]$Class = 'DeepSeekHarnessWindow.t21'
)
# 只给隔离测试用：直接往测试窗口投递消息，不动真鼠标、不抢焦点。
# click/middle/right：X、Y 是截图里的坐标（相对窗口左上角）；wheel：在 X、Y 处滚动，Id 是滚动量（-120 往下一格）；
# pick：往弹窗投 WM_APP+30，Id 是选项编号；key：投递按键 Id。
$ErrorActionPreference = 'Stop'
if (-not ('Ui.Native' -as [type])) {
    Add-Type -Namespace Ui -Name Native -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref POINT p);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
public struct RECT { public int Left, Top, Right, Bottom; }
public struct POINT { public int X, Y; }
'@
}
[void][Ui.Native]::SetThreadDpiAwarenessContext([IntPtr](-4))

$h = [IntPtr]::Zero
$target = [IntPtr]::Zero
$hidden = [IntPtr]::Zero
while ($true) {
    $h = [Ui.Native]::FindWindowEx([IntPtr]::Zero, $h, $Class, [NullString]::Value)
    if ($h -eq [IntPtr]::Zero) { break }
    if ([Ui.Native]::IsWindowVisible($h)) { $target = $h; break }
    if ($hidden -eq [IntPtr]::Zero) { $hidden = $h }
}
# 收到托盘的主窗口是隐藏的，关闭消息照样可以发给它
if ($target -eq [IntPtr]::Zero -and $Do -eq 'close') { $target = $hidden }
if ($target -eq [IntPtr]::Zero) { "没有找到可见的 $Class 窗口"; return }

function Get-Lparam([int]$cx, [int]$cy) { [IntPtr](($cy -shl 16) -bor ($cx -band 0xffff)) }

switch ($Do) {
    'pick' {
        [void][Ui.Native]::PostMessage($target, 0x8000 + 30, [IntPtr]$Id, [IntPtr]::Zero)
        "已向 $Class 投递选项 $Id"
    }
    'close' {
        [void][Ui.Native]::PostMessage($target, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        "已投递 WM_CLOSE"
    }
    'key' {
        [void][Ui.Native]::PostMessage($target, 0x0100, [IntPtr]$Id, [IntPtr]::Zero)
        [void][Ui.Native]::PostMessage($target, 0x0101, [IntPtr]$Id, [IntPtr]0xC0000001)
        "已投递按键 $Id"
    }
    'wheel' {
        # WM_MOUSEWHEEL 的坐标是屏幕坐标，高 16 位是滚动量
        $r = New-Object Ui.Native+RECT
        [void][Ui.Native]::GetWindowRect($target, [ref]$r)
        $l = Get-Lparam ($r.Left + $X) ($r.Top + $Y)
        [void][Ui.Native]::PostMessage($target, 0x020A, [IntPtr](($Id -band 0xffff) -shl 16), $l)
        "已在 ($X, $Y) 投递滚轮 $Id"
    }
    default {
        $r = New-Object Ui.Native+RECT
        [void][Ui.Native]::GetWindowRect($target, [ref]$r)
        $p = New-Object Ui.Native+POINT
        $p.X = $r.Left + $X; $p.Y = $r.Top + $Y
        [void][Ui.Native]::ScreenToClient($target, [ref]$p)
        $l = Get-Lparam $p.X $p.Y
        if ($Do -eq 'middle') {
            [void][Ui.Native]::PostMessage($target, 0x0207, [IntPtr]0x10, $l)
            [void][Ui.Native]::PostMessage($target, 0x0208, [IntPtr]::Zero, $l)
        } elseif ($Do -eq 'right') {
            [void][Ui.Native]::PostMessage($target, 0x0204, [IntPtr]2, $l)
            [void][Ui.Native]::PostMessage($target, 0x0205, [IntPtr]::Zero, $l)
        } else {
            [void][Ui.Native]::PostMessage($target, 0x0200, [IntPtr]::Zero, $l)
            [void][Ui.Native]::PostMessage($target, 0x0201, [IntPtr]1, $l)
            [void][Ui.Native]::PostMessage($target, 0x0202, [IntPtr]::Zero, $l)
        }
        "已在客户区 ($($p.X), $($p.Y)) 投递 $Do"
    }
}
