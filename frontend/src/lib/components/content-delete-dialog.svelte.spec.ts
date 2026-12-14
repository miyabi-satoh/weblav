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
	await page.getByRole('button', { name: '削除する' }).click();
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
