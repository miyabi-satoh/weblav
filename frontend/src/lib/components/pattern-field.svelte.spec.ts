import { expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import PatternField from './pattern-field.svelte';
import { ok } from '#lib/spec-support.ts';

const props = { label: '名前のパターン', help: '1行に1つ書きます。', emptyText: 'なし' };
const saved = ok(undefined);
const edit = page.getByRole('button', { name: '編集... 名前のパターン' });
const dialog = page.getByRole('dialog');
const textarea = dialog.getByRole('textbox');
const save = dialog.getByRole('button', { name: '保存', exact: true });

it('保存できたら、ダイアログを閉じる', async () => {
	const onsave = vi.fn().mockResolvedValue(saved);
	await render(PatternField, { ...props, value: '*.tmp', onsave });
	await edit.click();
	await userEvent.fill(textarea, '*.bak');
	await save.click();
	await expect.element(dialog).not.toBeInTheDocument();
	expect(onsave).toHaveBeenCalledExactlyOnceWith('*.bak');
});

it('保存できなければ、理由をダイアログの中に出し、書いた内容を残して保存し直せる', async () => {
	const onsave = vi
		.fn()
		.mockResolvedValueOnce({
			error: {
				error: {
					code: 'invalid_request_body',
					message: '',
					detail: { kind: 'hiddenPatternNotName', pattern: 'docs/private' }
				}
			},
			response: new Response(null, { status: 422 })
		})
		.mockResolvedValueOnce(saved);
	await render(PatternField, { ...props, value: '', onsave });
	await edit.click();
	await userEvent.fill(textarea, 'docs/private');
	await save.click();
	await expect
		.element(dialog.getByRole('alert'))
		.toHaveTextContent(
			'「docs/private」は使えません。名前のパターンでは、フォルダーの区切り (/ など) は末尾にしか使えません。'
		);
	await expect.element(textarea).toHaveValue('docs/private');
	await expect.element(textarea).toHaveFocus();
	await userEvent.fill(textarea, 'private/');
	await save.click();
	await expect.element(dialog).not.toBeInTheDocument();
	expect(onsave).toHaveBeenLastCalledWith('private/');
});

it('保存中は閉じられない', async () => {
	const pending = Promise.withResolvers<typeof saved>();
	await render(PatternField, { ...props, value: '', onsave: () => pending.promise });
	await edit.click();
	await userEvent.fill(textarea, '*.bak');
	await save.click();
	await expect.element(dialog.getByRole('button', { name: 'キャンセル' })).toBeDisabled();
	await dialog.getByRole('button', { name: '閉じる' }).click();
	await expect.element(dialog).toHaveAttribute('data-state', 'open');
	pending.resolve(saved);
	await expect.element(dialog).not.toBeInTheDocument();
});

it('変えずに保存を押すと、送らずに閉じる', async () => {
	const onsave = vi.fn();
	await render(PatternField, { ...props, value: '*.tmp', onsave });
	await edit.click();
	await save.click();
	await expect.element(dialog).not.toBeInTheDocument();
	expect(onsave).not.toHaveBeenCalled();
});

it('既定値に戻す操作は欄に入れるだけで、保存を押すまで送らない', async () => {
	const onsave = vi.fn().mockResolvedValue(saved);
	await render(PatternField, { ...props, value: '*.tmp', defaultPatterns: '.*\n@eaDir/', onsave });
	await edit.click();
	const reset = dialog.getByRole('button', { name: '既定値に戻す: 名前のパターン' });
	await reset.click();
	await expect.element(textarea).toHaveValue('.*\n@eaDir/');
	await expect.element(textarea).toHaveFocus();
	await expect.element(reset).not.toBeInTheDocument();
	expect(onsave).not.toHaveBeenCalled();
	await save.click();
	await expect.element(dialog).not.toBeInTheDocument();
	expect(onsave).toHaveBeenCalledExactlyOnceWith('.*\n@eaDir/');
});

it('保存を渡さなければ、確定しても値に入れるだけにする', async () => {
	await render(PatternField, { ...props, value: '*.tmp' });
	await edit.click();
	await userEvent.fill(textarea, '*.bak');
	await dialog.getByRole('button', { name: 'このパターンにする' }).click();
	await expect.element(dialog).not.toBeInTheDocument();
	await expect.element(page.getByText('*.bak')).toBeVisible();
});

it('開くと欄にフォーカスがあり、書き方のページへは新しいタブで移る', async () => {
	await render(PatternField, { ...props, value: '*.tmp' });
	await edit.click();
	await expect.element(textarea).toHaveFocus();
	const link = dialog.getByRole('link', { name: 'パターンの書き方' });
	await expect.element(link).toHaveAttribute('href', '/help/patterns');
	await expect.element(link).toHaveAttribute('target', '_blank');
});
