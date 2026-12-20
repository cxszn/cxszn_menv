# ADR-0028　Composer 与 PHP 命令同步

本决定扩展 [PHP 命令映射](ADR-0018-windows-php-commands-ini-catalog.md)、[客户端布局](ADR-0021-windows-client-layout.md) 和 [安装目录配置](ADR-0026-php-installation-ini.md)。范围为 Windows 桌面端及共用同一应用层的原生命令行。

## 来源与发布

随包提供一份原版 [Composer 2.11.4](https://getcomposer.org/download/)。构建准备脚本检查开发清单签名、信任根、有效期、版本、平台、来源和撤销状态，限制下载大小并禁止跳转，校验大小、摘要及 [官方正式版签名](https://composer.github.io/pubkeys.html)。构建时使用已验证缓存。桌面启动、扫描、启用和命令执行均不隐式下载 Composer。分发包保留原始 PHAR 内的许可和第三方声明。

安装器及免安装包将组件置于客户端的 `bin\composer.phar`。安装器检查目录、既有组件的安装位置记录及文件占用。没有对应安装记录时不得覆盖同名文件。普通 Cargo 测试在没有下载缓存时仍可构建，使用 Composer 前须准备缓存。

## 命令与兼容性

- [命令计划](../crates/application/schema/native-change-plan.schema.json) 和持久化的 `pathLease.phpCommands` 共用命令到运行时 ID 的映射。`command` 保持 `phpXY`。按 [官方运行要求](https://getcomposer.org/doc/00-intro.md#system-requirements)，PHP 至少为 7.2.5 才增加成对的 `composerXY`，只有当前默认 PHP 满足要求才提供 `composer`。不会替用户另选默认。
- 同分支补丁、迁移和回退沿用已有 PHP 命令变更逻辑。只移除时按实际已发布记录删除关联命令，不尝试升级或补发其他分支的命令。旧记录读取时不虚构 Composer。用户可在环境管理中确认“更新命令”。旧版未执行计划若与当前计算结果不符，须重新生成。
- 用户确认后，全部 Composer 命令在 MEnv 用户命令目录共用一份 `composer.phar`。副本由现有命令文件事务发布，提交失败时回滚。每条 Composer 记录绑定实际 PHP 和预期发行摘要，旧件须匹配记录才能替换。最后一个 Composer 绑定移除时清理这份副本。命令可在客户端移动或卸载后独立使用，前提是所选 PHP 安装仍在。安装器不接管用户 PATH 或现有租约。
- 只启动真实 PHP，传入通过校验的固定 PHAR 绝对路径和原始参数。分版本命令不经系统默认 PHP 中转。执行时核对同名 PHP 分支的记录、组件路径和构建时固定的发行摘要，持有只读共享句柄至退出。禁止从工作目录或 PATH 搜索 PHAR。自更新无法替换正在使用的受管文件，更新方式为升级客户端并更新命令。

## 执行边界

仅用户在终端执行 Composer 时才检查目标 PHP 实际加载的 OpenSSL 状态。用相同配置进行受限检查，已加载时沿用原状态。未加载时给本次 Composer 进程传入 `-d`，指向所选 PHP 安装目录内的 `ext\php_openssl.dll`。缺失时拒绝启动并提示修复。不会禁用 TLS、修改原配置或改变普通 PHP、网站进程的扩展。

保留终端工作目录、参数、标准输入输出和退出码。仅给 Composer 的进程环境前置对应 PHP 目录，以便子命令使用同一 PHP。沿用 CLI 的版本配置规则，不默认加载网站独立配置。由用户在可信项目中主动运行的 Composer 命令可以执行项目脚本、联网和写入依赖。未增加 GUI 自动安装依赖、任意执行、MCP 写操作、提权或机器 PATH 能力。
