// 画面を移る途中の上端のバーと、応答がないときの知らせ。SvelteKit の実際の画面の移りでしか出ないので、ここで見る。
import { TEST_ADMIN } from '../scripts/test-account.ts';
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

test('サーバーから応答がなければ、画面を移っても、操作をしても、WebLAV に接続できないと知らせる', async ({
	page,
	context
}) => {
	const message = "Couldn't connect to WebLAV. Check that WebLAV is running.";
	await logInAsAdmin(page);
	await page.goto('/account');
	const username = page.getByRole('textbox', { name: 'Username' });
	await expect(username).toBeVisible();
	await context.setOffline(true);

	await username.fill('teacher');
	await page.getByRole('form', { name: 'Username' }).getByRole('button', { name: 'Save' }).click();
	await expect(page.getByRole('alertdialog')).toContainText(message);
	await page.getByRole('alertdialog').getByRole('button', { name: 'Close' }).click();
	// 書きかけを戻し、離れるときの確認を出さない。
	await username.fill(TEST_ADMIN.username);

	// まだ開いていない画面は、画面のコードも取れない。
	await page.getByRole('link', { name: 'WebLAV', exact: true }).click();
	await expect(page.getByText(message)).toBeVisible();

	// つながれば、開き直せる。
	await context.setOffline(false);
	await page.getByRole('link', { name: 'Back to home' }).click();
	await expect(page.getByText(message)).toHaveCount(0);
	await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
});
