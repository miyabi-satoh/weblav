import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import type { components } from '#lib/api/schema.js';
import ShareOpsHost from './share-ops-host.svelte';
import { EntrySelection } from '#lib/entry-selection.svelte.ts';
import { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
import type { ShareDir, ShareTarget } from '#lib/share-ops.ts';
import { failure, ok } from '#lib/spec-support.ts';

const { get, post, startDownload } = vi.hoisted(() => ({
	get: vi.fn(),
	post: vi.fn(),
	startDownload: vi.fn()
}));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, POST: post } }));
vi.mock('#lib/download.ts', () => ({ startDownload }));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn() }));

let stopEffects: (() => void) | undefined;
afterEach(() => {
	stopEffects?.();
	get.mockReset();
	post.mockReset();
	startDownload.mockReset();
});

const file: ShareTarget = { name: '本.pdf', path: '教材/本.pdf', isDir: false, listed: false };

async function renderHost() {
	let dir = $state.raw<ShareDir>({
		shareId: 2,
		shareName: '共有',
		path: '教材',
		access: 'all',
		uploadMaxBytes: null,
		trash: true
	});
	// 選択の状態は、部品の初期化の中で作る前提の `$effect.pre` を持つ。
	let ops!: ShareOpsState;
	stopEffects = $effect.root(() => {
		ops = new ShareOpsState(
			() => dir,
			() => [{ id: 2, name: '共有', access: 'all' } as components['schemas']['ShareResponse']],
			async () => {},
			new EntrySelection(() => '')
		);
	});
	await render(ShareOpsHost, { props: { ops } });
	return { ops, moveTo: (path: string) => (dir = { ...dir, path }) };
}

it('closes the open dialog when the folder changes', async () => {
	const { ops, moveTo } = await renderHost();
	ops.open({ kind: 'newFolder' });
	await expect.element(page.getByRole('dialog')).toBeVisible();
	moveTo('写真');
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
	expect(ops.dialog).toBeNull();
});

it('keeps a delete dialog opened in another folder when the earlier delete request finishes', async () => {
	const { promise, resolve: answer } = Promise.withResolvers<unknown>();
	const checked = ok({ trash: true, listed: [] });
	post.mockResolvedValueOnce(checked).mockReturnValueOnce(promise).mockResolvedValueOnce(checked);
	const { ops, moveTo } = await renderHost();
	ops.open({ kind: 'delete', targets: [file] });
	await page.getByRole('button', { name: '削除' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(2);
	moveTo('写真');
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();

	ops.open({ kind: 'delete', targets: [{ ...file, name: '別.pdf', path: '写真/別.pdf' }] });
	await expect
		.element(page.getByRole('heading', { name: '「別.pdf」を削除しますか？' }))
		.toBeVisible();
	answer(failure(500, 'internal_error'));
	await expect.element(page.getByText('サーバーで問題が発生しました。')).toBeVisible();
	await new Promise((resolve) => setTimeout(resolve));
	expect(ops.dialog).toMatchObject({ kind: 'delete', targets: [{ name: '別.pdf' }] });
});

it('does not transfer what was chosen later when an abandoned check finishes', async () => {
	const { promise, resolve: answer } = Promise.withResolvers<unknown>();
	get.mockImplementation((_url: string, options: { params: { query: { path: string } } }) =>
		Promise.resolve(
			ok({
				share: { id: 2, name: '共有' },
				path: options.params.query.path,
				parent: '',
				access: 'all',
				entries: []
			})
		)
	);
	post.mockReturnValueOnce(promise);
	const { ops, moveTo } = await renderHost();
	ops.open({ kind: 'transfer', op: 'copy', targets: [file] });
	await page.getByRole('button', { name: 'ここにコピー' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	moveTo('写真');
	await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();

	const other = { ...file, name: '別.pdf', path: '写真/別.pdf' };
	ops.open({ kind: 'transfer', op: 'copy', targets: [other] });
	await expect.element(page.getByRole('button', { name: 'ここにコピー' })).toBeEnabled();
	answer(ok({ conflicts: [], totalBytes: 1, availableBytes: 2, trash: false, listed: [] }));
	await new Promise((resolve) => setTimeout(resolve));
	expect(post).toHaveBeenCalledTimes(1);
	await expect.element(page.getByRole('dialog')).toHaveAttribute('data-state', 'open');
});

it('starts a single file download only after the server accepts it', async () => {
	const { ops } = await renderHost();
	get.mockResolvedValueOnce(failure(404, 'not_found'));
	await ops.download([file]);
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	expect(startDownload).not.toHaveBeenCalled();

	get.mockResolvedValueOnce(ok(null));
	await ops.download([file]);
	expect(startDownload).toHaveBeenCalledWith(
		expect.stringContaining('/shares/2/download'),
		'本.pdf'
	);
});
