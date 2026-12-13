import { createRawSnippet } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentLayout from '../+layout.svelte';
import AxesPage from './+page.svelte';
import '../../../layout.css';

const { refreshAll, rescanArchive } = vi.hoisted(() => ({
	refreshAll: vi.fn(),
	rescanArchive: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate: vi.fn(), goto: vi.fn(), refreshAll }));
vi.mock('$app/state', () => ({
	page: {
		data: { user: { id: 1, role: 'admin' } },
		url: new URL('http://localhost/contents/5/axes')
	}
}));
vi.mock('#lib/archive-scan.ts', () => ({
	rescanArchive,
	waitForRunningScan: vi.fn().mockResolvedValue(false),
	cancelScan: vi.fn()
}));
let originalViewport: { width: number; height: number } | undefined;
afterEach(async () => {
	if (originalViewport) await page.viewport(originalViewport.width, originalViewport.height);
	originalViewport = undefined;
});

it('再スキャンで情報を取り直しても打ちかけのテンプレートを残す', async () => {
	originalViewport = { width: window.innerWidth, height: window.innerHeight };
	await page.viewport(390, 844);
	const content = {
		id: 5,
		title: '教材',
		type: 'folder',
		parentId: null,
		visibility: 'public',
		createdBy: 1,
		listView: true,
		titleTemplate: '{fileName}'
	};
	const data = { axes: [], content, contents: [content], contentId: 5 };
	const axes = await render(AxesPage, { params: { id: '5' }, data: data as never });
	refreshAll.mockImplementation(async () =>
		axes.rerender({ params: { id: '5' }, data: { ...data, content: { ...content } } as never })
	);
	rescanArchive.mockResolvedValue({
		ok: true,
		result: { added: 3, removed: 0, total: 3, cancelled: false }
	});
	const children = createRawSnippet(() => ({ render: () => '<span></span>' }));
	await render(ContentLayout, { params: { id: '5' }, data: data as never, children });
	const template = page.getByRole('textbox', { name: '表示タイトルのテンプレート' });
	await userEvent.fill(template, '{fileName} 書きかけ');
	await page.getByRole('button', { name: '教材 の操作' }).click();
	await page.getByRole('menuitem', { name: '再スキャンする' }).click();
	await expect.poll(() => refreshAll.mock.calls.length).toBe(1);
	await expect.element(template).toHaveValue('{fileName} 書きかけ');
});
