// J8 編集者の役割 (→ 要件 4.5「操作ごとの権限」、docs/access.md「ロールと操作」)。
import { PASSWORD_HASH_TIMEOUT, submitLogIn } from './steps';
import { expect, logInAsAdmin, otherBrowser, test } from './fixtures';

test('管理者がユーザーを追加すると、そのユーザーはログインしてコンテンツを足せるが、管理ページには入れない', async ({
	page,
	browser,
	baseURL
}) => {
	await logInAsAdmin(page);
	await page.goto('/admin/users');
	await page.getByRole('button', { name: 'Add user...' }).click();
	const dialog = page.getByRole('dialog');
	await dialog.getByRole('textbox', { name: 'Username' }).fill('editor');
	await dialog.getByRole('textbox', { name: 'Password', exact: true }).fill('Editor!2026');
	await dialog.getByRole('textbox', { name: 'Password (confirm)' }).fill('Editor!2026');
	await dialog.getByRole('button', { name: 'Add', exact: true }).click();
	// 追加したら、そのユーザーの編集ページへ移る。
	await page.waitForURL(/\/admin\/users\/\d+$/, { timeout: PASSWORD_HASH_TIMEOUT });
	await expect(page.getByRole('heading', { level: 1, name: 'editor' })).toBeVisible();

	const editor = await otherBrowser(browser, baseURL!);
	try {
		const own = editor.page;
		await own.goto('/login');
		await submitLogIn(own, 'editor', 'Editor!2026');
		await own.waitForURL('/', { timeout: PASSWORD_HASH_TIMEOUT });

		// ユーザーメニューに管理ページの入口は出ない。
		await own.getByRole('button', { name: 'editor', exact: true }).click();
		await expect(own.getByRole('menuitem', { name: 'Account' })).toBeVisible();
		await expect(own.getByRole('menuitem', { name: 'Admin' })).toHaveCount(0);
		await own.keyboard.press('Escape');

		// 管理ページを直に開いても、ホームへ戻される。
		for (const path of ['/admin/contents', '/admin/users']) {
			await own.goto(path);
			await own.waitForURL('/');
		}
		await expect(own.getByRole('navigation', { name: 'Admin' })).toHaveCount(0);

		// ホームの「Add」からリンクを足す。タイトルは移った編集ページで付ける。
		await own.getByRole('button', { name: 'Add', exact: true }).click();
		await own.getByRole('menuitem', { name: 'Link...' }).click();
		const form = own.getByRole('dialog');
		await form.getByRole('textbox', { name: 'URL' }).fill('http://localhost/weekly-quiz');
		await form.getByRole('button', { name: 'Add', exact: true }).click();
		await own.waitForURL(/\/contents\/\d+$/);
		await own.getByRole('textbox', { name: 'Title' }).fill('Weekly quiz');
		await own.getByRole('form', { name: 'Details' }).getByRole('button', { name: 'Save' }).click();
		await expect(own.getByRole('heading', { level: 1, name: 'Weekly quiz' })).toBeVisible();

		await own.goto('/');
		await expect(own.getByRole('link', { name: /^Weekly quiz/ })).toBeVisible();
	} finally {
		await editor.context.close();
	}
});
