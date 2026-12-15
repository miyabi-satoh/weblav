// J7 「ログインした人」だけのコンテンツ。
import { submitLogIn, PASSWORD_HASH_TIMEOUT } from './steps';
import { createContent, createUser, expect, test } from './fixtures';

test('「ログインした人」のグループは、ログインしていない人のホームに出ず、開くとログインへ送られ、ログインすると戻る', async ({
	page,
	adminApi
}) => {
	await createUser(adminApi, 'teacher', 'Teacher!2026');
	await createContent(adminApi, { type: 'group', title: 'Open day', visibility: 'public' });
	const staff = await createContent(adminApi, {
		type: 'group',
		title: 'Staff room',
		visibility: 'authenticated'
	});
	await createContent(adminApi, {
		type: 'link',
		title: 'Staff resource',
		url: 'https://example.com',
		parentId: staff.id,
		visibility: 'public'
	});

	await page.goto('/');
	await expect(page.getByRole('link', { name: 'Open day' })).toBeVisible();
	await expect(page.getByRole('link', { name: 'Staff room' })).toHaveCount(0);

	// 知っている URL を直に開いても、中は見せずにログインへ送る。
	await page.goto(`/groups/${staff.id}`);
	await page.waitForURL(
		(url) => url.pathname === '/login' && url.searchParams.get('redirect') === `/groups/${staff.id}`
	);
	await submitLogIn(page, 'teacher', 'Teacher!2026');
	await page.waitForURL(`/groups/${staff.id}`, { timeout: PASSWORD_HASH_TIMEOUT });
	await expect(page.getByRole('heading', { level: 1, name: 'Staff room' })).toBeVisible();
	await expect(page.getByText('Logged-in users only')).toBeVisible();
	await page.getByRole('link', { name: 'Search' }).click();
	await page.getByRole('textbox', { name: 'Search for' }).fill('Staff resource');
	await expect(
		page
			.getByRole('listitem')
			.filter({ hasText: 'Staff resource' })
			.getByText('Logged-in users only')
	).toBeVisible();

	await page.goto('/');
	await expect(page.getByRole('link', { name: 'Staff room' })).toBeVisible();
});
