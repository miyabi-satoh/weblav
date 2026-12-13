import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentsPage from './+page.svelte';
import '../../layout.css';

const { get, put } = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('$app/state', () => ({ page: { data: { user: { id: 1, role: 'admin' } } } }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, PUT: put } }));
const base = {
	createdBy: 1,
	createdByUsername: 'alice',
	listView: false,
	autoRescan: { mode: 'off', hours: null, time: null },
	url: null
};
const group = {
	...base,
	id: 1,
	title: 'グループ',
	type: 'group',
	parentId: null,
	visibility: 'public'
};
const child = {
	...base,
	id: 2,
	title: 'リンク',
	type: 'link',
	parentId: null,
	visibility: 'public',
	url: 'https://example.com'
};
let originalViewport: { width: number; height: number } | undefined;
function row(name: string) {
	return page
		.getByRole('row')
		.filter({ has: page.getByTestId('content-title').filter({ hasText: name }) });
}
async function showPage(contents: unknown[]) {
	get.mockResolvedValue({ data: contents, response: new Response(null, { status: 200 }) });
	put.mockResolvedValue({ data: child, response: new Response(null, { status: 200 }) });
	await render(ContentsPage, { params: {}, data: { contents, hasSharedFolders: true } as never });
}
async function startDrag(name: string) {
	await userEvent.pointer({
		target: row(name).getByTestId('reparent-handle'),
		keys: '[MouseLeft>]'
	});
}
async function dropOn(target: Element) {
	await userEvent.pointer({ target, keys: '[/MouseLeft]' });
}
afterEach(async () => {
	get.mockReset();
	put.mockReset();
	if (originalViewport) await page.viewport(originalViewport.width, originalViewport.height);
	originalViewport = undefined;
});

it('タイトル以外のセルを押しても編集ページのリンクが開く', async () => {
	originalViewport = { width: window.innerWidth, height: window.innerHeight };
	await page.viewport(1280, 720);
	await showPage([child]);
	// 行を覆うリンクが、ほかのセルの上でも押されるものになっている
	const cell = row('リンク').getByRole('cell', { name: '誰でも', exact: true }).element();
	const rect = cell.getBoundingClientRect();
	const hit = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
	expect(hit?.closest('a')?.getAttribute('href')).toBe('/contents/2');
});

it('行をグループにドラッグすると親の変更を保存する', async () => {
	await showPage([group, child]);
	await startDrag('リンク');
	await dropOn(row('グループ').element());
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(put.mock.calls[0][1].body.parentId).toBe(1);
});

it('グループ以外や自分の子孫にはドロップできない', async () => {
	const descendant = { ...group, id: 3, title: '子', parentId: 1 };
	await showPage([group, child, descendant]);
	for (const target of ['リンク', '子']) {
		await startDrag('グループ');
		// 運んでいる途中であることを確かめてから落とす (ドラッグが始まらずに保存されないのと区別する)
		await userEvent.pointer({ target: row(target).element() });
		await expect.element(page.getByTestId('reparent-ghost')).toBeVisible();
		await dropOn(row(target).element());
		await expect.element(page.getByTestId('reparent-ghost')).not.toBeInTheDocument();
	}
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
	expect(put).not.toHaveBeenCalled();
	expect(get).not.toHaveBeenCalled();
});

it('公開範囲が広がる移動は確認しキャンセルでは保存せず確定で保存する', async () => {
	const restricted = { ...group, id: 3, title: '限定', visibility: 'authenticated' };
	const nested = { ...child, parentId: 3 };
	await showPage([group, restricted, nested]);
	await startDrag('リンク');
	await dropOn(row('グループ').element());
	await page.getByRole('alertdialog').getByRole('button', { name: 'キャンセル' }).click();
	expect(put).not.toHaveBeenCalled();
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
	await startDrag('リンク');
	await dropOn(row('グループ').element());
	await page.getByRole('alertdialog').getByRole('button', { name: '保存する' }).click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(put.mock.calls[0][1].body.parentId).toBe(1);
});

it('見出しへのドロップでルートへ移すとき公開範囲が広がれば確認する', async () => {
	const restricted = { ...group, visibility: 'authenticated' };
	const nested = { ...child, parentId: 1 };
	await showPage([restricted, nested]);
	await startDrag('リンク');
	await expect.element(page.getByTestId('reparent-root-zone')).toBeVisible();
	await dropOn(page.getByTestId('reparent-root-zone').element());
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await page.getByRole('alertdialog').getByRole('button', { name: '保存する' }).click();
	await expect.poll(() => put.mock.calls.length).toBe(1);
	expect(put.mock.calls[0][1].body.parentId).toBeNull();
});
