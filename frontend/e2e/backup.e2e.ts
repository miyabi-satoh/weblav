// J10 バックアップを取って戻す (→ docs/access.md「バックアップとリストア」)。
// 戻した中身とログインが切れることの場合分けは tests/api/backup.rs で見る。ここでは画面から、取る・選ぶ・確かめる・
// ログインへ移る、がつながることを見る。
import type { Page } from '@playwright/test';
import { PASSWORD_HASH_TIMEOUT, submitLogIn } from './steps';
import { createContent, expect, logInAsAdmin, TEST_ADMIN, test } from './fixtures';

/** 「Restore from a backup...」でファイルを選び、確かめの窓で戻す。 */
async function restoreFrom(page: Page, file: string) {
	const chooser = page.waitForEvent('filechooser');
	await page.getByRole('button', { name: 'Restore from a backup...' }).click();
	await (await chooser).setFiles(file);
	const confirm = page.getByRole('alertdialog', { name: 'Restore from this backup?' });
	await confirm.getByRole('button', { name: 'Restore' }).click();
}

async function logInAgain(page: Page) {
	await page.waitForURL('/login');
	await submitLogIn(page, TEST_ADMIN.username, TEST_ADMIN.password);
	await page.waitForURL('/', { timeout: PASSWORD_HASH_TIMEOUT });
}

test('サイト設定でダウンロードしたバックアップから戻すと、入れたものが戻ってログインし直しになり、別のサーバーのサイト設定からも戻せる', async ({
	page,
	otherBrowser,
	adminApi,
	startServer
}, testInfo) => {
	const kept = await createContent(adminApi, {
		type: 'link',
		title: 'Kept in the backup',
		url: 'http://localhost/kept',
		visibility: 'public'
	});
	await logInAsAdmin(page);

	await page.goto('/admin/settings');
	const download = page.waitForEvent('download');
	await page.getByRole('button', { name: 'Download a backup' }).click();
	const backupPath = testInfo.outputPath('backup.zip');
	await (await download).saveAs(backupPath);

	// 取った後に消したものが、戻すと戻る。
	expect((await adminApi.delete(`/api/v1/contents/${kept.id}`)).ok()).toBe(true);
	const remaining = (await (await adminApi.get('/api/v1/contents')).json()) as { id: number }[];
	expect(remaining.map(({ id }) => id)).not.toContain(kept.id);

	await page.goto('/admin/settings');
	await restoreFrom(page, backupPath);
	// 全員のログインが切れるので、ログインの画面へ移る。
	await logInAgain(page);
	await expect(page.getByRole('link', { name: /^Kept in the backup/ })).toBeVisible();

	// 別のサーバーのサイト設定からも戻せる。
	// 2つ目の backend の起動は本文の中なので、server の fixture の別枠の時間に入らない。その分をテストの時間に足す。
	test.setTimeout(test.info().timeout + 30_000);
	const fresh = await startServer();
	const other = await otherBrowser(fresh.baseURL);
	try {
		await logInAsAdmin(other.page);
		await other.page.goto('/admin/settings');
		await restoreFrom(other.page, backupPath);
		// 戻したデータの管理者でログインする。
		await logInAgain(other.page);
		await expect(other.page.getByRole('link', { name: /^Kept in the backup/ })).toBeVisible();
		// 元のサーバーがポートを使っているので、設定だけが戻り、前のポートのまま動いていることをポートの欄で知らせる。
		await other.page.goto('/admin/settings');
		await expect(other.page.getByRole('textbox', { name: 'Port', exact: true })).toHaveValue(
			new URL(page.url()).port
		);
		await expect(
			other.page.getByText(`Currently running on port ${new URL(fresh.baseURL).port}.`)
		).toBeVisible();
	} finally {
		await other.context.close();
	}
});
