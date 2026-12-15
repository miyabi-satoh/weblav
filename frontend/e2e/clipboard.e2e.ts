// LAN からのプレーン HTTP (セキュアコンテキストでない) で、ダイアログからコピーできるか。
// 部品のテストは Chromium でしか流れないので、WebKit と Firefox の本物のクリップボードはここで見る。
// e2e は 127.0.0.1 に当てていてセキュアコンテキストになるので、`navigator.clipboard` を隠して
// execCommand の道を通す。写った中身は、隠す前に取っておいた本物で読む。
import { createUser, expect, logInByApi, test } from './fixtures';

type WindowWithClipboard = Window & { __realClipboard?: Clipboard };

test('セキュアコンテキストでない画面でも、作ったリカバリコードをコピーできる', async ({
	page,
	context,
	browserName,
	headless,
	baseURL,
	adminApi
}) => {
	// FIX: Playwright の Windows 版の WebKit は、ヘッドレスでは Clipboard API を OS から切り離した自前のクリップボードに
	// つなぐのに (microsoft/playwright#13097)、execCommand('copy') は OS のクリップボードに写す。写した中身をここでは
	// 読めず、流すたびに利用者の OS のクリップボードも書き換えるので外す。画面を出して流す (`--headed`) のは
	// 手で確かめるときだけなので、書き換わるのを受け入れて通す (読める)。
	// WebKit の本物のクリップボードは、CI (Linux) と macOS の手元の `just ci` で見る。
	test.skip(
		browserName === 'webkit' && process.platform === 'win32' && headless,
		'Windows の WebKit はヘッドレスで execCommand の写した先を読めない'
	);
	await createUser(adminApi, 'teacher', 'Teacher!2026');
	// FIX: Playwright の Firefox は clipboard-read の許可を知らない。読むのは設定で許す (→ playwright.config.ts の firefox)。
	if (browserName !== 'firefox') {
		await context.grantPermissions(['clipboard-read'], { origin: baseURL });
	}
	await context.addInitScript(() => {
		(window as WindowWithClipboard).__realClipboard = navigator.clipboard;
		Object.defineProperty(Navigator.prototype, 'clipboard', { get: () => undefined });
	});
	await logInByApi(page.request, 'teacher', 'Teacher!2026');

	await page.goto('/account');
	await page
		.getByRole('region', { name: 'Recovery code' })
		.getByRole('button', { name: 'Create' })
		.click();
	const dialog = page.getByRole('dialog');
	const output = dialog.locator('output');
	await expect(output).toHaveText(/[0-9A-Z]{5}(-[0-9A-Z]{5}){3}/);
	const code = ((await output.textContent()) ?? '').trim();

	// execCommand のために一時的に textarea へ移したフォーカスが、押したボタンに戻ることも見る。
	// WebKit ではボタンを押してもフォーカスが移らないので、押す前にボタンへフォーカスを当てない。
	const copy = dialog.getByRole('button', { name: 'Copy' });
	await copy.click();
	await expect(copy).toBeFocused();
	await expect(dialog.getByRole('button', { name: "I've kept it" })).toBeEnabled();
	expect(
		await page.evaluate(() => (window as WindowWithClipboard).__realClipboard?.readText())
	).toBe(code);
});
