// J11 パスワードを忘れた管理者が、リカバリコードで再設定する (→ docs/access.md「リカバリコード」)。
import { keepRecoveryCode, PASSWORD_HASH_TIMEOUT, submitLogIn } from './steps';
import { expect, TEST_ADMIN, test } from './fixtures';

test('パスワードを忘れた管理者が、ログイン画面からリカバリコードでパスワードを再設定し、新しいパスワードでログインできる', async ({
	page
}) => {
	// Argon2 のハッシュ化・照合を重ねるので、機械が混んでいると既定の時間を超える。
	test.slow();
	await page.goto('/login');
	await page.getByRole('link', { name: 'Forgot your password?' }).click();
	await page.waitForURL('/recover');

	await page.getByRole('textbox', { name: 'Username' }).fill(TEST_ADMIN.username);
	// 区切りを省いた小文字でも通る。
	await page
		.getByRole('textbox', { name: 'Recovery code' })
		.fill(TEST_ADMIN.recoveryCode.replaceAll('-', '').toLowerCase());
	await page.getByRole('textbox', { name: 'New password', exact: true }).fill('Renewed!2026');
	await page.getByRole('textbox', { name: 'New password (confirm)' }).fill('Renewed!2026');
	await page.getByRole('button', { name: 'Reset password' }).click();

	// 使ったコードは使えなくなるので、新しいコードを見せる。保管すると、ログインした状態で管理ページへ移る。
	await expect(page.getByText(/^Your password has been reset\./)).toBeVisible({
		timeout: PASSWORD_HASH_TIMEOUT
	});
	const newCode = await keepRecoveryCode(page);
	expect(newCode).not.toBe(TEST_ADMIN.recoveryCode);
	await page.waitForURL('/admin/contents');

	await page.context().clearCookies();
	await page.goto('/login');
	await submitLogIn(page, TEST_ADMIN.username, 'Renewed!2026');
	await page.waitForURL('/', { timeout: PASSWORD_HASH_TIMEOUT });
	await expect(page.getByRole('button', { name: TEST_ADMIN.username, exact: true })).toBeVisible();
});
