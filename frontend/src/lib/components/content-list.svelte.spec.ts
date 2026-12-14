import { expect, it } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentList from './content-list.svelte';
import { browseLayout } from '#lib/browse-layout.svelte.ts';

it('一覧で作成者だけに見える行に印を出す', async () => {
	browseLayout.value = 'list';
	const base = {
		type: 'group',
		parentId: null,
		visibility: 'public',
		createdBy: 1,
		description: null
	};
	await render(ContentList, {
		entries: [
			{ ...base, id: 1, title: '非公開', private: true },
			{ ...base, id: 2, title: '公開', private: false }
		] as never
	});
	const rows = page.getByRole('listitem').elements();
	expect(rows).toHaveLength(2);
	expect(rows[0].textContent).toContain('作成者のみ');
	expect(rows[1].textContent).not.toContain('作成者のみ');
});

it('タイルでも作成者だけに見える行に印を出す', async () => {
	browseLayout.value = 'tile';
	const base = { parentId: null, visibility: 'public', createdBy: 1, description: null };
	const group = { ...base, type: 'group' };
	// リンクのカードは、ほかの行と別の所で印を出す。
	const link = { ...base, type: 'link', url: 'https://example.com/page', preview: null };
	await render(ContentList, {
		entries: [
			{ ...group, id: 1, title: '非公開', private: true },
			{ ...link, id: 2, title: '非公開のリンク', private: true },
			{ ...group, id: 3, title: '公開', private: false },
			{ ...link, id: 4, title: '公開のリンク', private: false }
		] as never
	});
	const rows = page.getByRole('listitem').elements();
	expect(rows).toHaveLength(4);
	expect(rows[0].textContent).toContain('作成者のみ');
	expect(rows[1].textContent).toContain('作成者のみ');
	expect(rows[2].textContent).not.toContain('作成者のみ');
	expect(rows[3].textContent).not.toContain('作成者のみ');
});
