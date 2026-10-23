# MMDbridgeLib alpha0.2

2026-10-24 开发预览版本，Git 标签为 `alpha0.2`，程序与包版本为 `0.1.0-alpha.2`。本版本在 GitHub 标记为 Pre-release，功能、界面和数据结构仍可能调整。

## 相比 alpha0.1 的更新

- 更新玻璃界面与系统明暗主题，改善资产详情、错误提示、操作恢复日志及双击预览的稳定性。
- 改善 PMX / PMD 加载兼容性、缩略图主体取景与查看器加载失败提示；增加模型 Matcap 和场景日光 / 夜景预设、可选网格与原点参照。
- 扫描与缩略图流程生成格式、骨架、技术特征和保守的角色整体色标签；扩展配套标签 Skill 的视觉分类规则，保留手动标签和移除覆盖。
- 新增 AgentLink 的 Prompt / Log 页面与 Core / CLI 会话流程，保持接管范围固定，将命令绑定到对应会话，并提供与真实会话状态关联的动效。软件不自行启动外部 Agent。
- 改善并发更新下资源卡的发布、校验和显式预览刷新，避免旧任务覆盖当前信息。

## 下载与升级

下载 `MMDbridgeLib-alpha0.2-windows-x64-portable.zip`，解压到可写目录，运行 `MMDbridgeLib.exe`。包内包含 `mmdbridge.exe`、`skills/mmdbridge-card-manager/` 和本说明，不包含安装器、用户数据库、素材或调试文件。

适用于 Windows 10 / 11 x64；桌面界面需要 Microsoft Edge WebView2 Runtime。

升级已有便携版时，先退出桌面程序和 CLI，备份并保留原有 `data` 目录，再替换程序及 Skill。桌面与 CLI 共用 EXE 同目录下的 `data/library.sqlite3`。从 alpha0.1 升级时，桌面入口由 `mmdbridge-desktop.exe` 改为 `MMDbridgeLib.exe`，请相应更新快捷方式。

## 验证与当前限制

- 本轮检查范围为前端 TypeScript / Vite 生产构建、桌面与 CLI Release 构建、CLI 版本和便携 ZIP 内容。
- 既有功能复查记录见 [2026-10-08 复查说明](https://github.com/JDui/MMDbridgeLib/blob/alpha0.2/docs/REVALIDATION_20261008.md)，属于此前验证记录。
- 本轮未启动桌面程序，未执行真实资产库迁移、全库扫描或 Windows 实机 UI 验收。
- 模型、动作和场景预览仍可能与 MMD 存在差异；复杂物理、透明材质与变形效果仍需完善。VPD 当前通过缩略图查看，`.X` 已退出支持。

界面与功能介绍见 [README](https://github.com/JDui/MMDbridgeLib/tree/alpha0.2)。问题反馈请提交到 [Issues](https://github.com/JDui/MMDbridgeLib/issues)，分享素材时请遵守作者的配布规则。

## 本次补充

- 改善紧凑资源库布局与面板宽度调整。
- 修复文件监听和扫描快照导致的重复索引问题。
