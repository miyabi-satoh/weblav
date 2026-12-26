import { describe, expect, it } from 'vitest';
import {
	accessAtLeast,
	canAddTo,
	childSharePath,
	lastSegment,
	shareEntryHref,
	shareRowActions,
	shareSelectionActions
} from './share-ops';

const file = { listed: false };

describe('shareRowActions', () => {
	it('offers only reading actions where the viewer can only read', () => {
		expect(shareRowActions('read', file, true)).toEqual(['copy', 'download', 'listOnHome']);
	});

	it('does not offer rename, move or delete where the viewer can only add', () => {
		expect(shareRowActions('add', file, true)).toEqual(['copy', 'download', 'listOnHome']);
	});

	it('offers every action where the viewer can do everything', () => {
		expect(shareRowActions('all', file, true)).toEqual([
			'rename',
			'move',
			'copy',
			'download',
			'listOnHome',
			'delete'
		]);
	});

	it('drops copy when no share accepts additions', () => {
		expect(shareRowActions('all', file, false)).not.toContain('copy');
	});

	it('does not offer listing an entry that is already listed', () => {
		expect(shareRowActions('read', { listed: true }, true)).toEqual(['copy', 'download']);
	});
});

describe('shareSelectionActions', () => {
	it('offers what the row menu offers, except what works on one entry only', () => {
		expect(shareSelectionActions('all', true)).toEqual(['move', 'copy', 'download', 'delete']);
		expect(shareSelectionActions('read', false)).toEqual(['download']);
	});
});

describe('access helpers', () => {
	it('orders access levels like the server', () => {
		expect(accessAtLeast('all', 'add')).toBe(true);
		expect(accessAtLeast('add', 'all')).toBe(false);
		expect(accessAtLeast('none', 'read')).toBe(false);
		expect(canAddTo('read')).toBe(false);
		expect(canAddTo('add')).toBe(true);
	});
});

describe('share paths', () => {
	it('joins a name onto the folder path', () => {
		expect(childSharePath('', 'a.txt')).toBe('a.txt');
		expect(childSharePath('教材/英検', 'a.txt')).toBe('教材/英検/a.txt');
	});

	it('opens a folder itself, and a file in the folder that holds it', () => {
		expect(shareEntryHref('/shares/2', 'title', 'a/b', true)).toBe('/shares/2?path=a%2Fb');
		expect(shareEntryHref('/shares/2', 'new', '', true)).toBe('/shares/2?sort=new');
		expect(shareEntryHref('/shares/2', 'title', 'a/b/x.pdf', false)).toBe(
			'/shares/2?path=a%2Fb&preview=a%2Fb%2Fx.pdf'
		);
		expect(shareEntryHref('/shares/2', 'title', 'x.pdf', false)).toBe('/shares/2?preview=x.pdf');
	});

	it('names the share itself by the fallback', () => {
		expect(lastSegment('', '教材')).toBe('教材');
		expect(lastSegment('教材/英検', '教材')).toBe('英検');
	});
});
