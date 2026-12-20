import { createRawSnippet } from 'svelte';
import { describe, expect, it } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import BrowseHeading from './browse-heading.svelte';

const base = { heading: '2024', contentTitle: 'Class files', editHref: '/contents/1' };
const addItems = createRawSnippet(() => ({ render: () => '<div role="menuitem">Upload</div>' }));
const menuButton = page.getByRole('button', { name: '2024 の操作' });
const editItem = page.getByRole('menuitem', { name: 'Class filesを編集' });
const uploadItem = page.getByRole('menuitem', { name: 'Upload' });

describe('BrowseHeading', () => {
	it('puts editing and adding in one menu where things can be added', async () => {
		await render(BrowseHeading, { ...base, addItems, canEdit: true, canAdd: true });
		await userEvent.click(menuButton);
		await expect.element(editItem).toHaveAttribute('href', '/contents/1');
		await expect.element(uploadItem).toBeVisible();
	});

	it('offers only adding to a viewer who cannot edit', async () => {
		await render(BrowseHeading, { ...base, addItems, canEdit: false, canAdd: true });
		await userEvent.click(menuButton);
		await expect.element(uploadItem).toBeVisible();
		await expect.element(editItem).not.toBeInTheDocument();
	});

	it('keeps the menu for a viewer who can only edit', async () => {
		await render(BrowseHeading, { ...base, addItems, canEdit: true, canAdd: false });
		await userEvent.click(menuButton);
		await expect.element(editItem).toBeVisible();
		await expect.element(uploadItem).not.toBeInTheDocument();
	});

	it('shows no menu to a viewer who can do neither', async () => {
		await render(BrowseHeading, { ...base, addItems, canEdit: false, canAdd: false });
		await expect.element(page.getByRole('heading', { name: '2024' })).toBeVisible();
		await expect.element(menuButton).not.toBeInTheDocument();
	});

	it('links straight to the edit page on screens where nothing can be added', async () => {
		await render(BrowseHeading, { ...base, canEdit: true });
		await expect
			.element(page.getByRole('link', { name: 'Class filesを編集' }))
			.toHaveAttribute('href', '/contents/1');
		await expect.element(menuButton).not.toBeInTheDocument();
	});
});
