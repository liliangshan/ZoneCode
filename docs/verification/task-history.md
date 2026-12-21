# Z06 验收：项目任务历史与批次详情

2026-12-16，macOS arm64。对应[实施方案 Z06](../chat-execution-task-flow-implementation.md#z06)。测试只使用临时项目、应用私有临时数据、模拟桌面 IPC 和本机 CLI 回环；没有改动真实用户历史、安装扩展、推送或发布。

## 读取与完整性

- [原生查询](../../src-tauri/src/storage/task_history.rs)根据 `conversations.json` 枚举原始和保存会话，按原队列与受理回执核对终态、来源区域和任务归属。不会为查询切换会话。仅在请求时按会话建立内存索引，文件标识变化后重建；重启后首次查询重建，不新增独立可替换的正文库。重建按会话及每 64 条检查取消，列表不打开聊天正文。按完成毫秒降序、队列及任务和执行 ID 稳定排序。项目和查询绑定的快照保存 5 分钟；每页 10 条，关闭时释放。归档只读，移除或失去授权后拒绝。
- [结算](../../src-tauri/src/storage/closing.rs)只在新终态写入时生成证明，与结果一起原子保存。[详情投影](../../src-tauri/src/storage/task_history/detail.rs)按原始用户锚点、执行序号和已核验文本分段重建，排除子请求、压缩和工具内容。SHA-256 覆盖版本、项目、队列、批次、任务、最终执行、完成时间、状态和限额内标准化详情（含附件名、所有保留段、唯一答复、截断标记）。校验后再应用显示过滤。旧记录无证明不补签；不承诺防御同时篡改全部本地证据。
- [主窗命令](../../src-tauri/src/workspace/execution.rs)使用 `owner` 与后台文件读取。[桌面桥](../../src/bridge/taskHistory.ts)从挂载视图绑定项目和区域，不接收文件路径。历史详情要求已签发的快照和条目；批次详情在读取前后检查代次、队列及该批次行的终态引用。读取不走执行入口。

## 实测结果

| 场景 | 结果 |
| --- | --- |
| [同名项目及分页](../../src-tauri/src/storage/task_history/tests.rs) | 两个同名项目各两个会话，各 21 条，同标题且含相同完成时刻。分别返回 `10 + 10 + 1`，逐条验证各有 21 个不同正文，覆盖两个会话。跨项目条目、跨查询游标、过期游标均拒绝。 |
| [会话移动和只读不变量](../../src-tauri/src/runtime/tests/fifo/task_history.rs) | 原对话移出主区后历史仍可查，旧批次视图失效；在并行区重新挂载后，列表来源仍是主区。错队列、批次、任务、执行均拒绝。读取前后 `queue.json`、`messages.jsonl`、`draft.json` 逐字节一致，受控 CLI 仍只有最初一次输入。 |
| 反例与限制 | 原任务或最终答复前 180 字相同、只改尾字时校验失败；调换结果证明、未知回放版本、符号链接和硬链接均不返回正文。缺失、旧记录不可用、已核对跳过分开处理。损坏队列导致索引读取失败，未重写原文件。测试覆盖 Unicode 边界、转义后 1 MiB 限额、路径过滤和代码复制保真。 |
| [真实 CLI 2.1.141 隔离回环](../../src-tauri/src/runtime/tests/toolbar/cc_flow.rs) | 规划加三个步骤共四次物理执行，只生成一条历史。中间回复末两段依次是 `1`、`2`，仅 `3` 是最终答复。 |
| [浏览器交互](../../tests/browser/task-history.spec.ts) | 快速展开 A/B、翻页、关闭、切区均丢弃旧回包。10 秒超时只提示一次；重试仅重读。批次一次只展开一项。复制逐段核对正文；剪贴板拒绝仅显示一次「复制失败」。无可靠结果时显示「无最终答复」。截断时明示「复制已保存部分」。两次 Esc 依次收起详情、关闭弹窗并归还焦点。 |

## 样式及回归

本地打开改前 CC 恢复弹窗和批次完成面板（`z06-reference/`），对照相邻快捷按钮、队列状态标记及弹窗头尾。新入口位于「CC 任务流」之后。用 Chromium 和 WebKit 触发悬停、Enter、Space、Esc、翻页、复制、长文件名换行与长代码滚动。简体中文聊天容器实测 320 / 760 px，浅深两种主题下聊天区和弹窗列表横向溢出均为 0 px，长代码可在自身区域横向滚动。浏览器使用模拟 IPC，文件与派发由原生测试验证。

[列表与分页](task-history/history-list.png) · [320px 截断详情](task-history/history-detail.png) · [760px 长代码](task-history/history-code.png) · [批次与复制失败](task-history/batch-detail.png)

日志目录 `tests/.data/chat-execution-task-flow/`。`z06-red-native.log`、`z06-red-browser.log` 记录实现前缺接口和入口的失败。首次回归 `z06-final-browser.log` 有 4 项旧断言失败（脚本数期望 9、实为 10），同步原生和浏览器探针并增加历史脚本唯一性检查后复跑。

| 最终检查 | 结果 | 日志 |
| --- | --- | --- |
| Rust 格式、严格 Clippy、离线串行默认测试 | 格式与 Clippy 通过，库 211 项、应用 6 项通过，默认忽略 29 项 | `z06-checked-native.log` |
| TypeScript、Vite、Node、11 组 Chromium / WebKit | 构建通过，Node 19 项、浏览器 170 项通过 | `z06-checked.log` |
| 本机 CLI 三步回环 | 单独选取 1 项通过 | `z06-cli.log` |

未验证 Windows/Linux 实机或安装发行包。联合验收及回退单列 Z07。
