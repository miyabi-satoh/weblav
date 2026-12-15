// J12 検索して、その場で開く (→ weblav の docs/search.md)。一致の決まりと見える範囲はサーバーのテストで見る。
import { send } from './api-helpers';
import { silentWav } from './files';
import { createContent, expect, test } from './fixtures';

test('ヘッダーの検索から語を打つと、ライブラリのファイルが見つかり、押すとその場で鳴る', async ({
	page,
	adminApi,
	makeShare
}) => {
	const share = await makeShare('Exams', {
		'2024/listening.wav': silentWav(2),
		'2023/listening.wav': silentWav(2)
	});
	const folder = await createContent(adminApi, {
		type: 'folder',
		title: 'Past exams',
		path: share.path,
		visibility: 'public'
	});
	// ライブラリにして、表示タイトルを「年度 種類」の形にする。
	const library = (await send(adminApi, 'put', `/contents/${folder.id}`, {
		...folder,
		listView: true
	})) as object;
	await send(adminApi, 'post', `/contents/${folder.id}/axes`, {
		name: 'Year',
		source: 'dirLevel',
		dirLevel: 1,
		position: 0
	});
	const kind = (await send(adminApi, 'post', `/contents/${folder.id}/axes`, {
		name: 'Kind',
		source: 'filenameWord',
		position: 1
	})) as { id: number };
	await send(adminApi, 'put', `/contents/${folder.id}/axes/${kind.id}/values`, {
		values: [{ rawValue: 'listening', displayName: 'Listening' }]
	});
	// 完全上書き型の PUT なので、前の応答をそのまま送り直す。
	await send(adminApi, 'put', `/contents/${folder.id}`, {
		...library,
		titleTemplate: '{Year} {Kind}'
	});
	await send(adminApi, 'post', `/contents/${folder.id}/rescan`);

	await page.goto('/');
	await page.getByRole('link', { name: 'Search' }).click();
	const input = page.getByRole('textbox', { name: 'Search for' });
	await expect(input).toBeFocused();
	await input.fill('2023 listening');
	await expect(page).toHaveURL(/[?&]q=2023\+listening|[?&]q=2023%20listening/);

	const hit = page.getByRole('button', { name: /^2023 Listening/ });
	await expect(hit).toHaveCount(1);
	await expect(page.getByRole('button', { name: /^2024 Listening/ })).toHaveCount(0);
	await hit.click();
	const player = page.getByRole('region', { name: 'Audio player' });
	await expect(player).toContainText('2023 Listening');
	// 検索の画面に留まったまま鳴る。
	await expect(page).toHaveURL(/\/search\?/);
});

test('検索の場所を外して開いていた場所から追加できる', async ({ page, adminApi }) => {
	const group = await createContent(adminApi, {
		type: 'group',
		title: 'Study',
		visibility: 'public'
	});
	await page.goto(`/groups/${group.id}`);
	await page.getByRole('link', { name: 'Search' }).click();
	await page.getByRole('button', { name: 'Remove Study' }).click();
	await expect(page.getByText('All content', { exact: true })).toBeVisible();
	await page.getByRole('button', { name: 'Location' }).click();
	await expect(page.getByText('Where you were')).toBeVisible();
	await page.getByRole('menuitem', { name: 'Study' }).click();
	await expect(page.getByRole('button', { name: 'Remove Study' })).toBeVisible();
});
