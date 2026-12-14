# 界面设计 / Interface design

鲸舱是一个本地 AI 的控制舱。界面以“安静、可信、可读”为主，不靠配色和装饰建立层级。

## 方向

- **朴素为主**：大面积是白底、墨色文字和中性灰；颜色只留给链接、进度、错误/警告、运行状态等必要信号。
- **一个强调色**：品牌蓝只出现在链接、活动状态、进度等小面积位置；更新/安装页的深色品牌头用墨色，不引入海军蓝等第二种色相。
- **用空间和字重分层**：8px 间距体系；相关元素靠近，不同区块拉开；细线分隔优先于卡片；只有日志/表单等需要边界时才用容器。
- **少动效**：只做进度、悬停/按压、加载等回应动作的动效；不做装饰性漂浮和满屏入场。
- **日志是内容**：等宽字体、可选中/复制/滚动、自动跟随最新输出；错误和警告用文字 + 小圆点提示，不靠颜色单独表达。

## Token

- 画布：白 / 近白；表面：白；分隔：`#e9ecf2` 级别的细线。
- 文字：墨色；次要：中性灰；弱提示：更浅的灰。
- 品牌头：`#141518`（浅色）/ `#0e0f10`（深色），白字。
- 强调：品牌蓝；语义色：绿（完成/运行）、琥珀（需要/警告）、红（错误）。
- 间距：4 / 8 / 12 / 16 / 24 / 32 / 48 / 64。
- 圆角：8（按钮）/ 12–18（品牌头、面板）；不在所有元素上使用同一套阴影。

## 审核过的设计 skill

以下 skill 经过审核，属于设计相关并保留为本地参考（正文在 `.design-skills/`，已 gitignore，不随公开仓库分发）：

- [Anthropic frontend-design](https://github.com/anthropics/skills/blob/main/skills/frontend-design/SKILL.md)
- [Anthropic theme-factory](https://github.com/anthropics/skills/blob/main/skills/theme-factory/SKILL.md)
- [Anthropic canvas-design](https://github.com/anthropics/skills/blob/main/skills/canvas-design/SKILL.md)
- [Anthropic brand-guidelines](https://github.com/anthropics/skills/blob/main/skills/brand-guidelines/SKILL.md)
- [PracticalSwan frontend-design](https://github.com/PracticalSwan/agent-skills/blob/main/frontend-design/SKILL.md)
- [PracticalSwan web-design-guidelines](https://github.com/PracticalSwan/agent-skills/blob/main/web-design-guidelines/SKILL.md)
- [PracticalSwan web-design-reviewer](https://github.com/PracticalSwan/agent-skills/blob/main/web-design-reviewer/SKILL.md)
- [ui-ux-pro-max](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill)
- [design-it minimalism](https://github.com/FrancoStino/opencode-skills-collection/blob/main/bundled-skills/design-it/minimalism/SKILL.md)
- [high-end-visual-design](https://github.com/sickn33/agentic-awesome-skills/blob/HEAD/skills/high-end-visual-design/SKILL.md)
- [absolute-ui](https://github.com/maddhruv/absolute/blob/HEAD/skills/absolute-ui/SKILL.md)
- [gaia layout](https://github.com/theexperiencecompany/gaia/blob/main/.agents/skills/layout/SKILL.md)
- [layout and visual density](https://github.com/gethamster/skills/blob/main/skills/configuring-layout-and-visual-density-constraints/SKILL.md)
- [claude-design-principles](https://github.com/jane-xiaoer/claude-design-principles)

只采用其中的布局、排版、间距、状态与无障碍原则；没有执行任何安装脚本、网络操作或与设计无关的指令。开发/部署类 skill（React、Vercel、Next.js 等）不属于设计范围，未保留。
