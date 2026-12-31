import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentCreateDialog from './content-create-dialog.svelte';
import { failure, field, navigateAway, ok } from '#lib/spec-support.ts';

const { beforeNavigate, get, goto, post, refreshAll } = vi.hoisted(() => ({
	beforeNavigate: vi.fn(),
	get: vi.fn(),
	goto: vi.fn(),
	post: vi.fn(),
	refreshAll: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto, refreshAll }));
vi.mock('$app/state', () => ({
	page: { url: new URL('http://localhost/'), data: { user: { id: 1, role: 'admin' } } }
}));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, POST: post } }));
afterEach(() => {
	beforeNavigate.mockReset();
	get.mockReset();
	goto.mockReset();
	post.mockReset();
	refreshAll.mockReset();
});
it('グループ内から追加すると親グループが設定される', async () => {
	post.mockResolvedValue(ok({ id: 4 }, 201));
	const group = {
		id: 3,
		title: '教材',
		type: 'group',
		parentId: null,
		visibility: 'public',
		createdBy: 1
	};
	const { component } = await render(ContentCreateDialog, {
		contents: [group] as never,
		hasSharedFolders: true
	});
	component.start(group as never, 'group');
	await expect.element(page.getByText('「教材」の中に追加されます。')).toBeVisible();
	await userEvent.fill(field('content-title'), '子グループ');
	await page.getByRole('button', { name: '追加' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	expect(post.mock.calls[0][1].body.parentId).toBe(3);
});

it('共有がないとショートカットを選べず、理由と共有を追加するボタンを示す', async () => {
	const { component } = await render(ContentCreateDialog, {
		contents: [],
		hasSharedFolders: false
	});
	component.start(null);
	await expect.element(page.getByRole('button', { name: /ショートカット/ })).toBeDisabled();
	await expect.element(page.getByText('共有が必要です')).toBeVisible();
	await expect.element(page.getByRole('button', { name: '共有を追加...' })).toBeVisible();
});

it('フォルダー選択の窓が出ている間は、Esc で閉じず、失敗の理由を出す', async () => {
	const { promise, resolve: answer } = Promise.withResolvers<unknown>();
	post.mockReturnValue(promise);
	const { component } = await render(ContentCreateDialog, {
		contents: [],
		hasSharedFolders: false
	});
	component.start(null);
	await page.getByRole('button', { name: '共有を追加...' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	await userEvent.keyboard('{Escape}');
	await expect.element(page.getByRole('dialog')).toHaveAttribute('data-state', 'open');
	answer({ error: undefined, response: new Response(null, { status: 409 }) });
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
});

it('追加している間は、キャンセルも Esc も効かない', async () => {
	const { promise, resolve: answer } = Promise.withResolvers<unknown>();
	post.mockReturnValue(promise);
	const { component } = await render(ContentCreateDialog, { contents: [], hasSharedFolders: true });
	component.start(null, 'group');
	await expect.element(page.getByRole('dialog')).toBeVisible();
	await userEvent.fill(field('content-title'), '教材');
	await page.getByRole('button', { name: '追加' }).click();
	await expect.element(page.getByRole('button', { name: 'キャンセル' })).toBeDisabled();
	await expect.element(page.getByRole('button', { name: '閉じる' })).not.toBeInTheDocument();
	await userEvent.keyboard('{Escape}');
	await expect.element(page.getByRole('dialog')).toHaveAttribute('data-state', 'open');
	answer(ok({ id: 4 }, 201));
	await expect.poll(() => goto.mock.calls.length).toBe(1);
});

it('追加している間にほかの画面へ移ると閉じ、終わっても編集ページへ連れて行かない', async () => {
	const { promise, resolve: answer } = Promise.withResolvers<unknown>();
	post.mockReturnValue(promise);
	const { component } = await render(ContentCreateDialog, { contents: [], hasSharedFolders: true });
	component.start(null, 'group');
	await expect.element(page.getByRole('dialog')).toBeVisible();
	await userEvent.fill(field('content-title'), '教材');
	await page.getByRole('button', { name: '追加' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	navigateAway(beforeNavigate);
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	answer(ok({ id: 4 }, 201));
	await expect.poll(() => refreshAll.mock.calls.length).toBe(1);
	expect(goto).not.toHaveBeenCalled();
});

it('移った先で開き直したダイアログを、前の追加が終わっても閉じない', async () => {
	const { promise, resolve: answer } = Promise.withResolvers<unknown>();
	post.mockReturnValue(promise);
	const { component } = await render(ContentCreateDialog, { contents: [], hasSharedFolders: true });
	component.start(null, 'group');
	await expect.element(page.getByRole('dialog')).toBeVisible();
	await userEvent.fill(field('content-title'), '教材');
	await page.getByRole('button', { name: '追加' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	navigateAway(beforeNavigate);
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();

	component.start(null, 'group');
	await expect.element(page.getByRole('dialog')).toBeVisible();
	// 前の追加を待つ間も、新しいダイアログは操作できる。
	await expect.element(page.getByRole('button', { name: 'キャンセル' })).toBeEnabled();
	answer(ok({ id: 4 }, 201));
	await expect.poll(() => refreshAll.mock.calls.length).toBe(1);
	expect(goto).not.toHaveBeenCalled();
	await expect.element(page.getByRole('dialog')).toHaveAttribute('data-state', 'open');
});

it('空白のタイトルを断られても入力したダイアログを残す', async () => {
	post.mockResolvedValue(failure(422, 'invalid_request_body'));
	const { component } = await render(ContentCreateDialog, { contents: [], hasSharedFolders: true });
	component.start(null, 'group');
	await expect.element(page.getByRole('dialog')).toBeVisible();
	const title = field('content-title');
	await userEvent.fill(title, '   ');
	await page.getByRole('button', { name: '追加' }).click();
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	await expect.element(title).toHaveValue('   ');
});

it('登録前の確認で戻ると選んだ場所をフォームに残す', async () => {
	get.mockImplementation((url: string) =>
		Promise.resolve(
			url === '/api/v1/fs/count'
				? ok({ count: 1, truncated: false, unreadable: null })
				: ok({
						path: '/srv/教材',
						parent: '',
						root: '/srv/教材',
						rootName: '教材',
						selectable: true,
						entries: [],
						files: []
					})
		)
	);
	const { component } = await render(ContentCreateDialog, { contents: [], hasSharedFolders: true });
	component.start(null, 'folder');
	await page.getByRole('button', { name: '選択...' }).click();
	await page.getByRole('button', { name: 'このフォルダーを使用' }).click();
	await page.getByRole('button', { name: '追加' }).click();
	await page.getByRole('button', { name: '戻る' }).click();
	// 選んだ場所が残っていれば、欄は「未選択」でなく選び直しのボタンになる
	await expect.element(page.getByRole('button', { name: '変更...' })).toBeVisible();
	await expect.element(page.getByText('教材', { exact: true })).toBeVisible();
	expect(post).not.toHaveBeenCalled();
});

it('ファイルのショートカットは登録前の確認をせず追加する', async () => {
	get.mockResolvedValue(
		ok({
			path: '/srv/教材',
			parent: '',
			root: '/srv/教材',
			rootName: '教材',
			selectable: true,
			entries: [],
			files: [{ name: '本.pdf', path: '/srv/教材/本.pdf', selectable: true }]
		})
	);
	post.mockResolvedValue(ok({ id: 4 }, 201));
	const { component } = await render(ContentCreateDialog, { contents: [], hasSharedFolders: true });
	component.start(null, 'shortcut');
	await page.getByRole('button', { name: '選択...' }).click();
	await page.getByRole('button', { name: '本.pdf' }).click();
	await page.getByRole('button', { name: 'このファイルを使用' }).click();
	await page.getByRole('button', { name: '追加' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	expect(post.mock.calls[0][0]).toBe('/api/v1/contents');
	expect(page.getByRole('alertdialog').elements()).toHaveLength(0);
	expect(get.mock.calls.some(([url]) => url === '/api/v1/fs/count')).toBe(false);
});
