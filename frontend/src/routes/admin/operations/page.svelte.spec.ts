import { describe, expect, it, vi } from 'vitest';
import { page, userEvent, type Locator } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
// 開いた一覧の高さの上限を見るため、画面と同じ CSS を当てる。
import '../../layout.css';
import OperationsPage from './+page.svelte';
import { useViewport } from '#lib/spec-support.ts';

vi.mock('$app/navigation', () => ({ goto: vi.fn(), refreshAll: vi.fn() }));

async function renderDeleted(paths: string[]) {
	// 狭い幅と広い幅の一覧のどちらも描かれる。広い幅の側だけを見る。
	await useViewport(1280, 800);
	const operation = {
		id: 1,
		at: '2026-10-31T00:00:00Z',
		category: 'shares',
		op: 'delete',
		paths,
		itemCount: paths.length,
		byteCount: 1024,
		result: 'succeeded',
		shareId: 1,
		shareName: '教材',
		username: 'taro'
	};
	const data = { operations: { items: [operation], nextBefore: null }, users: [], filters: {} };
	await render(OperationsPage, { params: {}, data: data as never });
	return page.getByRole('table');
}

/** 件数の行を押す。文字の上には行の押せる範囲が重なるので、文字でなく行そのものを押す。 */
async function toggleNames(table: Locator) {
	await userEvent.click(table.element().querySelector('summary')!);
}

function photos(count: number): string[] {
	return Array.from({ length: count }, (_, index) => `運動会/写真-${index + 1}.jpg`);
}

describe('まとめて扱った操作', () => {
	it('件数の行を押すと名前を開き、もう一度押すと閉じる', async () => {
		const table = await renderDeleted(photos(1012));
		const last = table.getByText('写真-1012.jpg', { exact: true });

		await expect.element(table.getByText('教材/運動会').first()).toBeVisible();
		await expect.element(table.getByText(/^1,012\s件/)).toBeVisible();
		await expect.element(last).not.toBeInTheDocument();
		await toggleNames(table);
		await expect.element(last).toBeInTheDocument();
		await toggleNames(table);
		await expect.element(last).not.toBeInTheDocument();
	});

	it('多いときは最後の行が半分見える高さに収め、キーボードで送れる', async () => {
		const table = await renderDeleted(photos(32));
		await toggleNames(table);
		const list = table.getByRole('region', { name: '教材/運動会' });
		await expect.element(list).toHaveAttribute('tabindex', '0');

		const box = list.element();
		expect(box.clientHeight / parseFloat(getComputedStyle(box).lineHeight)).toBeCloseTo(10.5, 1);
		await userEvent.keyboard('{Tab}');
		expect(document.activeElement).toBe(box);
		await userEvent.keyboard('{End}');
		await vi.waitFor(() => expect(box.scrollTop).toBeGreaterThan(0));
	});

	it('全部見えているときは、キーボードの止まり先にしない', async () => {
		const table = await renderDeleted(photos(2));
		await toggleNames(table);
		await expect.element(table.getByText('写真-2.jpg', { exact: true })).toBeVisible();
		await expect
			.element(table.getByRole('region', { name: '教材/運動会' }))
			.not.toHaveAttribute('tabindex');
	});
});

it('1件だけの操作は、名前まで含めたパスを出し、開く行を置かない', async () => {
	const table = await renderDeleted(['運動会/写真-1.jpg']);
	await expect.element(table.getByText('教材/運動会/写真-1.jpg')).toBeVisible();
	await expect.element(table.getByText(/^1\s件/)).toBeVisible();
	expect(table.element().querySelector('details')).toBeNull();
});
