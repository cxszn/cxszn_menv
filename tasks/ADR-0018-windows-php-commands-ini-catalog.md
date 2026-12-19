# ADR-0018 Windows PHP 多版本命令、专属配置和官方版本发现

## 范围

适用于 Windows x64 开发者预览构建。补充 ADR-0014 至 ADR-0017。原生桌面和原生 CLI 共用 Rust application，TypeScript CLI 与 MCP 保留各自已有的动作和存储契约。未增加 MCP 文件编辑或下载安装权限。

## PHP 命令

- 受支持的 PHP 本地探测上限扩至 8.6。每个已启用的主次版本对应一个命令，例如 `php83`。不同补丁、路径或 TS/NTS 构建争用同一命令。确认启用另一个构建时，仅替换该命令，原构建文件保留。
- 首个启用的 PHP 默认提供 `php`。`set-default` 只接受已启用版本。已有 `switch` 仍可显式启用目标并设为默认，保留其他次版本。替换默认分支时 `php` 跟随。禁用默认只释放 MEnv 的默认映射和该安装的版本映射，不自动选其他版本。
- `pathLease.phpCommands` 存储命令到运行时 ID 的映射。`enabled` 指用户 PATH 中仍需保留 MEnv 的 bin，`runtimeId` 是可空的默认版本 ID。旧快照没有此映射时按已有默认入口读取。首次“更新命令”或其他明确确认的命令变更负责发布版本命令。读取和扫描不会重写用户 PATH 或旧启动器。
- `phpCommands` 预览列出受影响命令、替换项、变更前后默认值、最终映射及用户 PATH 摘要。确认绑定包含预览，apply 持锁重新计算。旧版缺少预览的未执行计划须重建。`native-change-plan.schema.json` 与 `scripts/validate-native-contracts.ps1` 覆盖该契约。
- 每个命令由独立的 `.exe` 和 `.target` 转发到原始 `php.exe`。统一使用控制台启动器，避免同盘硬链接改变 DLL 查找位置。只把 MEnv 的 bin 放到用户 PATH 首位，保留第三方项目及其顺序。外部终端可能优先命中机器 PATH 或 shell 自己的别名。新建内置终端合并进程环境。运行中的 PHP 不会被终止。
- 保存状态前保留命令文件备份，PATH 写入、读回、通知或 SQLite 提交报错时恢复原命令和本次变更的 PATH。遇到外部并发编辑不强行覆盖。该机制覆盖同步失败，不保证进程异常退出时的跨文件原子性。

## 配置和备份

- 专属配置按实际安装路径区分。`read_php_ini` 优先读专属文件，再读探测到的外部来源。无来源时允许从空配置开始。`extensions` 仅枚举本版本 ext 下符合约束的 PHP DLL，勾选只代表配置中的声明。配置编辑与格式检查不执行 PHP 或扩展。
- `plan_php_ini_save` 绑定运行时、已有来源和文件摘要、目标及配置正文摘要。`issue_confirmation_token` 复核来源，`apply_php_ini_save` 再次核对内容和已签发的确认。通用 apply 拒绝 `save-ini`。配置正文只通过读写请求和内存草稿传递，不进入计划、日志或操作表。
- 仅接受最大 4 MiB 的 UTF-8 文本。写入已有来源前先创建并校验备份。同目录临时文件写入、刷新和读回后再发布。配置文件发布和 SQLite 记录仍为两个步骤，失败会保留可恢复的文件并报告路径。手动登记和受管 PHP 安装本身均不改写。
- MEnv 启动器仅对目标子进程指定 `PHPRC`。显式 `-n` 和 `-c` 仍由 PHP 处理。旧版启动器需要先“更新命令”。直接使用外部 PHP、已运行的进程和外部 Web Server 不会自动采用这份配置。

## 在线版本与桌面入口

- `list_php_catalog` 离线读取内置签名清单。用户点“重新读取”时，`refresh_php_catalog` 仅访问 [PHP Windows 正式版索引](https://downloads.php.net/~windows/releases/releases.json)，禁用重定向、限制为 10 秒和 512 KiB，取 x64 NTS 正式版并按版本排序。未签名条目标记 `officialOnly=true` 和 `available=false`，不能生成安装计划。联网失败保留已加载列表。
- 签名清单修订 3 沿用既有开发公钥，新增 8.6.1、8.5.14、8.4.29、8.3.38、8.2.37。稳定分支使用官方归档路径，避免新补丁发布后旧地址失效。运行时不生成签名，必须更新可信清单后才能安装未来的新增条目。
- `MEnv.exe` 是 GUI 子系统程序，后台探测使用 `CREATE_NO_WINDOW`。同目录下 `cxszn-menv.exe` 保留控制台子系统承担 CLI 和 PHP 命令转发。新安装快捷方式指向 GUI。保留旧 CLI 无参数启动 GUI 的兼容行为，直接双击控制台文件仍可能看到窗口。
