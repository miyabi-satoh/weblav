/** `url` を読む。http・https でない・読めない URL は `undefined`。 */
export function parseHttpUrl(url: string): URL | undefined {
	let parsed: URL;
	try {
		parsed = new URL(url);
	} catch {
		return undefined;
	}
	return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed : undefined;
}
