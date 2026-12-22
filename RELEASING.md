# Dragonfly（蜻蜓）发版规范 / Release Policy

为保证版本节奏稳定、变更清晰可追溯，Dragonfly 自 `v26.12.22` 起严格执行以下发版纪律：

## 1. 版本号格式

- **常规日更版本**：`vYY.MM.DD`（以中国标准时间 UTC+8 发布日期为准，例如 `v26.12.22`）
- **应急安全修复版本**：`vYY.MM.DD_fixN`（`N` 从 `1` 起依次递增，例如 `v26.12.22_fix1`）

正则约束：

```regex
^v[0-9]{2}\.(0[1-9]|1[0-2])\.(0[1-9]|[12][0-9]|3[01])(_fix[1-9][0-9]*)?$
```

## 2. 每日一版原则

1. **一天只发一个常规版本**：同一自然日（UTC+8）最多发布一个 `vYY.MM.DD` 正式版本。
2. **剩余提交留待下一发布日**：当日常规版本发布之后合入 `main` 的所有功能、UI 优化与普通缺陷修复，一律留在 `main` 分支累积，统一在下一个发布日（`vYY.MM.(DD+1)` 或后续发布日）发布，**严禁同日追加普通版本**。
3. **应急安全修复例外**：仅当出现高危安全漏洞、凭据泄露风险或严重崩溃热修时，允许在同一发布日基于当前发布标签拉出热修提交，并以 `vYY.MM.DD_fix1`（后续如再需热修依次 `_fix2`）发布。

## 3. 版本号同步清单

发版前需同步以下配置文件中的版本字段（不含前导 `v`）：

- `Cargo.toml` → `[workspace.package].version = "YY.MM.DD"`
- `apps/nsh-app/nsh.json` → `"version": "YY.MM.DD"` 与 `"build": YYMMDD`（热修时递增 `build`）
- `apps/harmony-app/AppScope/app.json5` → `"versionName": "YY.MM.DD"` 与 `"versionCode": YYMMDD0`（热修时递增末位）

## 4. 发版前门禁检查

可使用仓库内脚本与 GitHub Actions 自动校验标签合规性：

```bash
./scripts/check-release-tag.sh v26.12.22
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./tests/e2e/run_desktop_trace.sh
```
