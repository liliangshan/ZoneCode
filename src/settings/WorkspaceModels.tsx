import type { AreaPolicy, ModelChoices, ModelKey } from '../bridge/storage';
import { AccessChoice } from './AccessChoice';
import { Dropdown } from '../shell/Dropdown';
import { useText } from '../i18n/context';
import { modelLabel } from './modelSettings';
import type { Provider } from './preferences';

export type Defaults = { revision: string; choices: ModelChoices; image: ModelKey | null; policy: AreaPolicy };
const effort = { auto: '自动', low: '低', medium: '中', high: '高', xhigh: '极高' } as const;
const roles = { normal: '普通模型', taskFlow: '任务流模型', compaction: '压缩模型', image: '图片模型' } as const;
type Role = keyof typeof roles;
const id = (key: ModelKey | null) => key ? JSON.stringify([key.providerId, key.modelId]) : '';
const choice = (value: Defaults, role: Role) => role === 'image' ? value.image : value.choices[role];
export function modelOptions(providers: readonly Provider[]) {
  return providers.filter(p => p.enabled !== false && p.revision).flatMap(p => p.models.map(modelId => ({
    key: { providerId: p.id, modelId }, name: `${p.name} · ${modelLabel(p, modelId)}`, preferred: p.defaultModel === modelId,
  })));
}
type Options = ReturnType<typeof modelOptions>;
export function validModels(value: Defaults, options: Options) {
  return (Object.keys(roles) as Role[]).every(role => {
    const key = choice(value, role);
    return !key ? role !== 'normal' : options.some(o => id(o.key) === id(key));
  });
}

export function WorkspaceModels({ value, options, change, disabled }: {
  value: Defaults; options: Options; change: (v: Defaults) => void; disabled: boolean;
}) {
  const t = useText();
  const policy = value.policy;
  function update(patch: Partial<AreaPolicy>) { change({ ...value, policy: { ...policy, ...patch } }); }
  function modelSelect(role: Role) {
    const current = id(choice(value, role));
    const selected = options.find(o => id(o.key) === current);
    return <Dropdown key={role} name={role} label={t(roles[role])} value={current} disabled={disabled}
      options={[
        ...(current && !selected ? [{ value: current, label: t('模型不可用，请重新选择。'), disabled: true }] : []),
        ...(role !== 'normal' ? [{ value: '', label: t(role === 'image' ? '暂不设置' : '跟随普通模型') }] : []),
        ...options.map(o => ({ value: id(o.key), label: o.name })),
      ]}
      onChange={next => {
        const key = options.find(o => id(o.key) === next)?.key ?? null;
        if (role === 'image') change({ ...value, image: key });
        else change({ ...value, choices: { ...value.choices, [role]: key } });
      }} />;
  }
  return <>
    <p className="setup-intro">{t('新项目沿用这些设置。修改项目设置会更新对应的全局默认值，不覆盖其他项目。')}</p>
    <div className="setup-grid">
      {modelSelect('normal')}{modelSelect('taskFlow')}{modelSelect('compaction')}
      <div className="image-choice">{modelSelect('image')}
        <p className="setup-note image-help">{t('请只选择支持图片生成的模型。')}</p>
      </div>
      <Dropdown<AreaPolicy['reasoningEffort']> name="reasoningEffort" label={t('思考模式')} value={policy.reasoningEffort}
        disabled={disabled} onChange={reasoningEffort => update({ reasoningEffort })}
        options={(Object.keys(effort) as (keyof typeof effort)[]).map(value => ({ value, label: t(effort[value]) }))} />
      <AccessChoice mode={policy.permissionMode} disabled={disabled} change={permissionMode => update({ permissionMode })} />
    </div>
    <div className="setup-toggles">
      <div className="preference-row"><strong>{t('自动压缩')}</strong><button type="button" className="settings-switch" role="switch" aria-label={t('自动压缩')}
        aria-checked={policy.autoCompact} disabled={disabled} onClick={() => update({ autoCompact: !policy.autoCompact })}/></div>
      {policy.permissionMode === 'bypassPermissions' && <p className="setup-note" role="status">{t('仅对可信项目启用。此偏好不会授予系统管理员权限。')}</p>}
    </div>
  </>;
}
