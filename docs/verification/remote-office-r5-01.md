# R5-01 · 附件传输及预览隔离

2026-12-27 · ZoneCode 0.1.72 · macOS arm64，Rust 1.99.1、Go 1.26.1、Node 25.8.1。对应[开发清单 §9](../phase2-remote-office-methods.md#r5)及[实施方案 R5](../phase2-remote-office-implementation.md#r5)。回环网络、临时数据目录、合成图片和受控子进程；没有连接生产服务。

## 传输与保存

1. **查看端**先读当前区域的队列。上传前分配本次 WebSocket 请求的 `requestId`，每份 HTTP 请求通过 `X-Queue-View`、`X-Queue-Request`、`X-Queue-Index` 绑定同一连接的 `viewRevision`、请求与最终位置。保留的图片也占位置。Web 和小程序按编辑顺序构造清单，一份失败就保留草稿，不提交剩余部分。保存重试分配新的传输请求，丢回执则仍按原 `submissionId` 查询。取消选择不清空已有图片。
2. **中控**在上传前后、读取前后、预览回传与向查看端返回时重验当前登录、应用归属、原挂载、路由、桌面会话与媒体能力。临时存储按账号、路由和请求位置分隔，日期与内容摘要本身不授予读取权。桌面只按进行中操作的 `relayId` 和位置取件。预览另用一次性中转，最长 12 秒，还受登录与区域剩余期限限制；原会话切换或挂载结束会唤醒等待者，迟到响应不能复用。图片字节不进入控制帧。
3. **桌面**[按序收件](../../src-tauri/src/remote/registration/operations/photos.rs)，每次操作最多并发下载两份。每张 JPEG 上限 2 MiB、最长边 1000 像素，最多五张；[原生清单校验](../../src-tauri/src/runtime/shared/images.rs)限制新增图片合计 4 MiB。全部收齐后重验账号、查看者、登记、租期、原会话和队列操作条件，再进入原有单写入队列。提交回执与任务一同保存；编辑按原条目修订保存。预览只能取原条目和修订下已授权的图片，不把本地路径当作远程地址。
4. **能力边界**：ZoneCode 仅在共享队列就绪时声明 JPEG，不开放 Markdown、生成文件或旧直接提交。原扩展的队列和独立 Markdown 路径保留；历史共享文件仍按账号、类型和日期读取，不作为新宿主的预览接口。网页撤销对象 URL，小程序释放临时预览文件；离开编辑区不会删除电脑上已经保存的附件。升级需配套中控和查看端，无数据迁移。

## 实测

| 场景 | 判据与结果 |
| --- | --- |
| [原生与中控闭环](../../tests/remote-owner/cross_test.go) | `test:queue-photos` 每轮 9 个成功暂存位置、8 次预览核对、25 次队列回复。失败的新提交无条目和回执；保存部分失败，原条目和队列版本不变。旧修订、其他条目和私有附件预览均无内容。 |
| [过期与顺序](../../src-tauri/src/runtime/tests/fifo/cross/photos.rs) | 第一项由 `[A,B]` 改为 `[B,C]`，第二项纯图由 `[A,B]` 交换为 `[B,A]`。实际运行中控日期清理并确认暂存桶消失，重查原提交仍返回原回执；同一提交号换序被拒。两查看端断开后恢复队列，按受控进程收到的图片字节摘要检查顺序，主区两次输入、并行区零次、直接命令零次。 |
| 存储故障 | [原生故障夹具](../../src-tauri/src/runtime/tests/fifo/cross/photos/faults.rs)覆盖内容替换、截断、数量超限、磁盘写满、队列文件替换失败和清单不匹配。不能把缺图任务降级成纯文本执行。 |
| 原路由与错归属 | 中控 `TestQueuePhotoOpening` 核对跨项目查看凭证、同账号另一连接、不同请求、缺少宿主证明、结束后的中转及同连接重挂载。`TestPhotoPreviewDuringSessionChange` 在回传读到部分内容时更换桌面会话，回传与原预览均为 404，无需等待卸载。`TestMountPending` 检查卸载只结束对应目录。`test:queue-task` 先给 A 上传，再由 B 引用，B 不产生错误回执或任务，随后两项目各执行自己的输入一次。 |
| [D16 慢上传](../../tests/remote-owner/photos_test.go) | `TestZoneCodePhotoSiblings` 使用中控 `measurePhotoSiblings`。A 的 1000 × 1000 合成 JPEG 共 786,419 字节，HTTP 处理器读到第一块后由屏障阻塞。在同一宿主连接交替上报 24 次工具进度，期间 B 的 `task.stopResult` 和 C 的 `workspace.renewed` 均已收到并核对，确认上传仍未结束才放行，随后 HTTP 上传成功。两轮测得停止确认 1、2 ms，续期 4、4 ms。判断依据是屏障内收到正确回执，不是耗时阈值；此处测协议确认，不声称测量了真实 CLI 终止时间。慢库分支见 [R1c](remote-office-r1c.md)，R7 另行复验。 |

## 可见内容验收

同端队列已有的文件标签、移除键、输入区缩略图和提示行作为样式参照，以下均为本地浏览器实测截图，不是设计稿。Web 及 Android 壳实际展开队列、悬停、预览失败后重试、取消选择、超限、换序、上传第二份失败和重新保存。两次上传位置均为 0、2，保留项在位置 1。第一次未发保存帧，重试只发一次，HTTP 与保存帧的请求号一致。

| 环境 | 同端参照 | 实测 |
| --- | --- | --- |
| Web 320 px 深色 | [原有队列标签](remote-office-r5-01/photo-320-reference.png) | [取消](remote-office-r5-01/photo-320-cancel.png)、[超限](remote-office-r5-01/photo-320-limit.png)、[换序](remote-office-r5-01/photo-320-ordered.png)。长文件名省略，按钮独立，队列内部可滚动到保存。 |
| Android 壳 390 px 浅色 | [原有队列标签](remote-office-r5-01/photo-390-reference.png) | [上传失败保留原编辑稿](remote-office-r5-01/photo-390-expired.png)，提示与刷新按钮同区，无页面横向滚动。 |
| 小程序 320 px 德语 | [原有任务提示](remote-office-r5-01/mini-320-de.png) | [混合排序与过期提示](remote-office-r5-01/photo-mini-320-de.png)。首次出现微信默认 184 px 按钮挤占文件名，修正为局部 34 px 操作键后，文字可省略、按钮不溢出。 |
| 小程序 390 px 中文 | [原有任务提示](remote-office-r5-01/mini-390-zh-CN.png) | [实际编译模板](remote-office-r5-01/photo-mini-390-zh-CN.png)，真实换序方法、禁用态、长文本和提示行均已检查。选图与上传回调另由本地平台替身驱动。 |

## 验证范围

- 桌面 `version:check`、`typecheck`、`typecheck:chat`、`npm test`（52 项，含缺少预览或慢传凭据时拒绝计为通过），设置 → 关于 `releases.spec.ts` 在 Chromium、WebKit 各 3 项通过。原生应用 17 项通过。`--lib -- remote:: runtime::tests::fifo` 首轮通过，随后一次并发复测中两条停止时限用例失败（`z61_outer_timeout_saved_during_simultaneous_expiry` 计数 0 而非 1，`z52_lagged_late_revoked_and_exit_keep_the_original_result` 超出原期限）；未放宽时限，两条单线程重跑通过，四线程整组重跑 332 通过、9 忽略。本批 Rust 文件单独格式检查通过；全库 `cargo fmt --all -- --check` 仍报告其他文件的格式差异：`runtime/shared.rs`、`runtime/stream.rs`、`runtime/tests/fifo.rs`、`storage/files/tests/copies.rs`，未改动这些文件。
- 中控 `go vet ./...`、`go build ./...`、`go test -race ./...` 五包通过。原挂载、会话切换、真实慢上传及旧队列转交带竞态检测复测三轮。跨端另跑 `test:cross`、`test:queue-task`、`test:queue-waits`、`test:queue-replies`。
- Web `typecheck`、`npm test`（39 文件、215 项）、`npm run build` 通过，`verify-android-queue.cjs` 覆盖 320 px 深色 Web、390 px 浅色 Android 壳和 1200 px Web 的挂载附件操作，另以 `verify-workspace-windows.cjs` 复核多窗口隔离。隔离目录补入本机已有的 Node 类型，未修改产品依赖。小程序 `npm test` 273 项通过，本地编译 16 个模板、21 份样式，`verify-queue-layout.cjs` 七语共 10 组通过。Android 本机 SDK 36 离线运行导航、语言策略和 Java 调试编译通过。
- 未测摄像头实拍、Android 真机 WebView、微信真机、生产网络、真实模型及独立 MySQL。没有安装、打包、部署或发布。
