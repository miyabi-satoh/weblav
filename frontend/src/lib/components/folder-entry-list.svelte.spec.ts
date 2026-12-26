import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import FolderEntryList from './folder-entry-list.svelte';
import SelectionHarness from './folder-entry-list-selection.test.svelte';

it('ビューアーのないファイルの行は新しいタブで開く', async () => {
	await render(FolderEntryList, {
		rows: [
			{
				source: { kind: 'content', id: 1 },
				path: 'old.doc',
				entry: {
					name: 'old.doc',
					isDir: false,
					isText: false,
					size: 1,
					modifiedAt: null,
					image: null,
					thumbnail: false
				}
			}
		] as never,
		dirHref: () => '',
		linksHref: () => undefined
	});
	await expect
		.element(page.getByRole('link', { name: /old.doc/ }))
		.toHaveAttribute('target', '_blank');
});

function shareRow(name: string, isDir = false) {
	return {
		source: { kind: 'share', id: 1 },
		path: `教材/${name}`,
		entry: { name, isDir, isText: false, size: 1, modifiedAt: null, image: null, thumbnail: false }
	};
}

it('選んでいる間は、行を押すと選ぶ・外すになり、選んだ行を操作に渡す', async () => {
	const onact = vi.fn();
	await render(SelectionHarness, {
		rows: [shareRow('英検', true), shareRow('音声.mp3'), shareRow('memo.doc')] as never,
		onact
	});
	await expect.element(page.getByText('3 件')).toBeVisible();
	await page.getByRole('button', { name: '選択' }).click();

	// 開く・再生する・⋮ は出さない。
	await expect.element(page.getByRole('checkbox', { name: '英検' })).toBeVisible();
	await expect.element(page.getByRole('link')).not.toBeInTheDocument();
	await expect
		.element(page.getByRole('button', { name: '音声.mp3 の操作' }))
		.not.toBeInTheDocument();
	await expect.element(page.getByRole('status')).toHaveTextContent('0 件');

	// チェックボックスの外 (行の文字) を押しても選べる。
	await page.getByText('音声.mp3').click();
	await page.getByRole('checkbox', { name: '英検' }).click();
	await expect.element(page.getByRole('status')).toHaveTextContent('2 件');
	const all = page.getByRole('checkbox', { name: 'すべて選択' });
	await expect.element(all).toHaveAttribute('aria-checked', 'mixed');
	await page.getByRole('button', { name: 'まとめて操作' }).click();
	expect(onact).toHaveBeenLastCalledWith(['教材/英検', '教材/音声.mp3']);

	await all.click();
	await expect.element(page.getByRole('status')).toHaveTextContent('3 件');
	await all.click();
	await expect.element(page.getByRole('status')).toHaveTextContent('0 件');

	await page.getByRole('button', { name: '完了' }).click();
	await expect.element(page.getByRole('checkbox')).not.toBeInTheDocument();
	await expect.element(page.getByRole('button', { name: '選択' })).toHaveFocus();
});

it('シンボリックリンクの行は開くだけで、⋮ を出さず、その場で鳴らす・見せることもせず、選べない', async () => {
	const onact = vi.fn();
	const link = (name: string, symlink: { href?: string; text: string }, isDir = false) => ({
		...shareRow(name, isDir),
		badge: 'シンボリックリンク',
		symlink
	});
	await render(SelectionHarness, {
		rows: [
			link('写真', { href: '#photos', text: '→ 保管 / 写真' }, true),
			link('曲.mp3', { href: '#song', text: '→ 保管 / 曲.mp3' }),
			link('資料.pdf', { href: '#handout', text: '→ 保管 / 資料.pdf' }),
			link('古い資料', { text: '開けません' }),
			shareRow('memo.doc')
		] as never,
		onact
	});
	await expect.element(page.getByRole('link', { name: '写真' })).toHaveAttribute('href', '#photos');
	await expect.element(page.getByText('→ 保管 / 写真')).toBeVisible();
	// 音声でも、その場で鳴らさずに先を開く。
	await expect.element(page.getByRole('link', { name: '曲.mp3' })).toHaveAttribute('href', '#song');
	await expect
		.element(page.getByRole('link', { name: '資料.pdf' }))
		.toHaveAttribute('href', '#handout');
	await expect.element(page.getByText('開けません')).toBeVisible();
	await expect.element(page.getByRole('link', { name: '古い資料' })).not.toBeInTheDocument();
	await expect.element(page.getByRole('button', { name: 'memo.doc の操作' })).toBeVisible();
	await expect.element(page.getByRole('button', { name: '写真 の操作' })).not.toBeInTheDocument();

	await page.getByRole('button', { name: '選択' }).click();
	await expect.element(page.getByRole('link')).not.toBeInTheDocument();
	await expect.element(page.getByRole('checkbox', { name: '写真' })).toBeDisabled();
	const all = page.getByRole('checkbox', { name: 'すべて選択' });
	await all.click();
	await expect.element(all).toHaveAttribute('aria-checked', 'true');
	await expect.element(page.getByRole('status')).toHaveTextContent('1 件');
	await page.getByRole('button', { name: 'まとめて操作' }).click();
	expect(onact).toHaveBeenLastCalledWith(['教材/memo.doc']);
});
