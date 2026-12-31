import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import { ArchiveRescanState } from '#lib/archive-rescan.svelte.ts';
import { ok } from '#lib/spec-support.ts';
import AxesPage from './+page.svelte';

const { get, post, put, context } = vi.hoisted(() => ({
	get: vi.fn(),
	post: vi.fn(),
	put: vi.fn(),
	context: { rescan: undefined as unknown }
}));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, POST: post, PUT: put } }));
vi.mock('#lib/archive-scan.ts', () => ({
	rescanArchive: vi.fn().mockResolvedValue({
		ok: true,
		result: { added: 1, removed: 0, total: 2, cancelled: false }
	}),
	waitForRunningScan: vi.fn(),
	cancelScan: vi.fn()
}));
// 状態はレイアウトが context で渡す。ここではページだけを出すので、本物の状態を直に渡す。
vi.mock('#lib/archive-rescan.svelte.ts', async (importOriginal) => ({
	...(await importOriginal<typeof import('#lib/archive-rescan.svelte.ts')>()),
	archiveRescan: () => context.rescan
}));

const axis = {
	id: 1,
	name: '年度',
	source: 'dirLevel',
	dirLevel: 1,
	position: 0,
	filterable: true,
	optionalInTitle: false
};
const content = { id: 5, title: '教材', type: 'folder', listView: true, titleTemplate: null };

let values: string[];
let rescan: ArchiveRescanState;

/** 値の辞書を出し、再スキャンで `2025` のフォルダーが見つかる状態にする。 */
async function showValues() {
	await render(AxesPage, {
		params: { id: '5' },
		data: { axes: [axis], content, contentId: 5 } as never
	});
	await page.getByRole('button', { name: /年度.*フォルダー/ }).click();
	await expect.element(page.getByRole('button', { name: '2024 の操作' })).toBeVisible();
	await expect.poll(() => post.mock.calls.length).toBe(1);
	values = ['2024', '2025'];
}

beforeEach(() => {
	values = ['2024'];
	rescan = new ArchiveRescanState();
	context.rescan = rescan;
	get.mockImplementation(async () =>
		ok(
			values.map((rawValue, position) => ({
				rawValue,
				displayName: null,
				matchPosition: 'anywhere',
				position
			}))
		)
	);
	post.mockResolvedValue(ok({ itemCount: 0, matched: 0, unset: 0, rows: [], unsetExamples: [] }));
});

afterEach(() => {
	get.mockReset();
	post.mockReset();
	put.mockReset();
});

it('再スキャンが終わったら、値の表と件数を取り直す', async () => {
	await showValues();
	await rescan.run(5, vi.fn());
	await expect.element(page.getByRole('button', { name: '2025 の操作' })).toBeVisible();
	await expect.poll(() => post.mock.calls.length).toBeGreaterThan(1);
});

it('値の表に打ちかけがあれば、再スキャンが終わっても残し、保存した後に取り直す', async () => {
	await showValues();
	const displayName = page.getByRole('textbox', { name: '2024 の表示名' });
	await userEvent.fill(displayName, '令和6年度');
	await rescan.run(5, vi.fn());
	await expect.poll(() => post.mock.calls.length).toBe(2);
	await expect.element(displayName).toHaveValue('令和6年度');
	await expect.element(page.getByRole('button', { name: '2025 の操作' })).not.toBeInTheDocument();
	put.mockResolvedValue(
		ok([{ rawValue: '2024', displayName: '令和6年度', matchPosition: 'anywhere', position: 0 }])
	);
	await page.getByRole('button', { name: '保存' }).first().click();
	await expect.element(page.getByRole('button', { name: '2025 の操作' })).toBeVisible();
});
