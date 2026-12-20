// 画面を Playwright で操作する共通の知識。仕様書・マニュアルの撮影と動画
// (`../scripts/shots.ts`・`manual-shots.ts`・`flip-stories.ts`) が読む。e2e のテストは `./steps.ts` を使う。
//
// **Node の組み込み以外のランタイムの import を足さないこと**。ショット撮影は
// `node scripts/generate-spec.ts` の型ストリップ実行で動くため、`import type` なら消えるが、
// 値の import はそのまま解決されて test runner を引き込む。
import type { Locator, Page } from '@playwright/test';

export function escapeRegExp(value: string): string {
	return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/**
 * FIX: Field.FieldLabelのrequired propが`<span aria-hidden>*</span>`をラベル内に
 * 追加するため、getByLabelは末尾の"*"を含めたラベル文字列でないとマッチしない
 * (getByRoleのaccessible name computationと違い、getByLabelはaria-hiddenの
 * 子要素も含めたラベルのテキスト内容全体でマッチするため)。
 */
export function requiredLabel(...labels: string[]): RegExp {
	return new RegExp(labels.map((label) => `^${escapeRegExp(label)}\\s*\\*?\\s*$`).join('|'));
}

/** 必須の入力欄のラベル。ログイン画面の欄は `*` が付かないので `LOGIN_*` を使う。 */
export const TITLE_LABEL = requiredLabel('タイトル', 'Title');
export const USERNAME_LABEL = requiredLabel('ユーザー名', 'Username');
export const PASSWORD_LABEL = requiredLabel('パスワード', 'Password');
export const PASSWORD_CONFIRM_LABEL = requiredLabel('パスワード (確認)', 'Password (confirm)');

/** ログイン画面の入力欄とボタン。表示言語 (ja/en) のどちらでも見つかるようにする。 */
export const LOGIN_USERNAME_LABEL = /^ユーザー名\s*$|^Username\s*$/;
export const LOGIN_PASSWORD_LABEL = /^パスワード\s*$|^Password\s*$/;
const LOGIN_BUTTON_NAME = /ログイン|Log in/;
export const FORGOT_PASSWORD_LINK_NAME = /^パスワードをお忘れですか？$|^Forgot your password\?$/;

/**
 * パスワードのハッシュ化・照合 (Argon2) を含む要求の結果を待つ時間。
 * Argon2 は重く、マシンが混んでいると既定の5秒を超えるため。
 */
export const PASSWORD_HASH_TIMEOUT = 15_000;

/** フォームの確定と、削除の確認ダイアログの確定。表示言語 (ja/en) のどちらでも見つかるようにする。 */
export const SAVE_BUTTON_NAME = /^保存$|^Save$/;

/**
 * コンテンツの編集ページの「基本情報」の区画の保存ボタン。
 * 編集ページは区画ごとに保存ボタンを持つため (→ docs/ui.md「編集ページの区画」)。
 */
export function basicSaveButton(page: Page): Locator {
	return page
		.getByRole('form', { name: /^基本情報$|^Details$/ })
		.getByRole('button', { name: SAVE_BUTTON_NAME });
}

/** 削除の確認ダイアログの確定ボタン。 */
const DELETE_CONFIRM_BUTTON_NAME = /^削除$|^Delete$/;

/** ダイアログやプレイヤーの「閉じる」。 */
export const CLOSE_BUTTON_NAME = /^閉じる$|^Close$/;

/** ダイアログの「キャンセル」。 */
export const CANCEL_BUTTON_NAME = /^キャンセル$|^Cancel$/;

/** ユーザー一覧の⋮メニューのパスワード再設定。 */
export const RESET_PASSWORD_MENU_ITEM_NAME = /パスワードを再設定|Reset password/;

/** コンテンツのフォームの公開範囲の欄。 */
export const VISIBILITY_LABEL = /^公開範囲|^Visibility/;

/**
 * 保存できたときに出るトーストの文言 (`admin_settings_saved_toast` など、何を保存したかが前に付く)。
 * トーストの要素のテキストは前後に空白を含むので、末尾の空白を許す。
 */
const SAVED_TEXT = /を保存しました。\s*$| saved\.\s*$/;

/** 行の⋮メニューの削除。表示言語 (ja/en) のどちらでも見つかるようにする。 */
export const DELETE_MENU_ITEM_NAME = /削除|Delete/;

/** 閲覧画面の下部に出るページ内プレイヤー。 */
export const AUDIO_PLAYER_REGION_NAME = /^オーディオプレーヤー$|^Audio player$/;

/** 閲覧画面の一覧の並べ方を切り替えるボタン。名前は押した先の並べ方。 */
export const BROWSE_LAYOUT_LIST_BUTTON_NAME = /^リストで表示$|^Show as list$/;
export const BROWSE_LAYOUT_TILE_BUTTON_NAME = /^タイルで表示$|^Show as tiles$/;

/** ページ内プレイヤーの「次の曲」。 */
export const NEXT_TRACK_BUTTON_NAME = /^次のトラック$|^Next track$/;

/** ホームの見出しの「追加」と、そのメニューの種類。 */
export const BROWSE_ADD_BUTTON_NAME = /^追加$|^Add$/;
export const BROWSE_ADD_MENU_ITEM_NAME = {
	link: /^リンク\.\.\.$|^Link\.\.\.$/,
	shortcut: /^ショートカット\.\.\.$|^Shortcut\.\.\.$/,
	group: /^グループ\.\.\.$|^Group\.\.\.$/
} as const;

/** アーカイブの「ファイル」のタブの「再スキャン」。 */
export const RESCAN_BUTTON_NAME = /^再スキャン$|^Rescan$/;

/**
 * 保存し、保存したことを知らせるトーストが出るまで待つ。
 * 保存ボタンが複数ある画面では押すボタン (`button`) を、どの保存かまで確かめたいときは
 * 待つ文言 (`toastText`) を渡す。省くと、画面に1つの「保存」と `SAVED_TEXT`。
 * ランタイムの import を足さないため、`expect` ではなく `waitFor` で待つ。
 * 直前の保存のトーストが消えずに残っていても取り違えないよう、押す前からあるトーストに印を付けて除く。
 * `keyboard` を渡すと、ボタンにフォーカスして Enter で押す。押す間際に上の表示が届いてボタンがずれる画面で、
 * マウスの押し損じを避けるため。
 */
export async function saveForm(
	page: Page,
	options: { button?: Locator; toastText?: RegExp; keyboard?: boolean } = {}
): Promise<void> {
	const {
		button = page.getByRole('button', { name: SAVE_BUTTON_NAME }),
		toastText = SAVED_TEXT,
		keyboard = false
	} = options;
	await page.evaluate(() => {
		document
			.querySelectorAll('[data-sonner-toast]')
			.forEach((toast) => toast.setAttribute('data-e2e-seen', ''));
	});
	if (keyboard) {
		// press は押せる状態を待たないので、click と同じ確かめ (表示・有効など) を押さずに済ませてから送る。
		await button.click({ trial: true });
		await button.press('Enter');
	} else {
		await button.click();
	}
	await page
		.locator('[data-sonner-toast]:not([data-e2e-seen])')
		.filter({ hasText: toastText })
		.waitFor();
}

/** フォルダー・アーカイブのパスを選ぶ。ボタン・ダイアログ・確定の順。 */
export const CHOOSE_PATH_BUTTON_NAME = /^選択\.\.\.$|^Choose\.\.\.$/;
export const DIR_PICKER_NAME =
	/^フォルダーを選択$|^Choose a folder$|^フォルダーかファイルを選択$|^Choose a folder or file$/;
export const USE_THIS_FOLDER_BUTTON_NAME = /^このフォルダーを使用$|^Use this folder$/;
/** 登録の画面で、選んだパスを選び直すボタン。 */
export const CHANGE_PATH_BUTTON_NAME = /^変更\.\.\.$|^Change\.\.\.$/;

/** 登録前の確認ダイアログと、その確定ボタン。 */
export const CONFIRM_REGISTER_NAME = /^この設定で登録しますか？$|^Register with these settings\?$/;
export const REGISTER_BUTTON_NAME = /^登録$|^Register$/;
/** 編集ページで保存するときの同じ確認ダイアログ。 */
export const CONFIRM_SAVE_NAME = /^この設定で保存しますか？$|^Save with these settings\?$/;

/** 管理画面の一覧の上にある追加ボタン。表示言語 (ja/en) のどちらでも見つかるようにする。 */
export const CONTENT_ADD_BUTTON_NAME = /^コンテンツを追加\.\.\.$|^Add content\.\.\.$/;
export const USER_ADD_BUTTON_NAME = /^ユーザーを追加\.\.\.$|^Add user\.\.\.$/;
/** 追加のダイアログの確定ボタン (コンテンツの作成の2段目・ユーザーの追加)。 */
export const ADD_SUBMIT_BUTTON_NAME = /^追加$|^Add$/;
export const ROOT_ADD_BUTTON_NAME = /^共有を追加\.\.\.$|^Add share\.\.\.$/;
/** 窓が閉じるのを待つ間の追加ボタン。名前の頭にスピナーの「読み込み中」が付く。 */
export const ROOT_ADD_BUTTON_LOADING_NAME =
	/^読み込み中 共有を追加\.\.\.$|^Loading Add share\.\.\.$/;

/** コンテンツの作成ダイアログで選ぶ種別のボタン。名前には説明が続くので前方一致で探す。 */
const CONTENT_TYPE_NAME = {
	link: /^リンク|^Link/,
	folder: /^ショートカット|^Shortcut/,
	group: /^グループ|^Group/
} as const;

/** 追加ボタンを押し、開いたダイアログのフォーカスが落ち着くまで待つ (→ `waitForDialog`)。 */
export async function openAddDialog(
	page: Page,
	name: RegExp,
	options: { timeout?: number } = {}
): Promise<void> {
	await page.getByRole('button', { name }).click();
	await waitForDialog(page, options);
}

/** コンテンツの作成ダイアログで種別を選び、2段目へ進む。 */
export async function chooseContentType(
	page: Page,
	type: keyof typeof CONTENT_TYPE_NAME
): Promise<void> {
	await page.getByRole('dialog').getByRole('button', { name: CONTENT_TYPE_NAME[type] }).click();
}

/**
 * 開いているログイン画面に入力して送信する。`?redirect=` 付きで送られてきた画面でも使える。
 * 成功・失敗のどちらを待つかは呼び出し側が決める。
 */
export async function fillLogInForm(page: Page, username: string, password: string): Promise<void> {
	await page.getByLabel(LOGIN_USERNAME_LABEL).fill(username);
	await page.getByLabel(LOGIN_PASSWORD_LABEL).fill(password);
	await page.getByRole('button', { name: LOGIN_BUTTON_NAME }).click();
}

/** ログイン画面を開いて送信する。成功・失敗のどちらを待つかは呼び出し側が決める。 */
export async function logIn(page: Page, username: string, password: string): Promise<void> {
	await page.goto('/login');
	await fillLogInForm(page, username, password);
}

/**
 * ダイアログが開き、**autofocus が落ち着く**まで待つ。
 *
 * bits-ui の Dialog は開いた直後はダイアログ本体にフォーカスを置き、そのあと
 * 非同期で中の最初の要素へ移す。これを待たずに2つ目の入力欄へ書き込むと、入力の
 * 途中でフォーカスを奪われて文字が最初の欄に流れ込み、2つ目が空のまま残る。
 * パスワード再設定で実際に起き、`fill` を2回呼んだ結果が
 * 「1つ目に2回分が連結・確認欄が空」になって送信がバリデーションで止まっていた。
 *
 * 移り先は入力欄とは限らない (種別を選ぶ Select が先頭にあるフォームでは button)。
 * **ダイアログ本体から中のどれかへ移ったこと**を待つ。
 *
 * `role` はダイアログの種類 (確認ダイアログは `alertdialog`)。
 * フォーカスを動かさないダイアログでは `awaitAutofocus` を `false` にする。
 * `timeout` を省くと Playwright の既定値に従う。
 */
export async function waitForDialog(
	page: Page,
	options: { role?: 'dialog' | 'alertdialog'; awaitAutofocus?: boolean; timeout?: number } = {}
): Promise<void> {
	const { role = 'dialog', awaitAutofocus = true, timeout } = options;
	await page.getByRole(role).waitFor({ timeout });
	if (!awaitAutofocus) return;

	// **最前面のダイアログの中へ**移ったことを見る。
	// - 最初に見つけたものを使うと、入れ子のダイアログ (コンテンツ登録から開く
	//   ディレクトリ選択など) で外側のフォーカスに当たって素通りし、防ぎたい競合が
	//   そのまま残る。ポータルは後から開いたものを後ろに積むので末尾を取る
	// - `data-state="open"` で絞る。bits-ui は閉じるアニメーションが終わるまで
	//   閉じた要素を DOM に残すので、絞らないと末尾が閉じかけの方になりうる
	// - 要素を掴んだまま待つと、ダイアログが作り直されたときに消えた方を見続けて
	//   タイムアウトする。毎回 DOM から取り直す
	await page.waitForFunction(
		(selector) => {
			const dialogs = document.querySelectorAll(selector);
			const dialog = dialogs[dialogs.length - 1];
			if (dialog === undefined) return false;
			const active = document.activeElement;
			return active !== null && active !== dialog && dialog.contains(active);
		},
		`[role="${role}"][data-state="open"]`,
		{ timeout }
	);
}

/**
 * `testId` の列の値が `text` と完全に一致する行。`getByRole('row', { name })` は行全体の
 * 名前の部分一致で、他の列 (親グループ名など) に同じ文字列を含む行まで拾ってしまうため、
 * 列を限定する。
 */
function rowByCell(page: Page, testId: string, text: string): Locator {
	return page
		.getByRole('row')
		.filter({ has: page.getByTestId(testId).and(page.getByText(text, { exact: true })) });
}

/** ユーザー管理の一覧で、ユーザー名が `username` の行。 */
export function userRow(page: Page, username: string): Locator {
	return rowByCell(page, 'user-username', username);
}

/** コンテンツ管理の一覧で、タイトルが `title` の行。 */
export function contentRow(page: Page, title: string): Locator {
	return rowByCell(page, 'content-title', title);
}

/** 閲覧の一覧の行のタイトルを持つリンク。 */
export function browseLink(page: Page, title: string): Locator {
	return page.getByRole('link', { name: title }).filter({ hasText: title });
}

/** 編集ページの最後の「削除」の区画の「削除...」 (→ docs/ui.md「編集ページの区画」)。 */
export function deleteSectionButton(page: Page): Locator {
	return page
		.getByRole('region', { name: /^削除$|^Delete$/ })
		.getByRole('button', { name: DELETE_MENU_ITEM_NAME });
}

/** 行の⋮メニューを開くボタン。名前には行の名前が入る (→ docs/ui.md「UI 全般」)。 */
export const ROW_ACTIONS_BUTTON_NAME = /の操作$|^Actions for /;

/** 開いている削除の確認ダイアログで、削除を確定する。 */
export async function confirmDelete(page: Page): Promise<void> {
	await page
		.getByRole('alertdialog')
		.getByRole('button', { name: DELETE_CONFIRM_BUTTON_NAME })
		.click();
}

/**
 * 行の⋮メニューを開き、名前が `name` に一致する項目を押す
 * (行の操作はメニューにまとめてある → docs/ui.md「UI 全般」)。
 */
export async function clickRowMenuItem(page: Page, row: Locator, name: RegExp): Promise<void> {
	await row.getByRole('button', { name: ROW_ACTIONS_BUTTON_NAME }).click();
	await page.getByRole('menu').getByRole('menuitem', { name }).click();
}
