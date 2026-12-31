import { expect, it } from 'vitest';
import { createRawSnippet } from 'svelte';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
// はみ出しは CSS で決まるので、画面と同じ CSS を当てる。
import '../../routes/layout.css';
import ConfirmDialog from './confirm-dialog.svelte';

it('空白のない長い名前を、ダイアログの幅の中で折り返す', async () => {
	const name = 'a'.repeat(120);
	await render(ConfirmDialog, {
		open: true,
		title: name,
		busy: false,
		onconfirm: () => {},
		children: createRawSnippet(() => ({ render: () => `<span>${name}</span>` }))
	});
	const dialog = page.getByRole('alertdialog');
	await expect.element(dialog).toBeVisible();
	const element = dialog.element();
	expect(element.scrollWidth).toBeLessThanOrEqual(element.clientWidth);
});
