# MEnv · Windows 开发环境管理器

**在一个面板中查看本机环境，下载、登记并切换 PHP 版本。**

MEnv 面向需要管理多个本地开发环境的 Windows 开发者，目前重点提供 PHP 多版本管理。
你可以从已验证的官方来源清单下载 PHP，也可以登记已有的 `php.exe`，在确认后启用所需版本。
面板分别显示安装来源、启用状态和健康状态，帮助你看清“电脑上有哪些环境”和“哪些版本已启用、哪个是命令行默认版本”。

[下载 EXE 安装包](https://github.com/cxszn/cxszn_menv/releases/download/v0.0.3/cxszn_menv_0.0.3_x64-setup.exe)
· [下载 ZIP 程序包](https://github.com/cxszn/cxszn_menv/releases/download/v0.0.3/cxszn_menv_0.0.3_windows-x64.zip)
· [版本发布页](https://github.com/cxszn/cxszn_menv/releases/tag/v0.0.3)
· [详细使用说明](./docs/windows-preview.zh-CN.md)

> 当前版本为 **0.0.3 未签名开发者预览版**，首发支持 **Windows 11 x64**。
> PHP 提供版本管理；Node.js、Python 和 MySQL 客户端目前仅支持只读检测。

开发中的 0.0.4 已增加侧栏“检查 MEnv 更新”。它按需查询 GitHub Releases，核验更新清单和安装包，安装版提供交互式升级向导，ZIP 版提供下载目录。上方公开下载的 0.0.3 仍需手动升级。详见 [客户端更新说明](docs/windows-preview.zh-CN.md#更新-menv-客户端)。

## MEnv 能做什么

| 使用场景 | 对应能力 |
| --- | --- |
| 了解电脑上已经装了哪些开发环境 | 扫描 PHP、Node.js、Python 和 MySQL 客户端，查看路径、版本和状态 |
| 为不同项目准备 PHP 版本 | 下载应用清单中可用的 PHP 构建，或登记已有的 `php.exe` |
| 选择当前使用的 PHP | 并行启用不同次版本，单独选择默认的 php 命令 |
| 在不同 PHP 下使用 Composer | 用 `composer` 跟随默认 PHP，或用 `composer83`、`composer85` 指定已启用分支 |
| 管理 PHP 扩展与配置 | 安装兼容的签名扩展、编辑 `php.ini` 并检查实际加载 |
| 保存并运行多个本地网站 | 在“网站管理 → 新增网站”中选择项目根、运行子目录、具体 PHP 和配置来源，检查并确认后保存或启动 |
| 检查外部 Web 配置 | 在“环境管理 → 工具 → Web 服务诊断”中按需只读检查 IIS、Apache 和 Nginx 常用配置位置 |
| 使用命令行或接入 AI 工具 | 提供 JSON CLI、本机 stdio MCP 和操作 Skill；写操作仍需确认 |

安装、登记和启用是不同操作：新安装或新登记的 PHP 默认未启用。
应用只维护自己的用户级环境入口。移除手动登记默认保留外部安装，永久删除外部专用目录需要另外选择并确认。

## 快速上手

### 1. 下载并打开

上方链接仍指向已发布的历史预览包。下述多命令、Composer、扩展管理、配置编辑、在线刷新和持久化网站管理需要使用新版程序。

- **EXE 安装包**：按安装向导完成当前用户安装，再打开 MEnv。
- **ZIP 程序包**：解压后双击 `MEnv.exe`。只有 `cxszn-menv.exe` 的旧版程序包中，双击该文件。电脑需已安装 Microsoft Edge WebView2 Runtime。

EXE 内嵌 WebView2 引导程序，缺少 Runtime 时仍需联网获取。ZIP 是免安装程序包，
新下载的 PHP 保存在客户端根目录的 `env\php\<完整版本号>` 下，启用的 `php.ini` 与该版本的 `php.exe` 同目录。状态、历史备份和命令入口仍按当前用户存放在 `%LOCALAPPDATA%\cxszn-menv`。请将整个程序包解压到长期使用且可写的目录，保留 `bin` 和 `docs` 的层级。

### 2. 找到或准备 PHP

打开左侧 **“环境管理”**。没有扫描历史时会自动进行首次扫描，之后可点击 **“重新扫描”**。

| 你的情况 | 操作 |
| --- | --- |
| 电脑上已经有 PHP | 点击“下载 PHP”右侧的“手动导入”，填写 `php.exe` 的绝对路径，验证版本和路径后确认导入 |
| 还没有需要的 PHP 版本 | 点击“下载 PHP”，选择可用构建，点击“下载并安装”，核对计划后“确认下载” |

点击 **“检查 PHP 更新”** 可联网查询 PHP 官方 Windows x64 NTS 正式版。桌面端默认在启动时检查，可在“环境管理”关闭。检查只读取版本信息。下载窗口按分支突出最新签名版，展开“历史版本”可选择旧补丁。官网已发布但尚未收录到签名清单的版本仅供查看。环境页分别显示最近环境扫描和上次官网更新检查的实际时间。

### PHP 补丁升级与回退

- 同一分支可以保留多个补丁，`php83` 同时只指向一个安装。托管版按主次版本、架构和 TS/NTS 分组。手动登记与外部检测的版本独立显示。
- 在当前版本行点击 **“升级”**，核对目标目录、配置和命令。例如从 8.3.35 升到 8.3.38，已启用的 `php83` 跟随切换，默认 `php` 仅在原来指向 8.3.35 时跟随。未启用的分支保持未启用。已有进程继续运行。
- 首次升级继承兼容的 `php.ini`，从签名清单重新取得兼容的受管扩展，验证后保留原启用状态。未启用且来源未核验或不兼容的扩展仅留在原安装目录。已启用的不兼容或无法核验的外部扩展会阻止升级。依赖旧目录的脚本、证书等请先放到共享目录并调整配置。切换到已安装版本或回退时，沿用目标原有配置和扩展文件。
- 默认保留旧版。展开 **“历史版本”** 可回退至上一版，无须下载。选择“更多 → 保留此版本”可隐藏清理入口。若不勾选“保留当前版本用于回退”，成功后还需单独确认卸载，取消卸载会保留两版。
- 升级、直接切换和回退都不改动已保存网站的 PHP 绑定。已停止的网站下次仍使用原安装；需要改用新版时，在“网站管理”中编辑该网站并确认。确认窗口会列出仍关联原安装的网站。

### 3. 安装位置、迁移和卸载

- 安装前核对弹窗中的完整目录。若 `MEnv.exe` 位于 `R:\App\Code_Tool\cxszn_menv`，PHP 8.6.1 将安装到 `R:\App\Code_Tool\cxszn_menv\env\php\8.6.1\php.exe`。目录不可写或已被占用时不会自动改装到其他位置。
- 新托管安装从发行包的 `php.ini-development` 模板创建版本目录内的 `php.ini`。旧托管版本可点击“迁移到客户端目录”。确认前处理遗留的 AppData 配置镜像，检查原目录和目标目录，并停止使用该安装的本地网站。迁移保留启用状态、默认命令及安装目录配置，同步更新已保存网站的 PHP 绑定，完成后清理原版本目录。历史备份留在 AppData，不随目录迁移。
- 托管 PHP 卸载前请核对进程名称和 PID，保存需要保留的文件。确认后会强制停止清单中的 PHP 进程，永久移除该版本目录及其中的 `php.ini`、安装日志和命令映射。其他版本、历史配置备份和操作审计记录保留。存在未处理的旧配置镜像时，须先在编辑器中处理，才能永久卸载。
- 手动 PHP 的“卸载”默认移除登记和 MEnv 关联项，原安装目录中的 `php.ini`、外部文件、进程及历史备份保留。若要删除整个专用版本目录，请先处理遗留配置镜像，再另选“永久删除外部 PHP 专用目录”，核对完整路径和进程后勾选并确认。仅检测、未登记的 PHP 不提供卸载。
- 卸载或仅移除登记前，确认窗口会列出关联网站（含已停止的网站）和适用的进程范围。已保存网站配置、项目目录和文件会保留，PHP 绑定标为失效，需重新选择安装。仅移除登记保留正在运行的进程，仍可在网站管理中单独停止。
- 若文件占用导致清理未完成，关闭相关进程后点击“重试清理”。不要手动删除临时目录或合并数据库。

### 4. 确认启用

在目标 PHP 行或其 **“更多”** 菜单中点击 **“启用”**，核对弹窗中的版本、路径和影响范围，再点击 **“确认启用”**。

- 第一次启用时，MEnv 同时设置 `php` 和版本命令。旧版已启用的记录可点击 **“更新命令”**，确认后补齐版本命令。
- 例如 `php83` 和 `php85` 可同时使用。若已启用 8.3.1，再启用 8.3.5，`php83` 将改用 8.3.5。原先默认的 8.3.1 也会随之更新。
- 点击已启用版本旁的 **“设为默认 php”**，可改变 `php -v` 命中的版本。点击 **“禁用”** 移除该版本的命令。若禁用的是默认版本，其他已启用的版本命令仍可用，MEnv 不会代选默认版本。
- 点击 **“扩展”** 或 **“php.ini”** 编辑安装目录中的同一份 `php.ini`。手动导入和仅检测到的第三方 PHP 也使用原安装目录的文件，不再向 AppData 创建配置副本。每次保存都需确认，修改第三方原件前还需单独确认对同一安装其他程序的影响，并先备份。缺少文件时，须额外确认后才创建。
- 缺少版本配置时，优先处理旧 AppData 配置，再读取安装目录中的 `php.ini-development`，不存在时才用 `php.ini-production`。模板通过安全检查后显示实际来源，确认后才创建，也可明确选择空白草稿。第三方安装仍需先确认外部写入影响。
- 旧托管版本缺少本地 `php.ini` 时可暂用旧 AppData 配置，编辑器会提示显式迁回安装目录。第三方安装不自动使用旧副本。两份都在时可比较差异，选择保留本地或使用旧配置。成功后旧镜像在原位置改名保留，历史备份不清理。已启用版本按需点击“更新命令”重新绑定，再在新终端核对 `php83 --ini`，已运行网站需重启后采用新配置。

### 管理 PHP 扩展

在“环境管理”的目标 PHP 行点击 **“扩展”**。列表区分内置、随包、第三方和来源未核验的本地 DLL。内置扩展不可停用。勾选修改 `php.ini` 草稿，点 **“保存配置…”** 并确认后才写入。点 **“检查实际加载”** 会启动所选 PHP 加载已保存配置。重新执行相关 PHP 命令，已运行的网站按需逐站重启。

托管或手动登记的 PHP 可按签名清单安装、升级或卸载扩展。每次核对目标和计划后确认，手动登记还须先确认会写入外部安装目录。仅扫描到的 PHP 需先登记才能变更扩展文件。安装后在相应 PHP 版本配置或网站独立配置内勾选扩展并单独保存。卸载前先停用引用并保存，MEnv 只卸载归属和内容核验通过的文件。

Windows PHP 8.3、8.4、8.5 x64 TS/NTS 提供 Imagick 3.8.1 签名构建。27 个 `CORE_RL_*.dll` 与所选 `php.exe` 同目录，其余 143 个包内文件放在该安装的 `ext\menv-imagick`。遇同名冲突会中止并保留外部原件，安装不改用户级或机器级 PATH。旧版已启用的 PHP 需先点“更新命令”再重新执行相关命令。Memcached 仍无一键安装入口。详细操作、外部启动所需的环境变量和清单到期规则见 [Windows 使用指南](docs/windows-preview.zh-CN.md#管理-php-扩展)。

### 5. 在新终端中验证

新开一个终端，执行：

```powershell
where.exe php
php -v
php83 -v
php85 -v
```

后两条要求已启用对应版本。用 `where.exe php` 核对实际优先级。机器 PATH 或其他工具可能先提供 `php`，禁用 MEnv 默认后也可能命中其他工具。已有进程继续运行，PATH 变更请在新终端验证。编辑器内新标签页可能继承编辑器启动时的环境，必要时重新打开编辑器后再验证。
桌面端已移除内嵌终端。可在 Windows Terminal、PowerShell 或命令提示符中验证以上命令。

### 使用 Composer

新版 Windows 包随附 [Composer 2.11.4](https://getcomposer.org/download/)。启用 PHP 7.2.5 或更高版本后，新终端可以直接运行 `composer -V`。已有的 PHP 在“环境管理”里点“更新命令”并确认，即可补齐 Composer。检查实际命令位置可用 `where.exe composer`。

同时启用 PHP 8.3 和 8.5 时，`composer83` 和 `composer85` 分别使用对应的 PHP。切换默认 PHP 只改变无后缀的 `composer` 和 `php`。在可信项目根目录执行 `composer83 install` 即可指定 PHP 分支，不影响其他项目。详见 [Windows 指南](docs/windows-preview.zh-CN.md#composer-命令)。

### 6. 保存和运行本地网站

左侧依次为 **“总览”“环境管理”“网站管理”“活动日志”**。总览显示已托管环境、已启用 PHP、已保存网站、运行中网站四项统计，并提供最多 3 个运行网站的打开、日志和停止操作。“网站管理”是新增网站的唯一入口。

1. 在 **“网站管理 → 新增网站”** 中选择项目根目录，例如 `D:\Sites\mall`。MEnv 按框架推荐相对运行目录，普通 PHP 可用 `.`，Laravel 等框架通常使用 `public`。可以修改项目内的相对路径，也可“恢复推荐”。实际访问目录会单独显示，可能暴露 `.env`、`.git` 或配置文件的目录会被拒绝。
2. 选择具体 PHP 安装和端口。历史安装、未启用安装也可选择，命令行默认 PHP 只用于预选。检查结果显示 PHP 版本约束、Composer 自动加载文件和入口。依赖尚未就绪时可先 **“仅保存”**，自行修复后重新检查。6000 等浏览器受限端口不能使用。
3. **“PHP 配置来源”** 常规只选默认的 **“PHP 版本配置”** 或 **“网站独立配置”**。第三方安装也使用前一个名称，并标明原目录来源。缺少版本文件时，可先创建或处理旧配置。旧版最小配置和没有项目字段的网站仍按原设置运行，进入编辑时需明确选择新的来源，才可保存。
4. 选择 **“仅保存”** 或 **“保存并启动”**，核对项目根、实际运行目录、PHP、配置来源、模式、端口和操作范围，再确认写入。编辑运行中的网站时，“仅保存”保留当前进程，需要重启的变更显示为待重启。“保存并重启”先保存，再停止当前实例并用新配置启动。启动失败也保留配置，可查看错误和可用日志后重试。
5. 网站页可搜索项目和运行目录，并按状态和具体 PHP 筛选。环境行的“关联网站／运行中”可跳到相应筛选，包含仍使用旧 PHP 的活跃实例。“另开端口”可为同一目录保存另一个独立网站。“移除配置”须确认，运行中时先停止该网站，项目目录、文件及外部独立配置保留。

在新增或编辑网站时，可到 **“Composer 扩展需求”** 点 **“手动检查扩展需求”**。检查读取 `composer.json` 的 `require`、`require-dev` 和 `composer.lock` 里的 `ext-*` 声明，识别为 Laravel 的项目还会检查 Laravel 12/13 官方列出的 13 项基础扩展。结果以所选 PHP 和配置实际加载的模块为准。检查不执行 Composer 或项目脚本。

选择网站独立配置后，可在实际 Web 目录之外的 `<项目根>\.cxszn_menv\php.ini` 创建或编辑配置。创建从当前版本配置原文复制，不覆盖已有文件，已有文件支持扩展开关和文本编辑，覆盖前先备份。每次写入都单独确认，其他自选 ini 一律只读。保存配置文件和保存网站是两次独立操作，取消网站表单不会撤销已确认的文件写入。同项目的多个网站可共用该文件，重启各站后生效。

网站“更多 → 忽略 php.ini 启动”只用于本次诊断。运行中会先确认停止当前实例，再以 `-n` 启动并标记“诊断模式”，不改变保存的来源。下次普通启动或重启按已保存配置运行。诊断只跳过 ini，仍检查项目路径、PHP 绑定、依赖和端口。

本地网站仅监听 `127.0.0.1`。自动模式为 Laravel 项目使用 PHP `-S` 配合项目内的官方框架 router，不执行 `artisan serve`，启动前需确认项目来源可信。其他项目使用 PHP 内置服务器。MEnv 不安装 Composer 依赖，也不修改用户环境变量。退出客户端会停止其启动的网站，下次打开仅恢复配置，不自动启动。具体范围见 [Windows 使用指南](docs/windows-preview.zh-CN.md)。

## 界面示例

以下为 **0.0.2 旧版真实程序截图，使用演示环境数据，仅供旧版参考**。
当前导航和网站管理入口以本文及实际界面为准。图中的路径、版本状态和活动记录不代表本机安装验收结果，下载清单以实际打开应用时为准。

### 总览：查看当前 PHP 与环境状态

旧版截图展示当时的 PHP、环境数量与近期操作；当前四项统计为已托管环境、已启用 PHP、已保存网站和运行中网站。

![MEnv 总览：当前 PHP 版本、环境数量与最近活动](./docs/images/menv-overview.jpg)

### 环境管理：区分安装来源、启用状态和健康状态（旧版截图）

PHP 可以选择版本启用；Node.js、Python 和 MySQL 客户端显示为“仅检测”。
当前手动导入入口位于“下载 PHP”旁；新增网站请前往“网站管理”。

![MEnv 旧版运行时列表，仅供旧版参考：PHP 版本管理与其他环境只读检测](./docs/images/menv-runtimes.jpg)

### 下载 PHP：先选择构建，再确认安装计划

清单显示版本、架构、TS/NTS、下载大小与维护状态。旧版会显示 legacy/EOL 提示，
所有下载均需确认安装计划，安装完成后仍保持未启用。

![MEnv PHP 下载清单：可用构建与旧版本风险提示](./docs/images/menv-php-catalog.jpg)

## 实现范围与预览版说明

MEnv 是 Windows 11 优先的多运行时开发环境管理器。`0.0.3` 当前是 unsigned developer preview，交付了 PHP 只读扫描/手动探测、Node/Python/MySQL client 只读扫描、HKCU PATH lease、app-owned shim、共享 Rust application service、Tauri NSIS current-user 安装包、ConPTY 结构化适配器、Ed25519 catalog 信任根/官方 PHP artifact 清单和安全安装器 adapter。Node/Python/MySQL 尚未接入安装、切换或 PATH 接管；macOS 仍只保留扩展契约。

安装后的 `bin\cxszn-menv.exe` 提供 JSON CLI，支持 `doctor`、`runtimes list`、`runtime scan/verify`、`catalog list --kind php`、`operation get/cancel` 及 `runtime add/enable/disable/set-default`。写操作仍须经过共享确认流程。

版本变更见 [CHANGELOG.md](./CHANGELOG.md)，正式发行前的待验事项见 [Windows 验收说明](./tasks/windows11-acceptance.md)。
当前仓库尚未声明开源许可证；本版本源码公开不等于授予生产、再分发或商用许可。
这是 `0.x` 预览 API，公共 JSON、CLI 和 MCP schema 仍可能在后续版本发生不兼容调整。
安全问题报告方式见 [SECURITY.md](./SECURITY.md)。

`0.0.3` 以 GitHub prerelease 形式交付，仍是未签名开发者预览版。下载
[EXE 安装包与 ZIP 程序包](https://github.com/cxszn/cxszn_menv/releases/tag/v0.0.3)，
使用说明见 [Windows 预览版说明](./docs/windows-preview.zh-CN.md)。catalog/GUI 完整回滚、
终端、干净机和正式发行门禁仍待完成；第三方声明见 [THIRD-PARTY-NOTICES.md](./THIRD-PARTY-NOTICES.md)。

## 已实现的边界

- PHP 探测使用绝对本地路径，解析版本、x64/x86、TS/NTS、`php --ini` 和健康诊断；支持 5.6–8.6 的版本模型，未验证的组合不会被标成可下载。
- PHP 配置页可编辑不超过 4 MiB 的 UTF-8 配置。格式检查不执行 PHP，勾选状态表示配置声明。实际加载可用 `php83 --ini` 和 `php83 -m` 核对。
- Windows 扫描已增加 Node.js 只读 RuntimeProvider：检查 PATH、常见 nodejs 目录和 nvm-windows 版本目录，探测版本/架构但不接管 PATH 或 nvm。
- Windows 扫描也增加 Python 只读 RuntimeProvider：检查 PATH、`PYTHONHOME`、常见 Python 目录并区分 `python.exe`/`py.exe` launcher，探测版本/架构但不接管 `py.exe`、venv 或 PATH。
- Windows 扫描也增加 MySQL/MariaDB client 只读 RuntimeProvider：仅执行本地 `mysql.exe --version`，不连接服务、不启动服务、不访问数据目录。
- 扫描默认为只读，状态分离为 availability、ownership、activation、health 和 operation；手动路径只登记元数据，不复制、覆盖或删除原文件。
- 首次启动在没有历史扫描记录时自动执行一次只读环境扫描；之后保留空环境结果，不反复扫描或自动接管外部运行时。
- Tauri 面板已支持手动登记 PHP：绝对路径验证后必须确认 plan，新登记默认为 manual/disabled；已有同路径记录的启用状态会保留，不会因登记修改 PATH 或外部文件。
- 手动登记会写入共享 operations 审计记录，使用 plan id 和幂等 key，重试不会重复登记。
- catalog PHP 安装成功后同样写入 `install` operation，活动日志和状态快照可追踪安装结果。
- catalog 安装失败会返回明确的 `HASH_MISMATCH`、`SIZE_MISMATCH`、`ARCHIVE_REJECTED`
  或 `DOWNLOAD_FAILED` 等错误码，不会统一伪装成平台错误。
- 变更统一走 `plan → host-issued confirmation token → apply`，有 plan hash、过期、actor、幂等 key 和操作状态；CLI/MCP 共享稳定 envelope。MCP 本身不从模型文字生成 token。
- PHP 下载计划在桌面重启后可恢复未过期的确认对话框；恢复过程只读，不会绕过用户确认自动下载。
- MCP 仅本机 stdio，stdout 只输出 JSON-RPC；当前工具不暴露任意 shell、URL 下载、artifact 安装或文件删除。Skill 随源码提供并通过静态校验，尚未证明已被 Codex runtime 自动发现。
- `catalog/trust/runtime-root.json` 和 `catalog/manifests/php-windows-official.json` 是可审计的静态签名清单；`pnpm catalog:verify` 只生成不写盘的下载计划。
- 当前 catalog 收录 PHP 8.6.1、8.5.14、8.4.29、8.3.38、8.2.37，保留 8.2.34、8.3.35、8.4.26、8.5.11，以及标记为 EOL/legacy 的 8.1.34、8.0.30、7.4.33；5.6 和更老的 7.x 因缺少可验证官方 x64 artifact 暂不显示为可下载。
- `crates/platform-windows/src/install.rs` 的 adapter 已实现固定来源、大小/SHA、Zip 安全检查和原子目录发布契约；Tauri GUI 已接入 PHP catalog 列表、确认计划和安装动作，安装完成仍保持 disabled，不附带 PHP、Node、MySQL 或 Python 二进制。
- PHP 默认命令和版本命令使用客户端的 `bin\cxszn-menv.exe` 作为启动器来源。每个命令独立转发到登记的 `php.exe`，保留原始参数及退出码。
- 内嵌 PowerShell 终端启动时会读取当前共享 PATH lease 快照，显式注入新会话环境；已有会话不会热切换。
- 桌面端通过原生计划执行托管 PHP 补丁升级和回退。版本切换与历史清理分别确认，详见 [ADR-0020](tasks/ADR-0020-php-patch-upgrade.md)。
- Windows bundle workflow 故意产出 unsigned NSIS developer artifact；本机安装/启动/卸载 smoke 已通过，不能据此宣称 SmartScreen 或发行商信任。NSIS 内嵌 WebView2 bootstrapper，安装时仍需要网络；完全离线安装包尚未纳入。
- Windows NSIS 默认安装目录名称为 `cxszn_menv`；显示名称仍为 `MEnv`。用户可以选择其他本地目录，例如 `R:\App\Code_Tool\cxszn_menv`。

## 当前验证边界

本机已验证 Node/pnpm、Rust/Cargo、Visual Studio MSVC；`cargo check/test/clippy`、隔离状态全量测试、HKCU PATH/shim roundtrip 和 unsigned NSIS 构建/既有 smoke 均有证据。Rust/Tauri 环境状态和 PHP install plans 默认使用 `%LOCALAPPDATA%\\cxszn-menv\\state-rust.sqlite3` 的 SQLite/WAL adapter，并从旧 JSON 文件迁移；安装 journal 仍以 JSONL 作为恢复源并镜像到 SQLite 审计表，统一 journal 事务和完整崩溃恢复仍未完成。GUI-subsystem ConPTY child I/O、输出上限和 wait/shutdown 已在 Win11 x64 通过；console-host child-I/O 用例因宿主输出竞态保持 ignored。七个 PHP catalog artifact 的 adapter live 安装已通过，Tauri GUI 回滚和用户可见验收仍未通过。

## 开发命令

```powershell
pnpm install
node scripts/catalog/prepare-composer.mjs
pnpm test
pnpm typecheck
pnpm build
```

首选验证命令是 workspace 命令：

```powershell
pnpm test
pnpm typecheck
pnpm build
pnpm lint
pnpm validate:contracts
pnpm catalog:verify
```

如果本机 pnpm registry 或 workspace 链接异常，当前工作区还保留以下仅供本机
排障的直接验证命令；其中 `node_modules/.ignored` 是本机依赖布局，不是发布契约：

```powershell
node node_modules/.ignored/vitest/vitest.mjs run --reporter=dot
node node_modules/.ignored/typescript/bin/tsc --noEmit --typeRoots node_modules/.ignored/@types -p packages/core/tsconfig.json
node node_modules/.ignored/typescript/bin/tsc --noEmit --typeRoots node_modules/.ignored/@types -p packages/cli/tsconfig.json
node node_modules/.ignored/typescript/bin/tsc --noEmit --typeRoots node_modules/.ignored/@types -p packages/mcp/tsconfig.json
npm --prefix apps/desktop run build
.\\.agents\\skills\\cxszn-menv-operator\\scripts\\validate-contract.ps1 -RepoRoot .
node node_modules/.ignored/tsx/dist/cli.mjs packages/mcp/scripts/validate-contracts.ts
```

上述 workspace 验证已取得：TypeScript/Vitest 测试、Core/CLI/MCP 类型检查、桌面端和 Tauri 前端 Vite build、CLI lint、catalog/Skill validator、8 个 MCP 工具 schema，以及 Windows MSVC `cargo check/test/clippy`。Windows 11 HKCU PATH/shim、ConPTY child I/O 和 unsigned installer smoke 有实机证据；artifact 安装回滚和完整 GUI 用户验收仍未取得证据。

安全和协作规则见 [AGENTS.md](./AGENTS.md)。
