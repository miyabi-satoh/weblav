import { settle } from '#lib/spec-support.ts';
import { describe, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareNameDialog from './share-name-dialog.svelte';

describe('ShareNameDialog', () => {
	it('selects the name without its extension when renaming a file', async () => {
		await render(ShareNameDialog, {
			props: {
				open: true,
				title: '名前の変更',
				submitLabel: '変更',
				initialName: 'report.final.pdf',
				selectStem: true,
				request: vi.fn(),
				ondone: () => {}
			}
		});

		const input = page.getByRole('textbox', { name: '名前' });
		await expect.element(input).toHaveFocus();
		const element = input.element() as HTMLInputElement;
		expect([element.selectionStart, element.selectionEnd]).toEqual([0, 'report.final'.length]);
	});

	it('keeps the dialog open and shows why when the name is taken', async () => {
		const request = vi.fn().mockResolvedValue({
			error: {
				error: {
					code: 'invalid_request_body',
					message: '',
					detail: { kind: 'entryNameTaken', name: 'a' }
				}
			},
			response: new Response(null, { status: 422 })
		});
		const ondone = vi.fn();
		await render(ShareNameDialog, {
			props: { open: true, title: '新しいフォルダー', submitLabel: '作成', request, ondone }
		});

		await userEvent.fill(page.getByRole('textbox', { name: '名前' }), ' a ');
		await userEvent.click(page.getByRole('button', { name: '作成' }));

		await expect
			.element(page.getByText('「a」という名前のものがすでにあります', { exact: false }))
			.toBeVisible();
		expect(request).toHaveBeenCalledWith('a');
		expect(ondone).not.toHaveBeenCalled();
	});

	it('stays open when a request sent before it was reopened finishes', async () => {
		const { promise, resolve: answer } = Promise.withResolvers<unknown>();
		const request = vi.fn().mockReturnValue(promise);
		const ondone = vi.fn();
		const props = { title: '新しいフォルダー', submitLabel: '作成', request, ondone };
		const { rerender } = await render(ShareNameDialog, { props: { open: true, ...props } });
		await userEvent.fill(page.getByRole('textbox', { name: '名前' }), 'a');
		await userEvent.click(page.getByRole('button', { name: '作成' }));
		await expect.poll(() => request.mock.calls.length).toBe(1);

		await rerender({ open: false });
		await expect.element(page.getByRole('dialog')).not.toBeInTheDocument();
		await rerender({ open: true });
		await expect.element(page.getByRole('dialog')).toBeVisible();
		answer({ response: new Response(null, { status: 201 }) });
		await expect.poll(() => ondone.mock.calls.length).toBe(1);
		// `ondone` の後の処理まで進めてから見る。
		await settle();
		await expect.element(page.getByRole('dialog')).toHaveAttribute('data-state', 'open');
	});
});
