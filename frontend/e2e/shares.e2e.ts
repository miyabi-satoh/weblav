// J9 共有の中のファイルを扱う。
import { rowActions } from './steps';
import { expect, logInAsAdmin, test } from './fixtures';

test('共有の中で、アップロード・名前の変更・移動・削除ができる', async ({ page, makeShare }) => {
	await makeShare('Class files', {
		'2024/answer.pdf': '%PDF-1.4\n%%EOF\n'
	});
	await logInAsAdmin(page);

	// ホームの「Shares」の区画から入る。
	await page.goto('/');
	await expect(page.getByRole('heading', { level: 2, name: 'Shares' })).toBeVisible();
	await page.getByRole('link', { name: 'Class files' }).click();
	await expect(page.getByRole('heading', { level: 1, name: 'Class files' })).toBeVisible();

	await rowActions(page, 'Class files').click();
	await page.getByRole('menuitem', { name: 'Upload...' }).click();
	const upload = page.getByRole('dialog');
	await upload.locator('input[type="file"]').setInputFiles({
		name: 'homework.txt',
		mimeType: 'text/plain',
		buffer: Buffer.from('homework')
	});
	await upload.getByRole('button', { name: 'Upload', exact: true }).click();
	// 置いた後に一覧を取り直すので、行の ⋮ が出れば届いている。
	await expect(rowActions(page, 'homework.txt')).toBeVisible();
	await page.keyboard.press('Escape');
	await expect(page.getByRole('dialog')).toHaveCount(0);

	await rowActions(page, 'homework.txt').click();
	await page.getByRole('menuitem', { name: 'Rename...' }).click();
	const rename = page.getByRole('dialog');
	await rename.getByRole('textbox', { name: 'Name' }).fill('homework-1.txt');
	await rename.getByRole('button', { name: 'Rename' }).click();
	await expect(rowActions(page, 'homework-1.txt')).toBeVisible();
	await expect(rowActions(page, 'homework.txt')).toHaveCount(0);

	// 置き先は今いるフォルダーから選び始める。
	await rowActions(page, 'homework-1.txt').click();
	await page.getByRole('menuitem', { name: 'Move...' }).click();
	const move = page.getByRole('dialog');
	await move.getByRole('button', { name: '2024', exact: true }).click();
	await move.getByRole('button', { name: 'Move here' }).click();
	await expect(rowActions(page, 'homework-1.txt')).toHaveCount(0);

	await page.getByRole('link', { name: '2024', exact: true }).click();
	await expect(page.getByRole('heading', { level: 1, name: '2024' })).toBeVisible();
	await expect(rowActions(page, 'answer.pdf')).toBeVisible();
	await rowActions(page, 'homework-1.txt').click();
	await page.getByRole('menuitem', { name: 'Delete...' }).click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
	await expect(rowActions(page, 'homework-1.txt')).toHaveCount(0);
	await expect(rowActions(page, 'answer.pdf')).toBeVisible();
});

test('管理者が共有をホームから外しても、共有の一覧から開け、編集ページで戻せる', async ({
	page,
	makeShare
}) => {
	await makeShare('Rarely used', { 'memo.txt': 'memo' });
	await logInAsAdmin(page);
	await page.goto('/');
	const section = page.getByRole('region', { name: 'Shares' });
	const row = section.getByRole('link', { name: 'Rarely used', exact: true });

	await expect(row).toBeVisible();
	await rowActions(page, 'Rarely used').click();
	await page.getByRole('menuitem', { name: 'Remove from Home' }).click();
	await expect(row).toHaveCount(0);

	await section.getByRole('link', { name: 'Show all shares' }).click();
	await expect(page).toHaveURL(/\/shares$/);
	await page.getByRole('link', { name: 'Rarely used', exact: true }).click();
	await expect(rowActions(page, 'memo.txt')).toBeVisible();

	await rowActions(page, 'Rarely used').click();
	await page.getByRole('menuitem', { name: 'Edit Rarely used', exact: true }).click();
	const toggle = page.getByRole('switch', { name: 'Show on Home' });
	await expect(toggle).not.toBeChecked();
	await toggle.click();
	await expect(toggle).toBeChecked();
	await expect(toggle).toBeEnabled();
	await page.goto('/');
	await expect(row).toBeVisible();
});
