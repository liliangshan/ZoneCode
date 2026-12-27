import { Channel, invoke } from '@tauri-apps/api/core';
import type { Label } from '../i18n';
import type { translator } from '../i18n';

export type Kind = 'custom' | 'ssh' | 'mysql' | 'mssql' | 'redis';
export type Step = 'check' | 'start' | 'list' | 'test' | 'close' | 'save';
export type Failure = { step?: Step; code: string; field?: string; at?: [number, number]; detail?: string };
export type Service = {
  label: string; kind: 'npx' | 'node' | 'stdio' | 'http' | 'unknown'; preset: string | null; enabled: boolean; ready: boolean;
  tools: number; readAt: number | null; failure: Failure | null; off: Area[];
};
export type Area = 'main' | 'parallel';
export const areas: Record<Area, Label> = { main: '主工作区', parallel: '并行任务区' };
/** Only third-party receipts include a timestamp (seconds since epoch). */
export type Lost = { id: string; service: string; tool: string } & (
  { at: number; credential?: never } |
  { credential: { area: Area; execution: string; stage: 'unknown' | 'undelivered' | 'withheld' } }
);
export type Status = { instances: Instance[]; lost: Lost[]; receiptsUnavailable: boolean };
/** A running copy of a service. Each chat area has its own. */
export type Instance = { label: string; area: Area; phase: 'waiting' | 'starting' | 'busy' | 'idle'; idle: number | null; local: boolean; memory: number | null };
export const phases: Record<Exclude<Instance['phase'], 'idle'>, Label> = { waiting: '等待可用名额', starting: '正在启动', busy: '正在执行' };
export type Usage = { tools: number; tokens: number; maxTools: number; maxTokens: number; common: number };
/** Too much for every request, so the model searches for all but the common tools. */
export const searched = (usage: Usage) => usage.tools > usage.maxTools || usage.tokens > usage.maxTokens;
export type Services = { revision: string; rows: Service[]; usage: Usage };
export type Detail = { protocol: string; server: string; tools: {
  name: string; description: string; inputSchema: unknown; readOnly: boolean; enabled: boolean; common: boolean; problem: string | null;
}[] };
/** `required`: true, false, or one of two. */
export type Field = { name: string; note: Label; required: boolean | 'either'; value?: string };

const field = (name: string, value: string, note: Label, required: Field['required'] = false): Field => ({ name, value, note, required });
const account: Label = '用户名，建议使用权限最小的专用账号';
const database: Label = '数据库地址，域名或 IP';

/** The published packages and their settings. Nothing here is downloaded until a tool is saved. */
export const templates: Record<Exclude<Kind, 'custom'>, { title: string; label: string; package: string; fields: Field[]; notes: Label[] }> = {
  ssh: { title: 'SSH', label: 'ssh', package: '@liangshanli/mcp-server-ssh', fields: [
    field('SSH_HOST', '', '主机地址，域名或 IP', true),
    field('SSH_PORT', '22', '端口'),
    field('SSH_USERNAME', '', '登录用户名，模型执行的命令拥有这个用户的全部权限', true),
    field('SSH_PASSWORD', '', '登录密码。与私钥二选一，不能同时填', 'either'),
    field('SSH_PRIVATE_KEY_PATH', '', '私钥文件的完整路径。可以用 ~/ 开头', 'either'),
    field('SSH_PRIVATE_KEY_PASSPHRASE', '', '私钥的口令，没有就留空'),
    field('SSH_HOST_FINGERPRINT', '', '主机指纹，格式为 SHA256:…，用来确认连的是正确的服务器。跳过校验时可不填', true),
    field('SSH_SKIP_HOST_VERIFICATION', 'false', '设为 true 可不填指纹，但无法发现有人冒充服务器'),
    field('SSH_CONNECT_TIMEOUT_MS', '15000', '连接超时，毫秒，最大 120000'),
    field('SSH_COMMAND_TIMEOUT_MS', '30000', '单条命令超时，毫秒，最大 3600000'),
  ], notes: ['这个工具没有限制命令的开关。它还能上传、下载文件，会读写本机文件。'] },
  mysql: { title: 'MySQL', label: 'mysql', package: '@liangshanli/mcp-server-mysql', fields: [
    field('MYSQL_HOST', '127.0.0.1', database, true),
    field('MYSQL_PORT', '3306', '端口'),
    field('MYSQL_USER', '', account, true),
    field('MYSQL_PASSWORD', '', '密码'),
    field('MYSQL_DATABASE', '', '默认数据库'),
    field('MYSQL_SSL', 'false', '是否加密连接。开启后会校验证书，地址必须与证书一致'),
    field('READONLY', 'false', '只读模式。开启后只允许 SELECT 和 SHOW，下面三个开关不起作用'),
    field('ALLOW_DDL', 'false', '允许建表、改表、重命名和清空表（TRUNCATE）'),
    field('ALLOW_DROP', 'false', '允许删除表、库等对象'),
    field('ALLOW_DELETE', 'false', '允许删除数据行'),
  ], notes: ['开关只认小写的 "true" 和 "false"。默认能查询、新增和修改，不能删除或改表结构。'] },
  mssql: { title: 'SQL Server', label: 'mssql', package: '@liangshanli/mcp-server-mssqlserver', fields: [
    field('MSSQL_SERVER', '127.0.0.1', database, true),
    field('MSSQL_PORT', '1433', '端口'),
    field('MSSQL_USER', '', account, true),
    field('MSSQL_PASSWORD', '', '密码', true),
    field('MSSQL_DATABASE', '', '要连接的数据库', true),
    field('MSSQL_SCHEMA', 'dbo', '默认架构，SQL 里没写架构时自动补上'),
    field('MSSQL_ENCRYPT', 'false', '是否加密连接，跨公网时应开启'),
    field('MSSQL_TRUST_SERVER_CERTIFICATE', 'true', '是否跳过证书校验。使用正规证书时改为 false'),
    field('ALLOW_DDL', 'false', '允许建表、改表和清空表'),
    field('ALLOW_DROP', 'false', '允许删除表、库等对象'),
    field('ALLOW_DELETE', 'false', '允许删除数据行'),
  ], notes: ['开关只认小写的 "true" 和 "false"。默认能查询、新增和修改，不能删除或改表结构。',
    '这个工具没有只读模式。它只检查 SQL 的开头，SELECT 1; DROP TABLE … 这样的多条语句能绕过上面三个开关，必须靠数据库账号限制权限。'] },
  redis: { title: 'Redis', label: 'redis', package: '@liangshanli/mcp-server-redis', fields: [
    field('HOST', '127.0.0.1', 'Redis 地址，域名或 IP', true),
    field('PORT', '6379', '端口'),
    field('PASSWORD', '', '密码，没有就留空'),
    field('ALLOW_INSERT', 'true', '允许写入数据'),
    field('ALLOW_UPDATE', 'true', '允许修改数据'),
    field('ALLOW_CREATE', 'true', '允许创建键。与 ALLOW_DROP 同时开启时可以重命名键'),
    field('ALLOW_DELETE', 'false', '允许删除数据'),
    field('ALLOW_DROP', 'false', '允许删除整个键'),
  ], notes: ['删掉某个开关等于允许，请保留全部开关。只能连接 0 号库，不支持用户名和 TLS。'] },
};
export const customFields: Field[] = [
  { name: 'command', note: 'MCP 程序名（如 npx、node、uvx、python3、docker）或可执行文件的绝对路径', required: 'either' },
  { name: 'args', note: '参数列表，例如包名或脚本路径，每项加引号', required: false },
  { name: 'env', note: '传给程序的环境变量，值都要加引号', required: false },
  { name: 'url', note: '远程服务地址，与 command 二选一', required: 'either' },
  { name: 'headers', note: '远程服务的请求头，例如令牌', required: false },
];
export const example = `{
  "command": "npx",
  "args": ["-y", "package-name"],
  "env": {}
}`;

export function template(kind: Kind) {
  if (kind === 'custom') return '';
  const { package: name, fields } = templates[kind];
  return JSON.stringify({ command: 'npx', args: ['-y', name], env: Object.fromEntries(fields.map(f => [f.name, f.value])) }, null, 2)
    // Keep the arguments on one line, the way they are usually written.
    .replace(/\[\s+"-y",\s+("[^"]+")\s+\]/, '["-y", $1]');
}

/** Another database of the same kind gets the next free name. */
export function freeLabel(kind: Kind, used: readonly string[]) {
  if (kind === 'custom') return '';
  const base = templates[kind].label, taken = new Set(used.map(s => s.toLowerCase()));
  for (let n = 1; ; n++) {
    const label = n === 1 ? base : `${base}-${n}`;
    if (!taken.has(label)) return label;
  }
}

const isObject = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value);

/** Recognise `{"mysql": {…}}`, `{"mcpServers": {…}}` and the same text without its outer braces. */
export function unwrap(text: string): { label: string; content: string } | 'several' | null {
  let value: unknown;
  for (const source of [text, `{${text.trim().replace(/,$/, '')}}`]) {
    try { value = JSON.parse(source); break; } catch { /* Ordinary edits are often incomplete. */ }
  }
  if (!isObject(value) || 'command' in value || 'url' in value) return null;
  for (const group of ['mcpServers', 'servers']) if (isObject(value[group])) { value = value[group]; break; }
  const rows = Object.entries(value as Record<string, unknown>);
  if (!rows.length || !rows.every(([, row]) => isObject(row) && ('command' in row || 'url' in row))) return null;
  const [first, more] = rows;
  return more || !first ? 'several' : { label: first[0], content: JSON.stringify(first[1], null, 2) };
}

export const steps: Record<Step, Label> = {
  check: '正在检查内容…', start: '正在启动，首次使用可能需要下载…', list: '正在读取工具列表…', test: '正在测试连接…', close: '正在关闭程序…', save: '正在保存…',
};
const reasons: Record<string, Label> = {
  sourceChanged: '来源文件已变化，请重新扫描。', placeholder: '配置含有变量，请在「添加工具」中手动填写实际值。', disabled: '来源中已停用',
  json: '第 {line} 行第 {column} 列格式有误，请检查逗号和引号。', object: '配置内容必须是一个 JSON 对象。',
  kind: '请填写 command 或 url 其中一个，type 要与它一致。', unknown: '不支持字段 {field}，请删除后再保存。',
  command: 'command 请填程序名或绝对路径，参数写在 args 中。不要填写 Shell 命令行或批处理文件。', args: 'args 必须是字符串数组。npx 需要包名，node 需要脚本路径。',
  text: '{field} 的值必须是文字，请加上引号。', masked: '{field} 看起来是隐藏后的内容，请填写真实的值。', required: '请填写 {field}。',
  either: 'SSH_PASSWORD 和 SSH_PRIVATE_KEY_PATH 只能填写一个。',
  executable: '找不到可执行程序。请确认已安装且有执行权限，或在 command 中填写绝对路径。',
  tools: '请先在「设置 → 本地运行环境」准备 Node.js 和 npx。', start: '无法启动这个程序。', exited: '程序启动后退出了，请查看错误输出。',
  protocol: '工具返回的内容不符合 MCP 协议。', invalid: '服务地址或请求头不符合要求。请使用 HTTPS，本机可用 http://127.0.0.1。',
  offline: '无法连接服务地址。', timeout: '工具没有及时响应。', denied: '令牌无效或无权限。', sessionExpired: '服务返回了错误，请稍后重试。',
  status: '服务返回了错误，请稍后重试。', refused: '工具拒绝了连接，请查看错误输出。', version: '暂不支持此工具的协议版本。', noTools: '这个程序没有提供任何工具。',
  locked: '凭据库未解锁，无法读取工具配置。', unavailable: '无法访问项目的 .LLSOAI 目录。请确认项目已打开，且该目录不是链接。',
  damaged: '工具配置已损坏或被改动，无法读取。', newer: '工具配置由更新版本的 ZoneCode 保存，请升级后再打开。',
  foreign: '工具配置来自其他电脑，或凭据库已重建，无法解密。', conflict: '工具配置已在别处修改。请返回列表，重新打开后再试。',
  label: '标志需为 1–24 个字母、数字、下划线或连字符，不能有连续两个下划线，也不能是系统保留名称。', duplicate: '当前工作区已有这个标志，请换一个。',
  missing: '这个工具已不存在，请返回列表。', budget: '常用工具已到上限（最多 {tools} 个工具，约 {tokens} Token）。请先取消其他常用工具。', limit: '配置内容过长，或工具数量过多。', storage: '写入失败，请返回列表核对后再试。',
  several: '一次只能添加一个工具，请逐个添加。', cancelled: '已取消，未保存。', busy: '已有测试正在进行，请稍后再试。',
  package: '下载源没有这个安装包，请检查包名和版本。',
  source: '无法从 npm 源站下载。请检查网络，或在 env 中加入 NPM_CONFIG_REGISTRY，值为 https://registry.npmmirror.com/。',
  connection: '工具可以启动，但无法连接目标服务器。请检查地址、账号和密码。', running: '无法确认程序已退出，未保存。请重启 ZoneCode 后再试。',
};

/** Only a known category becomes interface text. */
export function failure(reason: unknown): Failure {
  if (isObject(reason) && typeof reason.code === 'string' && Object.hasOwn(reasons, reason.code)) return reason as Failure;
  return { code: 'storage' };
}
export function explain(t: ReturnType<typeof translator>, { code, field = '', at = [1, 1] }: Failure, usage?: Usage) {
  return t(reasons[code] ?? '写入失败，请返回列表核对后再试。', { field, line: at[0], column: at[1], tools: usage?.maxTools ?? 100, tokens: (usage?.maxTokens ?? 0).toLocaleString() });
}

/** Run one test and report its steps. The attempt ID is what a cancellation refers to. */
export function runTest(command: 'mcp_service_save' | 'mcp_service_retest' | 'mcp_service_copy' | 'mcp_service_import', data: object, onStep: (step: Step) => void) {
  const attempt = crypto.randomUUID();
  let live = true;
  const progress = new Channel<Step>(step => { if (live && Object.hasOwn(steps, step)) onStep(step); });
  return { attempt, done: invoke<string>(command, { ...data, attempt, progress }).finally(() => { live = false; }),
    cancel: () => { void invoke('mcp_service_cancel', { attempt }).catch(() => { /* The test reports its own end. */ }); } };
}
