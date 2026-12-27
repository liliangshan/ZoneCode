# V01 · GPT-6 缓存：ZoneCode 与扩展对照

**2026-12-27 · 用户在 0.1.87 测试包确认可用。** 按使用结果关闭问题；下方分版本保留当时的验证范围。没有追加线上实验，不能据此认定某一个字段是唯一原因。

## 0.1.87 · Chat Completions 会话路由（2026-12-27）

[中转](../../src-tauri/src/runtime/relay.rs)在确认请求归属后区分普通 Chat 和内部请求，继续按原规则合并 system 消息。[发送端](../../src-tauri/src/providers/cli.rs)仅对普通 Chat 聊天及工具回传复用 Responses 的 `x-session-id` 与 `x-zcode-app-version`，不把 Responses 的 `user`、`metadata`、指令布局或 UA 带到 Chat。自动、透传及显式缓存都支持；提示缓存关闭且未启用显式缓存时不传。不会从正文或调用方提供的字段读取会话值。

- 在 0.1.86 上，[显式缓存](../../src-tauri/src/providers/model_tests.rs)和[普通对话与工具回传](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs)的新增 HTTP 断言均因 Chat 缺少会话头失败。后者从实际套接字读取路由标识，直接对照运行中的会话 UUID，不用 Chat 正文推断。
- macOS arm64，Rust 1.99.1 独立副本。修复后沿用下节 0.1.86 的原生测试命令，追加 `z48_manual_and_threshold_reject_before_success independent_native_requests`：127/127，覆盖主区与并行区、工具回传、子代理、四种缓存设置及三种协议。`cargo test --offline --locked --lib -- --ignored --test-threads=1 installed_every_protocol_calls_once_and_continues installed_responses_cache installed_write_markdown`：3/3，真实 CLI 2.1.352 与临时工具仅访问本机回环。未访问线上网关、未打包或安装。
- 网关原始 `session_hash.rs` 离线测试 6/6（原有 4 项及两个协议的合成对照）。Chat 在相同版本、相同会话下变更 system 提示、工具或显式缓存键仍使用同一指纹，换会话后指纹改变。仅验证选键，不代表线上复用了实例或读取了缓存。
- 参照 0.1.86「设置 → 关于」，Chromium、WebKit 的 `playwright test tests/browser/releases.spec.ts --workers=2` 共 6/6。深色中文和 320 px 大字号浅色德语均可用键盘展开，更新的说明在原段首正常换行，焦点、悬停、检查更新失败与重试正常。`npm test` 55/55，版本和两项类型检查通过。

## 0.1.86 · Responses 会话路由（2026-12-27）

**已验证本地出站和网关选键，未验证线上缓存命中。** [会话绑定](../../src-tauri/src/runtime/process.rs)来自当前区域已接收任务的 CLI 会话。[发送时](../../src-tauri/src/providers/cli.rs)普通 Responses 聊天和工具回传将该 UUID 写入 `x-session-id`，将应用版本写入 `x-zcode-app-version`。二者与现有正文会话标识使用相同条件：自动或透传模式不必开强缓；显式缓存优先；关闭提示缓存且未开强缓、会话缺失或全零时不加。子代理、内部请求、压缩、任务流、其他协议和无会话的单次请求不加。正文、强缓开关、采样和存储策略不变。请求副本只包含正文，不应在其中查找 HTTP 头。

- **为什么加头。** 对照的网关源码在协议转换前优先读取 `x-session-id` 组合头，版本号也参与计算。OpenAI 分支不读取正文 `user` 或 `metadata.session_id` 作为黏性键。没有会话头和显式键时，内容指纹包含工具定义、所有 system/developer 消息和首条用户输入；即使旧输入仍是完整前缀，追加 developer 提醒也可能改变指纹。两端当前对照的是 Responses 出站，不能把扩展接收的原始 Messages 当成网关入口。
- **网关离线对照。** 临时目录中直接编译未修改的 `session_hash.rs`，只替代协议枚举，使用合成请求。首次 Rust 1.96 与已有依赖不匹配，改用对应的 Rust 1.94 后，原有 4 项及补充对照共 5/5。单独追加 developer 消息或工具时，无头的 `content` 指纹均改变；有新头时来源为 `explicit`，两次变化和切换正文显式键均不改变指纹。换会话或应用版本会改变指纹。这里的 `explicit` 表示存在会话信号，不表示启用了强缓。
- **桌面离线验收。** macOS arm64 独立副本，Rust 1.99.1。旧版新增的 HTTP 断言因会话头为空失败。修改后 `cargo test --offline --locked --lib -- --test-threads=1 providers::tests:: providers::cli:: runtime::relay:: runtime::tests::streaming::relay_write::ownership:: runtime::tests::streaming::request_trace:: runtime::tests::streaming::compaction::responses:: storage::files::tests::copies:: a_real_cli_request_reaches_anthropic_recognizable z48_real_listener_consumes_one_attempt`：125/125。覆盖主区与并行区、伪造正文、单一请求头、关闭模式及非聊天路径。按下节相同的 4 项 `--ignored` 测试另跑真实 CLI 2.1.352 回环，4/4；自动模式工具往返和显式模式两轮均核对头与正文会话一致。
- `npm run version:check`、两项类型检查、本批 Rust 格式及 `git diff --check` 通过，`npm test` 55/55。`playwright test tests/browser/releases.spec.ts --workers=2`：Chromium 和 WebKit 6/6。与 0.1.85「关于」对照，深色中文和 320 px 大字号浅色德语下键盘展开后新增说明正常换行，操作按钮与焦点未变。
- **仍待线上验证。** 对连续两次成功请求核对 `sticky_source`、`session_hash` 是否一致（不记录原值）、`sticky_outcome`、实际实例与通道、最终缓存策略及 `input_tokens_details.cached_tokens`。黏性命中只表示复用实例，不等于模型读取缓存。本次未访问或重启在线网关，未打包或安装。

## 0.1.85 · Responses 请求头与模型字段顺序（2026-12-27）

**仅更新客户端请求格式，未确认线上命中。** 第 1–4 节保留 0.1.75 / 0.1.84 的排查结果。新版本参照扩展的做法，在 [Responses 生成请求](../../src-tauri/src/providers/mod.rs)上保留已校验的 CLI `User-Agent` 并追加一次 `zonecode/<应用版本>`。没有合法 CLI 标识时只发 ZoneCode 标识，不冒充扩展。`model` 由序列化器直接写为 JSON 首字段，不重排历史、工具或嵌套字段；[新生成的请求副本](../../src-tauri/src/storage/files/archive.rs)也在脱敏后采用相同的顶层顺序。旧副本不重写。未改 `Accept`、缓存字段、`store`、采样、输出上限、连接策略或其他协议。

- 旧代码上，UA 和首字段相关的 3 个新增断言场景均复现失败。改后 `cargo test --offline --locked --lib -- --test-threads=1 providers::tests:: providers::cli:: runtime::relay:: runtime::tests::streaming::relay_write::ownership:: runtime::tests::streaming::request_trace:: storage::files::tests::copies:: a_real_cli_request_reaches_anthropic_recognizable z48_real_listener_consumes_one_attempt`：123/123。覆盖单一 UA、重复标识、伪造正文、无 CLI、模型名转义、重试副本及请求归档脱敏。
- `cargo test --offline --locked --lib -- --ignored --test-threads=1 installed_responses_cache installed_write_markdown installed_stream_and_interrupt installed_relay_failures`：4/4，真实 CLI 2.1.352，仅本机回环。另用第 2 节的临时合成长历史夹具复测 24 次 HTTP POST：`model` 键起始字节偏移从 `1707860…1718761` 变为 `1`（紧跟 `{`）；与旧请求逐份解析比较内容全部相同，16 对历史前缀一致。
- `npm run version:check`、`npm run typecheck`、`npm run typecheck:chat`、本批 Rust 文件格式与 `git diff --check` 通过；`npm test` 55/55。`playwright test tests/browser/releases.spec.ts --workers=2`：Chromium 和 WebKit 共 6/6。参照 0.1.84 的「设置 → 关于」，深色中文和 320 px 大字号浅色德语均可用键盘展开，新说明在原段首正常换行。未对外发请求、未打包或安装。

## 0.1.84 及以前的排查记录

2026-12-27 · macOS arm64 · 状态：**本地对照完成，上游未命中的原因尚未定位。** 本次未改产品代码、模型设置或网关，未重放真实请求，也未向外部模型发起测试。

**结论：不能把是否开启强制缓存、是否携带 `user` 当成根因。** 扩展历史中有大量未发显式缓存键但上游确实读取缓存的请求。两版 ZoneCode 在连续工具调用的本地复现中均没有破坏前缀。下一步要比较同一网关上两端的实际转发与原始回包，特别是最终路由、有效缓存参数及前缀是否在转发后变化。

## 1. 真实样本能证明什么

**扩展。** 从用户指定的本地归档中按 GPT-6 类模型筛选 58 条历史记录（文件日期 2026-10-11 至 12-10）。按 `upstreamRequestBody` 顶层有无 `prompt_cache_key` 分组，不搜索正文中的字段名。读取 `upstreamResponseBody` 的最终 `usage.input_tokens_details.cached_tokens`，逐请求计数，排除无有效用量的 5 条。这里的「命中」指该值大于 0，不是 Token 加权的命中率。

| 扩展发出时 | 有可用原始计量 | 缓存读取 > 0 | 缓存读取 = 0 | 其中输入 ≥ 450000 且有读取 |
| --- | ---: | ---: | ---: | ---: |
| 不带显式键 | 46 | 43 | 3 | 19 |
| 带显式键和 `explicit / 30m` | 7 | 7 | 0 | 4 |

- 53 份有效回包均返回非空 `prompt_cache_key` 和 `prompt_cache_retention: 24h`。显式组 7 份回包的键都不同于发送值。**回包显示的参数与客户端不同，但仅据此无法判断是网关、后续代理还是服务商改写。** 3 份零读取也有键和 `24h`，所以两者存在不代表命中。
- 53 份回包均为 `store: false`、`temperature: 1`、`max_output_tokens: null`、`user: null` 和空 `metadata`。扩展请求不发 `store`、`temperature`，发送最大输出 `32000`。这些值可能在转发链路被规范化，不能仅凭请求差异断定原因。27 份返回的模型名与请求名不同。响应头的 HTTP 缓存状态在有模型缓存读取时也可为 MISS，不能用它代替模型用量。
- 这些是历史样本，非当前同一场景的同时段配对实验，不能从表格比较两种策略的优劣，也不能假定全部请求走当前入口。

**ZoneCode。** 本机原测试包与最近两个区域的请求副本均为 0.1.75，模型是 `gpt-astra-last`。两个 `latest.json` 各自与同会话的一份网络错误请求副本逐字节相同，不是四次独立成功请求。这里没有可与上表配对的连续成功原始回包，也没有 0.1.83 会话字段改动后的实际线上样本。[本地副本](../../src-tauri/src/runtime/relay/copies.rs)会保存最近一次请求和失败信息，不等于完整转发记录。

**路由。** 当前项目的桌面主区、并行区及扩展工作区设置解析到相同的 Responses 入口和别名，均为自动模式，未开显式缓存。已按供应商和 URL 比较，不是仅按同名模型判断。未对比凭据，不据此认定对应相同的网关分组、实际后端或实例。现有本地候选服务代码无法确认为线上部署版本。

## 2. 同源请求实验

在临时副本运行 Rust 1.99.1、Node 25.8.1、CLI 2.1.352；扩展使用指定目录的 3.2.168 编译产物及其 VS Code 测试桩。只使用本机回环、临时项目和合成输入。诊断代码仅在临时副本中，项目仓库不包含抓包数据。初次副本构建缺 `playwright-core`，补齐本地锁定依赖后通过。

1. **两版桌面与真实 CLI。** 0.1.75、0.1.84 各跑显式开和关。每组 2 条普通消息、5 次只输出固定文本的 Bash 工具调用，共 7 个出站请求，4 组共 28 个。24 对相邻请求中，前一轮全部 `input` 都是下一轮前缀，逐项和序列化字节检查均通过；每组的 `tools`、`instructions` 和其他非输入字段保持不变。
2. **同一 CLI 历史进入扩展。** 在临时测试环境替换设备与会话元数据，只取允许的请求头，用扩展 `OpenAIResponsesProxyAdapter` 对同一组合成消息做 HTTP 回环。两种开关均保留前轮输入；除各客户端自己的首条开发者指令外，该组每轮的消息和工具结果相同。这里比较的是转换器与代理，不是两端各启动一次真实用户环境。
3. **约 1.8 MB 的合成长历史。** 固定 50 个工具、310 对调用与结果、位置不变的历史提醒，再追加两轮工具结果。对 `gpt-astra-last` 和 `gpt-6.3-astra` 两个请求名，分别在两端跑基线、显式缓存开、最大输出 `32000`、切换是否发送温度四组，每组 3 个请求，共 48 个 HTTP POST。两端均保留 `727/727`、`729/729` 条前缀；同一输入单独开强缓仅增加 `prompt_cache_key` 和 `prompt_cache_options`，另两项单变量测试分别只改变输出上限和温度字段。**只验证客户端发了什么，不证明服务端缓存命中。**

## 3. 剩余差异与判断

| 项目 | 扩展 | ZoneCode | 解释与验证方式 |
| --- | --- | --- | --- |
| HTTP 请求头 | 保留 CLI `User-Agent` 并追加扩展产品名，`Accept: application/json` | Responses 无 `User-Agent`，`Accept: */*` | [桌面发送代码](../../src-tauri/src/providers/cli.rs)只给原生 Messages 设置这两个头。查网关是否按客户端分类、路由或缓存策略分支；不要伪装成扩展。 |
| 连接复用 | 本地允许 keep-alive 时，连续 3 个请求使用 1 条连接 | [每次建立新客户端](../../src-tauri/src/providers/mod.rs)，24 个请求使用 24 条连接 | 历史扩展命中样本的响应头也出现 `Connection: close`，不能认定连接复用为必要条件。仅在网关按连接分流时进一步测试。 |
| JSON 顺序 | `model` 在首字段 | `input` 在首字段，合成长请求的 `model` 在约 1.71 MB 后 | 正常完整解析的 JSON 不应受此影响；若网关只预读请求前段确认模型，核对长请求的实际识别结果。不能据此直接改序列化。 |
| 工具 | 省略 `strict`，对部分工具整理参数 | 发送 `strict: false`，保留可选参数 | 实际 CLI 的可用工具集不同；相同合成工具集去掉 `strict` 后一致。历史扩展回包的 Bash 工具被标记为严格模式。应比较网关转换后的工具清单是否跨轮稳定，不能直接去掉 `strict: false`。 |
| 输出预算与采样 | 实际样本最大输出 `32000`，未发送温度 | 实际样本最大输出 `128000`，发送温度 `1` | 相同合成 CLI 输入 `128000` 时扩展也传 `128000`，所以不是扩展固定写死 `32000`。先查网关是否据此分配不同路由，不改全局默认。 |
| 会话与存储 | 发送 `user` 及 `metadata.user_id`，部分入口有 `metadata.session_id`；不指定 `store` | 0.1.75 缺少上述用户字段，0.1.83 起按本机会话生成；`store: false` | 不能把会话字段的有无视为充分证据，不转发设备或账号标识，不通过取消存储保护来试错。 |

**另发现一个计量差异，不是本次上游未命中的解释。** [ZoneCode 解码器](../../src-tauri/src/providers/decode.rs)先看 `cache_read_input_tokens`、`prompt_tokens_details.cached_tokens`，再看 Responses 的 `input_tokens_details.cached_tokens`；扩展按协议优先读取 Responses 对应字段。测试输入总数 `50000`、标准字段 `48000`，两边都读到 `48000`；若同时存在旧协议字段且为 0，ZoneCode 在 JSON 和 SSE 中都读成 0，扩展仍读到 `48000`。53 份有效扩展样本均未出现这组冲突。只有确认应用原始回包非零而展示为零时，才将此项列为直接原因。

已有测试：扩展 `explicitPromptCache`、`anthropicHeaderContract`、`responsesReasoningIntegration` 共 40/40；桌面端会话隔离、显式缓存、工具前缀及计量专项 7/7。未测真实外部请求，不把这些测试计为线上命中复验。

## 4. 下一步需要的最少证据

1. 先选同一时间窗口、同一入口和同一授权分组，各取扩展和 ZoneCode **同一会话内连续两次成功请求**。优先选关闭强缓且第二次为工具结果回传的样本。只需脱敏的网关记录或可定位的时间与请求编号；不要发送鉴权信息、完整提示词或缓存键原值。
2. 每轮对比：请求别名 → 最终模型、后端池、所用缓存策略、是否生成或改写缓存键、保留时间、同客户端两轮的最终前缀一致长度、缓存旁路或未命中原因、原始 `input_tokens` 与 `input_tokens_details.cached_tokens`。不同客户端不要求拥有同一缓存键。
3. 如果仅桌面端未进入对应策略，先查客户端请求头、路由分组和长请求模型识别。若两端策略相同，再核对最终工具与完整指令的首处变化，并隔离最大输出与采样。若网关回包有读取、应用却显示零，再检查第 3 节的计量差异。
4. 只有在授权的测试网关上反复验证单一因素能使现象出现和消失后才判因。当前 [V01](../pending-confirmations.md) 保持未完成。
