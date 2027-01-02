import { afterEach, expect, it, vi } from 'vitest';
import { playbackSoftwareMissing } from './media-support';

afterEach(() => vi.restoreAllMocks());

/** ファイルを `type` で返し、`playable` を含む型だけを再生できるコンピューターにする */
function serve(type: string, playable: string[], status = 200) {
	vi.spyOn(window, 'fetch').mockResolvedValue(
		new Response(null, { status, headers: { 'content-type': type } })
	);
	vi.spyOn(HTMLMediaElement.prototype, 'canPlayType').mockImplementation((asked) =>
		playable.some((part) => asked.includes(part)) ? 'probably' : ''
	);
}

it.each([
	['video/mp4', ['vp9', 'opus'], true],
	['video/quicktime', ['avc1'], false],
	['audio/mp4', ['opus'], true],
	['audio/mp4', ['mp4a'], false],
	['audio/ogg', ['avc1', 'mp4a'], true],
	['audio/ogg', ['opus'], false],
	['audio/mpeg', ['audio/mpeg'], false],
	['audio/mpeg', [], true],
	['audio/x-ms-wma', [], false],
	['text/html', [], false]
])('%s with %j playable: software missing is %s', async (type, playable, missing) => {
	serve(type, playable);
	expect(await playbackSoftwareMissing(true, '/file')).toBe(missing);
});

it('does not blame the software when the file is gone or the server does not respond', async () => {
	serve('video/mp4', [], 404);
	expect(await playbackSoftwareMissing(true, '/file')).toBe(false);
	vi.spyOn(window, 'fetch').mockRejectedValue(new TypeError('Failed to fetch'));
	expect(await playbackSoftwareMissing(true, '/file')).toBe(false);
});

it('looks only in the app window', async () => {
	serve('video/mp4', []);
	expect(await playbackSoftwareMissing(false, '/file')).toBe(false);
});

it('treats a media element that does nothing as missing software', async () => {
	vi.spyOn(document, 'createElement').mockReturnValue(document.createElement('div'));
	expect(await playbackSoftwareMissing(true, '/file')).toBe(true);
});
