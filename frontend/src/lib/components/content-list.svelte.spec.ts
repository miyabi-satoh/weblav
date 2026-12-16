import { afterEach, expect, it } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentList from './content-list.svelte';
import { browseLayout } from '#lib/browse-layout.svelte.ts';

// 並べ方は端末に覚えるので、戻さないと後のテストがタイルで始まる。
afterEach(() => {
	browseLayout.value = 'list';
});

it.each(['list', 'tile'] as const)('一覧で作成者だけに見える行に印を出す (%s)', async (layout) => {
	browseLayout.value = layout;
	const base = { parentId: null, visibility: 'public', createdBy: 1, description: null };
	const group = { ...base, type: 'group' };
	// リンクのカードは、ほかの行と別の所で印を出す。
	const link = { ...base, type: 'link', url: 'https://example.com/page', preview: null };
	await render(ContentList, {
		entries: [
			{ ...group, id: 1, title: '非公開', effectiveVisibility: 'private' },
			{ ...link, id: 2, title: '非公開のリンク', effectiveVisibility: 'private' },
			{ ...group, id: 3, title: '公開', effectiveVisibility: 'public' },
			{ ...link, id: 4, title: '公開のリンク', effectiveVisibility: 'public' }
		] as never
	});
	const rows = page.getByRole('listitem').elements();
	expect(rows).toHaveLength(4);
	expect(rows[0].textContent).toContain('自分だけ');
	expect(rows[1].textContent).toContain('自分だけ');
	expect(rows[2].textContent).not.toContain('自分だけ');
	expect(rows[3].textContent).not.toContain('自分だけ');
});

it('編集できる行だけに操作を出し、編集ページへリンクする', async () => {
	const base = {
		parentId: null,
		visibility: 'public',
		effectiveVisibility: 'public',
		createdBy: 1,
		description: null,
		type: 'group'
	};
	await render(ContentList, {
		actions: true,
		entries: [
			{ ...base, id: 1, title: '閲覧のみ', canEdit: false },
			{ ...base, id: 2, title: '編集可能', canEdit: true }
		] as never
	});
	await expect
		.element(page.getByRole('button', { name: '閲覧のみ の操作' }))
		.not.toBeInTheDocument();
	await userEvent.click(page.getByRole('button', { name: '編集可能 の操作' }));
	await expect
		.element(page.getByRole('menuitem', { name: '編集' }))
		.toHaveAttribute('href', '/contents/2');
});
