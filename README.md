# MMDbridgeLib

MMDbridgeLib 是一款面向 **Windows 10 / 11** 的本地优先 MMD 资产管理工具，用于集中浏览、预览和整理模型、动作、姿势与场景。它面向已有的本地素材目录建立索引，让散落在文件夹中的资源成为可搜索、可筛选的资产库。

**开发预览 · alpha0.2**：本页介绍当前 `main` 分支与 alpha0.2 便携版。功能、界面和数据结构仍在持续完善。

[alpha0.2 便携版](https://github.com/JDui/MMDbridgeLib/releases/tag/alpha0.2) · [main 分支便携构建](https://github.com/JDui/MMDbridgeLib/actions/workflows/portable-windows.yml) · [反馈问题与建议](https://github.com/JDui/MMDbridgeLib/issues)

## 界面预览

界面采用玻璃材质，默认跟随系统明暗，也可选择深色或浅色；界面动效可关闭，并遵循系统的减少动态效果设置。

以下截图来自 2026-10-08 的隔离无窗口验证，展示当前前端和实际 Core 生成的合成素材预览。截图不包含用户素材；这是 Linux 软件渲染预览，不代表 Windows 实机字体或显卡性能。[截图来源与版本](docs/images/main/README.md)

**深色资产库与角色主体缩略图**

![玻璃风格资产库，异常骨架和飞点样例的缩略图仍显示角色主体](docs/images/main/library-dark.jpg)

<details>
<summary>查看浅色界面、角色与动作 Matcap、场景参照和自动标签</summary>

**浅色资产库（材质兼容性样例）**

![浅色玻璃资产库，展示 PMD 和 PMX 材质、动作与姿势预览](docs/images/main/library-light.jpg)

**角色 Matcap 与权重检查**

![角色查看器使用白瓷 Matcap，保留权重检查入口](docs/images/main/character-matcap.jpg)

**动作 Matcap 与时间轴**

![动作查看器使用银灰 Matcap，显示时间轴和镜头选择](docs/images/main/motion-matcap.jpg)

**场景渲染预设与原点参照**

![场景查看器使用冷色夜景预设，在原点显示设置中的参照角色](docs/images/main/scene-reference.jpg)

**扫描技术标签与缩略图整体色**

![扫描生成技术标签，角色缩略图完成后追加整体色标签](docs/images/main/automatic-tags.jpg)

</details>

## 资产库与文件夹浏览

- **统一资产库**：添加模型、动作或场景根目录，递归扫描并提取基本信息，通过缩略图卡片浏览素材。
- **文件夹视图**：保留原有目录组织方式，使用可折叠、独立滚动的目录树浏览资源，并切换是否包含子目录。
- **搜索与整理**：组合搜索和筛选条件，管理用户标签、收藏与智能集合；支持批量添加、移除标签及切换收藏。
- **可观察的后台任务**：扫描提供阶段、进度和队列，支持暂停、继续、停止、重试与调整待执行顺序；缩略图任务可取消和重试。
- **自动标签**：扫描时提取格式、骨架和技术特征；角色缩略图完成后保守提取整体色。两类自动标签可分别开关，保留手动与 Agent 标签，尊重手动移除覆盖。

## 缩略图与 3D 预览

- **资源卡与缩略图**：由 Rust Core 生成资产信息和 1024×1024 WebP 预览，质量 50，保存为 `.MMDRCV` 资源卡。支持单项重新生成和设置中的批量更新；显式重绘会重新渲染，普通标签或收藏修改可保留当前预览。
- **角色主体取景**：以可见网格与已有身体权重提示选取主体，处理巨大控制骨架、未使用远处顶点、飞点和分离碎片，并为保留的主体增加留白。仅调整自动缩略图，不修改源模型或查看器网格。
- **PMX / PMD 模型查看器**：从资产库或本地文件打开模型，查看材质贴图、骨骼、线框和顶点；支持 BDEF / SDEF / QDEF 类型统计、逐骨骼权重与 SDEF 参数检查。
- **角色与动作 Matcap**：提供原材质、柔光灰、白瓷、银灰和暖铜；切换时保留镜头，动作窗口保留当前帧与播放状态。权重检查继续使用原有分析色阶。
- **场景查看器**：支持键鼠移动、视角控制和原始光照、柔和日光、暖色室内、冷色夜景、高对比预设。可将设置中的 PMX / PMD 预览角色按原始比例放在世界原点，作为尺寸参照；支持隐藏、重载及地面网格切换。
- **VMD 动作查看器**：使用设置中的 PMX / PMD 预览角色播放动作、定位帧，并切换文件内镜头或已关联的配套镜头。
- **VPD 姿势预览**：使用预览模型生成姿势缩略图；当前通过缩略图查看。

**异常模型缩略图：旧取景与当前主体取景对比**

![合成模型的旧版与当前缩略图对比，展示远处碎片、PMX 和 PMD 飞点、高密度远处配件的主体取景改善](docs/images/main/thumbnail-framing.jpg)

主体选择是几何与权重启发式，不是人物语义识别。多角色、特别大的独立物体或超长附件仍可能选错主体；场景和有效 VMD 相机轨道保留原有构图。[取景规则与限制](docs/SUBJECT_FRAMING_20261006.md)

## AgentLink 与视觉标签

AgentLink 页面左右分为 **Prompt** 和 **Log**。选择资产类型和已启用目录后，将 Prompt 复制到能够访问本地文件、执行 CLI 的外部 Agent；日志显示接管身份、实际进度、标签变更与资源卡同步结果。

![AgentLink 的 Prompt 与 Log 双栏，显示工作状态、实际进度和标签操作记录](docs/images/main/agentlink-working.jpg)

| 标签内容 | 处理方式 |
| --- | --- |
| 格式、骨架、SDEF / QDEF、Morph、动作轨道等技术事实 | Core 在扫描与解析阶段生成 |
| 角色整体色 | Core 根据当前主体缩略图保守提取，不等同于发色或服装色 |
| 裙型、裙长、服装、发型、鞋型、配饰与模型语义分类 | 外部 Agent 按配套 Skill 查看已有缩略图，依据可见结构判断；看不清的项目跳过 |

软件不会自行启动外部 Agent 或上传素材。接管期间固定范围，取消或新建会话会阻止旧任务继续请求；标签操作保留已有来源和手动移除覆盖。工作动效绑定真实会话，取消或断开后停止，页面隐藏时暂停；进度未知时不显示虚构百分比。

[自动标签规则](docs/SCAN_TAGGING_20261006.md) · [AgentLink 工作流程](docs/agentlink-20261007.md) · [配套标签 Skill](skills/mmdbridge-card-manager/SKILL.md)

## 关联与文件整理

软件根据文件名、目录和解析信息提供动作与相机、版本家族的关联建议，由用户确认。纯相机 VMD 保留为动作配套资源，不占用普通资产列表。

资产包支持移动、重命名和移到 Windows 回收站。执行前会展示源路径、目标路径、受影响资产和依赖检查结果，并将操作记录保存在本地，便于检查未完成的操作。PMX 模型删除会根据目录归属与依赖检查确定仅回收所选 PMX 还是整个模型文件夹，并在执行前展示范围。

## 当前格式范围

| 资源 | 索引与预览范围 |
| --- | --- |
| 模型 | PMX / PMD，内置 3D 查看与骨骼权重检查 |
| 动作 / 姿势 | VMD / VPD，提供元数据与缩略图；VMD 支持 3D 动作播放 |
| 场景 | PMX / PMD，提供元数据、缩略图与场景预览 |

`.X` 格式已退出支持。模型权重查看、动作播放和缩略图采用不同的预览路径，显示结果可能与 MMD 有差异：PMD 物理未模拟，实时动作查看器的 SDEF / QDEF 使用既有线性蒙皮近似，实时顶点和材质 Morph 尚未显示。复杂透明、IK 和 Morph 的真实素材兼容性仍需持续验证。[格式支持与边界](docs/MODEL_COMPATIBILITY_20261006.md)

## 本地优先

MMDbridgeLib 使用 Rust Core、Tauri 和 React。扫描、解析、索引、资源卡及预览数据由同一个 Rust 核心处理，桌面程序与命令行工具共用这些能力。

alpha0.2 与当前 `main` 便携构建包含桌面程序 `MMDbridgeLib.exe`、命令行工具 `mmdbridge.exe` 和 `skills/mmdbridge-card-manager/`。alpha0.1 已发布包中的桌面程序名为 `mmdbridge-desktop.exe`。

桌面程序与 CLI 共用 EXE 所在目录下的 `data/library.sqlite3`。升级时先退出程序，备份并保留原 `data` 目录，再替换 EXE 和配套 Skill；本地索引、标签和收藏继续保存在该目录。资源卡也可能写入素材旁的 `.MMDRCV` 文件。

核心资产管理无需云端账号，不依赖 Python Runtime，也无需另外安装 MMD 或 PMXEditor。桌面界面使用 Microsoft Edge WebView2 Runtime。

## 验证与文档

当前功能的最近一轮完整复查对应提交 `bd2f76c`（2026-10-08）：Windows / Linux Core、模型加载和 CLI 回归，前端功能测试与构建，以及隔离模型、缩略图、Viewer、标签、AgentLink 和 Windows 便携构建均通过。截图和合成验证不代表 Windows 实机性能或所有真实模型均可正确预览；2 项需要真实素材 / 数据库副本的探针未运行。[复查范围与修复记录](docs/REVALIDATION_20261008.md)

[3D 查看器](docs/3D_VIEWER.md) · [查看器预设与原点参照](docs/VIEWER_PRESETS_20261006.md) · [资源卡格式](docs/MMDRCV_SPEC.md) · [架构](docs/ARCHITECTURE.md)

欢迎通过 Issues 反馈问题。提交预览问题时，请附上复现步骤、格式和必要的截图，并遵守素材作者的配布与使用规则。
