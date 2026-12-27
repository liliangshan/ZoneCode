/** Read-only task queries. A page, a history expansion and a batch expansion have
 * independent lifetimes. No command, attachment URI or rendered HTML is accepted. */
(function () {
    const labels = {
        'zh-cn': ['任务历史','上一页','下一页','读取中…','暂无任务历史','读取失败','重试','详情校验失败','原记录缺失','详情不可用','已核对并跳过，结果未知','原任务','附件名称','中间回复','最终答复','无最终答复','内容已截断','复制已保存部分','主工作区','副工作区','已完成','失败','已取消','已跳过','附件任务','关闭','读取超时'],
        'zh-tw': ['任務歷史','上一頁','下一頁','讀取中…','暫無任務歷史','讀取失敗','重試','詳細資料驗證失敗','原記錄遺失','詳細資料不可用','已核對並略過，結果未知','原任務','附件名稱','中間回覆','最終答覆','無最終答覆','內容已截斷','複製已儲存部分','主工作區','副工作區','已完成','失敗','已取消','已略過','附件任務','關閉','讀取逾時'],
        en: ['Task history','Previous','Next','Loading…','No task history','Read failed','Retry','Verification failed','Record missing','Details unavailable','Reviewed and skipped; outcome unknown','Original task','Attachments','Intermediate reply','Final answer','No final answer','Content truncated','Copy saved portion','Main','Parallel','Completed','Failed','Cancelled','Skipped','Attachment task','Close','Read timed out'],
        de: ['Aufgabenverlauf','Zurück','Weiter','Laden…','Keine Aufgaben','Lesefehler','Erneut versuchen','Prüfung fehlgeschlagen','Eintrag fehlt','Details nicht verfügbar','Geprüft und übersprungen; Ergebnis unbekannt','Aufgabe','Anhänge','Zwischenantwort','Endantwort','Keine Endantwort','Inhalt gekürzt','Gespeicherten Teil kopieren','Hauptbereich','Parallelbereich','Erledigt','Fehlgeschlagen','Abgebrochen','Übersprungen','Anhang','Schließen','Zeitüberschreitung'],
        fr: ['Historique des tâches','Précédent','Suivant','Chargement…','Aucune tâche','Lecture impossible','Réessayer','Échec de vérification','Données manquantes','Détails indisponibles','Vérifié et ignoré, résultat inconnu','Tâche initiale','Pièces jointes','Réponse intermédiaire','Réponse finale','Aucune réponse finale','Contenu tronqué','Copier la partie enregistrée','Principal','Parallèle','Terminé','Échec','Annulé','Ignoré','Pièce jointe','Fermer','Délai dépassé'],
        ko: ['작업 기록','이전','다음','불러오는 중…','작업 기록 없음','읽기 실패','다시 시도','검증 실패','기록 없음','세부 정보 없음','확인 후 건너뜀, 결과 알 수 없음','원래 작업','첨부 파일','중간 응답','최종 답변','최종 답변 없음','일부 내용 생략','저장된 부분 복사','기본','병렬','완료','실패','취소','건너뜀','첨부 작업','닫기','시간 초과'],
        ja: ['タスク履歴','前へ','次へ','読み込み中…','履歴なし','読み込み失敗','再試行','検証に失敗しました','記録がありません','詳細なし','確認済み・スキップ、結果不明','元のタスク','添付ファイル','途中の応答','最終回答','最終回答なし','一部省略','保存部分をコピー','メイン','並列','完了','失敗','キャンセル','スキップ','添付タスク','閉じる','タイムアウト']
    };
    // This line describes a local decision, never an acknowledgement or the task's outcome.
    const reasons = ['moved','identity','target','revoked','unclear','signedOut','otherAccount','unproven','unknown'];
    const ended = {
        'zh-cn':['已结束补报','目录已交由其他应用或电脑管理','电脑已重新登记','目录或会话已更换','远程授权已解除','目录归属有冲突','当时未登录','由其他账号发起','无法核实原账号','原因不明'],
        'zh-tw':['已結束補報','目錄已交由其他應用程式或電腦管理','電腦已重新登記','目錄或對話已更換','遠端授權已解除','目錄歸屬有衝突','當時未登入','由其他帳號發起','無法核實原帳號','原因不明'],
        en:['Reporting ended','Another app or computer took over the folder','Computer registered again','Folder or chat changed','Access revoked','Conflicting folder ownership','Signed out at the time','Started by another account','Original account unverified','Reason unknown'],
        de:['Nachmeldung beendet','Ein anderes Programm oder ein anderer Computer hat den Ordner übernommen','Computer neu registriert','Ordner oder Chat gewechselt','Zugriff widerrufen','Unklare Ordnerzuordnung','Damals abgemeldet','Von einem anderen Konto gestartet','Ursprüngliches Konto nicht bestätigt','Grund unbekannt'],
        fr:['Envoi arrêté','Dossier repris par une autre application ou un autre ordinateur','Ordinateur réenregistré','Dossier ou conversation modifié','Accès révoqué','Propriété du dossier contestée','Session déconnectée','Lancé par un autre compte','Compte initial non vérifié','Motif inconnu'],
        ja:['再送を終了','別のアプリまたは PC がフォルダーを管理','PC を再登録','フォルダーまたは会話を変更','アクセス許可を解除','フォルダーの管理元が競合','当時は未ログイン','別のアカウントで開始','元のアカウントを確認できません','理由不明'],
        ko:['재전송 종료','다른 앱 또는 컴퓨터로 폴더 관리 이전','컴퓨터 재등록','폴더 또는 대화 변경','원격 권한 해제','폴더 소유권 충돌','당시 로그아웃 상태','다른 계정에서 시작','원래 계정 미확인','이유 알 수 없음']
    };
    function node(tag, cls, text) {
        const el = document.createElement(tag);
        el.className = cls;
        if (text != null) el.textContent = text;
        return el;
    }
    function button(text, click, cls = 'task-restore__btn task-restore__btn--ghost') {
        const el = node('button', cls, text);
        el.type = 'button'; el.onclick = click;
        return el;
    }
    function create(layer, post, language, t, clipboard, signal) {
        const word = i => (labels[language()] || labels.en)[i];
        const pending = new Map();
        let current, lastFeedback;
        function receive(m) { pending.get(m.queryId)?.(m); }
        function query(message, result) {
            const queryId = crypto.randomUUID();
            const cancel = () => { clearTimeout(timer); pending.delete(queryId); };
            const timer = setTimeout(() => receive({queryId, state:'timeout'}), 10000);
            pending.set(queryId, m => { cancel(); if (!signal.aborted) result(m); });
            post({ ...message, queryId });
            return cancel;
        }
        signal.addEventListener('abort', () => {
            for (const resolve of pending.values()) resolve({state:'error'});
            current?.close();
        }, {once:true});
        function status(box, text, retry) {
            const line = node('div', 'task-history__notice', text);
            line.setAttribute('role','status');
            if (retry) line.append(button(word(6), retry));
            box.replaceChildren(line);
        }
        function show(box, detail) {
            const {original, attachments, replies, answer, truncated} = detail;
            box.replaceChildren();
            if (detail.missingReplies === true) {
                const gap = {'zh-cn':'部分执行没有保存回复','zh-tw':'部分執行沒有儲存回覆',en:'Some attempts have no saved reply.',de:'Für einige Versuche wurde keine Antwort gespeichert.',fr:'Certaines tentatives n’ont pas de réponse enregistrée.',ja:'一部の実行には保存された返信がありません。',ko:'일부 실행의 답변이 저장되지 않았습니다.'};
                box.append(node('div','task-history__notice',gap[language()] || gap.en));
            }
            if (truncated) box.append(node('div','task-history__notice',word(16)));
            function section(title, text, files) {
                const group = node('section','task-history__section');
                const head = node('div','task-history__heading');
                head.append(node('strong','',title));
                group.append(head);
                if (text?.trim()) {
                    const feedback = node('span','task-history__feedback');
                    feedback.setAttribute('role','status');
                    const copy = button(truncated ? word(17) : t('copy'), async () => {
                        if (copy.disabled) return;
                        if (lastFeedback) lastFeedback.textContent='';
                        lastFeedback=feedback;
                        copy.disabled = true; feedback.textContent = '';
                        try { await clipboard.write(text); if (lastFeedback===feedback) feedback.textContent = t('copySuccess'); }
                        catch {
                            const failed = {'zh-cn':'复制失败','zh-tw':'複製失敗',en:'Copy failed',ja:'コピーに失敗しました',ko:'복사 실패',fr:'Échec de la copie',de:'Kopieren fehlgeschlagen'};
                            if (lastFeedback===feedback) feedback.textContent = failed[language()] || failed.en;
                        }
                        finally { copy.disabled = false; }
                    },'task-restore__btn task-restore__btn--ghost task-history__copy');
                    head.append(copy);
                    const content = node('pre','task-history__text',text);
                    if (text.includes('```')) content.dataset.code='';
                    group.append(feedback, content);
                } else if (files) {
                    for (const file of files) group.append(node('div','task-history__file',file));
                } else group.append(node('span','task-history__notice',word(15)));
                box.append(group);
            }
            if (original.trim()) section(word(11),original);
            if (attachments.length) section(word(12),null,attachments);
            replies.forEach((text,i) => { if (text.trim()) section(word(13)+' '+(i+1),text); });
            section(word(14),answer);
        }
        function detail(box, target) {
            let off, closed = false;
            const load = () => {
                if (closed) return;
                status(box,word(3));
                off = query({type:'taskHistory/detail',target}, m => {
                    if (closed || !box.isConnected) return;
                    if (m.state === 'ready') show(box,m.detail);
                    else if (m.state === 'timeout' || m.state === 'error') status(box,word(m.state==='timeout'?26:5),load);
                    else status(box,word(({invalid:7,missing:8,unavailable:9,skipped:10})[m.state] || 9));
                });
            };
            load();
            return () => { closed=true; off?.(); box.replaceChildren(); };
        }
        function open(trigger) {
            if (current || signal.aborted) return;
            const dialog = node('dialog','task-restore task-history');
            dialog.dataset.role='task-history'; dialog.setAttribute('aria-label',word(0));
            const body = node('div','task-restore__body');
            const header = node('header','task-restore__header');
            const close = button('×', () => dialog.close());
            close.setAttribute('aria-label',word(25));
            header.append(node('h2','',word(0)), close);
            const list = node('div','task-history__list');
            const footer = node('footer','task-restore__footer');
            const pages=[];
            let snapshotId, page=0, cancelPage, collapse;
            const prev=button(word(1),()=>navigate(page-1));
            const next=button(word(2),()=>navigate(page+1));
            const number=node('span','task-history__page');
            footer.append(prev,number,next);
            function row(r) {
                const el=node('div','task-history__row');
                const view=button('',()=>{
                    const same=view.getAttribute('aria-expanded')==='true';
                    const top=view.getBoundingClientRect().top;
                    collapse?.(false);
                    list.scrollTop+=view.getBoundingClientRect().top-top;
                    if (same) return;
                    const box=node('div','task-history__detail'); el.append(box);
                    view.setAttribute('aria-expanded','true');
                    const cancel=detail(box,{kind:'history',snapshotId,entryId:r.entryId});
                    collapse=focus=>{
                        cancel(); box.remove(); view.setAttribute('aria-expanded','false');
                        if (focus) view.focus({preventScroll:true});
                        collapse=undefined;
                    };
                },'task-history__entry');
                view.dataset.entry=r.entryId;
                view.setAttribute('aria-expanded','false');
                const title=node('span','task-history__title',r.title || word(24));
                title.title=title.textContent;
                const source=word(r.chatArea==='main'?18:19)+' · '+r.conversation;
                const time=new Date(r.completedAtMs).toLocaleString(language(),{dateStyle:'short',timeStyle:'medium',hour12:false});
                const meta=node('span','task-history__meta');
                meta.append(node('span','',source),node('time','',time));
                view.append(title,node('span','task-queue__badge',word(({succeeded:20,failed:21,cancelled:22,skipped:23})[r.outcome])),meta);
                if (r.endedReason) {
                    const copy=ended[language()] || ended.en;
                    const reason=reasons.indexOf(r.endedReason);
                    view.append(node('span','task-history__delivery',copy[0]+' · '+copy[reason<0 ? reasons.length : reason+1]));
                }
                el.append(view);return el;
            }
            function navigate(index) {
                collapse?.(false); cancelPage?.();
                const display = m => {
                    if (!dialog.open) return;
                    if (m.state !== 'page') {
                        status(list,word(m.state==='timeout'?26:5),restart);return;
                    }
                    page=index; pages[index]=m;
                    list.replaceChildren(...m.rows.map(row)); list.scrollTop=0;
                    if (!m.rows.length) status(list,word(4));
                    number.textContent=String(index+1);
                    prev.disabled=!index; next.disabled=!m.nextCursor;
                };
                if (pages[index]) return display(pages[index]);
                prev.disabled=next.disabled=true;
                status(list,word(3));
                cancelPage=query({type:'taskHistory/list',snapshotId,cursor:pages[index-1]?.nextCursor},display);
            }
            function restart() { snapshotId=crypto.randomUUID(); pages.length=0; navigate(0); }
            dialog.addEventListener('cancel',event=>{ if (collapse) { event.preventDefault();collapse(true); } });
            dialog.addEventListener('close',()=>{
                cancelPage?.();collapse?.(false);current=undefined;
                post({type:'taskHistory/cancel',queryId:snapshotId});
                dialog.remove(); if (!signal.aborted) trigger.focus({preventScroll:true});
            },{once:true});
            body.append(header,list,footer);dialog.append(body);layer.append(dialog);
            current=dialog;dialog.showModal();restart();
        }
        return {open,detail,receive};
    }
    create.title = language => (labels[language] || labels.en)[0];
    window.createTaskHistory = create;
})();
