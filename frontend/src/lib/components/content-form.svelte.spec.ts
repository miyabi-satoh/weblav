import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ContentForm from './content-form.svelte';
import { ContentFormState, contentFormVisibilityNote } from '#lib/content-form.svelte.ts';

it('親の公開範囲が厳しいとき実際の見え方を欄の下に示す', async () => {
	const form = new ContentFormState();
	form.resetForCreate('1');
	form.chooseType('folder');
	const parent = { id: 1, type: 'group', parentId: null, visibility: 'authenticated' };
	const visibilityNote = contentFormVisibilityNote(form, new Map([[1, parent as never]]));
	await render(ContentForm, {
		form,
		variant: 'create',
		visibilityOptions: ['public', 'authenticated'],
		visibilityNote,
		onchoosepath: vi.fn()
	});
	await expect
		.element(page.getByText('親のグループの公開範囲により、実際には「ログインした人」になります。'))
		.toBeVisible();
});

it('一覧の表示を使うときだけ自動の再スキャンを出す', async () => {
	const form = new ContentFormState();
	form.resetForCreate();
	form.chooseType('folder');
	await render(ContentForm, { form, variant: 'edit', onchoosepath: vi.fn() });
	expect(document.getElementById('content-auto-rescan-legend')).toBeNull();
	await page.elementLocator(document.getElementById('content-list-view') as HTMLElement).click();
	await expect
		.element(
			page.elementLocator(document.getElementById('content-auto-rescan-legend') as HTMLElement)
		)
		.toBeVisible();
});
