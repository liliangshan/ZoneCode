/** Local task queue panel; renders host snapshots only, never schedules a send or interprets CLI state. */
window.createChatQueuePanel = function (root, post, language, stopLabel, copyText, attachmentUI, choices = new Map(), history, restartLabel) {
    let snap, expanded = true, running = false, renderedLanguage, picked, preview, pendingPreview;
    const list = document.createElement('ol');
    list.id = 'task-queue-items';
    const rows = new Map();
    let batchKey;
    const batchLabels = {
        zh:['已完成','全部完成','已结束','{n} 项失败','已跳过，结果未知','查看','复制摘要','{n} 个附件'],
        tw:['已完成','全部完成','已結束','{n} 項失敗','已略過，結果未知','檢視','複製摘要','{n} 個附件'],
        en:['Completed','All completed','Finished','{n} failed','Skipped, result unknown','View','Copy summary','Attachments: {n}'],
        ja:['完了','すべて完了','終了','{n} 件失敗','スキップ、結果不明','表示','要約をコピー','添付 {n} 件'],
        ko:['완료','모두 완료','종료','{n}개 실패','건너뜀, 결과 알 수 없음','보기','요약 복사','첨부 {n}개'],
        fr:['Terminé','Tout est terminé','File terminée','{n} échec(s)','Ignoré, résultat inconnu','Voir','Copier le résumé','Pièces jointes : {n}'],
        de:['Erledigt','Alle erledigt','Beendet','{n} fehlgeschlagen','Übersprungen, Ergebnis unbekannt','Anzeigen','Kurzfassung kopieren','Anhänge: {n}']
    };
    const historyMode = !!root.closest('[data-history-mode]');
    const drafts = new Map();
    const labels = {
        en:['Queue','waiting','Pause','Resume','Skip reviewed task; resume','Edit','Remove','Save','Cancel','Add to queue','Running','Pending review','Paused','Failed','Stopped','Editing'],
        zh:['任务队列','等待','暂停','继续','已核对，跳过该项并继续','编辑','移除','保存','取消','加入队列','执行中','待核对','已暂停','失败','已停止','编辑中'],
        tw:['任務佇列','等候','暫停','繼續','已核對，略過此項並繼續','編輯','移除','儲存','取消','加入佇列','執行中','待核對','已暫停','失敗','已停止','編輯中'],
        ja:['キュー','待機','一時停止','再開','確認済み：スキップして再開','編集','削除','保存','キャンセル','キューに追加','実行中','要確認','一時停止中','失敗','停止','編集中'],
        ko:['작업 대기열','대기','일시 정지','계속','확인한 작업 건너뛰기','편집','제거','저장','취소','대기열에 추가','실행 중','확인 필요','일시 정지','실패','중지됨','편집 중'],
        fr:['File','en attente','Pause','Reprendre','Ignorer après vérification','Modifier','Retirer','Enregistrer','Annuler','Ajouter à la file','En cours','À vérifier','En pause','Échec','Arrêté','Modification'],
        de:['Warteschlange','wartend','Pausieren','Fortsetzen','Geprüft: überspringen','Bearbeiten','Entfernen','Speichern','Abbrechen','Einreihen','Läuft','Zu prüfen','Pausiert','Fehlgeschlagen','Gestoppt','In Bearbeitung']
    };
    const followUp = {
        zh:['强制继续','只在原会话发送一次「继续」，不重发原文或附件。'],
        tw:['強制繼續','只在原對話中傳送一次「繼續」，不重送原文或附件。'],
        en:['Force continue','Send “Continue” once in this chat, without resending the original message or attachments.'],
        ja:['強制続行','元のメッセージや添付ファイルを再送せず、この会話で「続けてください」を一度だけ送信します。'],
        ko:['강제 계속','기존 메시지나 첨부 파일을 다시 보내지 않고 이 대화에 “계속해 주세요”만 한 번 보냅니다.'],
        fr:['Forcer la reprise','Envoyer « Continuez » une seule fois dans cette conversation, sans renvoyer le message ni les pièces jointes.'],
        de:['Fortsetzen erzwingen','„Bitte fortfahren“ einmal in diesem Chat senden, ohne die ursprüngliche Nachricht oder Anhänge erneut zu senden.']
    };
    const reasons = {
    "zh": {
        "manual": "已手动暂停或编辑已中断，请确认后继续。",
        "stopped": "任务已停止，点击继续处理后续任务。",
        "restarted": "工作区已重开，请确认后继续。",
        "untracked": "前序结果未确认，请核对后继续。",
        "failed": "任务失败，请检查后再继续。",
        "cancelled": "任务被取消，请核对后继续。",
        "remote-unavailable": "电脑与中控的连接中断，任务已保留。连接恢复后请点继续。",
        "unknown": "待核对",
        "target": "任务未发送，请在原电脑核对账号、目录和会话。",
        "stop": "停止并保持暂停",
        "succeeded": "任务完成"
    },
    "tw": {
        "manual": "已暫停或編輯中斷，請確認後繼續。",
        "stopped": "工作已停止，請按繼續處理後續項目。",
        "restarted": "工作區已重開，請確認後繼續。",
        "untracked": "前項結果未確認，請核對後繼續。",
        "failed": "工作失敗，請檢查後繼續。",
        "cancelled": "工作已取消，請核對後繼續。",
        "remote-unavailable": "電腦與中控連線中斷，工作已保留。恢復連線後請按繼續。",
        "unknown": "待核對",
        "target": "未傳送，請在原電腦核對帳號、目錄和會話。",
        "stop": "停止並保持暫停",
        "succeeded": "工作完成"
    },
    "en": {
        "manual": "Paused manually or editing interrupted. Check before resuming.",
        "stopped": "Stopped. Resume to process the remaining tasks.",
        "restarted": "Workspace reopened. Check before resuming.",
        "untracked": "Verify the previous result before resuming.",
        "failed": "Task failed. Check before resuming.",
        "cancelled": "Task cancelled. Check before resuming.",
        "remote-unavailable": "Computer disconnected. Tasks saved. Resume after reconnection.",
        "unknown": "Review required",
        "target": "Not sent. Check the original account, folder and chat.",
        "stop": "Stop and keep paused",
        "succeeded": "Task completed"
    },
    "ja": {
        "manual": "一時停止中または編集中断。確認して再開してください。",
        "stopped": "停止しました。残りは再開できます。",
        "restarted": "再起動後です。確認して再開してください。",
        "untracked": "前の結果を確認して再開してください。",
        "failed": "タスク失敗。確認して再開してください。",
        "cancelled": "キャンセル済み。確認して再開してください。",
        "remote-unavailable": "切断中。タスクは保存済みです。再接続後に再開してください。",
        "unknown": "要確認",
        "target": "未送信。元のアカウントとフォルダー、チャットを確認してください。",
        "stop": "停止して一時停止を維持",
        "succeeded": "タスク完了"
    },
    "ko": {
        "manual": "일시 정지 또는 편집 중단. 확인 후 계속하세요.",
        "stopped": "중지됨. 남은 작업은 계속할 수 있습니다.",
        "restarted": "다시 열렸습니다. 확인 후 계속하세요.",
        "untracked": "이전 결과를 확인한 후 계속하세요.",
        "failed": "작업 실패. 확인 후 계속하세요.",
        "cancelled": "작업 취소됨. 확인 후 계속하세요.",
        "remote-unavailable": "연결 끊김. 작업이 저장되었습니다. 다시 연결한 후 계속하세요.",
        "unknown": "확인 필요",
        "target": "전송되지 않음. 원래 계정, 폴더 및 대화를 확인하세요.",
        "stop": "중지 후 일시 정지 유지",
        "succeeded": "작업 완료"
    },
    "fr": {
        "manual": "Pause ou édition interrompue. Vérifiez avant de reprendre.",
        "stopped": "Arrêté. Reprenez les tâches restantes.",
        "restarted": "Espace rouvert. Vérifiez avant de reprendre.",
        "untracked": "Vérifiez le résultat précédent avant de reprendre.",
        "failed": "Échec. Vérifiez avant de reprendre.",
        "cancelled": "Tâche annulée. Vérifiez avant de reprendre.",
        "remote-unavailable": "Connexion perdue. Tâches conservées. Reprenez après reconnexion.",
        "unknown": "À vérifier",
        "target": "Non envoyé. Vérifiez le compte, le dossier et la discussion.",
        "stop": "Arrêter et rester en pause",
        "succeeded": "Tâche terminée"
    },
    "de": {
        "manual": "Pause oder Bearbeitung unterbrochen. Vor dem Fortsetzen prüfen.",
        "stopped": "Gestoppt. Zum Fortfahren fortsetzen.",
        "restarted": "Arbeitsbereich erneut geöffnet. Vor dem Fortsetzen prüfen.",
        "untracked": "Vorheriges Ergebnis vor dem Fortsetzen prüfen.",
        "failed": "Aufgabe fehlgeschlagen. Vor dem Fortsetzen prüfen.",
        "cancelled": "Abgebrochen. Vor dem Fortsetzen prüfen.",
        "remote-unavailable": "Verbindung getrennt. Aufgaben gespeichert. Nach Verbindung fortsetzen.",
        "unknown": "Prüfung nötig",
        "target": "Nicht gesendet. Konto, Ordner und Unterhaltung prüfen.",
        "stop": "Stoppen und pausiert lassen",
        "succeeded": "Aufgabe erledigt"
    }
};
    const copyLabels = {en:'Copy',zh:'复制',tw:'複製',ja:'コピー',ko:'복사',fr:'Copier',de:'Kopieren'};
    /** Use the existing chat language, including Simplified/Traditional Chinese. */
    function locale() { const k = String(language()).toLowerCase(); return /zh-(tw|hant)/.test(k) ? 'tw' : k.split('-')[0]; }
    function words() { return labels[locale()] || labels.en; }
    /** Buttons use native keyboard activation and never submit the composer. */
    function button(text, click, action) {
        const b = document.createElement('button');
        b.type = 'button'; b.textContent = text; b.onclick = click; b.dataset.queueAction = action;
        return b;
    }
    /** Add a queue label without interpreting task text as HTML. */
    function label(className, value) {
        const span = document.createElement('span');
        span.className = className; span.textContent = value;
        return span;
    }
    /** Scope picker and preview responses to the revision and view that requested them. */
    function sameTarget(a, b) { return a && b && a.queueId === b.queueId && a.itemId === b.itemId && a.revision === b.revision; }
    /** Render the same file chips as the composer, keeping edits and preview state inside this row. */
    function renderAttachments(row, item, draft) {
        const items = draft ? draft.attachments : item.attachments || [];
        if (draft && snap.textOnly) return;
        if (!items.length && !draft && !item.failureReason) return;
        const target = {queueId:snap.queueId,itemId:item.itemId,revision:item.revision};
        const bar = document.createElement('div'); bar.className = 'attachment-bar task-queue__attachments';
        for (const [index, a] of items.entries()) {
            const pill = label('attachment-pill', ''); pill.title = a.name;
            const name = label('attachment-pill__label', a.name);
            pill.append(label('attachment-pill__icon', attachmentUI.badge(a.name)), name);
            if (a.image && a.resourceId) {
                const toggle = button('', () => {
                    if (sameTarget(preview,target) && preview.resourceId === a.resourceId) { preview = undefined; pendingPreview = undefined; render(); return; }
                    const requestId = crypto.randomUUID();
                    pendingPreview = {...target,requestId,resourceId:a.resourceId};
                    post({type:'queue/preview',...pendingPreview});
                }, 'preview');
                toggle.className = 'attachment-pill__label task-queue__preview-button'; toggle.textContent = a.name;
                toggle.title = attachmentUI.previewLabel(a.name); toggle.setAttribute('aria-label',toggle.title);
                toggle.setAttribute('aria-expanded',String(!!(sameTarget(preview,target) && preview.resourceId === a.resourceId)));
                name.replaceWith(toggle);
            }
            if (draft) {
                const remove = button('×', () => {
                    draft.attachments.splice(index,1);
                    if (a.resourceId && sameTarget(preview,target) && preview.resourceId === a.resourceId) preview = undefined;
                    if (a.resourceId && sameTarget(pendingPreview,target) && pendingPreview.resourceId === a.resourceId) pendingPreview = undefined;
                    render();
                }, 'remove-attachment');
                remove.className = 'attachment-pill__remove'; remove.title = attachmentUI.removeLabel(a.name);
                remove.setAttribute('aria-label',remove.title); pill.append(remove);
            }
            bar.append(pill);
        }
        if (draft) bar.append(button(attachmentUI.pickLabel(), () => {
            picked = {...target,requestId:crypto.randomUUID()};
            post({type:'queue/pick',...picked});
        }, 'pick'));
        row.append(bar);
        if (item.failureReason === 'attachment' && !snap.attachmentReason) row.append(label('task-queue__attachment-hint', attachmentUI.unavailableLabel()));
        if (sameTarget(preview,target)) {
            const box = document.createElement('div'); box.className = 'task-queue__preview';
            if (preview.image) attachmentUI.renderImage(box,preview.image);
            else box.append(label('task-queue__attachment-hint',attachmentUI.unavailableLabel()));
            row.append(box);
        }
    }
    // A response is a wall-clock observation; elapsed time is a separate,
    // monotonic estimate between native checkpoints. Neither can enqueue work.
    const timingLabels = {
        zh:['最近模型响应','已用时','分','秒','等待授权','等待回答'], tw:['最近模型回應','已用時','分','秒','等待授權','等待回答'],
        en:['Last model response','Elapsed','min','s','Awaiting permission','Awaiting answer'],
        ja:['直近のモデル応答','経過','分','秒','承認待ち','回答待ち'], ko:['최근 모델 응답','경과','분','초','승인 대기','답변 대기'],
        fr:['Dernière réponse du modèle','Durée','min','s','Autorisation en attente','Réponse en attente'],
        de:['Letzte Modellantwort','Dauer','Min.','Sek.','Warte auf Freigabe','Warte auf Antwort']
    };
    let latest, receivedAt = 0, timer, statusNode, elapsedNode;
    function matchesHead(a) {
        const head = snap?.items?.[0];
        return a && head && (head.state === 'running' || head.state === 'dispatching') &&
            a.queueId === snap.queueId && a.itemId === head.itemId && a.executionId === head.executionId &&
            a.generation === snap.generation && Number.isSafeInteger(a.generation) && a.generation > 0;
    }
    function remember(a) {
        if (!matchesHead(a) || !Number.isSafeInteger(a.activitySeq) || a.activitySeq < 0) return false;
        const ms = a.lastModelResponseAtMs;
        if (a.activitySeq ? !Number.isSafeInteger(ms) || ms < 0 || ms > 8640000000000000 : ms !== undefined) return false;
        if (latest && (a.activitySeq < latest.activitySeq || (a.clockRevision ?? 0) < (latest.clockRevision ?? 0) ||
            (a.activitySeq === latest.activitySeq && (ms !== latest.lastModelResponseAtMs || (a.clockRevision ?? 0) <= (latest.clockRevision ?? 0))))) return false;
        latest = a;
        receivedAt = performance.now();
        return true;
    }
    // Match the adjacent todo list for ordinary states. An outstanding question
    // or permission needs a visible label instead of a busy spinner.
    function setStatus(status, kind, text) {
        if (status.dataset.kind === kind) return;
        status.dataset.kind = kind;
        const mark = {succeeded:'✓', failed:'×', cancelled:'−', skipped:'−', editing:'…', unread:'?', unknown:'!', permission:'!', question:'?'};
        status.querySelector('.task-queue__dot').textContent = mark[kind] || '';
        status.querySelector('.task-queue__badge').textContent = text;
        status.title = status.querySelector('.task-queue__sequence').textContent + ' · ' + text;
    }
    function showTime() {
        if (!statusNode || !latest) return;
        const names = timingLabels[locale()] || timingLabels.en;
        const state = latest.waitingFor === 'permission' ? names[4] : latest.waitingFor === 'question' ? names[5] : words()[10];
        setStatus(statusNode, latest.waitingFor || 'running', state);
        if (latest.lastModelResponseAtMs == null) return;
        const date = new Date(latest.lastModelResponseAtMs);
        const value = [date.getHours(),date.getMinutes(),date.getSeconds()].map(n => String(n).padStart(2,'0')).join(':');
        const row = statusNode.parentElement;
        const time = row.querySelector(':scope > time') || document.createElement('time');
        if (time.dateTime === value) return;
        time.className = 'task-queue__time';
        // The implicit time role does not accept an accessible name. Name this
        // readout without making every clock observation a live announcement.
        time.setAttribute('role', 'timer');
        time.setAttribute('aria-live', 'off');
        time.dateTime = time.textContent = value;
        time.title = names[0] + ': ' + value;
        time.setAttribute('aria-label', time.title);
        if (!time.parentNode) row.querySelector(':scope > .task-queue__text')?.after(time);
    }
    function stopTimer() {
        if (timer !== undefined) clearTimeout(timer);
        timer = undefined;
    }
    function refreshClock() {
        stopTimer();
        if (!latest || !running || !root.isConnected || root.hidden || panelDocument.hidden) return;
        showTime();
        if (!elapsedNode || !Number.isSafeInteger(latest.elapsedMs) || latest.elapsedMs < 0) return;
        const counting = latest.counting && !snap.paused && !latest.waitingFor;
        const ms = latest.elapsedMs + (counting ? Math.max(0, performance.now() - receivedAt) : 0);
        const seconds = Math.floor(ms / 1000);
        const names = timingLabels[locale()] || timingLabels.en;
        const value = names[1] + ' ' + (seconds >= 60 ? Math.floor(seconds / 60) + ' ' + names[2] + ' ' : '') + seconds % 60 + ' ' + names[3];
        if (elapsedNode.textContent !== value) {
            elapsedNode.textContent = elapsedNode.title = value;
            elapsedNode.hidden = false;
        }
        const title = root.closest('[data-chat-view]')?.querySelector('.task-process__elapsed[data-execution="' + CSS.escape(latest.executionId) + '"]');
        if (title && title.textContent !== value) title.textContent = value;
        if (counting) timer = setTimeout(refreshClock, Math.max(16, Math.ceil(1000 - ms % 1000)));
    }
    const panelDocument = root.ownerDocument;
    panelDocument.addEventListener('visibilitychange', refreshClock);
    panelDocument.defaultView?.addEventListener('focus', refreshClock);
    // A batch supplies order and summaries, never revisions, execution IDs, or edit rights.
    function projection(s, items) {
        const b = s?.batch;
        if (b?.format !== 1 || b.atVersion !== s.version || !Array.isArray(b.rows) || !b.rows.length ||
            b.total !== b.rows.length || !b.id) return;
        const live = new Map(items.map(i => [i.itemId, i]));
        const visible = [], seen = new Set();
        let last = 0, successes = 0, current;
        for (const r of b.rows) {
            if (!r?.itemId || seen.has(r.itemId) || !Number.isSafeInteger(r.number) || r.number <= last || typeof r.title !== 'string') return;
            seen.add(r.itemId); last = r.number;
            const i = live.get(r.itemId);
            if (i) {
                if (i.state !== r.state) return;
                current ??= i.itemId;
                visible.push({ ...i, sequence:r.number, title:r.title });
            } else {
                if (!['succeeded','cancelled','failed','skipped'].includes(r.state)) return;
                if (r.state === 'succeeded') successes++;
                visible.push({itemId:r.itemId, sequence:r.number, state:r.state, title:r.title, terminal:true,
                    terminalExecutionId:r.terminalExecutionId, attachmentCount:r.attachmentCount, canReadDetail:r.canReadDetail === true,
                    result:r.state === 'succeeded' ? r.resultPreview : undefined, truncated:r.previewTruncated});
            }
        }
        if (successes !== b.completed || current !== b.currentItemId || items.some(i => !seen.has(i.itemId) && !i.imageTaskId && !i.directOnly)) return;
        return { ...b, visible };
    }
    let opened;
    function closeResult(focus = false) {
        const old = opened;
        opened = undefined;
        old?.close(focus);
    }
    function resultControls(row, i, state, actions, names) {
        const summary = i.result ? i.result + (i.truncated ? '…' : '') : '';
        if (i.attachmentCount) row.append(label('task-queue__files',names[7].replace('{n}',i.attachmentCount)));
        if (i.canReadDetail) {
            const detail = document.createElement('div');
            detail.className = 'task-queue__detail'; detail.id = 'queue-detail-'+crypto.randomUUID();
            detail.textContent = [i.title, state, summary].filter(Boolean).join('\n');
            const view = button(names[5], () => {
                const same = opened?.row === row;
                const y = row.getBoundingClientRect().top;
                closeResult();
                if (same) return;
                let cancel;
                row.detailOpen = true; sync();
                list.scrollTop += row.getBoundingClientRect().top - y;
                opened = {row,close(focus) {
                    cancel?.(); row.detailOpen = false; sync();
                    if (focus) view.focus({preventScroll:true});
                }};
                if (i.terminalExecutionId && snap.generation && history) {
                    cancel = history.detail(detail,{kind:'batch',queueId:snap.queueId,generation:snap.generation,
                        batchId:snap.batch.id,itemId:i.itemId,executionId:i.terminalExecutionId});
                }
            },'detail');
            row.onkeydown = event => {
                if (event.key === 'Escape' && opened?.row === row) { event.preventDefault(); closeResult(true); }
            };
            view.setAttribute('aria-controls',detail.id);
            if (summary) view.title = summary;
            function sync() {
                detail.hidden = !row.detailOpen;
                view.setAttribute('aria-expanded',String(!!row.detailOpen));
            }
            sync(); actions.append(view);
            if (summary) {
                const copy = button(copyLabels[locale()] || copyLabels.en, () => copyText(i.result), 'copy');
                copy.title = names[6]; copy.setAttribute('aria-label',names[6]); actions.append(copy);
            }
            row.append(actions,detail);
        } else if (summary) {
            const preview = label('task-queue__result',summary);
            preview.title = summary;
            row.append(preview);
        }
    }
    /** Keep the list and each surviving row connected, including the IME composition target. */
    function render() {
        stopTimer();
        statusNode = elapsedNode = undefined;
        const w = words(), s = snap, items = s?.items || [];
        const batch = projection(s,items), names = batchLabels[locale()] || batchLabels.en;
        const key = batch && JSON.stringify(['batch',s.queueId,batch.id]);
        if (key !== batchKey) {
            closeResult();
            batchKey = key; expanded = key ? choices.get(key) ?? true : true;
            rows.clear(); list.replaceChildren(); list.scrollTop = 0;
        }
        if (batch) root.dataset.batch = batch.id; else delete root.dataset.batch;
        const readOnly = historyMode && !s?.canManage || s?.canManage === false;
        // A native review authorizes the head decision, not tail mutations.
        const rowsReadOnly = readOnly || (historyMode && !!s?.unknownId);
        const waiting = items.filter(i => i.state === 'waiting' || i.state === 'editing');
        renderedLanguage = language();
        root.hidden = !batch && !running && !items.length && !s?.paused && !s?.reconnect;
        if (root.hidden) { root.replaceChildren(); list.replaceChildren(); rows.clear(); return; }
        root.setAttribute('aria-label', w[0]);
        root.dataset.collapsed = String(!expanded);
        const focus = root.contains(panelDocument.activeElement) ? panelDocument.activeElement : null;
        const focused = focus?.dataset.editId;
        const actionKey = focus?.dataset.queueAction, focusItem = focus?.closest('li')?.dataset.itemId;
        const bar = document.createElement('div'); bar.className = 'task-queue__bar';
        const toggle = button('', () => {
            expanded = !expanded;
            if (key) {
                if (choices.size >= 4096 && !choices.has(key)) choices.delete(choices.keys().next().value);
                choices.set(key,expanded);
            }
            render();
        }, 'toggle');
        toggle.className = 'task-queue__toggle';
        const chevron = label('task-queue__chevron', '›'); chevron.setAttribute('aria-hidden', 'true');
        const count = batch ? batch.completed+'/'+batch.total : waiting.length + ' ' + w[1];
        const heading = label('task-queue__heading', '');
        heading.append(label('task-queue__title', w[0]), '(', label('task-queue__count', count), ')');
        toggle.append(chevron, heading);
        if (batch) {
            const failures = batch.rows.filter(r => r.state === 'failed').length;
            const phase = batch.phase === 'succeeded' ? names[1] : batch.phase === 'review' ? w[11] : batch.phase === 'ended'
                ? names[2] + (failures ? ' · ' + names[3].replace('{n}',failures) : '') : '';
            if (phase) toggle.append(label('task-queue__summary',phase));
            const current = batch.rows.find(r=>r.itemId === batch.currentItemId);
            if (!expanded && current) {
                const brief = label('task-queue__current',current.title); brief.title=current.title; toggle.append(brief);
            }
        }
        if (s?.paused) toggle.append(label('task-queue__paused', w[12]));
        if (running) {
            elapsedNode = label('task-queue__elapsed', '');
            elapsedNode.hidden = true;
            toggle.append(elapsedNode);
        }
        toggle.setAttribute('aria-expanded', String(expanded));
        toggle.setAttribute('aria-controls', 'task-queue-items');
        const actions = document.createElement('div'); actions.className = 'task-queue__actions';
        if (s?.reconnect) {
            const names = s.reread === true
                ? {zh:'重新读取',tw:'重新讀取',en:'Reload status',ja:'状態を再読込',ko:'상태 다시 읽기',fr:'Relire l’état',de:'Status neu laden'}
                : {zh:'重新连接',tw:'重新連線',en:'Reconnect',ja:'再接続',ko:'다시 연결',fr:'Reconnecter',de:'Neu verbinden'};
            actions.append(button(names[locale()] || names.en, () => {
                if (snap === s) post({type:'queue/read'});
            }, 'reconnect'));
        }
        if (readOnly && restartLabel && s?.canRestartCli && s.paused && !running && !s.reconnect) {
            actions.append(button(restartLabel(), () => {
                if (snap === s) post({type:'cli/restart', queueId:s.queueId, generation:s.generation, version:s.version});
            }, 'restart'));
        }
        if (!readOnly && !s?.reviewOnly && s?.paused !== 'attachment' && (items.length || s?.paused)) {
            // CC resume prepares an owner-bound draft. A generic Resume must
            // never reset the step budget or accept a review implicitly.
            const resumeFlow = s.paused && !s.unknownId && items[0]?.taskFlow && items[0].state === 'waiting';
            actions.append(button(s.unknownId ? w[4] : s.paused ? w[3] : w[2], () => {
                if (snap !== s) return;
                if (resumeFlow) post({type:'taskFlow/open'});
                else post({type:s.paused?'queue/resume':'queue/pause',queueId:s.queueId,version:s.version,acknowledgeUnknown:s.unknownId});
            }, 'pause'));
        }
        if (s?.unknownId && s.retryStep && !readOnly) {
            actions.append(button(s.retryStep, () => post({type:'queue/retryStep', queueId:s.queueId, version:s.version, executionId:s.unknownId}), 'retry-step'));
        }
        const reason = reasons[locale()] || reasons.en;
        const held = !running && items.find(i => i.state === (s?.unknownId ? 'unknown' : 'running'));
        if (held && (s.unknownId || s.idleId)) {
            const executionId = s.unknownId || s.idleId;
            const force = s.unknownId && s.canForceContinue === true;
            const [text, hint] = followUp[locale()] || followUp.en;
            const action = button(force ? text : reason.stop, () => {
                if (snap !== s || !action.isConnected) return;
                post({type:force ? 'queue/continueItem' : s.unknownId ? 'queue/reviewStop' : 'queue/stopItem',
                    queueId:s.queueId, version:s.version, itemId:held.itemId, revision:held.revision, executionId,
                    ...(force ? {generation:s.generation} : {})});
            }, 'hold');
            if (force) action.title = hint;
            actions.append(action);
        }
        const owner = items[0];
        const active = owner && (owner.state === 'running' || owner.state === 'dispatching') ? owner : null;
        if (running && (!batch || (!readOnly && active?.executionId))) {
            const text = stopLabel();
            // A delayed second click on the previous row must not stop its newly dispatched successor.
            const stop = button('', () => {
                if (running && s === snap && stop.isConnected) post({type:'user/cancel',queueItemId:active?.itemId, ...(active?.executionId ? {executionId:active.executionId} : {})});
            }, 'stop');
            stop.className = 'task-queue__stop';
            stop.title = text; stop.setAttribute('aria-label', text);
            const icon = label('task-queue__stop-icon', ''); icon.setAttribute('aria-hidden', 'true');
            stop.append(icon);
            actions.append(stop);
        }
        bar.append(toggle, actions);
        const top = list.getBoundingClientRect().top;
        const anchor = expanded && Array.from(list.children).find(el => el.getBoundingClientRect().bottom > top);
        // Scroll positions are quantized in WebKit. Match the rendered pixel on
        // each side rather than truncating a fractional delta when assigning scrollTop.
        const relativeTop = node => Math.round(node.getBoundingClientRect().top - list.getBoundingClientRect().top);
        const offset = anchor && relativeTop(anchor);
        list.hidden = !expanded;
        if (list.parentNode !== root) root.append(list);
        for (const child of Array.from(root.children)) if (child !== list) child.remove();
        list.before(bar);
        if (batch) {
            const progress = document.createElement('progress');
            progress.className = 'task-queue__progress'; progress.max = batch.total; progress.value = batch.completed;
            progress.title = w[0] + ' · ' + names[0] + ' ' + count;
            progress.setAttribute('aria-label', progress.title); progress.setAttribute('aria-valuetext',count);
            list.before(progress);
        }
        const auto = s?.paused === 'manual' && owner?.taskFlow && owner.failureReason === 'autoContinue';
        const interruption = {zh:'自动继续未启动，请检查后继续。',tw:'自動繼續未啟動，請檢查後繼續。',en:'Automatic continuation did not start. Check before resuming.',ja:'自動続行できませんでした。確認後に再開してください。',ko:'자동으로 이어지지 않았습니다. 확인 후 계속하세요.',fr:'La suite automatique n’a pas démarré. Vérifiez avant de reprendre.',de:'Die automatische Fortsetzung ist nicht gestartet. Vor dem Fortsetzen prüfen.'};
        const pauseText = auto ? interruption[locale()] || interruption.en : s?.paused === 'attachment' ? s.attachmentReason : Object.hasOwn(reason, s?.paused) && reason[s.paused];
        const reviewShown = s?.paused === 'unknown' && (batch?.phase === 'review' || (expanded && owner?.state === 'unknown'));
        if (s?.paused && !readOnly && pauseText && !reviewShown) {
            const note = label('task-queue__reason', pauseText);
            note.setAttribute('role','status');
            if (auto) note.dataset.autoContinue = 'true';
            if (s.paused === 'attachment') note.dataset.attachmentError = 'true';
            bar.after(note);
        }
        const visible = batch?.visible ?? items;
        const keep = new Set(visible.map(i => i.itemId));
        for (const [id,row] of rows) if (!keep.has(id)) {
            if (opened?.row === row) closeResult();
            row.remove(); rows.delete(id);
        }
        let position = 0, focusEditor;
        for (const i of visible) {
            const row = rows.get(i.itemId) || document.createElement('li');
            rows.set(i.itemId,row);
            if (list.children[position] !== row) list.insertBefore(row,list.children[position] || null);
            position++;
            const stamp = i.terminal && JSON.stringify([key,s.generation,language(),i]);
            if (stamp && row.terminalStamp === stamp) continue;
            if (opened?.row === row) closeResult();
            row.terminalStamp = stamp;
            const editing = !rowsReadOnly && i.state === 'editing' && i.editableHere !== false;
            const field = editing && row.editRevision === i.revision && row.querySelector('textarea');
            // Never reparent the focused editor. Adjacent controls may change language,
            // attachment counts or rights while a composition is still in progress.
            if (field) {
                for (const child of Array.from(row.children)) if (child !== field) child.remove();
            } else row.replaceChildren();
            const stale = !running && active?.itemId === i.itemId && (s?.reread === true ||
                (historyMode && s?.canManage === false && i.state === 'dispatching'));
            const pendingStatus = {zh:'状态待读取',tw:'狀態待讀取',en:'Status pending',ja:'状態の確認待ち',ko:'상태 확인 대기',fr:'État à vérifier',de:'Status ausstehend'};
            row.dataset.state = stale ? 'unread' : i.state; row.dataset.itemId = i.itemId;
            const state = stale ? (pendingStatus[locale()] || pendingStatus.en) :
                i.state === 'succeeded' ? names[0] : i.state === 'skipped' ? names[4] :
                i.state === 'editing' ? w[15] : i.state === 'waiting' ? w[1] : i.state === 'unknown' ? w[11] : i.state === 'failed' ? w[13] : i.state === 'cancelled' ? w[14] : w[10];
            const status = document.createElement('span'); status.className = 'task-queue__status';
            const dot = label('task-queue__dot', '');
            dot.setAttribute('aria-hidden', 'true');
            status.append(dot, label('task-queue__sequence', '#' + i.sequence), label('task-queue__badge', ''));
            setStatus(status, row.dataset.state, state);
            if (active && i.itemId === active.itemId) statusNode = status;
            row.prepend(status);
            const action = (action, text, attachments) => post({type:'queue/edit',queueId:s.queueId,action,itemId:i.itemId,revision:i.revision,text,attachments});
            const rowActions = document.createElement('div'); rowActions.className = 'task-queue__actions';
            if (editing) {
                const previous = drafts.get(i.itemId), fresh = previous?.revision !== i.revision;
                const draft = fresh ? {revision:i.revision,text:i.text ?? '',attachments:[...(i.attachments || [])]} : previous;
                drafts.set(i.itemId,draft);
                const editor = field || document.createElement('textarea');
                editor.dataset.editId = i.itemId; editor.rows = 2; editor.setAttribute('aria-label', w[5] + ' #' + i.sequence);
                row.editRevision = i.revision;
                if (!field) {
                    editor.value = draft.text;
                    row.append(editor);
                    if (fresh && !focused && expanded && (!actionKey || actionKey === 'begin')) focusEditor = editor;
                }
                editor.onkeydown = e => { if (e.key === 'Escape' && !e.isComposing) { e.preventDefault(); action('cancel'); } };
                const save = button(w[7], () => action('save',draft.text,draft.attachments.map(a => a.resourceId ? {resourceId:a.resourceId} : a)), 'save');
                const updateSave = () => { save.disabled = !draft.text.trim() && !draft.attachments.length; };
                editor.oninput = () => { draft.text = editor.value; updateSave(); }; updateSave();
                rowActions.append(save, button(w[8], () => action('cancel'), 'cancel'));
                editor.before(rowActions);
                if (attachmentUI) renderAttachments(row,i,draft);
            } else {
                const text = label('task-queue__text', i.title ?? i.text ?? ''); text.title = text.textContent; row.append(text);
                if (i.terminal) {
                    resultControls(row,i,state,rowActions,names);
                    continue;
                }
                const resolving = historyMode && root.closest('[data-submission-pending]');
                if (!rowsReadOnly && i.state === 'waiting' && !i.taskFlow && (!resolving || i.itemId === owner?.itemId)) {
                    if (!resolving && i.flowDone === undefined) rowActions.append(button(w[5], () => action('begin'), 'begin'));
                    rowActions.append(button(w[6], () => action('remove'), 'remove'));
                    row.append(rowActions);
                } else if (!rowsReadOnly && i.state === 'failed') {
                    if (i.text) rowActions.append(button(copyLabels[locale()] || copyLabels.en, () => copyText(i.text), 'copy'));
                    // Desktop may read legacy failures, but Remove only accepts waiting rows.
                    if (!historyMode) rowActions.append(button(w[6], () => action('remove'), 'remove'));
                    if (rowActions.childElementCount) row.append(rowActions);
                }
                if (attachmentUI) renderAttachments(row,i);
            }
        }
        if (anchor && list.contains(anchor)) list.scrollTop += relativeTop(anchor) - offset;
        if (focusEditor) focusEditor.focus();
        refreshClock();
        if (actionKey && !root.contains(panelDocument.activeElement)) {
            const same = Array.from(root.querySelectorAll('button')).find(b => b.dataset.queueAction === actionKey && b.closest('li')?.dataset.itemId === focusItem);
            (same || toggle).focus({preventScroll:true});
        }
    }
    return {
        /** Replace only monotonically newer snapshots for the same generation. */
        update(s) {
            if (s && snap?.queueId === s.queueId && s.version < snap.version) return;
            if (snap?.queueId !== s?.queueId) drafts.clear();
            snap = s;
            if (!matchesHead(latest)) latest = undefined;
            remember(s?.activity);
            const current = (target, test) => s?.items.some(i => sameTarget(target,{...i,queueId:s.queueId}) && test(i));
            for (const [id,draft] of drafts) if (!current({queueId:s?.queueId,itemId:id,revision:draft.revision},i => i.state === 'editing' && i.editableHere !== false)) drafts.delete(id);
            if (!current(picked,i => i.state === 'editing' && i.editableHere !== false)) picked = undefined;
            if (!current(preview,i => i.attachments?.some(a => a.resourceId === preview.resourceId))) preview = undefined;
            if (!current(pendingPreview,i => i.attachments?.some(a => a.resourceId === pendingPreview.resourceId))) pendingPreview = undefined;
            render();
        },
        /** Settle only the matching local picker/preview; switched or cancelled edits ignore stale responses. */
        attachmentResult(m) {
            if (m.type === 'queue/picked' && sameTarget(picked,m) && picked.requestId === m.requestId) {
                picked = undefined;
                const draft = drafts.get(m.itemId);
                if (!draft) return;
                for (const a of m.attachments || []) if (a?.path && !draft.attachments.some(old => old.path === a.path)) draft.attachments.push(a);
                render();
            } else if (m.type === 'queue/previewResult' && sameTarget(pendingPreview,m) && pendingPreview.requestId === m.requestId && pendingPreview.resourceId === m.resourceId) {
                pendingPreview = undefined; preview = m; render();
            }
        },
        /** Live evidence never replaces an editor, changes stop ownership or advances the queue. */
        elapsedFor(execution) { return latest?.executionId === execution ? elapsedNode?.textContent : ''; },
        activity(a) { if (running && remember(a)) refreshClock(); },
        dispose() {
            stopTimer();
            panelDocument.removeEventListener('visibilitychange', refreshClock);
            panelDocument.defaultView?.removeEventListener('focus', refreshClock);
            latest = statusNode = elapsedNode = undefined;
        },
        /** Show the stop action in the queue bar, independent of draft changes or queue availability. */
        controls(active) {
            if (running === active && renderedLanguage === language()) return;
            if (running && !active) latest = undefined;
            running = active;
            render();
        },
        get skippedLabel() { return (batchLabels[locale()] || batchLabels.en)[4]; },
        get state() { return snap; }
    };
};
