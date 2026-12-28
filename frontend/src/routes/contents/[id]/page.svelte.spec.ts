import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentPage from './+page.svelte';
import { failure, field, navigateAway, ok } from '#lib/spec-support.ts';

const { beforeNavigate, goto, get, put, del, scan } = vi.hoisted(() => ({
	beforeNavigate: vi.fn(),
	goto: vi.fn(),
	get: vi.fn(),
	put: vi.fn(),
	del: vi.fn(),
	scan: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto, refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({ page: { data: { user: { id: 1, role: 'admin' } } } }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, PUT: put, DELETE: del } }));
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
/** `latest` は、保存を押して取り直したときの値。 */
async function showPage(item = content, latest = item) {
	get.mockResolvedValue(ok([latest]));
	await render(ContentPage, {
		params: { id: '5' },
		data: { content: item, contents: [item], users: [] } as never
	});
}
afterEach(() => {
	beforeNavigate.mockReset();
	goto.mockReset();
	get.mockReset();
	put.mockReset();
	del.mockReset();
	scan.mockReset();
});

it('書きかけで画面を離れるときは確認する', async () => {
	await showPage();
	await userEvent.fill(field('content-title'), '書きかけ');
	const cancel = navigateAway(beforeNavigate);
	expect(cancel).toHaveBeenCalledOnce();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('空白のタイトルを保存するとエラーを示し入力を残す', async () => {
	put.mockResolvedValue(failure(422, 'invalid_request_body'));
	await showPage();
	await userEvent.fill(field('content-title'), '   ');
	await page.getByRole('form', { name: '基本情報' }).getByRole('button', { name: '保存' }).click();
	await expect
		.element(page.getByRole('alertdialog').getByText('入力内容を確認してください。'))
		.toBeVisible();
	await expect.element(field('content-title')).toHaveValue('   ');
});

it('書きかけのコンテンツを削除すると離脱確認なしで一覧へ戻る', async () => {
	del.mockResolvedValue({ response: new Response(null, { status: 204 }) });
	const cancel = vi.fn();
	goto.mockImplementation(() => {
		navigateAway(beforeNavigate, new URL('http://localhost/admin/contents'), cancel);
	});
	await showPage();
	await userEvent.fill(field('content-title'), '書きかけ');
	await page.getByRole('button', { name: '削除...' }).click();
	await page.getByRole('alertdialog').getByRole('button', { name: '削除' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	expect(goto).toHaveBeenCalledWith('/admin/contents');
	expect(cancel).not.toHaveBeenCalled();
});

it('一覧表示を有効にした後のスキャンに失敗しても保存を残し再スキャンを案内する', async () => {
	const folder = { ...content, type: 'folder', path: '/srv/教材', listView: false };
	put.mockResolvedValue(ok({ ...folder, listView: true }));
	scan.mockResolvedValue({ ok: false, retryable: true, message: '失敗しました。' });
	await showPage(folder);
	await page.getByRole('switch', { name: 'ライブラリとして整理する' }).click();
	await page
		.getByRole('form', { name: '場所と見せ方' })
		.getByRole('button', { name: '保存' })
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

it('片方の区画の保存で、開いた後に別の所で変わったもう一方の区画の値を戻さない', async () => {
	const folder = { ...content, type: 'folder', path: '/srv/教材', listView: false };
	const latest = { ...folder, title: '新しい題', visibility: 'authenticated' };
	put.mockImplementation(async (_url: string, options: { body: object }) =>
		ok({ ...latest, ...options.body })
	);
	await showPage(folder, latest);
	const basic = page.getByRole('form', { name: '基本情報' });
	const specific = page.getByRole('form', { name: '場所と見せ方' });
	scan.mockResolvedValue({ ok: true, result: { cancelled: false, total: 0 } });
	await page.getByRole('switch', { name: 'ライブラリとして整理する' }).click();
	await specific.getByRole('button', { name: '保存' }).click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(get).toHaveBeenCalledWith('/api/v1/contents/manage');
	expect(put.mock.calls[0][1].body).toMatchObject({
		title: '新しい題',
		visibility: 'authenticated',
		listView: true
	});
	// 触っていない区画は、今の値を見せて保存済みの扱いにする
	await expect.element(field('content-title')).toHaveValue('新しい題');
	await expect.element(basic.getByRole('button', { name: '保存' })).toBeDisabled();
	await expect.poll(() => navigateAway(beforeNavigate).mock.calls.length).toBe(0);
});

it('片方の区画を保存しても、もう一方の書きかけは残し、送らない', async () => {
	const folder = { ...content, type: 'folder', path: '/srv/教材', listView: false };
	const latest = { ...folder, title: '新しい題' };
	put.mockImplementation(async (_url: string, options: { body: object }) =>
		ok({ ...latest, ...options.body })
	);
	scan.mockResolvedValue({ ok: true, result: { cancelled: false, total: 0 } });
	await showPage(folder, latest);
	await userEvent.fill(field('content-title'), '書きかけ');
	await page.getByRole('switch', { name: 'ライブラリとして整理する' }).click();
	const specific = page.getByRole('form', { name: '場所と見せ方' });
	await specific.getByRole('button', { name: '保存' }).click();
	await expect.element(specific.getByRole('button', { name: '保存' })).toBeDisabled();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(put.mock.calls[0][1].body.title).toBe('新しい題');
	await expect.element(field('content-title')).toHaveValue('書きかけ');
	await expect
		.element(page.getByRole('form', { name: '基本情報' }).getByRole('button', { name: '保存' }))
		.toBeEnabled();
});

it('保存の前に今の値を取れなければ、何も送らずに理由を示して書きかけを残す', async () => {
	await showPage();
	get.mockResolvedValue(ok([]));
	await userEvent.fill(field('content-title'), '書きかけ');
	await page.getByRole('form', { name: '基本情報' }).getByRole('button', { name: '保存' }).click();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	expect(put).not.toHaveBeenCalled();
	await expect.element(field('content-title')).toHaveValue('書きかけ');
});

it('ほかの人が変えた公開範囲は、確認の窓を出さず、戻さずに送る', async () => {
	const folder = { ...content, type: 'folder', path: '/srv/教材', listView: false };
	const latest = { ...folder, createdBy: 1, visibility: 'private' };
	put.mockImplementation(async (_url: string, options: { body: object }) =>
		ok({ ...latest, ...options.body })
	);
	await showPage(folder, latest);
	await userEvent.fill(field('content-title'), '新しい題');
	await page.getByRole('form', { name: '基本情報' }).getByRole('button', { name: '保存' }).click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(put.mock.calls[0][1].body).toMatchObject({ title: '新しい題', visibility: 'private' });
	await expect.poll(() => navigateAway(beforeNavigate).mock.calls.length).toBe(0);
});

it('取り直している間に始めた移動は、保存の後に続ける', async () => {
	await showPage();
	const latest = Promise.withResolvers<unknown>();
	get.mockReturnValue(latest.promise);
	put.mockImplementation(async (_url: string, options: { body: object }) =>
		ok({ ...content, ...options.body })
	);
	await userEvent.fill(field('content-title'), '新しい題');
	await page.getByRole('form', { name: '基本情報' }).getByRole('button', { name: '保存' }).click();
	await expect.poll(() => get.mock.calls.length).toBe(1);
	const cancel = navigateAway(beforeNavigate);
	expect(cancel).toHaveBeenCalledOnce();
	latest.resolve(ok([content]));
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	expect(put).toHaveBeenCalledOnce();
});
