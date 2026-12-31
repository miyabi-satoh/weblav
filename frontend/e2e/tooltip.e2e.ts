// アイコンだけのボタンのツールチップ (→ docs/ui.md「ツールチップ」)。
import { createContent, expect, logInAsAdmin, test } from './fixtures';
import { rowActions } from './steps';
import { mockConnectionInfo } from '../scripts/shot-page.ts';

test('ヘッダーのアイコンだけのボタンは、ポインターを合わせたときとキーボードで移ったときに名前のツールチップを出す', async ({
	page
}) => {
	await mockConnectionInfo(page, 'my-pc.local');
	await page.goto('/');
	const search = page.getByRole('link', { name: 'Search' });
	await search.hover();
	await expect(page.getByRole('tooltip', { name: 'Search' })).toBeVisible();

	await page.mouse.move(0, 400);
	await expect(page.getByRole('tooltip')).toHaveCount(0);

	// ロゴの次がヘッダーの検索。ロゴから Tab で移る。
	// FIX: Windows の WebKit は、Safari と同じく tabindex のないリンク (ロゴ) を Tab で飛ばすので、ページの頭から数えない。
	await page.getByRole('link', { name: 'WebLAV' }).focus();
	await page.keyboard.press('Tab');
	await expect(search).toBeFocused();
	await expect(page.getByRole('tooltip', { name: 'Search' })).toBeVisible();
	await page.keyboard.press('Tab');
	await expect(page.getByRole('tooltip', { name: 'Share this page' })).toBeVisible();
});

test('行の⋮は、ツールチップを操作の語だけにし、読み上げ名には行の名前を残す', async ({
	page,
	adminApi
}) => {
	await createContent(adminApi, { type: 'group', title: 'Materials', visibility: 'public' });
	await logInAsAdmin(page);
	await page.goto('/');

	await rowActions(page, 'Materials').hover();
	await expect(page.getByRole('tooltip', { name: 'Actions' })).toBeVisible();
	await rowActions(page, 'Materials').click();
	await expect(page.getByRole('tooltip')).toHaveCount(0);
	await expect(page.getByRole('menu')).toBeVisible();
});
