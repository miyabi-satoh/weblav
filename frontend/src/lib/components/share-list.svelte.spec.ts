import { afterEach, describe, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareList from './share-list.svelte';

const { state } = vi.hoisted(() => ({ state: { data: { user: { role: 'user' } } } }));
vi.mock('$app/state', () => ({ page: state }));

// 管理者にした役割を、途中で落ちたテストの後も戻す。
afterEach(() => {
	state.data.user.role = 'user';
});

describe('ShareList', () => {
	it('links each share to its page and tells what the user can do in it', async () => {
		await render(ShareList, {
			shares: [
				{ id: 1, name: 'Music', access: 'read' },
				{ id: 2, name: 'Uploads', access: 'add' },
				{ id: 3, name: 'Projects', access: 'all' }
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
			{ id: 1, name: 'Music', access: 'read' },
			{ id: 2, name: 'Projects', access: 'all' }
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
	await render(ShareList, { shares: [{ id: 1, name: 'Music', access: 'read' }] });
	await expect.element(page.getByRole('button', { name: 'Music の操作' })).not.toBeInTheDocument();
});
