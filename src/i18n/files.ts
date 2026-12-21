import type { Translations } from './shell.ts';

/** Project inspector labels. File names, source text and native errors are never translation keys. */
export const files = {
  '查看后变化 · 只读': ['Changed since viewing · Read-only','檢視後變更 · 唯讀','閲覧後の変更 · 読み取り専用','열람 후 변경 · 읽기 전용','Changement depuis la lecture · Lecture seule','Seit Ansicht geändert · Nur lesen'],
  '上一级': ['Up one level','上一層','上の階層','상위 폴더','Dossier parent','Eine Ebene höher'],
  '刷新': ['Refresh','重新整理','更新','새로 고침','Actualiser','Aktualisieren'],
  '正在读取…': ['Reading…','正在讀取…','読み込み中…','읽는 중…','Lecture…','Wird gelesen…'],
  '没有可显示的文件': ['No files to display','沒有可顯示的檔案','表示できるファイルがありません','표시할 파일 없음','Aucun fichier à afficher','Keine anzeigbaren Dateien'],
  '只支持不超过 1 MiB 的 UTF-8 文本。': ['Only UTF-8 text up to 1 MiB is supported.','只支援不超過 1 MiB 的 UTF-8 文字。','1 MiB 以下の UTF-8 テキストのみ表示できます。','1 MiB 이하의 UTF-8 텍스트만 지원합니다.','Texte UTF-8 uniquement, 1 Mio maximum.','Nur UTF-8-Text bis 1 MiB.'],
  '目录超过 4096 项，无法完整列出。': ['Over 4096 entries. Cannot list the entire folder.','目錄超過 4096 項，無法完整列出。','4096 件を超えるため一覧を表示できません。','4096개가 넘어서 모두 표시할 수 없습니다.','Plus de 4096 entrées. Liste complète indisponible.','Mehr als 4096 Einträge. Vollständige Liste nicht verfügbar.'],
  '项目或文件不可用，请检查目录权限后刷新。': ['Project or file unavailable. Check folder permissions and refresh.','專案或檔案無法使用，請檢查目錄權限後重新整理。','プロジェクトまたはファイルを開けません。権限を確認して更新してください。','프로젝트 또는 파일을 열 수 없습니다. 폴더 권한을 확인하고 새로 고치세요.','Projet ou fichier inaccessible. Vérifiez les droits et actualisez.','Projekt oder Datei nicht verfügbar. Ordnerrechte prüfen und aktualisieren.'],
  '仅显示本次运行中可核实的修改。': ['Only verified changes from this app session are shown.','僅顯示本次執行中可核實的修改。','今回の起動中に確認できた変更だけを表示します。','이번 실행에서 확인된 변경만 표시합니다.','Seules les modifications vérifiées de cette session sont affichées.','Nur bestätigte Änderungen dieser Sitzung werden angezeigt.'],
  '新增': ['Added','新增','追加','추가','Ajout','Neu'],
  '修改': ['Modified','修改','変更','수정','Modification','Geändert'],
  '删除': ['Deleted','刪除','削除','삭제','Suppression','Gelöscht'],
  '修改前': ['Before','修改前','変更前','변경 전','Avant','Vorher'],
  '修改后': ['After','修改後','変更後','변경 후','Après','Nachher'],
  '空文件': ['Empty file','空檔案','空のファイル','빈 파일','Fichier vide','Leere Datei'],
  '文件不存在': ['File absent','檔案不存在','ファイルなし','파일 없음','Fichier absent','Datei nicht vorhanden'],
  '撤销修改': ['Undo change','復原修改','変更を元に戻す','변경 취소','Annuler la modification','Änderung rückgängig machen'],
  '确认撤销': ['Confirm undo','確認復原','元に戻す','실행 취소 확인','Confirmer l’annulation','Bestätigen'],
  '已撤销': ['Undone','已復原','元に戻しました','실행 취소됨','Annulé','Rückgängig gemacht'],
  '将移除本次新增的文件。': ['This removes the newly created file.','將移除本次新增的檔案。','今回追加したファイルを削除します。','새로 만든 파일을 삭제합니다.','Le fichier ajouté sera supprimé.','Die neu angelegte Datei wird entfernt.'],
  '将恢复修改前的文件内容。': ['This restores the original file contents.','將還原修改前的檔案內容。','変更前のファイル内容を復元します。','이전 파일 내용을 복원합니다.','Le contenu initial du fichier sera rétabli.','Der ursprüngliche Dateiinhalt wird wiederhergestellt.'],
  '文件已变化或无法核实，不能撤销。': ['The file changed or could not be verified. Undo is unavailable.','檔案已變動或無法核實，不能復原。','変更または検証不能のため元に戻せません。','파일이 변경되었거나 확인할 수 없어 취소할 수 없습니다.','Fichier modifié ou non vérifiable. Annulation impossible.','Datei geändert oder nicht überprüfbar. Rückgängig machen nicht möglich.'],
  '撤销结果待核对，请检查文件及同目录的 .zonecode-undo- 临时文件。': ['Undo unconfirmed. Check the file and any .zonecode-undo- files beside it.','復原結果待核對，請檢查檔案與同目錄的 .zonecode-undo- 暫存檔。','復元結果を確認してください。同じフォルダーの .zonecode-undo- ファイルも確認してください。','복원을 확인하세요. 같은 폴더의 .zonecode-undo- 파일도 확인하세요.','Annulation à vérifier. Vérifiez le fichier et les fichiers .zonecode-undo- du dossier.','Ergebnis unklar. Datei und benachbarte .zonecode-undo- Dateien prüfen.'],
} satisfies Record<string, Translations>;
