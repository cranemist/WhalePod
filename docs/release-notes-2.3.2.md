# WhalePod 2.3.2 / 鲸舱 2.3.2

日志更好用，语言按钮更明显。Better logs, a visible language button.

## 中文

**失败页日志块**
- 日志改成原生的只读编辑框：可以用鼠标选中文字、`Ctrl+C` 复制、拖动滚动条或用滚轮查看。
- 新增“复制日志”按钮，一次复制整段错误和最近的输出。
- 新增“日志文件夹”按钮，直接打开日志所在的文件夹。
- 控制台正常页的日志卡片也加了“复制”和“日志文件夹”。

**语言按钮**
- 从“⋯”菜单里移出来，放到控制台底栏右侧，图标是地球网格；点一下直接弹出语言列表。
- 新增“跟随系统”：跟随 Windows 的显示语言，启动时自动识别，系统设置变化时也会跟着切；选了具体语言就记住，选“跟随系统”就清除保存的语言。
- 界面语言仍然不依赖外部语言包：四种语言的文字嵌在程序里，离线可用；Windows 只负责它自己的系统对话框和标准按钮。

## English

**Failure page log**
- The log block is now a native read-only edit control: select text with the mouse, copy with `Ctrl+C`, and scroll with the scrollbar or the mouse wheel.
- New “Copy log” button copies the whole error and recent output at once.
- New “Log folder” button opens the log folder directly.
- The console log card also has “Copy” and “Log folder”.

**Language button**
- Moved out of the “⋯” menu to the right side of the console's bottom bar, with a globe-grid icon; clicking it opens the language list.
- New “Follow system”: follows the Windows display language, detected at startup and on system setting changes. Choosing a specific language remembers it; choosing “Follow system” clears the saved language.
- The UI still does not depend on external language packs: the four translations are embedded in the program and work offline. Windows only localizes its own dialogs and standard buttons.
