# 本机固定开发签名验收

2026-12-16 · macOS arm64 · ZoneCode 0.1.0 · 仅内部测试

当前检出目录的 `npm run desktop:build` 和 `npm run package:test` 通过本地忽略文件 `.zonecode-development.sha256` 绑定登录钥匙串中的 `ZoneCode Development`。该文件只有公开证书指纹。私钥通过内存管道导入，设置为仅签名、不可导出，未写入源代码或归档；未修改系统信任设置。证书为自签名、非 CA、仅代码签名，有效期至 2036-12-13 UTC。不要删除私钥或用同名新证书替代它；名称相同不等于身份相同。新克隆没有本机绑定时仍为 ad hoc，详见 [打包规则](../../DISTRIBUTION.md#macos)。

## 结果

- 在先前构建的隔离副本和本次重新打包的应用上分别签名，CDHash 分别为 `9ca3ca4e7fd2f7b5d3dc73cd8a3218aacf9ab5e8` 和 `daef2c8a770292d8c97a7c9ec8594c98cee06c75`。两者均通过 `codesign --verify --deep --strict`，指定要求相同，绑定 `dev.zonecode.desktop` 和同一张叶证书，而不是应用二进制哈希。错误的 SHA-256 指纹在选取身份和审计时均被拒绝。
- 19 项前端及打包策略测试通过。`npm run package:test` 校验归档前后的签名和文件清单。ZIP 为 `ZoneCode-0.1.0-macos-arm64-TEST-SELF-SIGNED.zip`，7,597,749 字节，SHA-256 `2cd3cb5299b20bbbed0f2492eba95683e5dbf781d860fe6025ad295c3996476f`。包内不含签名私钥。未安装、上传或发布。
- 首次由 `codesign` 使用签名私钥时可能出现系统授权框。应用运行时访问模型等已有钥匙串项目是另一类授权。从旧临时签名切换后，各项目仍可能要求重新授权；未读取真实用户凭据，未验证跨版本弹窗次数。
- 自签名不等于 Apple Developer ID。未公证，Gatekeeper 评估拒绝（退出码 3），不可用于正式分发。Windows 打包逻辑未改，未在 Windows 实测。
