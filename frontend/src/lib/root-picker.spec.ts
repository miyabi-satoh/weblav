import { expect, it, vi } from 'vitest';
import * as m from '#lib/paraglide/messages.js';
import { pickRootFolder } from './root-picker';
import type { ErrorDialogState } from './error-dialog-state.svelte';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));

it('フォルダー選択が既に開いているときはその旨を知らせる', async () => {
	post.mockResolvedValue({ response: new Response(null, { status: 409 }) });
	const show = vi.fn();
	const dialog = { show } as unknown as ErrorDialogState;

	await expect(pickRootFolder(dialog)).resolves.toBeNull();
	expect(show).toHaveBeenCalledWith(m.admin_roots_picker_already_open());
});
