import assert from 'node:assert/strict';
import test from 'node:test';
import { parseList, parseScenarios } from './check-e2e-list.mjs';

test('scenario の文字列の題と一覧を読む', () => {
	assert.deepEqual(
		parseScenarios(
			`// scenario('無視')\nscenario('一つ', async () => {}); scenario("二つ", { skip: true }, () => {});`
		),
		['一つ', '二つ']
	);
	assert.throws(() => parseScenarios('scenario(title, () => {})'), /文字列リテラル/);
	assert.throws(() => parseScenarios("scenario('題' + suffix, () => {})"), /単独/);
	assert.deepEqual(
		[...parseList('## macOS の確認の一覧\n\n### x.test.mjs\n- 一つ\n- 二つ\n').entries()],
		[['x.test.mjs', ['一つ', '二つ']]]
	);
});

test('Playwright の test の題と一覧を読み、test.use などは数えない', () => {
	assert.deepEqual(
		parseScenarios(
			`test.use({ locale: 'de-DE' });\ntest('一つ', async ({ page }) => { test.slow(); });\n// test('無視')\nbase.test('別', () => {});`,
			'x.e2e.ts',
			'test'
		),
		['一つ']
	);
	assert.deepEqual(
		[
			...parseList(
				'## Playwright の E2E の一覧\n\n### x.e2e.ts\n- 一つ\n  - 要件: 字下げは読まない\n\n## 次の節\n- 外\n',
				'Playwright の E2E の一覧',
				'.e2e.ts'
			).entries()
		],
		[['x.e2e.ts', ['一つ']]]
	);
});
