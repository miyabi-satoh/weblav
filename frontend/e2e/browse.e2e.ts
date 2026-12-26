// J3 ログインしていない人がホームからグループ・フォルダーへ辿る。
import { createContent, expect, logInAsAdmin, test } from './fixtures';
import { rowActions } from './steps';

test('書き換えられる人が、ホームの行の⋮からグループの中に追加する窓を開き、行を削除する', async ({
	page,
	adminApi
}) => {
	await createContent(adminApi, { type: 'group', title: 'Materials', visibility: 'public' });
	await createContent(adminApi, {
		type: 'link',
		title: 'Delete me',
		url: 'https://example.com',
		visibility: 'public'
	});
	await logInAsAdmin(page);
	await page.goto('/');

	await rowActions(page, 'Materials').click();
	await page.getByRole('menuitem', { name: 'Add inside...' }).click();
	await expect(page.getByRole('dialog')).toBeVisible();
	await page.keyboard.press('Escape');

	// グループの画面では、見出しの⋮から編集と追加の両方ができる。
	await page.getByRole('link', { name: 'Materials' }).click();
	await expect(page.getByRole('heading', { level: 1, name: 'Materials' })).toBeVisible();
	await rowActions(page, 'Materials').click();
	await expect(page.getByRole('menuitem', { name: 'Edit Materials' })).toBeVisible();
	await page.getByRole('group', { name: 'Add' }).getByRole('menuitem', { name: 'Link...' }).click();
	await expect(page.getByRole('dialog')).toContainText('This will be added inside “Materials”.');
	await page.keyboard.press('Escape');
	await page.goto('/');

	await rowActions(page, 'Delete me').click();
	await page.getByRole('menuitem', { name: 'Delete...' }).click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Delete', exact: true }).click();
	await expect(rowActions(page, 'Delete me')).toHaveCount(0);
});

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
	await expect(page.getByText('2 items', { exact: true })).toBeVisible();
	await filter.fill('2024');
	await expect(page.getByText('1 / 2 items', { exact: true })).toBeVisible();
	await filter.fill('no match');
	await expect(page.getByText('0 / 2 items', { exact: true })).toBeVisible();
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

// 消えるのは、Linux の Chromium でヒンティングが効くとき (→ routes/layout.css の text-rendering)。Playwright の
// headless の Chromium は、OS の設定によらず効かせる。消える大きさは画面の倍率でも変わるので、使う大きさを並べて見る。
test('ファイル名の「_」が、どの文字の大きさでも消えない', async ({ page }) => {
	await page.goto('/');
	// Linux の目印は、画面が組み上がったときに付く。
	await expect(page.getByRole('link', { name: 'Log in' })).toBeVisible();
	await page.evaluate(async () => {
		await document.fonts.load('16px "BIZ UDPGothic"', '_');
		if (!document.fonts.check('16px "BIZ UDPGothic"', '_')) throw new Error('font not loaded');
		const box = document.createElement('div');
		// ボタンは、ブラウザーの既定のスタイルが text-rendering を戻すので、別に見る。
		for (const tag of ['span', 'button']) {
			for (const size of [12, 14, 16, 18, 20, 24]) {
				const sample = document.createElement(tag);
				sample.dataset.sample = `${tag} ${size}px`;
				sample.style.cssText = `display: block; width: 40px; height: 40px; font-size: ${size}px`;
				box.append(sample);
			}
		}
		document.body.replaceChildren(box);
	});
	for (const sample of await page.locator('[data-sample]').all()) {
		await sample.evaluate((element) => (element.textContent = '_'));
		const drawn = await sample.screenshot();
		await sample.evaluate((element) => (element.textContent = ''));
		const blank = await sample.screenshot();
		expect(drawn.equals(blank), (await sample.getAttribute('data-sample'))!).toBe(false);
	}
});
