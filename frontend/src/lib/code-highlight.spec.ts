import { describe, expect, it } from 'vitest';
import { highlightCode } from './code-highlight';

describe('highlightCode (Markdown)', () => {
	it('先頭のフロントマターに YAML の色を付け、見出しにしない', async () => {
		const html = await highlightCode('a.md', '---\nstatus: open\nafter: 1\n---\n# 題\n');
		expect(html).toContain('<span class="hljs-attr">after:</span>');
		expect(html?.match(/hljs-section/g)).toHaveLength(1);
		expect(html).toContain('<span class="hljs-section"># 題</span>');
	});

	it('本文の途中の --- で囲んだ部分と下線の見出しは、Markdown のまま', async () => {
		const html = await highlightCode('a.md', '---\na: 1\n---\n---\nb: 2\n---\n');
		expect(html).toContain('<span class="hljs-attr">a:</span>');
		expect(html).not.toContain('<span class="hljs-attr">b:</span>');
		expect(html).toContain('hljs-section');
	});

	it('字下げした続きの行をコードとみなさず、囲んだコードには色を付ける', async () => {
		const html = await highlightCode(
			'a.md',
			'- 項目\n\n    続きの **強調**\n    - 中の項目\n\n```\ncode\n```\n'
		);
		expect(html).toContain('続きの <span class="hljs-strong">**強調**</span>');
		expect(html?.match(/hljs-code/g)).toHaveLength(1);
		expect(html).toContain('<span class="hljs-code">```\ncode\n```</span>');
	});
});
