import type { Translations } from './shell.ts';

export const conversations = {
  '切换会话': ['Switch conversation','切換會話','会話を切り替え','대화 전환','Changer de conversation','Unterhaltung wechseln'],
  '新建会话': ['New conversation','新建會話','新しい会話','새 대화','Nouvelle conversation','Neue Unterhaltung'],
  '编辑标题': ['Edit title','編輯標題','タイトルを編集','제목 편집','Modifier le titre','Titel bearbeiten'],
  '修改会话标题': ['Edit conversation title','修改會話標題','会話タイトルを編集','대화 제목 편집','Modifier le titre de la conversation','Unterhaltungstitel bearbeiten'],
  '会话标题': ['Conversation title','會話標題','会話タイトル','대화 제목','Titre de la conversation','Unterhaltungstitel'],
  '留空可恢复默认标题。': ['Leave blank to restore the default title.','留空可恢復預設標題。','空欄にすると既定のタイトルに戻ります。','비워 두면 기본 제목으로 돌아갑니다.','Laissez vide pour rétablir le titre par défaut.','Leer lassen, um den Standardtitel wiederherzustellen.'],
  '无法保存会话标题。请核对当前会话后重试。': ['Could not save the title. Check the current conversation and try again.','無法儲存會話標題。請確認目前會話後再試。','タイトルを保存できません。現在の会話を確認して再試行してください。','제목을 저장할 수 없습니다. 현재 대화를 확인한 후 다시 시도하세요.','Impossible d’enregistrer le titre. Vérifiez la conversation et réessayez.','Titel nicht gespeichert. Aktuelle Unterhaltung prüfen und erneut versuchen.'],
  '会话列表': ['Conversations','會話列表','会話一覧','대화 목록','Conversations','Unterhaltungen'],
  '当前会话': ['Current','目前會話','現在の会話','현재 대화','En cours','Aktuell'],
  '新会话': ['New chat','新會話','新しい会話','새 대화','Nouvelle discussion','Neuer Chat'],
  '今天': ['Today','今天','今日','오늘','Aujourd’hui','Heute'],
  '昨天': ['Yesterday','昨天','昨日','어제','Hier','Gestern'],
  '本周': ['This week','本週','今週','이번 주','Cette semaine','Diese Woche'],
  '本月': ['This month','本月','今月','이번 달','Ce mois-ci','Dieser Monat'],
  '正在加载会话…': ['Loading conversations…','正在載入會話…','会話を読み込み中…','대화 불러오는 중…','Chargement…','Unterhaltungen werden geladen…'],
  '暂无会话': ['No conversations','暫無會話','会話はありません','대화 없음','Aucune conversation','Keine Unterhaltungen'],
  '无法加载会话列表。': ['Could not load conversations.','無法載入會話列表。','会話一覧を読み込めません。','대화 목록을 불러올 수 없습니다.','Impossible de charger les conversations.','Unterhaltungen konnten nicht geladen werden.'],
  '会话已被占用，请选择其他会话。': ['Conversation already in use. Choose another one.','會話已被占用，請選擇其他會話。','使用中です。別の会話を選んでください。','사용 중입니다. 다른 대화를 선택하세요.','Cette conversation est déjà utilisée. Choisissez-en une autre.','Diese Unterhaltung ist belegt. Bitte wählen Sie eine andere.'],
  '当前工作区还有未结束的任务，请先处理队列。': ['Finish the outstanding tasks in this area first.','目前工作區還有未結束的任務，請先處理佇列。','この領域のキューに残っているタスクを先に処理してください。','현재 작업 영역의 대기열을 먼저 처리하세요.','Terminez d’abord les tâches en cours dans cet espace.','Schließen Sie zuerst die Aufgaben in diesem Bereich ab.'],
  '会话切换失败，请重新打开会话列表。': ['Could not switch. Reopen the conversation list.','會話切換失敗，請重新開啟會話列表。','会話を切り替えられません。一覧を開き直してください。','대화를 전환하지 못했습니다. 목록을 다시 여세요.','Changement impossible. Rouvrez la liste des conversations.','Wechsel fehlgeschlagen. Öffnen Sie die Liste erneut.'],
} as const satisfies Record<string, Translations>;
