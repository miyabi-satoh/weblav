import { describe, expect, it } from 'vitest';
import { visibilityMark, shareAccessMark } from './row-marks';

describe('visibilityMark', () => {
	it('shows only a stricter visibility than the baseline', () => {
		expect(visibilityMark('public', 'public')).toBeUndefined();
		expect(visibilityMark('authenticated', 'public')?.label).toBe('Logged-in users only');
		expect(visibilityMark('authenticated', 'authenticated')).toBeUndefined();
		expect(visibilityMark('private', 'public')?.label).toBe('Only you');
		expect(visibilityMark('private', 'public', true)?.label).toBe('Creator only');
		expect(visibilityMark('hidden', 'private')?.label).toBe('Hidden');
		expect(visibilityMark('private', 'hidden')).toBeUndefined();
	});
});

describe('shareAccessMark', () => {
	it('shows read and add, but not full access', () => {
		expect(shareAccessMark('read')).toBeDefined();
		expect(shareAccessMark('add')).toBeDefined();
		expect(shareAccessMark('all')).toBeUndefined();
		expect(shareAccessMark('none')).toBeUndefined();
	});
});
