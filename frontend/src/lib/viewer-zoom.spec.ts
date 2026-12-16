import { describe, expect, it } from 'vitest';
import { nextZoomStep } from './viewer-zoom';

describe('nextZoomStep', () => {
	it('moves to the next or previous step from between steps', () => {
		expect(nextZoomStep(1.2, 1)).toBe(1.25);
		expect(nextZoomStep(1.2, -1)).toBe(1.1);
	});
	it('stops at 25% and 500%', () => {
		expect(nextZoomStep(0.25, -1)).toBe(0.25);
		expect(nextZoomStep(5, 1)).toBe(5);
	});
	it('does not go below the fit minimum', () => {
		expect(nextZoomStep(0.8, -1, 0.78)).toBe(0.78);
		expect(nextZoomStep(0.78, -1, 0.78)).toBe(0.78);
	});
});
