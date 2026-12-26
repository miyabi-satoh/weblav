import { afterEach, describe, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareList from './share-list.svelte';

const { state, put, refreshAll } = vi.hoisted(() => ({
	state: { data: { user: { role: 'user' } } },
	put: vi.fn(),
	refreshAll: vi.fn()
}));
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: put } }));
vi.mock('$app/navigation', () => ({ refreshAll }));
vi.mock('$app/state', () => ({ page: state }));

// 管理者にした役割を、途中で落ちたテストの後も戻す。
afterEach(() => {
	state.data.user.role = 'user';
	put.mockReset();
	refreshAll.mockReset();
});

describe('ShareList', () => {
	it('links each share to its page and tells what the user can do in it', async () => {
		await render(ShareList, {
			shares: [
				{ id: 1, name: 'Music', access: 'read', onHome: true },
				{ id: 2, name: 'Uploads', access: 'add', onHome: true },
				{ id: 3, name: 'Projects', access: 'all', onHome: true }
			]
		});

		await expect
			.element(page.getByRole('link', { name: 'Music' }))
			.toHaveAttribute('href', '/shares/1');
		await expect.element(page.getByText('読み取り専用')).toBeVisible();
		await expect.element(page.getByText('追加のみ')).toBeVisible();
		await expect.element(page.getByText('フルアクセス')).not.toBeInTheDocument();
	});
});

it('shows each admin menu and its edit link', async () => {
	state.data.user.role = 'admin';
	await render(ShareList, {
		shares: [
			{ id: 1, name: 'Music', access: 'read', onHome: true },
			{ id: 2, name: 'Projects', access: 'all', onHome: true }
		]
	});
	for (const [name, id] of [
		['Music', 1],
		['Projects', 2]
	] as const) {
		await userEvent.click(page.getByRole('button', { name: `${name} の操作` }));
		await expect
			.element(page.getByRole('menuitem', { name: '編集' }))
			.toHaveAttribute('href', `/admin/roots/${id}`);
		await userEvent.keyboard('{Escape}');
	}
});

it('does not show menus to a non-admin', async () => {
	await render(ShareList, { shares: [{ id: 1, name: 'Music', access: 'read', onHome: true }] });
	await expect.element(page.getByRole('button', { name: 'Music の操作' })).not.toBeInTheDocument();
});

it('takes a share off Home from the admin menu, only in the Home section', async () => {
	state.data.user.role = 'admin';
	put.mockResolvedValue({ data: {}, response: new Response(null, { status: 200 }) });
	const shares = [{ id: 1, name: 'Music', access: 'all' as const, onHome: true }];
	const { rerender } = await render(ShareList, { shares });
	const menuButton = page.getByRole('button', { name: 'Music の操作' });
	const takeOff = page.getByRole('menuitem', { name: 'ホームから外す' });

	await userEvent.click(menuButton);
	await expect.element(page.getByRole('menuitem', { name: '編集' })).toBeVisible();
	await expect.element(takeOff).not.toBeInTheDocument();
	await userEvent.keyboard('{Escape}');

	await rerender({ shares, home: true });
	await userEvent.click(menuButton);
	await userEvent.click(takeOff);
	await vi.waitFor(() => expect(refreshAll).toHaveBeenCalledOnce());
	expect(put).toHaveBeenCalledExactlyOnceWith('/api/v1/admin/roots/{id}/home', {
		params: { path: { id: 1 } },
		body: { onHome: false }
	});
});
