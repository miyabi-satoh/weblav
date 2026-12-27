import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ConfirmRegister from './confirm-register.svelte';

const { get } = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));
afterEach(() => get.mockReset());

async function renderUncountable(countOptional: boolean) {
	get.mockResolvedValue({
		error: { error: { code: 'not_found', message: 'not found' } },
		response: new Response(null, { status: 404 })
	});
	const onconfirm = vi.fn();
	await render(ConfirmRegister, {
		props: {
			open: true,
			contentType: 'folder',
			path: '/nas/写真',
			pathLabel: '写真',
			visibility: 'public',
			editing: true,
			countOptional,
			onconfirm
		}
	});
	await expect.element(page.getByText('見つかりません', { exact: false })).toBeVisible();
	return onconfirm;
}

it('場所を変えない保存は、数えられなくても続けられる', async () => {
	const onconfirm = await renderUncountable(true);
	await expect
		.element(page.getByText('この場所のファイルすべてを閲覧できます', { exact: false }))
		.toBeVisible();
	await page.getByRole('button', { name: '保存' }).click();
	expect(onconfirm).toHaveBeenCalledTimes(1);
});

it('場所を変える保存は、数えられなければ続けられない', async () => {
	await renderUncountable(false);
	await expect.element(page.getByRole('button', { name: '保存' })).toBeDisabled();
});
