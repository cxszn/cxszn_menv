# ADR-0022 Windows 本地 PHP 服务与只读 Web 服务诊断

多网站版本的服务数量、恢复查询、日志授权和目录保护以 [ADR-0023](ADR-0023-windows-php-multiple-sites.md) 为准。本记录保留初版约定。

## 入口与范围

可用 PHP 版本行的“更多 → 启动本地服务”绑定该行运行时 ID。启动前显示版本和可执行文件。用户选择网站根目录和端口，点击“启动服务”后才会创建进程。当前范围为每个客户端进程一个内置服务。总览和运行时页面共享状态，切换选中行、默认命令或移除手动登记后仍使用实际启动时的服务 ID 和版本。不可用或已报告故障的 PHP 不提供启动操作。

外部服务诊断位于“运行时 → 工具”。首次打开仅显示未检查，用户主动检查后返回 IIS、Apache 和 Nginx 各自的配置线索。不会自动运行、修改配置、安装软件或重启外部服务。CLI 和 MCP 不增加服务控制能力。

## 原生命令

所有命令沿用原有响应结构。下表按桌面端使用的字段名列出。对象示例和校验见 [Web 服务契约](../crates/application/schema/native-web-service.schema.json) 及[正反例](../crates/application/schema/fixtures/native-web-service.cases.json)。

| 命令 | 输入 | 成功结果 |
| --- | --- | --- |
| `choose_php_docroot` | 无 | 原生文件夹选择结果，取消为 null |
| `php_server_start` | `request` 绑定 runtimeId、docroot、host、port | serverId、runtimeId、version、docroot、endpoint、logPath |
| `get_current_php_server` | 无 | 当前服务信息，未运行时为 null |
| `php_server_status` | serverId | 对应服务进程是否仍在运行 |
| `open_php_server` | serverId | 使用系统默认浏览器打开该服务，成功返回 null |
| `read_php_server_log` | serverId | 最近一次服务日志文本 |
| `php_server_stop` | serverId | 停止并回收该服务，成功返回 null |
| `diagnose_web_servers` | 无 | 按服务返回 server、detected、checkedPaths、configPaths、phpReferences、readErrors、warnings |

启动失败且已经产生日志时，错误对象附带 `server_id`。端口冲突使用 `PHP_SERVER_PORT_IN_USE`，已失效的服务控制请求使用 `PHP_SERVER_NOT_RUNNING`。选择目录和打开地址不提供通用文件、命令或 URL 执行接口。

## 生命周期

原生端根据运行时 ID 解析 PHP 路径。使用本机绝对路径、固定的 `-n -S 127.0.0.1:<端口> -t <网站根目录>` 参数和普通用户权限。兼容请求中的 localhost，实际监听固定为 127.0.0.1。仅接受 1024–65535。拒绝相对路径、根目录和重解析点。挂起创建子进程，加入关闭句柄即回收进程树的 Windows Job Object 后恢复，不打开控制台。

启动前检查监听冲突，启动后最多等待 5 秒，只有新进程仍存活且指定回环端口属于其 PID 时才报告成功。端口冲突不会终止占用者。启动失败、停止或客户端退出会释放自身进程。启动成功只证明进程监听，不保证项目业务页面可用。启动时不加载 php.ini，依赖扩展的应用需要另行核对。

网页视图重载时查询本客户端现有服务。运行时每 2 秒按 ID 查询一次原进程句柄，避免请求重叠和旧结果覆盖新服务。状态查询出错时显示状态未知，恢复查询失败可重试。停止失败时保留操作入口。迁移仍检查该版本的运行状态，真正卸载按原有进程清单另行确认。

服务日志位于用户数据根的 `logs\php-server`。仅记录服务生命周期、启动失败原因及退出信息，不转储原始标准输出、错误流、HTTP 请求或用户配置。界面只允许查询当前客户端最近一次服务日志，读取上限为 8 KiB。

## 外部诊断

只读固定候选位置的本地常规文件，每个文件检查前 512 KiB。读取失败与截断会分别反馈，单个文件失败不阻断其他结果。引用摘要仅保留配置路径、行号与类别，配置值和凭据不返回桌面。结果包括直接配置中的 PHP/FastCGI 线索，不追踪 include，不推断运行状态及生效配置。
