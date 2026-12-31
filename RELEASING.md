# Dragonfly（蜻蜓）发版规范 / Release Policy

为保证版本节奏稳定、变更清晰可追溯，Dragonfly 自 `v26.12.22` 起严格执行以下发版纪律：

## 1. 版本号格式

- **常规日更版本**：`vYY.MM.DD`（以中国标准时间 UTC+8 发布日期为准，例如 `v26.12.31`）
- **应急安全修复版本**：`vYY.MM.DD_fixN`（`N` 从 `1` 起依次递增，例如 `v26.12.31_fix1`）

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

## 4. 标签与源码检查

创建标签前，在已同步标签的仓库中检查拟发布版本。将示例日期替换成当天未使用的版本。普通版本已存在时，第一条检查应当失败。

```bash
tag=v26.12.31
./scripts/check-release-tag.sh "$tag"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./tests/e2e/run_desktop_trace.sh
python3 scripts/test-release-artifacts.py
```

只有复核已有标签时使用 `ALLOW_EXISTING_TAG=1 ./scripts/check-release-tag.sh v26.12.28`。这一开关允许检查已存在的常规版本。热修检查还要求基础版本及上一热修标签存在。

## 5. 生成并核对发布文件

使用 Python 3.11 及以上版本。全量打包默认输出到 `dist/native-jar/<tag>/`，可通过 `OUT_DIR` 指定独立目录。单平台打包允许部分产物，全量打包要求六个非空普通文件，分别为 iOS IPA、macOS DMG、Windows 便携 ZIP 和安装 EXE、Android 手机 APK 和 TV APK。文件名须与指定标签完全一致。目录中不允许符号链接、子目录或其他文件。

打包脚本会生成候选清单。所有签名和封装结束后，在受信任的构建目录中重新生成一次清单。审计下载文件时只执行只读校验，避免覆盖原始证据。

```bash
candidate="dist/native-jar/$tag"
./scripts/verify-release-artifacts.sh --require-complete --write "$candidate" "$tag"
./scripts/verify-release-artifacts.sh --require-complete "$candidate" "$tag"
```

随六个安装包一起上传以下三个文件。

- `SHA256SUMS.txt` 按文件名排序列出六个安装包的 SHA-256。
- `RELEASE-MANIFEST.json` 记录版本、包名、字节数、SHA-256 和 SBOM 摘要。
- `SBOM.cdx.json` 为 CycloneDX 1.5 格式的 Rust 依赖清单，基于仓库的 `Cargo.lock`，包含工作区包、所有目标和开发依赖，以及 crates.io 校验值。它不覆盖 Java、JRE、Android、平台 SDK 或其他预编译库。审计其他版本时使用 `--lockfile /path/to/Cargo.lock` 指向该标签的锁文件。

仅有历史校验文件的旧版本可执行 `./scripts/verify-release-artifacts.sh --require-complete --checksums-only dist/v26.12.28 v26.12.28`。该模式仅验证文件集合和 SHA-256。

## 6. 发布签名与二次构建

Android 使用维护者的正式 keystore。macOS 和 iOS 发行包默认作为用户自签候选包提供，用户需要使用自己的 Apple 账号签名。若要发布 Developer ID macOS 包，可在受控环境中提供 `MACOS_SIGN_IDENTITY` 和 `MACOS_TEAM_ID`，但这不是当前发行模式。

- `--require-signatures android` 需要 PATH 中的 `apksigner`。两个 APK 均须通过 v1、v2 校验，签名证书 SHA-256 均需匹配环境变量 `ANDROID_CERT_SHA256`，并拒绝 Android Debug 证书。
- `--require-signatures macos` 仅用于可选的 Developer ID macOS 构建。用户自签候选包不使用此选项。
- 当前正式发布门禁使用 `--require-signatures android`。Apple DMG/IPA、Windows ZIP/EXE 只核验文件集合、清单和 SHA-256，并在发行说明中标记为用户自签候选。

在独立工作区用相同提交、锁文件、工具链及外部依赖再构建一次。两次构建各自生成元数据，再运行以下只读命令。可在 macOS 上配置好两个签名标识和 Android SDK Build Tools 后合并执行。

```bash
rebuild="dist/rebuild/$tag"
./scripts/verify-release-artifacts.sh --require-complete --compare "$rebuild" "$candidate" "$tag"
./scripts/verify-release-artifacts.sh --require-signatures android "$candidate" "$tag"
```

`--compare` 会重新计算两组安装包的字节数和摘要，验证各自清单，拒绝同一目录和共享文件。校验器无法证明两个目录的构建过程彼此独立。签名时间戳、归档时间和磁盘镜像元数据均可能造成差异。若最终签名使字节变化，可另外比较签名前的两个候选目录，并将结论限定在签名前产物。

## 7. GitHub Actions 的检查范围

- 普通 CI 使用临时测试文件验证校验器，仓库忽略 `dist/`。
- 推送 `v*` 标签时检查版本和热修顺序。发布前须在本地完成真实产物、复现和签名检查。
- Release 发布后，`Release Policy Guard` 用只读令牌下载实际附件，从默认分支运行校验脚本，并从标签读取 `Cargo.lock`。Ubuntu 和 macOS 分别验证 Android 与 macOS 签名。仓库 Actions 变量需设置 `ANDROID_CERT_SHA256` 和 `MACOS_TEAM_ID`。此时失败会报告问题，无法阻止已经完成的发布。
- 也可手动指定现有 Release 标签。开启 `compare_rebuild` 时，工作流还会读取同仓库 `rebuild-<tag>` 的 Release 附件，其中的六个包名和三份元数据必须使用原标签。工作流不会构建、签名或上传文件。
