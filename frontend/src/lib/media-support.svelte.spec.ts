import { afterEach, expect, it, vi } from 'vitest';
import { playbackSoftwareMissing } from './media-support';

afterEach(() => vi.restoreAllMocks());

it('looks for missing playback software only in the app window', () => {
	vi.spyOn(HTMLMediaElement.prototype, 'canPlayType').mockReturnValue('');
	expect(playbackSoftwareMissing(true)).toBe(true);
	expect(playbackSoftwareMissing(false)).toBe(false);
});

it('treats a media element that does nothing as missing software', () => {
	vi.spyOn(document, 'createElement').mockReturnValue(document.createElement('div'));
	expect(playbackSoftwareMissing(true)).toBe(true);
});

it('does not report missing software when common videos can be played', () => {
	vi.spyOn(HTMLMediaElement.prototype, 'canPlayType').mockReturnValue('probably');
	expect(playbackSoftwareMissing(true)).toBe(false);
});
