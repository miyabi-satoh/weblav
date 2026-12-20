import { describe, expect, it } from 'vitest';
import { renderFrontMatterTable, splitFrontMatter } from './front-matter';

describe('splitFrontMatter', () => {
	it.each([
		['LF', '---\na: 1\n---\n# 本文\n'],
		['CRLF', '---\r\na: 1\r\n---\r\n# 本文\r\n'],
		['コメントから始まる', '---\n# 説明\na: 1\n---\n# 本文\n'],
		['引用符の項目名', '---\n"a b": 1\n---\n# 本文\n'],
		['値が次の行から', '---\na:\n  - 1\n---\n# 本文\n']
	])('先頭のフロントマターを本文と分ける (%s)', (_, text) => {
		const result = splitFrontMatter(text);
		expect(result?.body.trim()).toBe('# 本文');
		expect(result && result.raw + result.body).toBe(text);
	});

	it('本文のないファイルは、閉じの --- で終わってよい', () => {
		expect(splitFrontMatter('---\na: 1\n---')?.yaml).toBe('a: 1\n');
	});

	it.each([
		['先頭にない', '# 題\n\n---\na: 1\n---\n'],
		['閉じていない', '---\na: 1\n\n# 本文\n'],
		['区切り線の後に空行がある', '---\n\n注: 本文\n\n---\n'],
		['区切り線の後が本文', '---\n本文\n---\n'],
		['区切り線の後が URL', '---\nhttps://example.com\n---\n'],
		['区切り線の後が箇条書き', '---\n- a: 1\n---\n'],
		['中が空', '---\n---\n']
	])('フロントマターとみなさない (%s)', (_, text) => {
		expect(splitFrontMatter(text)).toBeUndefined();
	});

	it('閉じのない長い入力でも、長さの二乗の時間をかけない', () => {
		const started = performance.now();
		for (const text of [
			'---\na' + ' '.repeat(256 * 1024),
			'---\n' + '#\n'.repeat(128 * 1024),
			'---\na: 1\n' + 'b\r\n'.repeat(85 * 1024)
		]) {
			expect(splitFrontMatter(text)).toBeUndefined();
		}
		expect(performance.now() - started).toBeLessThan(1000);
	});
});

describe('renderFrontMatterTable', () => {
	it('値を、書かれたとおりの文字で、書かれた順に出す', async () => {
		expect(await renderFrontMatterTable('b: 1.10\n2: 2026-12-21\na: true\nn:\n')).toBe(
			'<table><tbody><tr><th>b</th><td>1.10</td></tr><tr><th>2</th><td>2026-12-21</td></tr>' +
				'<tr><th>a</th><td>true</td></tr><tr><th>n</th><td></td></tr></tbody></table>'
		);
	});

	it('文字の一覧はつなぎ、入れ子の値は YAML のコードの塊にする', async () => {
		const html = await renderFrontMatterTable(
			'tags: [a, b]\nmeta:\n  v: "1.0"\n  env:\n    - key: <X>\n'
		);
		expect(html).toContain('<tr><th>tags</th><td>a, b</td></tr>');
		expect(html).toMatch(
			/<th>meta<\/th><td><pre><code class="language-yaml">v: ["&#39;quot;]*1\.0["&#39;quot;]*\nenv:\n *- key: &lt;X&gt;\n<\/code><\/pre><\/td>/
		);
	});

	it('複数行の値の改行を残し、HTML をエスケープする', async () => {
		expect(await renderFrontMatterTable('a: |\n  <b>1</b>\n  2\n')).toContain(
			'<td>&lt;b&gt;1&lt;/b&gt;<br>2</td>'
		);
	});

	it.each([
		['YAML として読めない', 'a: b: c\n'],
		['エイリアスを使う', 'a: &x [1]\nb: [*x, *x]\n']
	])('表にしない (%s)', async (_, yaml) => {
		expect(await renderFrontMatterTable(yaml)).toBeUndefined();
	});
});
