// J13 マニュアルとライセンス (→ docs/help.md・docs/third-party-licenses.md)。
import { readFileSync } from 'node:fs';
import path from 'node:path';
import type { Page } from '@playwright/test';
import { expect, test } from './fixtures';

/**
 * マニュアルのページの題 (先頭の見出し)。文言は文書の側で変わるので、原稿から引く。
 * 開発用のビルドの backend は、マニュアルを起動後もディスクから読むので、原稿と食い違わない。
 */
function manualTitle(locale: 'ja' | 'en', file: string): string {
	const source = readFileSync(
		path.resolve(import.meta.dirname, '../../docs/manual', locale, file),
		'utf8'
	);
	return source.split('\n', 1)[0].replace(/^#\s+/, '');
}

/** /licenses の、名前が `name` のパッケージの行。 */
function licenseRow(page: Page, name: string) {
	return page.locator('details').filter({
		has: page.locator('summary').getByText(name, { exact: true })
	});
}

test('ログインしていない人が、表示言語のマニュアルを読み、言語を切り替えると同じページが切り替わり、マニュアルからライセンスの一覧へ移れる', async ({
	page
}) => {
	await page.goto('/help');
	await expect(page.getByRole('heading', { level: 1, name: 'Using WebLAV' })).toBeVisible();
	await page
		.getByRole('link', { name: manualTitle('en', '04-shares.md') })
		.first()
		.click();
	await expect(page).toHaveURL('/help/shares');
	const body = page.locator('.help-body');
	await expect(body).toHaveAttribute('lang', 'en');
	await expect(
		body.getByRole('heading', { level: 1, name: manualTitle('en', '04-shares.md') })
	).toBeVisible();

	// 表示言語を日本語にすると、同じ URL のまま本文も日本語になる。
	await page.getByRole('button', { name: 'Toggle language' }).click();
	await page.getByRole('menuitemradio', { name: 'Japanese' }).click();
	await expect(body).toHaveAttribute('lang', 'ja');
	await expect(
		body.getByRole('heading', { level: 1, name: manualTitle('ja', '04-shares.md') })
	).toBeVisible();
	await expect(page).toHaveURL('/help/shares');

	// ライセンスは、アプリ本体 (Rust) と画面 (npm) の2つの出どころから組むので、両方から1つずつ見る。
	await page.goto('/help');
	await page.getByRole('link', { name: 'サードパーティソフトウェアのライセンス' }).click();
	await expect(
		page.getByRole('heading', { level: 1, name: 'サードパーティソフトウェア' })
	).toBeVisible();
	await expect(licenseRow(page, 'argon2')).toBeVisible();
	await expect(licenseRow(page, 'svelte')).toBeVisible();
});
