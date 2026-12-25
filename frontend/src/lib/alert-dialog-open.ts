/**
 * 確認やエラーのダイアログ (AlertDialog) が開いているか。画面全体でキーを受けるビューアーが、
 * 手前のダイアログを操作している間は受けないようにするために見る。
 * フォーカスの場所では決めない。ダイアログの外を押すと、開いたままフォーカスだけが body に移るため。
 */
export function alertDialogOpen(): boolean {
	return document.querySelector('[role="alertdialog"][data-state="open"]') !== null;
}
