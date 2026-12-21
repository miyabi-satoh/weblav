import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import BrowseSort from './browse-sort.svelte';
import { SORT_OPTIONS } from '#lib/browse-sort.ts';
import { ARCHIVE_SORT_OPTIONS } from '#lib/archive-sort.ts';

const { goto } = vi.hoisted(() => ({ goto: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto }));
afterEach(() => {
	goto.mockReset();
});

const href = (sort: string) => `/list?sort=${sort}`;

it.each([
	{
		name: 'ホーム・フォルダー',
		options: SORT_OPTIONS,
		labels: ['タイトル順', '新しい順', '古い順']
	},
	{
		name: 'アーカイブ',
		options: ARCHIVE_SORT_OPTIONS,
		labels: ['既定の順序', 'タイトル順', '新しい順', '古い順']
	}
])(
	'$name の並べ替えは新しい順のすぐ後に古い順を出し、押すと古い順の URL へ移る',
	async ({ options, labels }) => {
		await render(BrowseSort, { value: 'new', options, href });
		await page.getByRole('combobox', { name: /^並べ替え: / }).click();
		await expect
			.poll(() =>
				page
					.getByRole('option')
					.elements()
					.map((e) => e.textContent?.trim())
			)
			.toEqual(labels);
		await page.getByRole('option', { name: '古い順' }).click();
		expect(goto).toHaveBeenCalledWith('/list?sort=old');
	}
);

it('新しい順からキーで1つ下へ移ると古い順を選ぶ', async () => {
	await render(BrowseSort, { value: 'new', options: SORT_OPTIONS, href });
	await page
		.getByRole('combobox', { name: /^並べ替え: / })
		.element()
		.focus();
	await userEvent.keyboard('{Enter}');
	await expect
		.element(page.getByRole('option', { name: '新しい順' }))
		.toHaveAttribute('data-highlighted');
	await userEvent.keyboard('{ArrowDown}');
	await userEvent.keyboard('{Enter}');
	expect(goto).toHaveBeenCalledWith('/list?sort=old');
});
