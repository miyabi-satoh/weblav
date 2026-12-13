// J6 フォルダーをライブラリとして整理し、分類で絞り込む (→ 要件 4.2「一覧の表示 (索引型)」)。
import { createContent, expect, logInAsAdmin, otherBrowser, test } from './fixtures';

test('管理者がフォルダーをライブラリにしてスキャンし、分類を足すと、ログインしていない人がその分類で絞り込める', async ({
	page,
	browser,
	baseURL,
	adminApi,
	makeShare
}) => {
	const share = await makeShare('Exams', {
		'2024/listening.mp3': 'ID3',
		'2024/answer.pdf': '%PDF-1.4\n%%EOF\n',
		'2023/listening.mp3': 'ID3'
	});
	const folder = await createContent(adminApi, {
		type: 'folder',
		title: 'Past exams',
		path: share.path,
		visibility: 'public'
	});
	await logInAsAdmin(page);

	// 一覧の表示を使い始めると、保存に続けてスキャンする。
	await page.goto(`/contents/${folder.id}`);
	await page.getByRole('switch', { name: 'Organize as a library' }).click();
	await page
		.getByRole('form', { name: 'Location and display' })
		.getByRole('button', { name: 'Save' })
		.click();
	await expect(page.getByText('“Location and display” saved. Found 3 files.')).toBeVisible();

	// 第1階層のフォルダー名 (年度) を分類にする。
	await page.getByRole('link', { name: 'Categories' }).click();
	await page.getByRole('button', { name: 'Add category...' }).click();
	const dialog = page.getByRole('dialog');
	await dialog.getByRole('textbox', { name: 'Category name' }).fill('Year');
	await dialog.getByRole('combobox', { name: 'Source' }).click();
	await page.getByRole('option', { name: 'Folder level' }).click();
	await dialog.getByRole('radio', { name: 'Level 1' }).check();
	await dialog.getByRole('button', { name: 'Save' }).click();
	await expect(dialog).toHaveCount(0);
	await expect(page.getByRole('heading', { name: 'Values for Year' })).toBeVisible();

	const visitor = await otherBrowser(browser, baseURL!);
	try {
		const view = visitor.page;
		await view.goto('/');
		await view.getByRole('link', { name: 'Past exams' }).click();
		await expect(view.getByRole('heading', { level: 1, name: 'Past exams' })).toBeVisible();
		await expect(view.getByText('3 files', { exact: true })).toBeVisible();

		await view.getByRole('combobox', { name: 'Year', exact: true }).click();
		await view.getByRole('option', { name: /^2023/ }).click();
		await expect(view).toHaveURL(/[?&]Year=2023/);
		await expect(view.getByText('1 file', { exact: true })).toBeVisible();
		await expect(view.getByRole('button', { name: /listening/ })).toHaveCount(1);
		await expect(view.getByRole('link', { name: /answer/ })).toHaveCount(0);

		await view.getByRole('link', { name: 'Clear filters' }).click();
		await expect(view).not.toHaveURL(/Year=/);
		await expect(view.getByText('3 files', { exact: true })).toBeVisible();
	} finally {
		await visitor.context.close();
	}
});
