import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentPage from './+page.svelte';

const { beforeNavigate, goto, put, del, scan } = vi.hoisted(() => ({
	beforeNavigate: vi.fn(),
	goto: vi.fn(),
	put: vi.fn(),
	del: vi.fn(),
	scan: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto, refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({ page: { data: { user: { id: 1, role: 'admin' } } } }));
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: put, DELETE: del } }));
vi.mock('#lib/archive-rescan.svelte.ts', () => ({ archiveRescan: () => ({ runAfterSave: scan }) }));
const content = {
	id: 5,
	title: '教材',
	type: 'group',
	parentId: null,
	visibility: 'public',
	createdBy: 1,
	listView: false,
	autoRescan: { mode: 'off', hours: null, time: null }
};
function field(id: string) {
	return page.elementLocator(document.getElementById(id) as HTMLElement);
}
async function showPage(item = content) {
	await render(ContentPage, {
		params: { id: '5' },
		data: { content: item, contents: [item], users: [] } as never
	});
}
afterEach(() => {
	beforeNavigate.mockReset();
	goto.mockReset();
	put.mockReset();
	del.mockReset();
	scan.mockReset();
});

it('書きかけで画面を離れるときは確認する', async () => {
	await showPage();
	await userEvent.fill(field('content-title'), '書きかけ');
	const cancel = vi.fn();
	beforeNavigate.mock.calls[0][0]({
		type: 'link',
		to: { url: new URL('http://localhost/') },
		cancel
	});
	expect(cancel).toHaveBeenCalledOnce();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('空白のタイトルを保存するとエラーを示し入力を残す', async () => {
	put.mockResolvedValue({
		error: { error: { code: 'invalid_request_body', message: '' } },
		response: new Response(null, { status: 422 })
	});
	await showPage();
	await userEvent.fill(field('content-title'), '   ');
	await page
		.getByRole('form', { name: '基本情報' })
		.getByRole('button', { name: '保存する' })
		.click();
	await expect
		.element(page.getByRole('alertdialog').getByText('入力内容を確認してください。'))
		.toBeVisible();
	await expect.element(field('content-title')).toHaveValue('   ');
});

it('書きかけのコンテンツを削除すると離脱確認なしで一覧へ戻る', async () => {
	del.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	const cancel = vi.fn();
	goto.mockImplementation(() => {
		beforeNavigate.mock.calls[0][0]({
			type: 'link',
			to: { url: new URL('http://localhost/admin/contents') },
			cancel
		});
	});
	await showPage();
	await userEvent.fill(field('content-title'), '書きかけ');
	await page.getByRole('button', { name: '削除...' }).click();
	await page.getByRole('alertdialog').getByRole('button', { name: '削除する' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	expect(goto).toHaveBeenCalledWith('/admin/contents');
	expect(cancel).not.toHaveBeenCalled();
});

it('一覧表示を有効にした後のスキャンに失敗しても保存を残し再スキャンを案内する', async () => {
	const folder = { ...content, type: 'folder', path: '/srv/教材', listView: false };
	put.mockResolvedValue({
		data: { ...folder, listView: true },
		response: new Response(null, { status: 200 })
	});
	scan.mockResolvedValue({ ok: false, retryable: true, message: '失敗しました。' });
	await showPage(folder);
	await page.getByRole('switch', { name: 'ライブラリとして整理する' }).click();
	await page
		.getByRole('form', { name: '場所と見せ方' })
		.getByRole('button', { name: '保存する' })
		.click();
	await expect
		.element(
			page
				.getByRole('alertdialog', { name: 'ファイルをスキャンできませんでした' })
				.getByText('「場所と見せ方」を保存しました。失敗しました。再スキャンしてください。')
		)
		.toBeVisible();
	expect(put).toHaveBeenCalledOnce();
	expect(put.mock.calls[0][1].body.listView).toBe(true);
	expect(scan).toHaveBeenCalledOnce();
});
