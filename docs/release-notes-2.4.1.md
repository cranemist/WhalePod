# WhalePod 2.4.1 / 鲸舱 2.4.1

更新页和安装页重做，日志看得全、能复制、能跟随。A cleaner update/install pass, with a real log surface.

## 中文

**更新页**
- 日志区占满页面剩余高度，随窗口宽度变化；显示完整输出，不再只截最后 8 行。
- 原生只读编辑框：鼠标选中、`Ctrl+C`、拖动滚动条、滚轮都可以；右上角有“复制日志”“日志文件夹”。
- 自动跟随最新输出；用户滚上去或选中文字时暂停跟随，回到底部或取消选区后自动追上。
- 显示“当前”最后一行，汇总错误/警告条数；有小圆点提示，但不再用大面积彩色胶囊。
- 修正 Win32 编辑框的换行：日志按行显示，不再黏成一大段；取消 32K 字符上限。

**视觉**
- 更新页与首次安装页统一为：墨色品牌头、白底、细线分隔、少量状态点；蓝色只留在链接/进度等必要位置，错误/警告才用红/琥珀。
- 首次安装页重做：Node.js / DSH 两行状态、细进度线、错误说明与重试；不再用灰色卡片堆叠。
- exe 安装器重排：白底、大标题、宽间距、路径/选项/说明分区，语言和操作放在底部；主按钮改为中性样式，不再跟随系统默认蓝。

## English

**Update page**
- The log now fills the remaining page height and follows the window width; it shows the full output instead of the last eight lines.
- Native read-only edit control: select with the mouse, copy with `Ctrl+C`, drag the scrollbar or use the wheel; “Copy log” and “Log folder” sit at the top right.
- Auto-follows the newest output. Scrolling up or selecting text pauses following; returning to the bottom or clearing the selection resumes it.
- Shows the current line and counts errors/warnings with small dots instead of large colored pills.
- Fixed Win32 edit-control line breaks (the log is no longer one glued paragraph) and removed the 32K character limit.

**Visual**
- The update and first-run pages now share one restrained system: ink brand header, white surface, hairline rules and small status dots. Blue stays for links/progress only; red and amber appear only for errors and warnings.
- The first-run page was rebuilt around a Node.js / DSH status list, a thin progress line, and a clear error/retry state — no stacked gray cards.
- The exe installer was re-laid out with a white surface, larger heading, generous spacing, clear path/options/notes regions, language and actions at the bottom, and a neutral primary button instead of the system-accent blue.

## 说明 / Notes

- DSH 0.3.0-rc.1 声明需要 Node 24.22.3+；本机 Node 24.22.1 会记录 `EBADENGINE` 警告，但后端仍能启动。更新页现在会把这类 npm 警告完整显示出来。
- DSH 0.3.0-rc.1 asks for Node 24.22.3+; Node 24.22.1 logs an `EBADENGINE` warning but the backend still starts. The update page now surfaces these npm warnings in full.
