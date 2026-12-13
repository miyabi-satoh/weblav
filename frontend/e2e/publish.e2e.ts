// J2 共有の中のフォルダーを選んで公開する (→ docs/folders.md「一覧 API」・「登録前の確認」)。
import { expect, logInAsAdmin, otherBrowser, test } from './fixtures';

test('管理者が共有の中のフォルダーを選び、件数と見える範囲を確かめて登録すると、ログインしていない人のホームに出る', async ({
	page,
	browser,
	baseURL,
	makeShare
}) => {
	const share = await makeShare('Materials', {
		'unit-1/2024/listening.mp3': 'ID3',
		'unit-1/2024/answer.pdf': '%PDF-1.4\n%%EOF\n',
		'unit-1/2023/listening.mp3': 'ID3',
		'unit-2/notes.txt': 'notes'
	});
	await logInAsAdmin(page);

	await page.goto('/admin/contents');
	await page.getByRole('button', { name: 'Add content...' }).click();
	await page
		.getByRole('dialog')
		.getByRole('button', { name: /^Shortcut/ })
		.click();
	const form = page.getByRole('dialog', { name: 'Add Shortcut' });
	// 場所を選ぶまでは追加できない。
	await expect(form.getByRole('button', { name: 'Add', exact: true })).toBeDisabled();

	await form.getByRole('button', { name: 'Choose...' }).click();
	const picker = page.getByRole('dialog', { name: 'Choose a folder' });
	const useThisFolder = picker.getByRole('button', { name: 'Use this folder' });
	// 上の一覧には、登録した共有が名前で並ぶ。ここでは決められない。
	await expect(useThisFolder).toBeDisabled();
	await picker.getByRole('button', { name: share.name, exact: true }).click();
	// 一覧は押すたびに読み直すので、選んでいる場所が移り終わるのを待ってから次を押す。
	await expect(picker.getByText('Materials', { exact: true }).last()).toBeVisible();
	await picker.getByRole('button', { name: 'unit-1', exact: true }).click();
	await expect(picker.getByText('Materials / unit-1', { exact: true }).last()).toBeVisible();
	await useThisFolder.click();
	await expect(picker).toHaveCount(0);

	// 選んだ場所は、フルパスではなく「共有の名前 / その先」で出る。
	await expect(form.getByText('Materials / unit-1', { exact: true })).toBeVisible();
	await form.getByRole('button', { name: 'Add', exact: true }).click();

	const confirm = page.getByRole('dialog', { name: 'Register with these settings?' });
	await expect(confirm.getByText(/Anyone on the LAN can view all 3 of these files/)).toBeVisible();
	await confirm.getByRole('button', { name: 'Register' }).click();
	await page.waitForURL(/\/contents\/\d+$/);
	await expect(page.getByRole('heading', { level: 1, name: 'unit-1' })).toBeVisible();

	const visitor = await otherBrowser(browser, baseURL!);
	try {
		await visitor.page.goto('/');
		await visitor.page.getByRole('link', { name: 'unit-1' }).click();
		await expect(visitor.page.getByRole('heading', { level: 1, name: 'unit-1' })).toBeVisible();
		await expect(visitor.page.getByRole('link', { name: '2024', exact: true })).toBeVisible();
	} finally {
		await visitor.context.close();
	}
});
