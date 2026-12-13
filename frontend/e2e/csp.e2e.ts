// 全ての応答に付ける CSP (→ docs/architecture.md「応答のヘッダー」) が、画面の中で使う枠を止めないこと。
// 枠の中の文書は親の CSP を引き継ぐので (srcdoc)、ヘッダーを変えたときに印刷と動画の埋め込みが黙って壊れうる。
// 本物のヘッダーをブラウザーが当てたときにしか分からないので、ここで見る。
import type { Page } from '@playwright/test';
import { createContent, createUser, expect, logInByApi, test } from './fixtures';

/** ページと枠の中で出た CSP の違反を集める。 */
function collectCspViolations(page: Page): string[] {
	const violations: string[] = [];
	page.on('console', (message) => {
		// Chromium と WebKit は「Content Security Policy」、Firefox は「Content-Security-Policy」と書く。
		if (/Content[- ]Security[- ]Policy/i.test(message.text())) violations.push(message.text());
	});
	return violations;
}

test('リカバリコードの印刷: 文面だけの枠が描かれ、CSP に止められない', async ({
	page,
	context,
	adminApi
}) => {
	// まだリカバリコードを持たないユーザーで作る。
	await createUser(adminApi, 'teacher', 'Teacher!2026');
	// 印刷の窓はヘッドレスのブラウザーでは確かめられないので、枠の中の print を、文面を残して閉じたことにする形に替える。
	// 初期化のスクリプトは枠の中の文書にも入る。
	await context.addInitScript(() => {
		if (window.top === window) return;
		window.print = () => {
			(window.top as Window & { __printed?: string }).__printed = document.body.innerText;
			window.dispatchEvent(new Event('afterprint'));
		};
	});
	const violations = collectCspViolations(page);
	await logInByApi(page.request, 'teacher', 'Teacher!2026');

	await page.goto('/account');
	const section = page.getByRole('region', { name: 'Recovery code' });
	await section.getByRole('button', { name: 'Create' }).click();
	const output = page.locator('output');
	await expect(output).toHaveText(/[0-9A-Z]{5}(-[0-9A-Z]{5}){3}/);
	const code = ((await output.textContent()) ?? '').trim();

	await page.getByRole('button', { name: 'Print' }).click();
	await expect
		.poll(() => page.evaluate(() => (window as Window & { __printed?: string }).__printed))
		.toContain(code);
	await expect(page.getByRole('button', { name: "I've kept it" })).toBeEnabled();
	expect(violations).toEqual([]);
});

test('動画サイトの埋め込み: ビューアーの枠に YouTube のプレイヤーを読み込み、CSP に止められない', async ({
	page,
	adminApi
}) => {
	// 外へはつながず、埋め込みの口への要求をこちらで答える。
	await page.route('https://www.youtube-nocookie.com/**', (route) =>
		route.fulfill({
			contentType: 'text/html',
			body: '<!doctype html><title>player</title><p>e2e player</p>'
		})
	);
	const violations = collectCspViolations(page);
	await createContent(adminApi, {
		type: 'link',
		title: 'Lesson video',
		url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
		visibility: 'public'
	});

	await page.goto('/');
	await page.getByRole('link', { name: 'Lesson video', exact: true }).click();
	const player = page.frameLocator('iframe[src^="https://www.youtube-nocookie.com/embed/"]');
	await expect(player.getByText('e2e player')).toBeVisible();
	expect(violations).toEqual([]);
});
