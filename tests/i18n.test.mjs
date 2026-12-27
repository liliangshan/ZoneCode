import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import ts from 'typescript';
import { languages, systemLanguage, localize, messages, systemCopy, translator } from '../src/i18n/index.ts';

test('language: region, script, invalid locale and per-key English fallback', () => {
  for (const [tag, code] of Object.entries({ 'zh-CN':'zh-cn', 'zh_HK':'zh-tw', 'zh-Hant-CN':'zh-tw', 'zh-Hans-TW':'zh-cn', 'ja-JP':'ja', 'ko-KR':'ko', 'fr-CA':'fr', 'de-AT':'de', 'en-GB':'en', 'es-ES':'en' })) {
    assert.equal(systemLanguage([tag]), code, tag);
  }
  assert.equal(systemLanguage(['invalid!', 'es-MX', 'de-CH']), 'de');
  assert.equal(localize('de', '设置', ['Settings']), 'Settings');
  assert.equal(localize('fr', '设置', ['Settings', '設定', '設定', '설정', '  ']), 'Settings');
  assert.equal(translator('de')('附件：{name}', { name: '设置-{area}.$&' }), 'Anhang: 设置-{area}.$&');
});

test('language: all desktop entries, placeholders and notification destinations', () => {
  assert.equal(Object.keys(languages).length, 7);
  for (const [key, cells] of Object.entries(messages)) {
    assert.equal(cells.length, 6, key);
    for (const value of cells) {
      assert.ok(value.trim(), key);
      assert.deepEqual((value.match(/\{\w+\}/g) ?? []).sort(), (key.match(/\{\w+\}/g) ?? []).sort(), key);
    }
  }
  for (const code of Object.keys(languages)) {
    const copy = systemCopy(code);
    assert.ok([...copy.setup, ...Object.values(copy.tray), ...Object.values(copy.permission)].every(Boolean));
    for (const kind of ['finished', 'failed', 'question', 'authorization']) {
      const main = copy.notification(kind, '项目-{area}', 'main');
      const parallel = copy.notification(kind, '项目-{area}', 'parallel');
      assert.ok(main.title && main.body.startsWith('项目-{area} · '));
      assert.notEqual(main.body, parallel.body);
    }
  }
});

const legacy = file => readFileSync(new URL(`../packages/chat-ui/legacy/${file}.js`, import.meta.url), 'utf8');
const codes = Object.keys(languages);
// Entry → rendered keys, not the extension's session manager, restart, editor or browser consent UI.
// The sample port exposes editing; history/scratch/archive ports never expose resend.
const desktopEntries = {
  composer: `composerPlaceholder attachFile contextPanelAria clearContext dropFilesHere removeAttachment genericFile
    sendMessage stopResponse pasteImageFailed pasteImageLimit pasteImagePending previewError previewPrefix
    selectionName attachSelection voiceInput mcpTools projectCredentials remoteOfficeTitle remoteOfficeLabel`,
  models: `modelsBarNormal modelsBarTaskFlow openModelPicker noModelConfigured taskFlowNotConfigured taskFlowNotConfiguredToast
    compactionNotConfigured pickerTitle pickerDescription pickerClose pickerNormalSection pickerNormalHint pickerOnSave
    pickerTaskFlowSection pickerTaskFlowHint pickerCompactionSection pickerCompactionHint pickerRestartHint pickerCancel
    pickerSave unavailable reasoningTitle reasoningAria reasoningAuto reasoningLow reasoningMedium reasoningHigh reasoningXHigh
    subagentsLabel subagentsTitle autoCompactLabel autoCompactTitle`,
  context: `contextUsage contextWindowTitle contextWindowReserved contextWindowCompact meterThreshold compactWorking
    autoCompactDisabled compactFailed compactSameSession unknownError
    compactHeading before after saved tokenUnit showSummary hideSummary cacheSolutionLink cacheSolutionTitle cacheSolutionSteps
    cacheSolutionSettings cacheSolutionSessionHint cacheSolutionCaveat cacheSolutionUnknownModel cacheSolutionClose`,
  queue: `ccTaskFlow taskHistory queueNotReady retryFlow flowDraftBusy flowStart flowNew flowTextOnly restoreTitle
    restoreDesc restoreContinue restoreClear restoreDismiss taskTodoTitle taskTodoOpen taskTodoToggleAria taskTodoStatusPending taskTodoStatusInProgress
    taskTodoStatusCompleted taskTodoStatusBlocked claudeTodoTitle claudeTodoToggleAria`,
  prompt: `assistantNeedsConfirmation askManyQuestions askOneQuestion noQuestionText multiSelect customReplyLabel
    customReplyPlaceholder sendReply cancel`,
  messages: `copy copyCode copySuccess copyBodySourceFailed longTextOutput longCodeBlock longDiffOutput
    collapsibleSummary truncatedChars usageModel usageInput usageOutput usageCacheWrite usageCacheRead usageCacheHit usageRead
    usageWrite usageHit usageInterrupted usageUnknown toolRunning toolSuccess toolFailed toolPermissionDenied toolPending toolCancelled
    toolFile toolError toolDesc toolTimeout toolMode toolBackground toolReplaceAll toolSize toolLine toolLines toolPreview
    toolNotebook toolCellId toolCellType toolEditMode toolSource toolUrl toolQuery toolPrompt toolAllowed toolBlocked
    toolAgent toolModel toolIsolation toolInput toolQuestion toolPages toolTodoCount toolQuestionCount toolOnce toolCredentialList toolCredentialWaiting toolCredentialSaved toolCredentialCancelled`,
  sample: 'resendTitle resendAria resendConfirm resendCancel resendEditorAria',
};

// Run the actual classic-script initialization up to the first widget, before t() can hide a missing cell.
function chatRows(native) {
  const window = {};
  runInNewContext(legacy('taskHistory'), { window });
  const source = legacy('main');
  const start = source.indexOf('const DEFAULT_CHAT_LANGUAGE');
  const end = source.indexOf('const imageGenerationUi =');
  assert.ok(start > 0 && end > start);
  return runInNewContext(`${source.slice(start,end)}\nchatTranslations`, {
    window, host:{ desktop:true, historyMode: native ? 'saved' : undefined }, viewRoot:{ hasAttribute: () => native },
  });
}

function checkCells(table, keys, entry, queue = false) {
  const slots = text => (text.match(/\{\w+\}/g) ?? []).sort();
  for (const code of codes) {
    const row = table[queue ? ({'zh-cn':'zh','zh-tw':'tw'}[code] ?? code) : code];
    assert.ok(row, `${entry}.${code}`);
    for (const key of keys) {
      const id = `${entry}.${code}.${key}`;
      assert.ok(Object.hasOwn(row,key) && typeof row[key] === 'string' && row[key].trim(),id);
      assert.deepEqual(slots(row[key]),slots(table.en[key]),id);
    }
  }
}

for (const [entry, words] of Object.entries(desktopEntries)) test(`Z34 desktop chat: ${entry} names and slots`, () => {
  checkCells(chatRows(entry !== 'sample'), words.trim().split(/\s+/), entry);
});

test('Z34 queue, history, flow, permissions, thinking and image tables have all seven raw rows', () => {
  // Read literal tables, including inline retry/status variants, without running DOM, network or host code.
  for (const [file, names] of Object.entries({
    main: ['flowLabels','taskLabels','labels'], taskQueue:['labels','reasons','followUp','batchLabels','timingLabels','copyLabels','interruption','pendingStatus','names'],
    taskHistory:['labels','gap','failed'], permissionPicker:['copy'], thinking:['labels'],
  })) {
    const source = ts.createSourceFile(file + '.js', legacy(file), ts.ScriptTarget.ESNext, true);
    const seen = new Set();
    function visit(node) {
      if (ts.isObjectLiteralExpression(node)) {
        const parent = ts.isConditionalExpression(node.parent) ? node.parent.parent : node.parent;
        const name = parent.name?.text;
        if (names.includes(name) && node.properties.some(p => ['en','zh','zh-cn'].includes(p.name?.text))) {
          seen.add(name);
          const table = runInNewContext(`(${node.getText()})`);
          for (const key of Object.keys(table)) if (typeof table[key] === 'string') table[key] = [table[key]];
          checkCells(table,Object.keys(table.en),`${file}.${name}`,file==='taskQueue');
        }
      }
      ts.forEachChild(node,visit);
    }
    visit(source);
    assert.deepEqual([...seen].sort(),names.sort(),file);
  }
  const src = legacy('imageGeneration');
  const end = src.indexOf('window.imageGenerationLabel =');
  assert.ok(end > 0);
  const rows = runInNewContext(`${src.slice(0,end)}return translations;})()`);
  checkCells(rows,Object.keys(rows.en),'imageGeneration');
});
