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

it('HTML ページとして開くフォルダーでは、HTML の行だけを新しいタブのページとして開く', async () => {
	const row = (name: string, htmlPages: boolean) => ({
		source: { kind: 'content', id: 1 },
		path: `報告 1/${name}`,
		htmlPages,
		entry: {
			name,
			isDir: false,
			isText: true,
			size: 1,
			modifiedAt: null,
			image: null,
			thumbnail: false
		}
	});
	await render(FolderEntryList, {
		rows: [
			row('index.html', true),
			row('OLD.HTM', true),
			row('memo.txt', true),
			row('source.html', false)
		] as never,
		dirHref: () => '',
		linksHref: () => undefined
	});
	for (const name of ['index.html', 'OLD.HTM']) {
		const link = page.getByRole('link', { name: `${name} 新しいタブで開きます` });
		await expect.element(link).toHaveAttribute('target', '_blank');
		await expect
			.element(link)
			.toHaveAttribute('href', `/html/1/${encodeURIComponent('報告 1')}/${name}`);
	}
	// ほかは、今までどおりページの中のビューアーで開く。
	for (const name of ['memo.txt', 'source.html']) {
		await expect
			.element(page.getByRole('link', { name, exact: true }))
			.toHaveAttribute('href', expect.stringMatching(/^\/api\//));
	}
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
	const link = (name: string, symlink: { href?: string }, isDir = false) => ({
		...shareRow(name, isDir),
		symlink
	});
	await render(SelectionHarness, {
		rows: [
			link('写真', { href: '#photos' }, true),
			link('曲.mp3', { href: '#song' }),
			link('資料.pdf', { href: '#handout' }),
			link('古い資料', {}),
			shareRow('memo.doc')
		] as never,
		onact
	});
	// 見た目ではアイコンだけで区別するので、読み上げの名前でリンクだと伝える。
	await expect
		.element(page.getByRole('link', { name: '写真 シンボリックリンク' }))
		.toHaveAttribute('href', '#photos');
	// 音声でも、その場で鳴らさずに先を開く。
	await expect
		.element(page.getByRole('link', { name: '曲.mp3 シンボリックリンク' }))
		.toHaveAttribute('href', '#song');
	await expect
		.element(page.getByRole('link', { name: '資料.pdf シンボリックリンク' }))
		.toHaveAttribute('href', '#handout');
	await expect.element(page.getByText('開けません')).toBeVisible();
	await expect
		.element(page.getByRole('link', { name: '古い資料 シンボリックリンク' }))
		.not.toBeInTheDocument();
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
