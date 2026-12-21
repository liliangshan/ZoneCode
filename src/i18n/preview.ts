import type { Translations } from './shell.ts';

/** Project-only preview controls and local failures. No page-generated text is a translation key. */
export const preview = {
  '文件已修改，预览未启动，页面未验证。请检查系统 WebView 后重试。': ['File modified. Preview did not start; page not verified. Check the system WebView and try again.','檔案已修改，預覽未啟動，頁面未驗證。請檢查系統 WebView 後重試。','ファイルは変更済みです。プレビューが起動せず、ページは未検証です。システムの WebView を確認して再試行してください。','파일은 수정됐지만 미리보기가 시작되지 않아 페이지는 확인되지 않았습니다. 시스템 WebView를 확인하고 다시 시도하세요.','Fichier modifié. L’aperçu n’a pas démarré, page non vérifiée. Vérifiez la WebView système et réessayez.','Datei geändert. Vorschau nicht gestartet, Seite nicht geprüft. System-WebView prüfen und erneut versuchen.'],
  '项目网页路径': ['Project page path','專案網頁路徑','プロジェクト内のページ','프로젝트 페이지 경로','Chemin de la page','Seitenpfad im Projekt'],
  '打开网页': ['Open page','開啟網頁','ページを開く','페이지 열기','Ouvrir la page','Seite öffnen'],
  '后退': ['Back','上一頁','戻る','뒤로','Précédent','Zurück'],
  '前进': ['Forward','下一頁','進む','앞으로','Suivant','Vorwärts'],
  '手机宽度': ['Mobile width','手機寬度','モバイル幅','모바일 너비','Largeur mobile','Mobilbreite'],
  '自适应宽度': ['Fit width','自適應寬度','幅に合わせる','너비 맞춤','Ajuster la largeur','Breite anpassen'],
  '读取页面': ['Read page','讀取頁面','ページを読み取る','페이지 읽기','Lire la page','Seite auslesen'],
  '截图': ['Screenshot','截圖','スクリーンショット','스크린샷','Capture','Bildschirmfoto'],
  '控制台错误': ['Console errors','主控台錯誤','コンソールエラー','콘솔 오류','Erreurs de console','Konsolenfehler'],
  '点击：{name}': ['Click: {name}','點擊：{name}','クリック：{name}','클릭: {name}','Cliquer : {name}','Klicken: {name}'],
  '关闭网页': ['Close page','關閉網頁','ページを閉じる','페이지 닫기','Fermer la page','Seite schließen'],
  '在隔离视图中打开项目内的静态 HTML。仅运行可信项目。': ['Open local HTML in an isolated view. Only run trusted projects.','在隔離檢視中開啟專案內的靜態 HTML。僅執行可信專案。','隔離ビューで静的 HTML を開きます。信頼できるプロジェクトのみ実行してください。','격리된 보기에서 정적 HTML을 엽니다. 신뢰하는 프로젝트만 실행하세요.','Ouvrez le HTML local dans une vue isolée. Utilisez des projets fiables uniquement.','Lokales HTML in einer isolierten Ansicht öffnen. Nur vertrauenswürdige Projekte ausführen.'],
  '只能打开当前项目内的 HTML 相对路径。': ['Use an HTML path relative to this project.','只能開啟目前專案內的 HTML 相對路徑。','プロジェクト内の HTML 相対パスを指定してください。','프로젝트 내 HTML 상대 경로를 입력하세요.','Indiquez un chemin HTML relatif à ce projet.','Relativen HTML-Pfad in diesem Projekt angeben.'],
  '预览不可用，页面未验证。请检查入口文件和系统 WebView。文件修改不受影响。': ['Preview unavailable. Page not verified. Check the entry file and system WebView. File changes are unaffected.','預覽無法使用，頁面未驗證。請檢查入口檔案及系統 WebView。檔案修改不受影響。','プレビュー不可。ページは未検証です。ファイルと WebView を確認してください。変更は保持されます。','미리보기를 열 수 없어 페이지를 확인하지 못했습니다. 파일과 WebView를 확인하세요. 변경 사항은 유지됩니다.','Aperçu indisponible. Page non vérifiée. Vérifiez le fichier et la WebView. Les modifications sont conservées.','Vorschau nicht verfügbar. Seite ungeprüft. Startdatei und WebView prüfen. Dateiänderungen bleiben erhalten.'],
  '页面不可见、未就绪或已变化，请重新读取。': ['Page hidden, not ready or changed. Read again.','頁面不可見、尚未就緒或已變動，請重新讀取。','ページが非表示、準備中または変更済みです。再度読み取ってください。','페이지가 숨겨졌거나 준비 중이거나 변경되었습니다. 다시 읽으세요.','Page masquée, non prête ou modifiée. Relisez-la.','Seite verborgen, nicht bereit oder geändert. Erneut auslesen.'],
  '未取得当前页面的截图。': ['Could not capture the current page.','未取得目前頁面的截圖。','現在のページを撮影できません。','현재 페이지를 캡처할 수 없습니다.','Capture de la page impossible.','Seite konnte nicht aufgenommen werden.'],
} satisfies Record<string, Translations>;
