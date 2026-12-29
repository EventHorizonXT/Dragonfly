# 质量与隐私说明

## 当前保护

- 网络请求使用共享超时、节流、有限重试和可取消操作。直播换源和节目单查询会丢弃过期结果。
- 更新包在下载完成、打开安装器前和系统授权返回后重新检查文件名、大小、普通文件属性、魔数与官方 SHA-256。失败会清除缓存摘要，用户可以重新下载。
- SQLite 使用版本迁移并拒绝未来数据库。主机密钥以原子方式创建，敏感凭据加密保存，日志会移除凭据和播放地址中的敏感字段。
- WebDAV 同步使用版本和删除墓碑保护本地删除。首次创建使用条件写入，冲突时重新下载并合并。
- QuickJS 站点可以声明 ext.dragonfly 权限。可用权限是 network、local.read、local.write、local.delete 和 source.file。未声明的旧站点保持兼容模式，宿主可以继续收紧权限。
- 诊断默认关闭。手动导出只包含版本和计数，发送前由用户选择 HTTPS 收件端，不会自动上传。

## 使用建议

运行完整检查可以使用

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
./tests/e2e/run_desktop_trace.sh
```

发布审计只接受六个普通文件、清单、SHA-256 和基于 Cargo.lock 的 SBOM。正式签名需要公开的 Android 证书摘要、macOS Team ID 和受控签名环境。未签名 Android 构建只能用于验证矩阵，不能通过总打包入口进入发布目录。

## 已知限制

HarmonyOS 构建需要可信 DevEco self-hosted runner。当前仓库没有真实生产 keystore、Developer ID 身份、公证凭据或真机回归环境，因此本地检查不会代替正式签名和发布前验证。iOS 与 Windows 包的发布者签名仍需在各平台发布流程中单独确认。

启用本地加密存储后，请备份数据目录中的 .omnibox.key。删除凭据、日志或隐私数据前，应用会要求二次确认。
