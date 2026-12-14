// E2E の土台。テスト1本ごとに、新しいデータ (一時 WEBLAV_HOME・空きポート) の backend を起動し、終わったら止める。
// ADR: テストどうしでサーバーもデータも分ける。同じサーバーを使い回すと、前のテストが残したものや同時に流れる
// テストの書き換えに結果が左右され、流す順や並べ方で落ちたり通ったりするため (→ docs/testing.md「Playwright の E2E の作り」)。
//
// 準備 (管理者・共有・コンテンツ・ファイル) は API とファイルで行い、画面では組まない。画面で確かめたい操作だけを画面でする。
// 落ちたテストには、backend のログを添付する (画面の記録は playwright.config.ts の trace)。
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import {
	test as base,
	expect,
	type APIRequestContext,
	type BrowserContext,
	type Page
} from '@playwright/test';
import { insertTestAdmin, startBackend, type Backend } from '../scripts/backend-process.ts';
import { TEST_ADMIN } from '../scripts/test-account.ts';
import { send } from './api-helpers.ts';

export { expect };

/** フィクスチャのファイルの中身。音声や画像のように中身を読ませるものはバイト列で渡す。 */
export type FileTree = Record<string, string | Uint8Array>;

/** 共有に登録したフォルダー。 */
export type Share = { id: number; name: string; path: string };

/** テストのファイルの木の置き場。共有に登録できる場所に置く (システムの一時フォルダーは避ける)。 */
const FIXTURE_BASE = path.resolve(import.meta.dirname, '../../target/e2e-fixtures');

type Fixtures = {
	/** 管理者 (TEST_ADMIN) を入れておくか。最初の管理者を作るテストだけが外す。 */
	seedAdmin: boolean;
	/** このテストだけの backend。 */
	server: Backend;
	/**
	 * もう1つ backend を起動する。データを丸ごと置き換えるテスト (バックアップから戻す) が、別のサーバーを要るときに使う。
	 * 起動したものはテストの終わりに止める。
	 */
	startServer: (options: { seedAdmin: boolean }) => Promise<Backend>;
	/** 管理者でログインした API の口。準備に使う。 */
	adminApi: APIRequestContext;
	/** ファイルの木を作り、その絶対パスを返す。テストの終わりに消す。 */
	makeTree: (files: FileTree) => string;
	/** ファイルの木を作って共有に登録する。 */
	makeShare: (name: string, files: FileTree) => Promise<Share>;
	/**
	 * ほかの人のブラウザー (別のコンテキスト) を開く。端末と表示言語はこのテストのものを引き継ぎ、宛先だけ渡す。
	 * 呼び出し側が閉じる (閉じ忘れはテストの終わりに閉じる)。
	 */
	otherBrowser: (
		baseURL: string,
		overrides?: { locale?: string }
	) => Promise<{ context: BrowserContext; page: Page }>;
};

export const test = base.extend<Fixtures>({
	seedAdmin: [true, { option: true }],

	// makeTree に頼るのは、片付けの順のため。fixture は頼る先より先に片付くので、backend を止めてからファイルを消す
	// (Windows では動いている backend が共有の中のファイルを掴んでいる)。
	startServer: async ({ makeTree }, use, testInfo) => {
		void makeTree;
		const started: Backend[] = [];
		await use(async ({ seedAdmin }) => {
			const backend = await startBackend('weblav-e2e-');
			started.push(backend);
			if (seedAdmin) insertTestAdmin(backend.dbPath);
			return backend;
		});
		// 1つの添付や停止に失敗しても、残りの backend は止める。最初の失敗は、全部止めてから投げる。
		const errors: unknown[] = [];
		for (const [index, backend] of started.entries()) {
			try {
				if (testInfo.status !== testInfo.expectedStatus) {
					await testInfo.attach(`backend-${index + 1}.log`, {
						body: backend.log(),
						contentType: 'text/plain'
					});
				}
			} catch (err) {
				errors.push(err);
			}
			await backend.stop().catch((err: unknown) => errors.push(err));
		}
		if (errors.length > 0) throw errors[0];
	},

	// 起動を待つ時間を、テストの時間 (既定 30 秒、Firefox は 60 秒) とは別に取る。遅い CI で起動に時間がかかっても、テストの本文の時間を削らないため
	// (起動の上限は backend-process.ts の STARTUP_TIMEOUT_MS)。
	server: [
		async ({ startServer, seedAdmin }, use) => {
			await use(await startServer({ seedAdmin }));
		},
		{ timeout: 60_000 }
	],

	baseURL: async ({ server }, use) => {
		await use(server.baseURL);
	},

	adminApi: async ({ playwright, server }, use) => {
		const api = await playwright.request.newContext({ baseURL: server.baseURL });
		await logInByApi(api, TEST_ADMIN.username, TEST_ADMIN.password);
		await use(api);
		await api.dispose();
	},

	// eslint-disable-next-line no-empty-pattern -- FIX: Playwright は fixture の第1引数を分割代入の形で書くことを求め、使うものが無くても `{}` が要る。
	makeTree: async ({}, use, testInfo) => {
		const roots: string[] = [];
		await use((files) => {
			const root = path.join(
				FIXTURE_BASE,
				`${testInfo.testId}-${testInfo.retry}-${roots.length}-${Math.random().toString(36).slice(2, 8)}`
			);
			roots.push(root);
			for (const [relPath, body] of Object.entries(files)) {
				const filePath = path.join(root, relPath);
				mkdirSync(path.dirname(filePath), { recursive: true });
				writeFileSync(filePath, body);
			}
			// 空のフォルダーだけの木も作れるように、置き場そのものは必ず作る。
			mkdirSync(root, { recursive: true });
			return root;
		});
		// Windows では消した直後もファイルを掴まれていることがあるので、やり直す (→ backend-process.ts)。
		for (const root of roots) {
			try {
				rmSync(root, { recursive: true, force: true, maxRetries: 5 });
			} catch (err) {
				// 片付けの失敗で、テストの成否を覆さない (→ backend-process.ts の stop)。
				console.warn(`フィクスチャのファイルを消せませんでした (${root}):`, err);
			}
		}
	},

	// ADR: browser.newContext はプロジェクトやテストの use を引き継がないので、option の fixture から渡す。
	otherBrowser: async (
		{ browser, viewport, userAgent, deviceScaleFactor, isMobile, hasTouch, locale },
		use
	) => {
		const opened: BrowserContext[] = [];
		await use(async (baseURL, overrides = {}) => {
			const context = await browser.newContext({
				baseURL,
				viewport,
				userAgent,
				deviceScaleFactor,
				isMobile,
				hasTouch,
				locale,
				...overrides
			});
			opened.push(context);
			return { context, page: await context.newPage() };
		});
		for (const context of opened) await context.close().catch(() => {});
	},

	makeShare: async ({ adminApi, makeTree }, use) => {
		await use(async (name, files) => {
			const root = makeTree(files);
			const share = (await send(adminApi, 'post', '/admin/roots', { path: root, name })) as {
				id: number;
			};
			return { id: share.id, name, path: root };
		});
	}
});

/** そのコンテキストでログインする。以降のページの移動もログインした状態になる。 */
export async function logInByApi(
	request: APIRequestContext,
	username: string,
	password: string
): Promise<void> {
	await send(request, 'post', '/auth/login', { username, password });
}

/** 管理者でログインした状態のページにする。 */
export async function logInAsAdmin(page: Page): Promise<void> {
	await logInByApi(page.request, TEST_ADMIN.username, TEST_ADMIN.password);
}

type ContentBody = {
	type: 'link' | 'group' | 'folder';
	title?: string;
	url?: string;
	path?: string;
	visibility?: 'public' | 'authenticated' | 'private' | 'hidden';
	parentId?: number;
};

/** コンテンツを API で登録し、作成時の応答を返す。 */
export async function createContent(
	api: APIRequestContext,
	body: ContentBody
): Promise<Record<string, unknown> & { id: number }> {
	return (await send(api, 'post', '/contents', body)) as Record<string, unknown> & { id: number };
}

/** ユーザーを API で作り、id を返す。`role` の既定は編集者 (`user`)。 */
export async function createUser(
	api: APIRequestContext,
	username: string,
	password: string,
	role: 'admin' | 'user' = 'user'
): Promise<number> {
	return ((await send(api, 'post', '/admin/users', { username, password, role })) as { id: number })
		.id;
}

export { TEST_ADMIN };
