# Tauri host

`src-tauri` is the Windows desktop composition root. The Vue panel lives in
`apps/desktop` and is deliberately kept as a separate frontend package so it
can be type-checked and previewed without a Rust toolchain.

Tauri uses the same panel in development and packaging:

- dev: `pnpm --dir ../desktop dev` on port `1420`
- build: `pnpm --dir ../desktop build`
- static frontend: `../../desktop/dist`

On a Windows host with Rust/MSVC installed, run `node scripts/catalog/prepare-composer.mjs`
from the repository root before `pnpm --dir apps/tauri bundle:windows`. The bundle hook
verifies the prepared PHAR offline. For local Cargo builds, prepare it before building
to exercise Composer commands. When no cache exists, Cargo compiles without downloading it.
See [ADR-0028](../../tasks/ADR-0028-composer-commands.md).

Open `MEnv.exe` for the desktop app. In an installed or extracted package,
the JSON CLI is under `bin`. Both executables resolve the same client root.
Raw Cargo builds keep the binaries side by side. From the package root, run

```powershell
.\bin\cxszn-menv.exe doctor --json
.\bin\cxszn-menv.exe runtimes list --json
.\bin\cxszn-menv.exe runtime scan --json
.\bin\cxszn-menv.exe runtime verify --family php --path R:\\App\\Env\\php\\php8.5.11\\php.exe --json
.\bin\cxszn-menv.exe runtime add --family php --path R:\\App\\Env\\php\\php8.5.11\\php.exe --json
.\bin\cxszn-menv.exe catalog list --kind php --json
.\bin\cxszn-menv.exe change plan --action enable --family php --runtime-id <id> --json
.\bin\cxszn-menv.exe runtime set-default --family php --runtime-id <enabled-id> --json
.\bin\cxszn-menv.exe change plan --action backup-ini --family php --runtime-id <id> --json
.\bin\cxszn-menv.exe change confirm --plan-id <id> --json
.\bin\cxszn-menv.exe change apply --plan-id <id> --confirmation-token <token> --idempotency-key <key> --json
.\bin\cxszn-menv.exe operation get --id <operation-id> --json
.\bin\cxszn-menv.exe operation cancel --id <operation-id> --json
```

Write operations remain behind the shared confirmation-bound application
service and are not exposed as arbitrary shell commands or `--yes` bypasses.
`change confirm --json` now requires Windows console input and a visible console
stderr prompt. Inspect the displayed plan and enter `approve <full-plan-UUID>`.
Other input, EOF, pipes or file-redirection of input/prompt refuse issuance;
stdout remains a single JSON envelope. The nonce must actually have been issued
by the shared service: matching fields or an arbitrary nonempty string are not
sufficient. Windows stores only its SHA-256 and bound metadata in SQLite so
separate confirm/apply processes can validate it. Token debug formatting is
redacted. Old unrecorded tokens need fresh approval, without deleting old plans.
This console check is not proof of human identity or protection against software
controlling a real terminal. See `tasks/ADR-0016-native-issued-confirmation.md`.
Manual registration approval displays the full verified runtime, and its digest
binds that payload. Old unbound registration plans must be generated again.

The desktop can cancel a PHP install plan before installation starts. Cancellation
is durable and idempotent; stale callers cannot apply a cancelled plan. Started
plans return `OPERATION_NOT_CANCELLABLE`. On an error, “关闭（保留计划）” only
dismisses the dialog and preserves the plan. This does not interrupt an active
download. See `tasks/ADR-0017-pending-install-plan-cancellation.md`.

CLI environment snapshots redact individual PATH entries while retaining lease
state and hashes; the GUI/internal service keeps the full path list for PATH
operations.

Native PHP ini backup plans carry `backupSource.path` and `backupSource.sha256`
in the approved plan hash. Input is limited to 4 MiB. Generic core apply rejects
this action; the dedicated shared application method uses a typed backup store,
flushes and verifies a new artifact before recording success. It never edits
the source. A failure after creation returns `BACKUP_RECOVERY_REQUIRED` with a
retained path and `retryable=false`; inspect that artifact and create a new
plan instead of deleting or overwriting it automatically. Completed retries
verify the original artifact. Older unbound backup plans must be regenerated;
old operations without `planHash` remain readable but cannot be replayed.
See `tasks/ADR-0015-ini-backup-effect-and-recovery.md` and
`crates/application/schema/native-change-plan.schema.json`. This native action
is not automatically available in the TypeScript CLI or MCP tool contract.

## PHP installation configuration

正常配置来源改为 `php.exe` 同目录的 `php.ini`。新托管安装从 `php.ini-development` 模板生成该文件。手动登记和只读检测到的第三方安装也读取原安装目录，不再向 AppData 新建活动配置副本。规则见 [ADR-0026](../../tasks/ADR-0026-php-installation-ini.md)。

配置编辑器对第三方原件默认只读，先经“启用本次编辑…”和“允许本次编辑”核对外部影响，普通保存仍需计划及确认。覆盖已有文件前先备份，缺失时另外确认创建。计划绑定当前原件与待处理镜像，签发和应用时复核，不能用仅针对旧副本的批准覆盖外部文件。备份继续写入用户数据根下的 `backups\php-ini`，文件操作不清理历史备份。

版本文件缺失时优先处理旧镜像，再从安装目录查找 `php.ini-development`，仅在不存在时查找 `php.ini-production`。模板须通过本机普通文件、读取上限和文本等安全校验，界面与创建计划显示来源，不能在模板无效时静默跳到另一个模板。用户也可明确从空白草稿创建。读取和载入草稿不写入文件，第三方目标仍需额外确认外部影响。

安装目录缺少 `php.ini` 时，托管安装可暂时使用旧 AppData 镜像，第三方不自动回退。编辑器经“核对旧配置…”展示差异，允许保留本地配置或用旧配置替换。处理成功后，旧镜像在原位置改名保留，后续不再作为活动配置。已改名镜像和历史备份继续保存在 AppData。

CLI 和网站的版本来源优先解析安装目录配置。旧命令绑定须按提示更新，已有 PHP 进程不会切换配置，运行网站须重启。显式 `-n` 和站点 `custom` 独立配置保持原行为。

## PHP 扩展管理

“环境管理”的目标 PHP 行可打开“扩展”。`list_php_extensions` 默认以 `-n` 探测内置模块。界面结合安装目录与签名清单显示随包、第三方和来源未核验的本地 DLL。“检查实际加载”才用所选 PHP 加载保存的 ini。勾选只改草稿，按现有 ini 规则单独确认保存，重启已有进程后生效。

桌面端通过 `plan_php_extension`、`issue_confirmation_token` 和 `apply_php_extension` 管理托管或手动登记的 PHP 扩展文件。计划按 PHP 版本、架构、TS/NTS 和编译器匹配签名构建，每次确认后才应用。手动登记还须先确认外部写入影响。仅扫描到的 PHP 只可查看 DLL。启用须在实际使用的版本或网站独立 ini 中单独勾选并确认。升级和卸载仅处理归属及内容核验通过的文件，卸载前先停用版本及引用该扩展的网站配置并保存。扩展文件操作不主动停止进程。

Imagick 3.8.1 有 Windows PHP 8.3、8.4、8.5 x64 TS/NTS 签名构建。每包 27 个 `CORE_RL_*.dll` 放在所选 `php.exe` 同目录，另外 143 个包内文件和单独的归属记录放入 `ext\menv-imagick`。同名冲突会中止并保留外部原件，安装过程不改用户级或机器级 PATH。Memcached 仍无一键安装入口。

启动时，MEnv 的 PHP、Composer 命令和正常网站入口为所选 PHP 核验已安装的 Imagick 文件，并向对应进程设置 `MENV_IMAGICK_DIR`、`MAGICK_CODER_MODULE_PATH`、`MAGICK_FILTER_MODULE_PATH` 和 `MAGICK_HOME`。非 ASCII 安装路径的 ini 声明使用 `${MENV_IMAGICK_DIR}\php_imagick.dll`。绕过 MEnv 启动 PHP 需自行设置进程环境。旧版已启用的 PHP 需先“更新命令”。保存后重新执行相关 PHP 命令，已有网站需单独重启。清单到期阻止新的文件管理操作，启动时仍核验已安装的 Imagick。详见 [ADR-0029](../../tasks/ADR-0029-php-extension-management.md)。

## PHP file operations

The desktop derives `env\php\<version>` from the running executable and shows
the resolved directory before installation. `plan_php_files` accepts a runtime ID,
`migrate` or `uninstall`, and an idempotency key. Manual PHP removal also requires
`manualRemoval`. The default choice `unregister` retains the installation and
running processes. The separate `delete-directory` plan requires explicit
approval of the external directory and the listed processes. The host verifies the source and
issues a confirmation before `apply_php_files`. `retry_php_cleanup` takes only
the operation ID of an already committed change. No file-management command is
exposed to MCP or the JSON CLI. See `tasks/ADR-0019-client-php-files.md`.

迁移旧安装目录或永久卸载前，存在尚未处理的 AppData 配置镜像时会拒绝继续，须先在配置编辑器完成选择。版本目录迁移包含其 `php.ini`，历史备份留在用户数据根。永久卸载会删除安装目录中的配置，但不清理历史备份或已改名的旧镜像。仅移除第三方登记保留原安装配置和进程。

## PHP patch upgrades

The desktop calls `plan_php_upgrade` with a managed runtime ID, an idempotency
key and either a signed artifact ID or the previous runtime ID for rollback.
The host revalidates the plan at `issue_confirmation_token` and again at
`apply_php_upgrade`. Removing a previous version requires a separate uninstall
plan and confirmation. See `tasks/ADR-0020-php-patch-upgrade.md`.

首次升级会在升级计划中列出扩展处理方式，从签名清单重新取得兼容受管构建并验证加载，保留原启用状态。未启用但无法核验或不兼容的 DLL 仅留在原安装目录。已启用的不兼容或无法核验的扩展会阻止操作。已安装的目标和回退版本沿用自己的配置和 DLL，应用升级计划不会覆盖这些文件。

Upgrading, switching or rolling back PHP does not change a saved website's
installation binding, including stopped websites. File migration updates those
bindings to the migrated installation. Uninstalling PHP or removing its
registration retains the saved website records and project files, marking the
binding invalid instead of selecting another PHP installation. Registration-only
removal keeps existing processes alive, with stop and log actions still available
in website management. Confirmation shows associated websites, including stopped
ones, and the applicable process scope.

The desktop no longer registers the embedded PowerShell session commands.
The external JSON CLI and the PHP command launchers remain available.

## Saved local PHP websites

The panel navigation is 总览, 环境管理, 网站管理 and 活动日志. The overview shows
managed environments, enabled PHP installations, saved websites and running
websites, plus shortcuts for at most three live websites. Environment rows link
to website management filtered by the concrete PHP installation. They do not
create websites; 网站管理 → 新增网站 is the sole creation entry. External Web
configuration diagnostics remain under 环境管理 → 工具.

编辑器分别保存项目根和相对运行目录。`.` 表示项目根，`public` 等相对路径表示实际 Web 目录。`inspect_php_site_project` 只读识别框架、推荐目录、PHP 版本约束、Composer 自动加载文件和运行入口，不执行项目脚本或安装依赖。用户可覆盖推荐目录，原生端仍校验项目边界、敏感文件和受保护目录，拒绝公开 `.env`、`.git`、`composer.json`、`php.ini` 等入口。6000 等浏览器受限端口不可使用。

“手动检查扩展需求”调用 `check_php_site_extensions`，按当前表单的 PHP 和已保存 ini 探测实际加载。它核对 `composer.json` 的 `require`、`require-dev` 及 `composer.lock` 中依赖包声明的 `ext-*` 要求，识别为 Laravel 时同时检查 Laravel 12/13 官方列出的 13 项基础扩展。检查不执行 Composer 或项目脚本。配置修正后可重新检查，已有网站须重启后才会读取修正后的配置。

具体 PHP 安装可以是可用的历史或未启用安装，CLI 默认仅用于新增时预选。新建、编辑和移除仍经过计划、摘要确认和 apply。摘要列出项目根、实际运行目录、PHP、运行模式、配置来源和端口。`list_php_sites` 读取用户级 SQLite 记录，`plan_php_site` 和 `apply_php_site` 处理确认写入。持久化契约见 [ADR-0024](../../tasks/ADR-0024-saved-websites.md)，项目和配置边界见 [ADR-0025](../../tasks/ADR-0025-website-projects.md)。

常规表单只提供默认的“PHP 版本配置”与“网站独立配置”，分别对应 `version` 和 `custom`。第三方也使用“PHP 版本配置”名称，另标明原安装来源及写入影响。版本来源优先读取安装目录 `php.ini`，仅托管版在缺少本地文件时可暂用旧镜像并提示迁移。`version` 和 `custom` 用 `-c` 指定实际文件。旧 `minimal` 与没有 `project` 的记录保留原目录、模式和 `-n` 行为，进入编辑时必须明确选择新的来源，不自动代选。新规则见 [ADR-0027](../../tasks/ADR-0027-website-ini-diagnostics.md)。

`custom` 可选项目固定配置或其他现有本机 `.ini`。只有从项目根派生的 `.cxszn_menv\php.ini` 允许逐次确认创建或编辑，且实际运行目录必须是项目内的安全子目录，目标须在所有已保存及活动网站的 Web 根与 MEnv 程序、数据目录之外。读取、生成计划、签发和应用都重建该范围，拒绝越界或重解析点。其他自选路径一律只读，不能借编辑器写入。

项目配置缺失时只能从当前可用版本配置原文创建，计划显示来源和目标，创建不覆盖已有文件。已有项目配置复用扩展开关与文本编辑，覆盖前先备份，每次保存仍须确认。文件保存与网站配置提交分开，取消网站表单不撤销已经确认的文件写入。同一项目的多站可共用该文件，分别重启后读取新配置，移除网站保留该文件。

“更多 → 忽略 php.ini 启动”是单次诊断动作，不保存为 `iniMode`。运行中须确认停止已核对的当前实例，随后仅本次以 `-n` 启动并标记 `diagnostic`。下一次普通启动或重启回到已保存配置。诊断只跳过 ini 加载，项目路径、PHP 绑定、敏感目录、依赖、入口和端口检查继续执行，不能借此绕过其他启动限制。

自动模式对 Laravel 使用 PHP `-S` 加项目内的 `vendor/laravel/framework/src/Illuminate/Foundation/resources/server.php`。它不执行 `artisan serve`。显式 Laravel 模式还要求框架 router 和公开目录的 `index.php`，启动前确认项目来源可信。其他模式使用 PHP 内置服务器。旧记录缺少项目字段时继续使用原实际目录、PHP 内置模式和 `-n`，不静默切换运行方式或配置。

依赖或版本检查未就绪时可仅保存，修复后重新检查，启动时再次校验。路径、端口或 ini 来源错误不能通过仅保存绕过。运行中仅保存保留当前进程，项目、目录、PHP、模式、配置或端口变更显示为待重启。保存并重启先保存，再停止该实例并启动新配置，停止失败不会另起进程。启动失败保留配置和可用日志，移除网站保留项目及外部 ini。重开客户端恢复配置，不自动启动网站。MEnv 不修改用户环境变量。

The desktop runs one independent loopback process tree per site. Several
sites can share a PHP installation or serve the same directory on different
ports. The host checks the listening PID before reporting startup and keeps
the executable, runtime version, port and server ID bound to each instance.
All sites bind only to `127.0.0.1`. PHP configuration follows the explicit source
above. There is no hosts management or automatic startup.
`list_php_servers` returns all running sites in startup order.
`get_current_php_server` remains available for callers expecting the first site.
The desktop opens sites and queries lifecycle logs by service ID.
See [ADR-0023](../../tasks/ADR-0023-windows-php-multiple-sites.md) for lifecycle
and directory protection, and [ADR-0022](../../tasks/ADR-0022-windows-web-services.md)
for external configuration diagnostics.

## Windows installer

The Windows bundle is an NSIS installer configured for `currentUser` mode. It
installs under the user's local application data directory and does not request
machine-wide elevation. The default folder name is `cxszn_menv`; a user can
still choose another local installation directory such as `R:\App\Code_Tool\cxszn_menv`.
The bundle target is intentionally limited to `nsis`
until the Windows acceptance gate covers other targets.

The configuration reads its version from `apps/tauri/package.json`, so the
package version and installer version cannot silently diverge. The checked-in
icon source is `src-tauri/icons/menv.svg`; generated PNG/ICO variants are
required inputs to the bundler.

CI currently produces an explicitly **unsigned** NSIS artifact. No certificate,
private key, or signing command is stored in this repository. A signed release
must add a protected certificate workflow and a separate release approval gate;
the unsigned CI artifact must not be presented as a trusted Windows release.

The Vue panel uses the Rust application service when running inside Tauri. It
scans local PHP, Node.js (including nvm-windows version directories), Python,
and MySQL/MariaDB client paths, and after the confirmation flow enables the
app-owned HKCU shim/PATH lease for PHP only. Existing terminals must be
reopened after a change; the current process environment is intentionally not
hot-swapped. Node, Python, and MySQL discovery are read-only in this slice and
do not take over external managers or services.

Unexpired PHP download plans are restored from the user-scoped plan file after
desktop restart. Restoration only repopulates the confirmation dialog; the
download remains blocked until a new user confirmation token is issued.
