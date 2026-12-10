# WhalePod 2.4.0 / 鲸舱 2.4.0

第一次启动就能把运行环境装好。A first-run installer for the runtime.

## 中文

**自动检测与安装**
- 第一次启动时检查 Node.js 24.9+ 和 DeepSeek Harness；缺了会显示“安装运行环境”页，列出缺什么。
- 点“自动安装”即可：下载 Node.js 便携版（校验 SHA256、解压），再用 npm 把 DSH 装进数据目录，不需要管理员权限。
- 安装过程有进度、当前步骤和已用时间；失败可以重试，下载支持断点续传。

**下载源**
- 默认官方源：Node.js 用 nodejs.org，DSH 用 npm 官方源，国外用户直接用。
- 中文系统会优先国内镜像（Node.js 用 npmmirror CDN，npm 用 registry.npmmirror.com），失败自动换另一个源。
- 也可以在 `config.json` 里用 `nodeMirror`、`npmRegistry` 指定自己的镜像。

**容错**
- npm 超过 20 分钟会连同子进程一起结束，不会留下后台进程。
- 只看入口文件会误判“已安装”；现在会检查关键依赖，半成品会重新安装。
- 装完自动写配置并重启后端，不需要手动改 `nodePath` / `dshInstallDir`。

**说明**
- DSH 依赖较多（约 400 MB、几万个文件），第一次安装在慢盘上可能要几分钟；进度页会显示已用时间。
- 2.3.2 的日志选中/复制/滚动、右下角地球语言按钮、跟随系统语言也都包含在内。

## English

**Automatic detection and installation**
- On first launch WhalePod checks for Node.js 24.9+ and DeepSeek Harness; if either is missing it shows an “Install the runtime” page listing what is missing.
- Click “Install automatically”: it downloads a portable Node.js (SHA256 verified, extracted), then installs DSH with npm into the data folder. No administrator rights.
- The page shows progress, the current step and elapsed time. Failures can be retried; downloads resume.

**Download sources**
- Official sources by default: nodejs.org for Node.js and the official npm registry for DSH, which works directly for users outside China.
- Chinese systems prefer the China mirrors (npmmirror CDN for Node.js, registry.npmmirror.com for npm) and fall back to the other source automatically.
- You can set your own mirrors with `nodeMirror` and `npmRegistry` in `config.json`.

**Fault tolerance**
- npm is stopped together with its child processes after 20 minutes; no orphan installers are left behind.
- Checking only the entry file used to misreport a partial install as complete; key dependencies are now checked, and an incomplete install is repaired.
- When installation finishes, the config is written and the backend restarts automatically; no manual `nodePath` / `dshInstallDir` editing.

**Notes**
- DSH has many dependencies (about 400 MB and tens of thousands of files); on a slow disk the first install can take several minutes. The progress page shows elapsed time.
- The 2.3.2 log selection/copy/scroll, the bottom-right globe language button and follow-system language are included.
