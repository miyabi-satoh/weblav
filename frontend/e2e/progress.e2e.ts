// 画面を移る途中の上端のバー。SvelteKit の実際の画面の移り (load を待つ間) でしか出ないので、ここで見る。
import { expect, logInAsAdmin, test } from './fixtures';

test('画面を移る途中は、移る先の読み込みが終わるまで上端にバーが出る', async ({ page }) => {
	await logInAsAdmin(page);
	let release!: () => void;
	const released = new Promise<void>((resolve) => (release = resolve));
	await page.route(
		(url) => url.pathname === '/api/v1/admin/users',
		async (route) => {
			await released;
			await route.continue();
		}
	);
	await page.goto('/admin/contents');
	const progress = page.getByRole('progressbar', { name: 'Loading' });
	await expect(page.getByRole('heading', { level: 1, name: 'Content' })).toBeVisible();
	await expect(progress).toHaveCount(0);

	await page.getByRole('link', { name: 'Users' }).click();
	await expect(progress).toBeVisible();

	release();
	await page.waitForURL('/admin/users');
	await expect(progress).toHaveCount(0);
});
