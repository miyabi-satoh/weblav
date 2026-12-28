// `{{shot:id}}` プレースホルダーに対応する撮影手順のレジストリ。
// 「どうやってその画面状態に到達するか」はコードでしか表現できないため、
// 仕様書の原稿の側にはロジックを書かず、ここに手順として持たせる。
//
// 各エントリの `run` は (page, ctx) => Promise<void> の形。ctx.baseURL は一時起動した
// weblav backend のURL、ctx.outFile は撮影後のスクリーンショット保存先。
// `viewports` を省略すると既定で desktop/tablet/mobile の3サイズを撮り、
// generate-spec.ts 側で横並び比較表として展開する。レスポンシブで見た目が
// 変わらないと分かったショットは `viewports: ['desktop']` のように絞って1枚に縮小できる。

import type { Browser, BrowserContext, BrowserContextOptions, Page } from 'playwright';
import {
	AUDIO_PLAYER_REGION_NAME,
	BROWSE_LAYOUT_LIST_BUTTON_NAME,
	basicSaveButton,
	BROWSE_LAYOUT_TILE_BUTTON_NAME,
	CHOOSE_PATH_BUTTON_NAME,
	CONFIRM_SAVE_NAME,
	CONTENT_ADD_BUTTON_NAME,
	DELETE_MENU_ITEM_NAME,
	DIR_PICKER_NAME,
	ROOT_ADD_BUTTON_LOADING_NAME,
	ROOT_ADD_BUTTON_NAME,
	VISIBILITY_LABEL,
	USER_ADD_BUTTON_NAME,
	chooseContentType,
	clickRowMenuItem,
	logIn,
	openAddDialog,
	userRow,
	waitForDialog
} from '../e2e/helpers.ts';
import { withQuery } from '../src/lib/href.ts';
import { TEST_ADMIN, TEST_USER } from './test-account.ts';

/** generate-spec.ts が作成したフィクスチャのid(→ 同ファイルの setupArchiveFixtures)。 */
export interface ShotFixtures {
	groupId: number;
	folderId: number;
	archiveId: number;
	/** 登録済みの「共有」の絶対パス (→ docs/folders.md「共有」)。 */
	sharedFolder: string;
	/** `sharedFolder` の名前。ピッカーの最初の一覧に、フルパスの代わりに出る。 */
	sharedFolderName: string;
}

interface ShotContext {
	baseURL: string;
	outFile: string;
	fixtures: ShotFixtures;
}

type ShotFn = (page: Page, ctx: ShotContext) => Promise<void>;

export type ViewportName = 'desktop' | 'tablet' | 'mobile';

export const VIEWPORTS: Record<ViewportName, { width: number; height: number }> = {
	desktop: { width: 1280, height: 800 },
	tablet: { width: 768, height: 1024 },
	mobile: { width: 390, height: 844 }
};

export const DEFAULT_VIEWPORTS: ViewportName[] = ['desktop', 'tablet', 'mobile'];

interface ShotEntry {
	run: ShotFn;
	/** 省略時は DEFAULT_VIEWPORTS (レスポンシブ比較表になる)。 */
	viewports?: ViewportName[];
}

/**
 * 「他の端末からはつながりません」の案内でなく QR コードを出させる。使い捨ての backend は 127.0.0.1 で待ち受けるので、
 * 他の端末から開ける設置と同じ答えを返させる。`mdnsHostname` は画面に出る、この PC の名前。
 */
export async function mockConnectionInfo(
	target: Page | BrowserContext,
	mdnsHostname: string
): Promise<void> {
	await target.route('**/api/v1/connection-info', (route) =>
		route.fulfill({
			json: {
				mdnsHostname,
				onAllInterfaces: true,
				port: 8370,
				previousPorts: [],
				lanAddresses: []
			}
		})
	);
}

/**
 * 画面の表示言語を `lang` に固定したブラウザーの状態を作る。日時の書式はブラウザーの言語に従うので、`options.locale` も
 * 合わせて渡す。
 * どちらも渡すのは、実行する PC の言語で写る画面が変わらないようにするため (→ docs/ui.md「UI 全般」)。表示言語は
 * Cookie で決まり (→ vite.config.ts の strategy)、無ければブラウザーの言語になる。
 */
export async function newLocalizedContext(
	browser: Browser,
	lang: string,
	options: BrowserContextOptions & { baseURL: string; locale: string }
): Promise<BrowserContext> {
	const context = await browser.newContext(options);
	await context.addCookies([{ name: 'WEBLAV_LOCALE', value: lang, url: options.baseURL }]);
	return context;
}

async function login(page: Page, username: string, password: string) {
	// 先に前のショットのセッションを捨てる。残っているとログインページは
	// ログイン済みと見なして行き先へ送り返し、フォームが描画されない
	// (→ frontend/src/routes/login/+page.ts)。
	await logout(page);
	await logIn(page, username, password);
	await page.waitForURL('/', { timeout: 5000 });
}

/** 管理者でログインしてから画面を開き、共通の描画完了まで待つ。 */
async function openAsAdmin(page: Page, baseURL: string, pathname: string): Promise<void> {
	await login(page, TEST_ADMIN.username, TEST_ADMIN.password);
	await gotoReady(page, new URL(pathname, baseURL).toString());
}

/**
 * セッションCookieを捨てて未ログイン状態に戻す。
 * ショットは1つの Page を共有するため、前のショットのログインがそのまま残る。
 * ロケール指定の Cookie (`WEBLAV_LOCALE`) だけは撮影言語を保つために復元する。
 */
async function logout(page: Page) {
	const context = page.context();
	const kept = (await context.cookies()).filter((cookie) => cookie.name === 'WEBLAV_LOCALE');
	await context.clearCookies();
	await context.addCookies(kept);
}

/**
 * ナビゲーション直後、他に待つべき要素操作が無いショットの「落ち着き待ち」。
 * `waitUntil: 'networkidle'` は不安定なテストの原因になるとして公式に非推奨
 * (playwright-core `types.d.ts` "DISCOURAGED")なので使わない。かわりに、全ページ
 * 共通のヘッダー(既知要素)の描画とフォント読み込み完了を待つ。個々のページの
 * データはSvelteKitの`load()`がコンポーネントの描画前に解決している(→各+page.ts)
 * ため、ヘッダーが描画された時点でページ本体のデータも揃っている。
 */
export async function waitForPageReady(page: Page): Promise<void> {
	await page.getByRole('link', { name: 'WebLAV' }).waitFor({ timeout: 5000 });
	await page.evaluate(() => document.fonts.ready);
}

/** 画面を開き、共通の描画完了まで待つ (→ `waitForPageReady`)。 */
export async function gotoReady(page: Page, url: string): Promise<void> {
	await page.goto(url);
	await waitForPageReady(page);
}

/** ログインしていない状態で画面を開き、共通の描画完了まで待つ。 */
async function openAnonymous(page: Page, baseURL: string, pathname: string): Promise<void> {
	await logout(page);
	await gotoReady(page, `${baseURL}${pathname}`);
}

/** フィクスチャのフォルダーの中の `dir` を、管理者で開く。 */
async function openFolder(page: Page, ctx: ShotContext, dir: string): Promise<void> {
	const pathname = withQuery(`/folders/${ctx.fixtures.folderId}`, { path: dir });
	await openAsAdmin(page, ctx.baseURL, pathname);
}

/** フィクスチャの `写真` フォルダーを開き、行の縮小画像が読み込まれるまで待つ。 */
async function openPhotoFolder(page: Page, ctx: ShotContext): Promise<void> {
	await openFolder(page, ctx, '写真');
	await waitForThumbnails(page, { timeout: SHOT_THUMBNAIL_TIMEOUT_MS });
}

/** 画面撮りで縮小画像を待つ長さ。撮影用の小さな画像なので、これで出なければ壊れている。 */
const SHOT_THUMBNAIL_TIMEOUT_MS = 5000;

/**
 * 一覧の縮小画像が出そろうのを待つ。紹介の動画の筋書きと共有する。
 * 動画は `timeout` を渡さず、筋書きの1手の待ちに任せる。
 */
export async function waitForThumbnails(
	page: Page,
	{ timeout }: { timeout?: number } = {}
): Promise<void> {
	await page.waitForFunction(
		() => {
			const thumbnails = [
				...document.querySelectorAll<HTMLImageElement>('img[data-thumbnail-for]')
			];
			return (
				thumbnails.length > 0 && thumbnails.every((img) => img.complete && img.naturalWidth > 0)
			);
		},
		null,
		{ timeout }
	);
}

export const shots: Record<string, ShotEntry> = {
	// 未ログイン状態でログインページへ直接アクセスした初期状態。
	login_initial: {
		async run(page, ctx) {
			await gotoReady(page, `${ctx.baseURL}/login`);
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// パスワードを誤ってログインし、エラーダイアログが表示された状態。
	login_error: {
		async run(page, ctx) {
			await logIn(page, TEST_ADMIN.username, 'wrong-password');
			await waitForDialog(page, { role: 'alertdialog', awaitAutofocus: false, timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// ログイン済みでトップページ(コンテンツ一覧)を表示した状態。自分の「作成者のみ」の行に印が付く。
	home_with_contents: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 未ログインでトップページを表示した状態。ヘッダーがログインリンクになり、
	// visibility='public' のコンテンツだけが並ぶ。
	home_anonymous: {
		async run(page, ctx) {
			await openAnonymous(page, ctx.baseURL, '/');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// ログイン済みで、ヘッダーのユーザーメニューを開いた状態。
	header_user_menu: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/');
			await page.getByRole('button', { name: TEST_ADMIN.username, exact: true }).click();
			await page.getByRole('menu').waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 自分のアカウントのページ。
	account_page: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/account');
			await page.screenshot({ path: ctx.outFile, fullPage: true });
		}
	},

	// 確定したときにサーバーが確かめ直しを求め、パスワードを聞いている状態。
	// ログインしたばかりのセッションは確かめた内に入るので、断る応答を作って出す。保存はさせない。
	password_confirmation_dialog: {
		viewports: ['desktop'],
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/account');
			await page.route('**/api/v1/auth/username', (route) =>
				route.fulfill({
					status: 403,
					json: { error: { code: 'password_confirmation_required', message: '' } }
				})
			);
			await page.locator('#account-username').fill(`${TEST_ADMIN.username}-new`);
			await page
				.getByRole('button', { name: /^保存$/ })
				.first()
				.click();
			await waitForDialog(page);
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 未ログインで、パスワードの再設定ページを開いた状態。
	recover_initial: {
		async run(page, ctx) {
			await openAnonymous(page, ctx.baseURL, '/recover');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 管理画面: コンテンツ一覧。作成者の列に他人 (testuser) と削除されたユーザーも出て、非表示の行も並ぶ。
	admin_contents_list: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/contents');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 管理画面: 「コンテンツを追加」ダイアログを開いた状態 (1段目の種別の選択)。
	admin_contents_add_dialog: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/contents');
			await openAddDialog(page, CONTENT_ADD_BUTTON_NAME, { timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 作成ダイアログの2段目。フォルダーを選んだ状態 (公開範囲はフォルダーにだけ出る)。
	admin_contents_add_form: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/contents');
			await openAddDialog(page, CONTENT_ADD_BUTTON_NAME, { timeout: 5000 });
			await chooseContentType(page, 'folder');
			await page.getByRole('button', { name: CHOOSE_PATH_BUTTON_NAME }).waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// ディレクトリ選択ダイアログ。登録済みの「共有」から1階層降りた状態
	// (パンくずが共有から始まる)。
	admin_contents_dir_picker: {
		viewports: ['desktop'],
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/contents');
			await openAddDialog(page, CONTENT_ADD_BUTTON_NAME, { timeout: 5000 });
			await chooseContentType(page, 'folder');
			await page.getByRole('button', { name: CHOOSE_PATH_BUTTON_NAME }).click();
			await page.getByRole('dialog', { name: DIR_PICKER_NAME }).waitFor({ timeout: 5000 });
			// 最初の一覧は登録済みの「共有」。その中へ1階層降りる。
			// ボタンの accessible name はアイコンのSVGを含んで完全一致しないため、
			// 行内のテキストで特定する (クリックは親のbuttonへバブルする)。
			await page.getByText(ctx.fixtures.sharedFolderName, { exact: true }).click();
			// 降りた後にだけ出る「上の階層へ」の行で、一覧の切り替わりを待つ。
			await page.getByText(/1\sつ上へ|Go up one level/).waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// コンテンツの編集ページ。一覧の表示を使うフォルダーなので「設定」「分類」「ファイル」「対象外」のタブが出る。
	admin_contents_edit: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/contents/${ctx.fixtures.archiveId}`);
			await basicSaveButton(page).waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 登録前の確認ダイアログ。フィクスチャのディレクトリを指す folder の公開範囲を
	// 変えて保存しようとした状態 (件数と実効的な閲覧範囲が出る)。
	admin_contents_confirm_register: {
		viewports: ['desktop'],
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/contents/${ctx.fixtures.folderId}`);
			// パスを変えずに公開範囲だけ変えても確認が出ることを示す。
			await page.getByLabel(VISIBILITY_LABEL).click();
			await page.getByRole('option', { name: /ログインした人|Logged-in users/ }).click();
			await basicSaveButton(page).click();
			await page.getByRole('dialog', { name: CONFIRM_SAVE_NAME }).waitFor({ timeout: 5000 });
			await page.waitForFunction(
				() => !/ファイルを数えています|Counting files/.test(document.body.innerText),
				null,
				{ timeout: 10000 }
			);
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: ユーザー一覧。
	admin_users_list: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/users');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 管理画面: ユーザーの編集ページ (ユーザー名・権限の区画)。一覧の一般ユーザーの行を押して開く。
	admin_users_edit: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/users');
			await userRow(page, TEST_USER.username).click();
			await page.waitForURL(/\/admin\/users\/\d+$/);
			await page.getByRole('heading', { level: 1 }).waitFor();
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: サイト設定。seed.sql が入れた例の値が入っている。下の「サーバー」の区画まで撮る。
	admin_settings: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/settings');
			await page.screenshot({ path: ctx.outFile, fullPage: true });
		}
	},

	// 管理画面: 共有。seed.sql の登録済みフォルダーが並ぶ。
	admin_roots: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/roots');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 管理画面: 共有の追加で、OS のフォルダー選択の窓が閉じるのを待っているところ。
	// 窓はブラウザーの外に出るので、撮るときは窓を開く口の応答を返さずに待たせる。
	admin_roots_picking: {
		viewports: ['desktop', 'mobile'],
		async run(page, ctx) {
			await page.route('**/api/v1/admin/roots/pick', () => {});
			await openAsAdmin(page, ctx.baseURL, '/admin/roots');
			await page.getByRole('button', { name: ROOT_ADD_BUTTON_NAME }).click();
			await page
				.getByRole('button', { name: ROOT_ADD_BUTTON_LOADING_NAME, disabled: true })
				.waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: 共有の編集ページ (場所・名前・権限の区画)。一覧の行を押して開く。
	admin_roots_edit: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/roots');
			await page.getByTestId('root-name').first().click();
			await page.waitForURL(/\/admin\/roots\/\d+$/);
			await page.getByRole('heading', { level: 1 }).waitFor();
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: 共有の削除の確認。中のコンテンツの件数が文中に入る。
	admin_roots_delete_confirm: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/roots');
			await clickRowMenuItem(page, page.getByRole('row').nth(1), DELETE_MENU_ITEM_NAME);
			await waitForDialog(page, { role: 'alertdialog', awaitAutofocus: false });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: 「ユーザーを追加」ダイアログを開いた状態。
	admin_users_add_dialog: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/users');
			await openAddDialog(page, USER_ADD_BUTTON_NAME, { timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: ユーザー削除の確認ダイアログ。対象ユーザー名と、そのユーザーが作成者の
	// 「作成者のみ」の件数が文中に入る。
	admin_users_delete_confirm: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, '/admin/users');
			const row = userRow(page, TEST_USER.username);
			await clickRowMenuItem(page, row, DELETE_MENU_ITEM_NAME);
			await waitForDialog(page, { role: 'alertdialog', awaitAutofocus: false, timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// フォルダー閲覧: 英検/2024配下に降りた状態(パンくず2階層、音声/PDFが混在する一覧)。
	folder_browse: {
		async run(page, ctx) {
			await openFolder(page, ctx, '英検/2024');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// フォルダー閲覧: 写真の並ぶフォルダー。画像の行は先頭に縮小画像が出る (→ docs/ui.md「画像のプレビュー」)。
	folder_browse_images: {
		async run(page, ctx) {
			await openPhotoFolder(page, ctx);
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// フォルダー閲覧: 写真の並ぶフォルダーをタイルに切り替えた状態 (→ docs/ui.md「UI 全般」)。
	// 並べ方は端末 (viewport ごとの context) に覚えさせるので、撮ったらリストに戻して後のショットに持ち越さない。
	folder_browse_images_tile: {
		async run(page, ctx) {
			await openPhotoFolder(page, ctx);
			await page.getByRole('button', { name: BROWSE_LAYOUT_TILE_BUTTON_NAME }).click();
			await waitForThumbnails(page, { timeout: SHOT_THUMBNAIL_TIMEOUT_MS });
			// 押したボタンの色は遷移で変わるので、終わってから撮る (途中だとホバーの色が残って写る)。
			await page.waitForFunction(() => document.getAnimations().length === 0, null, {
				timeout: 5000
			});
			await page.screenshot({ path: ctx.outFile });
			await page.getByRole('button', { name: BROWSE_LAYOUT_LIST_BUTTON_NAME }).click();
		}
	},

	// 画像のビューアー: 写真の行を押し、ページの上に重ねて開いた状態。
	image_viewer: {
		async run(page, ctx) {
			await openPhotoFolder(page, ctx);
			await page.getByRole('link', { name: /運動会_閉会式/ }).click();
			await page.waitForFunction(
				() => {
					const image = document.querySelector<HTMLImageElement>(
						'.pswp__img:not(.pswp__img--placeholder)'
					);
					const background = document.querySelector('.pswp__bg');
					// 開くアニメーションは背景の濃さと同じ長さなので、濃さが最後まで上がれば終わっている。
					return (
						image?.complete === true &&
						image.naturalWidth > 0 &&
						background !== null &&
						getComputedStyle(background).opacity === '1'
					);
				},
				null,
				{ timeout: 5000 }
			);
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// PDF・動画・テキストのビューアー: PDF を開き、1ページ目を描き終えた状態。
	file_viewer: {
		async run(page, ctx) {
			await openFolder(page, ctx, '共通テスト');
			await page.getByRole('link', { name: /2024_問題\.pdf/ }).click();
			// 描き終えるまでキャンバスは幅を持たない (→ pdf-view.svelte)。
			await page.waitForFunction(
				() => (document.querySelector<HTMLCanvasElement>('canvas')?.width ?? 0) > 0,
				null,
				{ timeout: 10_000 }
			);
			await page.waitForTimeout(300);
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// グループ閲覧: type=link/folder/archive/file/groupの全種類の行が並ぶ状態。
	group_browse: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/groups/${ctx.fixtures.groupId}`);
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 編集ページの「分類」のタブ。「級」軸(filenameWord)を選択し、
	// 値の辞書(照合語リスト)も併せて表示する。
	admin_archive_axes: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/contents/${ctx.fixtures.archiveId}/axes`);
			// ボタンの accessible name は軸名+抽出元バッジの2行分になるため前方一致で探す。
			// 上下ボタンの読み上げ名も軸名で始まるので、行の先頭にある軸を選ぶボタンを取る。
			await page.getByRole('button', { name: /^級/ }).first().click();
			// 値の辞書は軸を選んでから取得するので、行が出るまで待つ (待たないと空の表が写る)。
			await page.locator('form tbody tr').first().waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: ファイル名に含まれる語の軸 (「級」) の値の辞書。表にまだ無い語の候補と、
	// 今の表での一致・未設定の件数が出る。未設定のファイルの例も開いておく。
	admin_archive_axes_word_suggestions: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/contents/${ctx.fixtures.archiveId}/axes`);
			await page.getByRole('button', { name: /^級/ }).first().click();
			// 候補と件数は軸を選んでから取るので、どちらも出るまで待つ。
			const words = page.getByRole('region', {
				name: /^ファイル名によく出る単語$|^Common words in file names$/
			});
			await words.getByRole('listitem').first().waitFor({ timeout: 5000 });
			await page
				.getByText(/^一致: \d+ \/ 未設定: \d+$|^Matched: \d+ \/ Unset: \d+$/)
				.waitFor({ timeout: 5000 });
			await page.getByText(/^未設定のファイルの例$|^Examples of unset files$/).click();
			// 狭い幅では値の辞書が軸の一覧の下に来るので、候補の区画を画面に入れる。
			await words.scrollIntoViewIfNeeded();
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: アーカイブの軸の追加ダイアログ。フォルダーの階層を、階層ごとの値の例を見て選ぶ。
	admin_archive_axes_add_dialog: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/contents/${ctx.fixtures.archiveId}/axes`);
			await openAddDialog(page, /^分類を追加\.\.\.$|^Add category\.\.\.$/, { timeout: 5000 });
			// 階層ごとの値はダイアログを開いてから取るので、選択肢が出るまで待つ。
			await page.getByRole('dialog').getByRole('radio').first().waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 管理画面: アーカイブのファイルのタブ。公開済みのファイルが並ぶ状態。
	admin_archive_items: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/contents/${ctx.fixtures.archiveId}/items`);
			// 一覧の行が出るまで待つ。
			await page.getByRole('listitem').first().waitFor({ timeout: 5000 });
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// アーカイブ閲覧: 絞り込み前の全件表示(軸ドロップダウン+導出済みタイトルの一覧)。
	archive_view: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/archives/${ctx.fixtures.archiveId}`);
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// アーカイブ閲覧: 音声を押して、下部固定のページ内プレイヤーを出した状態。
	archive_view_player: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, `/archives/${ctx.fixtures.archiveId}`);
			await page
				.getByRole('button', { name: /リスニング/ })
				.first()
				.click();
			await page.getByRole('region', { name: AUDIO_PLAYER_REGION_NAME }).waitFor();
			// 再生中の行の塗りは色の切り替えのアニメーションで付くので、終わりまで早送りして撮る。
			await page.screenshot({ path: ctx.outFile, animations: 'disabled' });
		}
	},

	// 検索: 語で探した結果 (コンテンツとフォルダーの中の2区画)。
	search: {
		async run(page, ctx) {
			await openAsAdmin(page, ctx.baseURL, withQuery('/search', { q: 'リスニング' }));
			await page.getByRole('heading', { level: 2 }).first().waitFor();
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// マニュアル: 目次(匿名で開ける)。
	help_toc: {
		async run(page, ctx) {
			await openAnonymous(page, ctx.baseURL, '/help');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// マニュアル: 個別ページ(「設置する」)。目次のハイライトも併せて見える。
	help_page: {
		async run(page, ctx) {
			await openAnonymous(page, ctx.baseURL, '/help/setup');
			await page.screenshot({ path: ctx.outFile });
		}
	},

	// 第三者のライセンス(匿名で開ける)。本文の開閉は閉じたまま撮る。
	licenses: {
		async run(page, ctx) {
			await openAnonymous(page, ctx.baseURL, '/licenses');
			await page.screenshot({ path: ctx.outFile });
		}
	}
};
