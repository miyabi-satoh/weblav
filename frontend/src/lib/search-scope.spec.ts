import { describe, expect, it } from 'vitest';
import {
	decodeSearchScope,
	encodeSearchScope,
	searchScopesFromQuery,
	searchScopeLevels
} from './search-scope';

describe('searchScopeLevels', () => {
	it('is empty outside folder levels', () => {
		expect(searchScopeLevels(undefined)).toEqual({ upper: '', last: '' });
		expect(searchScopeLevels('')).toEqual({ upper: '', last: '' });
	});

	it('shows up to the last two levels', () => {
		expect(searchScopeLevels('2025')).toEqual({ upper: '', last: ' / 2025' });
		expect(searchScopeLevels('2025/2')).toEqual({ upper: ' / 2025', last: ' / 2' });
	});

	it('elides the levels above the last two', () => {
		expect(searchScopeLevels('eiken/2025/2')).toEqual({ upper: ' / … / 2025', last: ' / 2' });
	});
});

describe('search scopes', () => {
	it('reads repeated scopes and drops malformed and duplicate values', () => {
		expect(
			searchScopesFromQuery(
				new URL('http://x/search?scope=s3:2024&scope=c9&scope=s3:2024&scope=c5:')
			)
		).toEqual([
			{ kind: 'share', id: '3', path: '2024' },
			{ kind: 'content', id: '9', path: '' }
		]);
	});
	it('round trips paths containing colons', () => {
		const scope = { kind: 'content' as const, id: '5', path: 'a:b' };
		expect(decodeSearchScope(encodeSearchScope(scope))).toEqual(scope);
		for (const value of ['c', 'cx', 'x3', 'c5:']) expect(decodeSearchScope(value)).toBeNull();
	});
});
