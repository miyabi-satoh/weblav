import assert from 'node:assert/strict';
import test from 'node:test';
import { checkText } from './check-ui-text-rules.mjs';

const layout = 'frontend/src/routes/layout.css';

test('対象の折り返しと placeholder を検出する', () => {
	assert.equal(checkText('frontend/src/a.svelte', '<input placeholder="x">').length, 1);
	assert.equal(checkText('frontend/src/a.ts', 'const c = "text-pretty"').length, 1);
	assert.equal(checkText('frontend/src/a.css', 'h1 { text-wrap: balance; }').length, 1);
	assert.equal(checkText('frontend/src/a.css', 'h1 { word-break: auto-phrase; }').length, 1);
	for (const selector of [
		'html',
		'body',
		':root',
		'*',
		':lang(ja)',
		'h1, body',
		':is(body, h1)',
		'html.dark h1',
		':lang(ja) *'
	]) {
		assert.equal(checkText(layout, `${selector} { word-break: auto-phrase; }`).length, 1);
	}
});

test('短い文と shadcn の上書きは許す', () => {
	assert.deepEqual(checkText(layout, ':lang(ja) :is(h1, button) { word-break: auto-phrase; }'), []);
	assert.deepEqual(checkText(layout, "[class*='title'] { word-break: auto-phrase; }"), []);
	assert.deepEqual(checkText(layout, "[class *= ' body'] { word-break: auto-phrase; }"), []);
	assert.deepEqual(
		checkText(layout, ":lang(ja) [data-slot='field-description'] { text-wrap: wrap; }"),
		[]
	);
});
