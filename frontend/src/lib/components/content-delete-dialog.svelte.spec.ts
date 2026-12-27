import { expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentDeleteDialog from './content-delete-dialog.svelte';

const { del } = vi.hoisted(() => ({ del: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { DELETE: del } }));

it('削除の処理中は Esc を無視し失敗したら確認を閉じてエラーを示す', async () => {
	let finish!: (value: unknown) => void;
	del.mockReturnValue(
		new Promise((resolve) => {
			finish = resolve;
		})
	);
	const content = {
		id: 1,
		title: '教材',
		type: 'link',
		visibility: 'public',
		parentId: null
	} as never;
	await render(ContentDeleteDialog, {
		content,
		contents: [content],
		contentById: new Map(),
		ondeleted: vi.fn()
	});
	await page.getByRole('button', { name: '削除' }).click();
	await userEvent.keyboard('{Escape}');
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	finish({
		error: { error: { code: 'not_found', message: '' } },
		response: new Response(null, { status: 404 })
	});
	await expect
		.element(page.getByRole('alertdialog').getByText('指定されたデータが見つかりませんでした。'))
		.toBeVisible();
	await expect
		.element(page.getByRole('alertdialog', { name: 'このコンテンツを削除しますか？' }))
		.not.toBeInTheDocument();
	expect(del).toHaveBeenCalledOnce();
});

it('消し終えて一覧が取り直されても、閉じるまで見える範囲の広がる子を出し続ける', async () => {
	del.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	const group = {
		id: 1,
		title: '教材',
		type: 'group',
		visibility: 'private',
		parentId: null
	} as never;
	const child = {
		id: 2,
		title: '英検の音声',
		type: 'link',
		visibility: 'public',
		parentId: 1
	} as never;
	const contentById = new Map([
		[1, group],
		[2, child]
	]);
	const texts: string[] = [];
	const { rerender } = await render(ContentDeleteDialog, {
		content: group,
		contents: [group, child],
		contentById,
		ondeleted: async () => {
			await rerender({ contents: [], contentById: new Map() });
			// 取り直した一覧で描き直すのを待つ。
			await new Promise((resolve) => requestAnimationFrame(resolve));
			texts.push(document.querySelector('[role="alertdialog"]')?.textContent ?? '');
		}
	});
	await expect.element(page.getByText('英検の音声', { exact: false })).toBeVisible();
	await page.getByRole('button', { name: '削除' }).click();
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
	expect(texts).toHaveLength(1);
	expect(texts[0]).toContain('英検の音声');
});
