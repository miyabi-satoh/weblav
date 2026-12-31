import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import AxesPage from './+page.svelte';
import { field, ok } from '#lib/spec-support.ts';

const { get, put, post, del } = vi.hoisted(() => ({
	get: vi.fn(),
	put: vi.fn(),
	post: vi.fn(),
	del: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, PUT: put, POST: post, DELETE: del } }));
const axis = {
	id: 1,
	name: '種類',
	source: 'dirLevel',
	dirLevel: 1,
	position: 0,
	filterable: true,
	optionalInTitle: false
};
const content = { id: 5, title: '教材', type: 'folder', listView: true, titleTemplate: '{種類}' };
async function showPage() {
	await render(AxesPage, {
		params: { id: '5' },
		data: { axes: [axis], content, contentId: 5 } as never
	});
}
afterEach(() => {
	get.mockReset();
	put.mockReset();
	post.mockReset();
	del.mockReset();
});

it('階層番号が入力途中なら Esc で追加ダイアログを閉じない', async () => {
	get.mockResolvedValue(ok([]));
	await showPage();
	await page.getByRole('button', { name: '分類を追加...' }).click();
	await expect.poll(() => document.getElementById('axis-dir-level')).not.toBeNull();
	const level = field('axis-dir-level');
	await userEvent.fill(level, '');
	await userEvent.keyboard('{Escape}');
	await expect.element(page.getByRole('dialog')).toBeVisible();
	await userEvent.fill(level, '1');
	await userEvent.keyboard('{Escape}');
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
});

it('階層の選択肢にそれぞれの値の例を読み上げ用の説明として示す', async () => {
	get.mockResolvedValue(
		ok([
			{
				level: 1,
				itemCount: 3,
				valueCount: 2,
				samples: [
					{ value: '2024', count: 2 },
					{ value: '2023', count: 1 }
				]
			},
			{
				level: 2,
				itemCount: 3,
				valueCount: 2,
				samples: [
					{ value: '1st', count: 2 },
					{ value: '2nd', count: 1 }
				]
			}
		])
	);
	await showPage();
	await page.getByRole('button', { name: '分類を追加...' }).click();
	await expect.element(page.getByRole('radio', { name: '階層 1' })).toBeChecked();
	const description = document.getElementById('axis-dir-level-1-description');
	await expect.poll(() => description?.textContent).toContain('2024、2023');
	await expect
		.element(page.getByRole('radio', { name: '階層 2' }))
		.toHaveAttribute('aria-describedby', 'axis-dir-level-2-description');
	expect(document.getElementById('axis-dir-level-2-description')?.textContent).toContain(
		'1st、2nd'
	);
});

it('削除後のテンプレートに分類が残る間は削除を押せない', async () => {
	await showPage();
	await page.getByRole('button', { name: '種類 の操作' }).click();
	await page.getByRole('menuitem', { name: '削除...' }).click();
	await userEvent.fill(page.getByRole('textbox', { name: '削除した後の形式' }), '{種類}');
	await expect
		.element(page.getByRole('alertdialog').getByRole('button', { name: '削除' }))
		.toBeDisabled();
});

it('分類を上に移すと操作ボタンへフォーカスを戻し保存中の移動を止める', async () => {
	const second = { ...axis, id: 2, name: '年度', position: 1 };
	const finish: (() => void)[] = [];
	put.mockImplementation(
		(
			_url: string,
			options: { params: { path: { axis_id: number } }; body: { position: number } }
		) =>
			new Promise((resolve) => {
				finish.push(() =>
					resolve(
						ok({
							...(options.params.path.axis_id === 1 ? axis : second),
							position: options.body.position
						})
					)
				);
			})
	);
	await render(AxesPage, {
		params: { id: '5' },
		data: { axes: [axis, second], content, contentId: 5 } as never
	});
	const menu = page.getByRole('button', { name: '年度 の操作' });
	await menu.click();
	await page.getByRole('menuitem', { name: '上へ移動' }).click();
	await menu.click();
	await expect.element(page.getByRole('menuitem', { name: '下へ移動' })).toBeDisabled();
	await userEvent.keyboard('{Escape}');
	for (const resolve of finish) resolve();
	await expect.element(menu).toHaveFocus();
	await menu.click();
	await expect.element(page.getByRole('menuitem', { name: '下へ移動' })).toBeEnabled();
});

it('辞書の行を上へ移すとその行の操作ボタンへフォーカスを戻す', async () => {
	get.mockResolvedValue(
		ok([
			{ rawValue: '2024', displayName: '', position: 0 },
			{ rawValue: '2023', displayName: '', position: 1 }
		])
	);
	post.mockResolvedValue(ok({ itemCount: 0, matched: 0, unset: 0, rows: [], unsetExamples: [] }));
	await showPage();
	await page.getByRole('button', { name: /種類.*フォルダー/ }).click();
	const menu = page.getByRole('button', { name: '2023 の操作' });
	await menu.click();
	await page.getByRole('menuitem', { name: '上へ移動' }).click();
	await expect.element(menu).toHaveFocus();
	// 並べ替えは保存するまで画面の中だけで変わる
	const moved = menu.element();
	const other = page.getByRole('button', { name: '2024 の操作' }).element();
	expect(moved.compareDocumentPosition(other) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
	expect(put).not.toHaveBeenCalled();
});

it('表示タイトルの保存で、開いた後に別の所で変わった項目を戻さない', async () => {
	const latest = {
		...content,
		title: '新しい題',
		visibility: 'private',
		parentId: 7,
		path: '/srv/新しい場所',
		includePatterns: '*.pdf',
		excludePatterns: null,
		autoRescan: { mode: 'off', hours: null, time: null }
	};
	get.mockResolvedValue(ok([latest]));
	put.mockResolvedValue(ok({ ...latest, titleTemplate: '{種類} {fileName}' }));
	await showPage();
	const template = page.getByRole('textbox', { name: '表示タイトルの形式' });
	await userEvent.fill(template, '{種類} {fileName}');
	await page
		.getByRole('form', { name: '表示タイトルの形式' })
		.getByRole('button', { name: '保存' })
		.click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(get).toHaveBeenCalledWith('/api/v1/contents/manage');
	expect(put.mock.calls[0][1].body).toMatchObject({
		title: '新しい題',
		visibility: 'private',
		parentId: 7,
		path: '/srv/新しい場所',
		includePatterns: '*.pdf',
		titleTemplate: '{種類} {fileName}'
	});
});

it('分類の新しい名前に $ の記法が入っていても、書きかけのテンプレートをそのまま置き換える', async () => {
	get.mockResolvedValue(ok([]));
	put.mockResolvedValue(ok({ ...axis, name: 'A$$B$&' }));
	await showPage();
	const template = page.getByRole('textbox', { name: '表示タイトルの形式' });
	await userEvent.fill(template, '{種類} 書きかけ');
	await page.getByRole('button', { name: '種類 の操作' }).click();
	await page.getByRole('menuitem', { name: '編集...' }).click();
	const dialog = page.getByRole('dialog');
	await expect.element(dialog).toBeVisible();
	await userEvent.fill(field('axis-name'), 'A$$B$&');
	await dialog.getByRole('button', { name: '保存' }).click();
	await expect.element(dialog).not.toBeInTheDocument();
	await expect.element(template).toHaveValue('{A$$B$&} 書きかけ');
});

it('分類を削除しても、書きかけのテンプレートからその分類だけを外して残す', async () => {
	const current = {
		...content,
		visibility: 'public',
		parentId: null,
		path: '/srv/教材',
		includePatterns: null,
		excludePatterns: null,
		autoRescan: { mode: 'off', hours: null, time: null }
	};
	get.mockResolvedValue(ok([current]));
	put.mockResolvedValue(ok({ ...current, titleTemplate: null }));
	del.mockResolvedValue(ok(undefined, 204));
	await showPage();
	const template = page.getByRole('textbox', { name: '表示タイトルの形式' });
	await userEvent.fill(template, '{種類} {fileName} 書きかけ');
	await page.getByRole('button', { name: '種類 の操作' }).click();
	await page.getByRole('menuitem', { name: '削除...' }).click();
	const dialog = page.getByRole('alertdialog');
	await dialog.getByRole('button', { name: '削除' }).click();
	await expect.element(dialog).not.toBeInTheDocument();
	await expect.element(template).toHaveValue('{fileName} 書きかけ');
	// 書きかけのまま、保存していない扱いで残る。
	await expect
		.element(
			page.getByRole('form', { name: '表示タイトルの形式' }).getByRole('button', { name: '保存' })
		)
		.toBeEnabled();
});

it('階層の値の種類の数を3桁ごとに区切る', async () => {
	get.mockResolvedValue(
		ok([{ level: 1, itemCount: 5000, valueCount: 1234, samples: [{ value: '2024', count: 2 }] }])
	);
	await showPage();
	await page.getByRole('button', { name: '分類を追加...' }).click();
	await expect
		.poll(() => document.getElementById('axis-dir-level-1-description')?.textContent)
		.toMatch(/1,234\s種類/);
});
