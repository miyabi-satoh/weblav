// J1 最初の管理者を作る (→ docs/access.md「初回セットアップ」)。管理者のいないサーバーで始める。
import { keepRecoveryCode } from './steps';
import { expect, test } from './fixtures';

test.use({ seedAdmin: false });

test('セットアップのリンクから最初の管理者を作ると、リカバリコードを見せてから、ログインしてコンテンツの管理へ移る。使えないリンクではフォームを出さない', async ({
	page,
	request
}) => {
	// 管理者がいないうちは、ログイン画面に最初の管理者を作る手順への案内を出す。
	await page.goto('/login');
	await expect(
		page.getByRole('link', { name: "Haven't created the first administrator yet?" })
	).toHaveAttribute('href', /\/help\/setup$/);

	// トレイの「Setup」と同じ口でトークンを受け取る。この PC の中からの要求だけが通る。
	const issued = await request.post('/api/v1/setup/token');
	expect(issued.ok()).toBe(true);
	const token = await issued.text();
	const setupUrl = `/setup?token=${encodeURIComponent(token)}`;

	// トークンの無いリンクと違うトークンのリンクでは、フォームを出さない。
	for (const url of ['/setup', `/setup?token=${'0'.repeat(token.length)}`]) {
		await page.goto(url);
		await expect(page.getByText(/^This link cannot be used\./)).toBeVisible();
		await expect(page.getByRole('button', { name: 'Create administrator' })).toHaveCount(0);
	}

	await page.goto(setupUrl);
	await expect(page.getByText('Create the first administrator.')).toBeVisible();
	await page.getByRole('textbox', { name: 'Username' }).fill('first-admin');
	await page.getByRole('textbox', { name: 'Password', exact: true }).fill('E2eSetup!2026');
	await page.getByRole('textbox', { name: 'Password (confirm)' }).fill('E2eSetup!2026');
	await page.getByRole('button', { name: 'Create administrator' }).click();

	// リカバリコードを保管してから管理画面へ移る (→ docs/access.md「リカバリコード」)。
	await expect(
		page.getByText('The administrator has been created. Next, keep your recovery code.')
	).toBeVisible();
	await keepRecoveryCode(page);
	await page.waitForURL('/admin/contents');
	await expect(page.getByRole('heading', { level: 1, name: 'Content' })).toBeVisible();
	await expect(page.getByRole('button', { name: 'first-admin', exact: true })).toBeVisible();

	// トークンは使い切り。同じリンクを開き直してもフォームは出ない。
	await page.goto(setupUrl);
	await expect(page.getByText(/^This link cannot be used\./)).toBeVisible();

	// 管理者ができたら、ログイン画面の案内は消える。
	await page.context().clearCookies();
	await page.goto('/login');
	await expect(page.getByRole('link', { name: 'Forgot your password?' })).toBeVisible();
	await expect(
		page.getByRole('link', { name: "Haven't created the first administrator yet?" })
	).toHaveCount(0);
});
