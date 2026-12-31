import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareOpsHost from './share-ops-host.svelte';
import { EntrySelection } from '#lib/entry-selection.svelte.ts';
import { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
import type { ShareDir, ShareTarget } from '#lib/share-ops.ts';
import { failure, ok } from '#lib/spec-support.ts';

const { get, startDownload } = vi.hoisted(() => ({ get: vi.fn(), startDownload: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));
vi.mock('#lib/download.ts', () => ({ startDownload }));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn() }));

let stopEffects: (() => void) | undefined;
afterEach(() => {
	stopEffects?.();
	get.mockReset();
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
			() => [],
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
