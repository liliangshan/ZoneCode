import type { Translations } from './shell.ts';

/** Tabs of the right panel and the paths that go from there to the chat. */
export const dock = {
  '概览': ['Overview','概覽','概要','개요','Aperçu','Übersicht'],
  '展开右栏': ['Show right panel','展開右欄','右パネルを開く','오른쪽 패널 표시','Afficher le panneau droit','Rechte Leiste einblenden'],
  '收起右栏': ['Hide right panel','收合右欄','右パネルを閉じる','오른쪽 패널 숨기기','Masquer le panneau droit','Rechte Leiste ausblenden'],
  '关闭标签': ['Close tab','關閉分頁','タブを閉じる','탭 닫기','Fermer l’onglet','Tab schließen'],
  '关闭其他标签': ['Close other tabs','關閉其他分頁','他のタブを閉じる','다른 탭 닫기','Fermer les autres onglets','Andere Tabs schließen'],
  '关闭右侧标签': ['Close tabs to the right','關閉右側分頁','右側のタブを閉じる','오른쪽 탭 닫기','Fermer les onglets à droite','Tabs rechts schließen'],
  '关闭全部标签': ['Close all tabs','關閉全部分頁','すべてのタブを閉じる','모든 탭 닫기','Fermer tous les onglets','Alle Tabs schließen'],
  '全部标签': ['All tabs','全部分頁','すべてのタブ','모든 탭','Tous les onglets','Alle Tabs'],
  '调整右栏宽度': ['Resize right panel','調整右欄寬度','右パネルの幅を調整','오른쪽 패널 너비 조절','Redimensionner le panneau droit','Breite der rechten Leiste anpassen'],
  '打开': ['Open','開啟','開く','열기','Ouvrir','Öffnen'],
  '在访达中打开': ['Open in Finder','在 Finder 中開啟','Finder で開く','Finder에서 열기','Ouvrir dans le Finder','Im Finder öffnen'],
  '在资源管理器中打开': ['Open in File Explorer','在檔案總管中開啟','エクスプローラーで開く','파일 탐색기에서 열기','Ouvrir dans l’Explorateur de fichiers','Im Explorer öffnen'],
  '自动换行': ['Wrap lines','自動換行','行を折り返す','자동 줄 바꿈','Retour à la ligne','Zeilenumbruch'],
  '查看源码': ['View source','檢視原始碼','ソースを表示','소스 보기','Afficher le code source','Quelltext anzeigen'],
  '无法预览此网页，已显示源码。': ['This page cannot be previewed. Its source is shown instead.','無法預覽此網頁，已顯示原始碼。','このページはプレビューできないため、ソースを表示しています。','이 페이지를 미리 볼 수 없어 소스를 표시합니다.','Impossible de prévisualiser cette page. Son code source est affiché.','Diese Seite kann nicht angezeigt werden. Stattdessen sehen Sie den Quelltext.'],
  '复制相对路径': ['Copy relative path','複製相對路徑','相対パスをコピー','상대 경로 복사','Copier le chemin relatif','Relativen Pfad kopieren'],
  '添加到聊天': ['Add to chat','新增到聊天','チャットに追加','채팅에 추가','Ajouter à la conversation','Zum Chat hinzufügen'],
  '敏感数据请保存在 .LLSOAI 目录中。': ['Keep sensitive data in the .LLSOAI folder.','敏感資料請儲存在 .LLSOAI 目錄中。','機密データは .LLSOAI フォルダーに保存してください。','민감한 데이터는 .LLSOAI 폴더에 저장하세요.','Conservez les données sensibles dans le dossier .LLSOAI.','Speichern Sie vertrauliche Daten im Ordner .LLSOAI.'],
  '.gitignore 已屏蔽此目录，新文件不会上传到仓库。': ['.gitignore covers it, so new files are not uploaded to the repository.','.gitignore 已忽略此目錄，新檔案不會上傳到儲存庫。','.gitignore で除外されているため、新しいファイルはリポジトリにアップロードされません。','.gitignore에서 제외되어 새 파일은 저장소에 업로드되지 않습니다.','.gitignore l’exclut : les nouveaux fichiers ne sont pas envoyés dans le dépôt.','.gitignore schließt ihn aus, neue Dateien gelangen nicht ins Repository.'],
  '.gitignore 还没有屏蔽此目录，提交代码时可能一起上传。': ['.gitignore does not cover it yet, so it may be uploaded with your commits.','.gitignore 尚未忽略此目錄，提交程式碼時可能一併上傳。','.gitignore でまだ除外されていないため、コミットと一緒にアップロードされる可能性があります。','아직 .gitignore에서 제외되지 않아 커밋과 함께 업로드될 수 있습니다.','.gitignore ne l’exclut pas encore : il peut être envoyé avec vos commits.','.gitignore schließt ihn noch nicht aus, er kann mit Ihren Commits hochgeladen werden.'],
  '加入 .gitignore': ['Add to .gitignore','加入 .gitignore','.gitignore に追加','.gitignore에 추가','Ajouter à .gitignore','Zu .gitignore hinzufügen'],
  '.gitignore 刚被其他程序修改，请重试。': ['Another program just changed .gitignore. Try again.','.gitignore 剛被其他程式修改，請重試。','.gitignore が別のプログラムで変更されました。もう一度お試しください。','다른 프로그램이 방금 .gitignore를 변경했습니다. 다시 시도하세요.','Un autre programme vient de modifier .gitignore. Réessayez.','Ein anderes Programm hat .gitignore gerade geändert. Versuchen Sie es erneut.'],
} satisfies Record<string, Translations>;
