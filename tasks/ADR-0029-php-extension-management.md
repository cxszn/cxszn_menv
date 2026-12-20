# ADR-0029　PHP 扩展管理、网站依赖与升级迁移

更新记录见 [ADR-0030](ADR-0030-imagick.md)。第 3 版清单新增 Imagick。下文第 2 版的单 DLL、仅写入 `ext` 和不提供 Imagick 安装的限制已由该决定调整，Memcached 保持原有处理。

本决定扩展 [PHP 补丁升级](ADR-0020-php-patch-upgrade.md)、[安装目录配置](ADR-0026-php-installation-ini.md) 和 [网站独立配置](ADR-0027-website-ini-diagnostics.md)。仅新增桌面原生命令。CLI、MCP、用户 PATH 以及网站启停权限不变。

## 扩展来源与实际加载

打开配置抽屉时，从运行时记录定位所选 PHP，通过 `-n` 读取内置模块和构建信息，保留原有的本地 DLL 枚举及配置声明解析。随包名称分类只用于显示，不能据此认领文件。内置模块只读，扩展勾选只修改草稿。

点“检查实际加载”后才用 `-c` 加载选定的已保存配置，核对 PHP 版本、实际读取路径以及是否存在额外扫描文件。探测会启动本机 PHP 并执行配置中的扩展初始化，只适用于可信安装和配置。禁用项目脚本钩子、预加载和配置日志，使用受控环境和工作目录，隐藏控制台，使用 Job Object、5 秒时限与每个输出流 64 KiB 上限。仅返回结构化模块名称、版本、构建信息及是否有启动诊断，不传回原始诊断或完整 phpinfo。此结果反映按指定文件新启动的 PHP，已经运行的网站须重启才采用修改。

## 签名来源和文件边界

签名清单 [php-extensions-official.json](../catalog/manifests/php-extensions-official.json) 使用项目现有开发信任根。第 2 版固定来源为 `https://downloads.php.net/~windows/pecl/releases/`。构建清单时比对官方发布字节，校验 DLL 架构及 PHP 构建标识，签名绑定 ZIP 和目标 DLL 的大小、摘要、文件名、来源及构建。应用验证签名、密钥时效、清单有效期、最低版本、撤销和固定路径，拒绝跳转和未批准条目。当前清单在 2027-03-19 00:00 UTC 到期，续期需要重新审核并签发。清单不可用时，基本扩展查看和配置仍可使用，依赖该清单的下载与归属操作暂停。

目前支持 Windows PHP 8.3、8.4、8.5 的 x64 TS/NTS，按实际版本、架构、线程类型、PHP 扩展 API、编译器及 Zend API 匹配。清单共 42 项，包含 Redis、Xdebug、igbinary、APCu、MongoDB 和 YAML，APCu 有两个版本。每次仅解压一份签名条目指定的扩展 DLL，不执行包内脚本。YAML 2.3.0 在 8.4 和 8.5 包中的特定无关附件分别为 `libxml2.dll`、`libzstd.dll`，仅识别并跳过，不解压。MongoDB 要求本地 PHP 自带对应 OpenSSL 运行库。Imagick 与 Memcached 依赖其他运行库，当前仅展示不可安装原因，已有文件不接管。

## 确认与恢复

1. `list_php_extensions` 返回当前配置范围下的可见模块及可用构建。手动登记 PHP 每次管理 DLL 先核对外部影响。仅扫描发现的 PHP 不允许变更 DLL。既有的安装目录与网站配置编辑权限不变。
2. 桌面调用 `plan_php_extension` 生成 `manage-php-extension` 计划。共享应用层校验安装来源和托管依据。计划绑定操作、运行时、文件身份、托管状态、签名包 ID、版本、DLL 路径和摘要。用户确认前可以取消，不产生文件变更。确认后由专用分支签发确认令牌，`apply_php_extension` 使用相同运行时互斥锁，重查计划和当前文件，幂等重放既有结果。通用执行入口不得执行此动作。
3. 仅修改选定 PHP 的 `ext` 目录。在 DLL 旁保留 `.php_<名称>.dll.menv` 归属记录。升级和卸载须同时符合有效清单、归属记录及 DLL 实际内容。单独存在的 DLL、记录漂移、重解析点、目录冲突、占用文件均不强行覆盖或删除。修改过程中持有目录和文件句柄，新文件先暂存和校验，再通过不覆盖的重命名发布。使用 `-n` 单独核对模块能否加载及实际版本。验证或状态提交失败时尝试恢复，无法完整恢复则保留现场并报错。文件与 SQLite 分步提交，仍不保证断电时跨文件原子恢复。
4. 文件安装不自动写配置。启用或停用须通过原有配置计划单独确认，覆盖前备份。卸载前检查当前版本与已保存网站的配置引用。升级或卸载扩展时先停止使用该版本的普通本机网站，程序不自动终止进程。其他外部服务和脚本的依赖无法完整枚举。移除手动登记保留外部文件。

## 网站与 PHP 升级

`check_php_site_extensions` 按当前表单的 PHP、运行目录和配置来源复核路径，显式检查选定配置。仅解析项目根目录下的 `composer.json` 和 `composer.lock`，大小上限分别为 128 KiB、8 MiB。区分生产、开发及传递依赖，识别 Laravel 时补充 [Laravel 12](https://laravel.com/docs/12.x/deployment#server-requirements) 和 [Laravel 13](https://laravel.com/docs/13.x/deployment#server-requirements) 官方基础清单。只对可判断的常用数字版本约束报告匹配，复杂约束提示核对。检查不调用 Composer、不执行项目脚本、不读取 .env，也不会安装依赖或保存草稿。取消等待后丢弃迟到结果。

PHP 补丁升级把第三方扩展的处理决定加入原计划。新装目标从签名来源重新取得匹配构建，在暂存目录验证，保留启用或未启用状态。未知或不兼容的未启用扩展只留在源版本，已启用且无法确认兼容性的扩展阻止确认与应用。已有目标和回退沿用目标自身的配置与扩展，不覆盖。升级不替换已保存网站的 PHP 绑定或项目独立配置。

原生契约见 [变更计划](../crates/application/schema/native-change-plan.schema.json) 与 [扩展检查](../crates/application/schema/native-php-extension.schema.json)。空迁移列表可省略，保留旧计划序列化形式。签发和执行按当前状态重新计算，旧计划无法跳过实际检查。
