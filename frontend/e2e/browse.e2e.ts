// J3 ログインしていない人がホームからグループ・フォルダーへ辿る (→ 要件 4.3「フォルダーの表示」)。
import { createContent, expect, test } from './fixtures';

test('ログインしていない人が、ホームからグループ・フォルダーへ下り、絞り込み・パンくず・ブラウザーの戻るで戻れる', async ({
	page,
	adminApi,
	makeShare
}) => {
	const share = await makeShare('Materials', {
		'2024/listening.mp3': 'ID3',
		'2024/answer.pdf': '%PDF-1.4\n%%EOF\n',
		'2023/listening.mp3': 'ID3'
	});
	const group = await createContent(adminApi, {
		type: 'group',
		title: 'Grade 1',
		visibility: 'public'
	});
	const folder = await createContent(adminApi, {
		type: 'folder',
		title: 'Unit 1',
		path: share.path,
		parentId: group.id,
		visibility: 'public'
	});

	await page.goto('/');
	await expect(page.getByRole('link', { name: 'Grade 1' })).toBeVisible();
	// 共有はログインした人のもの。ホームの「Shares」の区画は出さない。
	await expect(page.getByRole('heading', { level: 2, name: 'Shares' })).toHaveCount(0);

	await page.getByRole('link', { name: 'Grade 1' }).click();
	await expect(page.getByRole('heading', { level: 1, name: 'Grade 1' })).toBeVisible();
	await page.getByRole('link', { name: 'Unit 1' }).click();
	await expect(page.getByRole('heading', { level: 1, name: 'Unit 1' })).toBeVisible();
	await expect(page).toHaveURL(`/folders/${folder.id}`);

	// 名前で絞り込むと、当たる行だけが残り、語が URL に載る。
	const filter = page.getByRole('textbox', { name: 'Filter by name' });
	await filter.fill('2024');
	await expect(page.getByRole('link', { name: '2023', exact: true })).toHaveCount(0);
	await expect(page).toHaveURL(/[?&]filter=2024/);

	await page.getByRole('link', { name: '2024', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1, name: '2024' })).toBeVisible();
	await expect(page.getByRole('button', { name: /^listening\.mp3/ })).toBeVisible();
	await expect(page.getByRole('link', { name: /^answer\.pdf/ })).toBeVisible();

	// ブラウザーの戻るでは、絞り込んだままの一覧に戻る。
	await page.goBack();
	await expect(page.getByRole('heading', { level: 1, name: 'Unit 1' })).toBeVisible();
	await expect(filter).toHaveValue('2024');
	await expect(page.getByRole('link', { name: '2023', exact: true })).toHaveCount(0);

	// パンくずで上の階層へ戻る。
	await page.goForward();
	await expect(page.getByRole('heading', { level: 1, name: '2024' })).toBeVisible();
	// パンくずは名前の無い navigation で、画面に1つだけある。
	const breadcrumb = page.getByRole('navigation');
	await breadcrumb.getByRole('link', { name: 'Grade 1' }).click();
	await expect(page.getByRole('heading', { level: 1, name: 'Grade 1' })).toBeVisible();
	await breadcrumb.getByRole('link', { name: 'Home' }).click();
	await expect(page).toHaveURL('/');

	await page.goBack();
	await expect(page.getByRole('heading', { level: 1, name: 'Grade 1' })).toBeVisible();
});
