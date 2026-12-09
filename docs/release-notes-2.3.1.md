# WhalePod 2.3.1 / 鲸舱 2.3.1

修复一个界面卡住的问题。Fixes a UI freeze.

## 中文

**问题**：点窗口的 ×、重启后端、更新或更改工作区时，程序会弹确认框，并在窗口上盖一层灰色遮罩。遮罩是工具窗口，系统会把它排到确认框上面，结果确认框被自己的遮罩盖住：主窗口变灰、所有按钮都点不动，但程序并没有卡死，只是在等一个看不见的回答。

**修复**：创建确认框后，显式把遮罩压到确认框下面。现在确认框始终在灰色遮罩之上，可以正常点击。

**说明**：如果你正在用 2.2.0/2.3.0 并且已经卡在灰屏，可以先关掉程序再装 2.3.1；对话记录在 `~/.dsh`，不会丢。装好后第一次启动会照常迁移数据目录。

## English

**Problem**: clicking the window's ×, restarting the backend, updating, or changing the workspace opens a confirmation dialog with a dimming shade over the window. The shade is a tool window, so Windows placed it **above** the dialog: the main window went gray, every button stopped responding, but the app was not frozen — it was waiting for an answer that could not be seen.

**Fix**: after creating the dialog, the shade is explicitly placed below it. The dialog now stays above the dimming shade and can be clicked normally.

**Note**: if you are on 2.2.0/2.3.0 and already stuck on the gray screen, close the app and install 2.3.1; conversations live in `~/.dsh` and are safe. The data folder is migrated on first start as usual.
